use std::sync::Arc;

use openaide_app_server_protocol::client::{
    ClientProbeLifecycle, ClientProbeParams, ClientProbeResult, InitializeParams, InitializeResult,
    APP_SERVER_PROTOCOL_VERSION,
};
mod agent_handlers;
mod attachment_handlers;
mod background_command_handlers;
mod client_diagnostics_handlers;
mod client_handlers;
pub(crate) mod concurrent_reads;
mod delivery_signal;
mod device_handlers;
mod diagnostics_handlers;
mod file_viewer_handlers;
mod global_state_publication;
mod host_updates;
pub mod local_http;
mod messages;
mod navigation_handlers;
mod notification_handlers;
mod off_lock;
pub(crate) mod outbox;
mod project_handlers;
pub(crate) mod reliable_session;
mod request_log;
pub(crate) mod responses;
mod routing;
mod server_request_handlers;
mod settings_handlers;
mod shared_gateway;
mod shell_handlers;
pub mod stdio;
mod task_attention_handlers;
mod task_handlers;
mod terminal_handlers;
mod waiting_requests;
mod worktree_handlers;

pub use delivery_signal::DeliverySignal;
pub use messages::{GatewayOutcome, GatewayResponse, InboundProtocolMessage};
pub use shared_gateway::SharedRpcGateway;

use openaide_app_server_protocol::envelopes::RequestMeta;
use openaide_app_server_protocol::methods::{CLIENT_INITIALIZE, STATE_UNSUBSCRIBE};
use openaide_app_server_protocol::state::{
    StateSubscribeParams, StateSubscribeResult, StateUnsubscribeParams, StateUnsubscribeResult,
    SubscriptionSnapshot,
};
use serde_json::Value;

use crate::agent::product_api::{
    AgentAuthenticateWorkflow, AgentCatalogMutationWorkflow, AgentProbeWorkflow,
    AgentSettingsDetailsWorkflow,
};
use crate::app_lifecycle::{AppLifecycle, InitializeAdmission, LifecycleState};
use crate::client_lifecycle::{AppServerTime, ClientHub, ConnectionId};
use crate::diagnostics::RuntimeDiagnosticsWorkflow;
use crate::dispatcher::Dispatcher;
use crate::global_state::GlobalAreas;
use crate::projects::ConfiguredProjectRoots;
use crate::protocol::errors::RuntimeError;
use crate::server_requests::ServerRequestRuntime;
use crate::settings::{
    AppPreferencesWorkflow, McpServersSettingsWorkflow, NewTaskDefaultsWorkflow,
    RuntimeSettingsWorkflow, SkillsSettingsWorkflow,
};
use crate::shell_file_handles::ShellFileRevealRegistry;
use crate::snapshots::{SnapshotBuilder, SnapshotProvider, TaskSnapshotSource};
use crate::tasks::product_api::{
    AgentListSessionsWorkflow, AttachmentFileBrowserWorkflow, TaskFileSearchWorkflow,
    TaskMetadataWorkflow, TaskOpenWorkflow, TaskPlanWorkflow, TaskReleaseWorkflow,
    TaskSetConfigOptionWorkflow, TaskStorageMaintenanceWorkflow,
};
use crate::tasks::product_api::{
    TaskAcquireWorkflow, TaskAdoptNativeSessionWorkflow, TaskArchiveWorkflow, TaskCancelWorkflow,
    TaskHistoryWorkflow, TaskSendWorkflow,
};

use self::off_lock::{Request, Step};

pub struct RpcGateway {
    pub(crate) client_hub: ClientHub,
    pub(crate) lifecycle: AppLifecycle,
    /// Who watches what, and every connection's outbound sequence. Reachable without this
    /// gateway's lock: Task commits publish through it directly.
    pub(crate) dispatcher: Dispatcher,
    /// The one owner of the global state; every change to it is published through it.
    pub(crate) global_state: crate::global_state::GlobalStateOwner,
    pub(crate) server_requests: ServerRequestRuntime,
    ready_catalog_agents: std::collections::HashSet<openaide_app_server_protocol::ids::AgentId>,
    pub(crate) shell_file_reveals: ShellFileRevealRegistry,
    pub(crate) file_viewer: crate::file_viewer::FileViewerRegistry,
    pub(crate) chat_image_previews: crate::chat_image_previews::ChatImagePreviews,
    pub(crate) navigation_search: Arc<dyn crate::navigation_search::NavigationSearchWorkflow>,
    pub(crate) snapshots: SnapshotBuilder,
    pub(crate) task_snapshots: Arc<dyn TaskSnapshotSource>,
    project_roots: ConfiguredProjectRoots,
    probe_facts: AppServerProbeFacts,
    diagnostics: Arc<dyn RuntimeDiagnosticsWorkflow>,
    agent_probe: Arc<dyn AgentProbeWorkflow>,
    agent_authenticate: Arc<dyn AgentAuthenticateWorkflow>,
    agent_catalog_mutations: Arc<dyn AgentCatalogMutationWorkflow>,
    agent_settings_details: Arc<dyn AgentSettingsDetailsWorkflow>,
    mcp_servers_settings: Arc<dyn McpServersSettingsWorkflow>,
    skills_settings: Arc<dyn SkillsSettingsWorkflow>,
    app_preferences: Arc<dyn AppPreferencesWorkflow>,
    new_task_defaults: Arc<dyn NewTaskDefaultsWorkflow>,
    runtime_settings: Arc<dyn RuntimeSettingsWorkflow>,
    agent_list_sessions: Arc<dyn AgentListSessionsWorkflow>,
    attachments: Arc<dyn AttachmentFileBrowserWorkflow>,
    task_acquire: Arc<dyn TaskAcquireWorkflow>,
    task_file_search: Arc<dyn TaskFileSearchWorkflow>,
    task_adopt_native_session: Arc<dyn TaskAdoptNativeSessionWorkflow>,
    task_send: Arc<dyn TaskSendWorkflow>,
    task_cancel: Arc<dyn TaskCancelWorkflow>,
    task_open: Arc<dyn TaskOpenWorkflow>,
    task_history: Arc<dyn TaskHistoryWorkflow>,
    task_set_config_option: Arc<dyn TaskSetConfigOptionWorkflow>,
    task_metadata: Arc<dyn TaskMetadataWorkflow>,
    task_plan: Arc<dyn TaskPlanWorkflow>,
    task_release: Arc<dyn TaskReleaseWorkflow>,
    task_archive: Arc<dyn TaskArchiveWorkflow>,
    task_storage_maintenance: Arc<dyn TaskStorageMaintenanceWorkflow>,
    worktrees: Arc<crate::worktrees::WorktreeManager>,
    shutdown: Arc<dyn AppServerShutdownWorkflow>,
    update_shutdown: Option<UpdateShutdownBarrier>,
    remote_devices: Arc<dyn crate::remote_devices::RemoteDevicesWorkflow>,
    remote_device_service: Option<crate::remote_devices::RemoteDevices>,
    pub(crate) terminals: crate::terminals::Terminals,
}

pub(crate) trait AppServerShutdownWorkflow: Send + Sync {
    fn shutdown(&self) -> Result<(), RuntimeError>;
    fn shutdown_blockers(&self) -> Result<ShutdownBlockers, RuntimeError>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ShutdownBlockers {
    pub active_turns: usize,
    pub pending_task_requests: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UpdateShutdownBarrier {
    owner: openaide_app_server_protocol::ids::ClientInstanceId,
    attempt_id: String,
    committed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppServerProbeFacts {
    pub state_root_fingerprint: String,
    pub protocol_version: String,
    pub app_version: String,
}

impl AppServerProbeFacts {
    pub fn new(state_root_fingerprint: impl Into<String>) -> Self {
        Self {
            state_root_fingerprint: state_root_fingerprint.into(),
            protocol_version: APP_SERVER_PROTOCOL_VERSION.to_string(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }
}

impl RpcGateway {
    // This is the App Server composition root: dependencies remain explicit so
    // protocol handlers cannot acquire hidden global workflow state.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        client_hub: ClientHub,
        lifecycle: AppLifecycle,
        dispatcher: Dispatcher,
        server_requests: ServerRequestRuntime,
        shell_file_reveals: ShellFileRevealRegistry,
        snapshots: SnapshotBuilder,
        task_snapshots: Arc<dyn TaskSnapshotSource>,
        project_roots: ConfiguredProjectRoots,
        probe_facts: AppServerProbeFacts,
        diagnostics: Arc<dyn RuntimeDiagnosticsWorkflow>,
        agent_probe: Arc<dyn AgentProbeWorkflow>,
        agent_authenticate: Arc<dyn AgentAuthenticateWorkflow>,
        agent_catalog_mutations: Arc<dyn AgentCatalogMutationWorkflow>,
        agent_settings_details: Arc<dyn AgentSettingsDetailsWorkflow>,
        mcp_servers_settings: Arc<dyn McpServersSettingsWorkflow>,
        skills_settings: Arc<dyn SkillsSettingsWorkflow>,
        app_preferences: Arc<dyn AppPreferencesWorkflow>,
        runtime_settings: Arc<dyn RuntimeSettingsWorkflow>,
        agent_list_sessions: Arc<dyn AgentListSessionsWorkflow>,
        attachments: Arc<dyn AttachmentFileBrowserWorkflow>,
        task_acquire: Arc<dyn TaskAcquireWorkflow>,
        task_file_search: Arc<dyn TaskFileSearchWorkflow>,
        task_adopt_native_session: Arc<dyn TaskAdoptNativeSessionWorkflow>,
        task_send: Arc<dyn TaskSendWorkflow>,
        task_cancel: Arc<dyn TaskCancelWorkflow>,
        task_open: Arc<dyn TaskOpenWorkflow>,
        task_history: Arc<dyn TaskHistoryWorkflow>,
        task_set_config_option: Arc<dyn TaskSetConfigOptionWorkflow>,
        task_metadata: Arc<dyn TaskMetadataWorkflow>,
        task_plan: Arc<dyn TaskPlanWorkflow>,
        task_release: Arc<dyn TaskReleaseWorkflow>,
        task_archive: Arc<dyn TaskArchiveWorkflow>,
        worktrees: Arc<crate::worktrees::WorktreeManager>,
        shutdown: Arc<dyn AppServerShutdownWorkflow>,
    ) -> Self {
        let terminals = crate::terminals::Terminals::default();
        server_requests.announce_to(dispatcher.clone());
        dispatcher.deepen_discovery_with(Arc::downgrade(&agent_list_sessions));
        Self {
            client_hub,
            lifecycle,
            dispatcher,
            global_state: Default::default(),
            server_requests,
            ready_catalog_agents: Default::default(),
            shell_file_reveals,
            file_viewer: crate::file_viewer::FileViewerRegistry::new(),
            chat_image_previews: Default::default(),
            navigation_search: Arc::new(crate::navigation_search::NoNavigationSearch),
            snapshots: snapshots.with_terminals(terminals.clone()),
            task_snapshots,
            project_roots,
            probe_facts,
            diagnostics,
            agent_probe,
            agent_authenticate,
            agent_catalog_mutations,
            agent_settings_details,
            mcp_servers_settings,
            skills_settings,
            app_preferences,
            new_task_defaults: Arc::new(NoopNewTaskDefaults),
            runtime_settings,
            agent_list_sessions,
            attachments,
            task_acquire,
            task_file_search,
            task_adopt_native_session,
            task_send,
            task_cancel,
            task_open,
            task_history,
            task_set_config_option,
            task_metadata,
            task_plan,
            task_release,
            task_archive,
            task_storage_maintenance: Arc::new(NoopTaskStorageMaintenance),
            worktrees,
            shutdown,
            update_shutdown: None,
            remote_devices: Arc::new(crate::remote_devices::NoRemoteDevices),
            remote_device_service: None,
            terminals,
        }
    }

    /// The snapshot builder reads the same service, so a subscription and a
    /// pairing response can never disagree about who is trusted.
    pub(crate) fn with_remote_devices(
        mut self,
        remote_devices: crate::remote_devices::RemoteDevices,
    ) -> Self {
        let workflow: Arc<dyn crate::remote_devices::RemoteDevicesWorkflow> =
            Arc::new(remote_devices.clone());
        self.snapshots = self.snapshots.with_remote_devices(workflow.clone());
        self.remote_devices = workflow;
        self.remote_device_service = Some(remote_devices);
        self
    }

    /// The service the network edge attaches to, when this gateway has one.
    pub(crate) fn remote_device_service(&self) -> Option<crate::remote_devices::RemoteDevices> {
        self.remote_device_service.clone()
    }

    pub(crate) fn with_navigation_search(
        mut self,
        workflow: Arc<dyn crate::navigation_search::NavigationSearchWorkflow>,
    ) -> Self {
        self.navigation_search = workflow;
        self
    }

    pub(crate) fn with_task_storage_maintenance(
        mut self,
        workflow: Arc<dyn TaskStorageMaintenanceWorkflow>,
    ) -> Self {
        self.task_storage_maintenance = workflow;
        self
    }

    pub(crate) fn with_new_task_defaults(
        mut self,
        workflow: Arc<dyn NewTaskDefaultsWorkflow>,
    ) -> Self {
        self.new_task_defaults = workflow;
        self
    }

    fn handle_client_probe(
        &self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        if let Err(error) = serde_json::from_value::<ClientProbeParams>(params) {
            return self.error(connection_id, id, meta, responses::invalid_params(error));
        }
        self.result(
            connection_id,
            id,
            meta,
            ClientProbeResult {
                state_root_fingerprint: self.probe_facts.state_root_fingerprint.clone(),
                protocol_version: self.probe_facts.protocol_version.clone(),
                app_version: self.probe_facts.app_version.clone(),
                lifecycle: probe_lifecycle(self.lifecycle.state()),
            },
        )
    }

    pub(crate) fn probe_facts(&self) -> AppServerProbeFacts {
        self.probe_facts.clone()
    }

    fn handle_initialize(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
        now: AppServerTime,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<InitializeParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        if let Some(client_version) = params.protocol_version {
            if !APP_SERVER_PROTOCOL_VERSION.accepts_client(client_version) {
                crate::logging::warn(
                    "client_initialize_incompatible_protocol",
                    serde_json::json!({
                        "client_protocol_version": client_version.to_string(),
                        "server_protocol_version": APP_SERVER_PROTOCOL_VERSION.to_string(),
                    }),
                );
                return self.error(
                    connection_id,
                    id,
                    meta,
                    responses::incompatible_protocol(CLIENT_INITIALIZE.to_string()),
                );
            }
        }
        if let Some(barrier) = &self.update_shutdown {
            if barrier.owner == params.client_instance_id {
                // A WebView reload keeps the native Desktop client identity. Clearing its
                // abandoned barrier restores the app after a crash between prepare and detach.
                self.update_shutdown = None;
            } else {
                return self.error(
                    connection_id,
                    id,
                    meta,
                    responses::update_shutdown_in_progress(CLIENT_INITIALIZE.to_string()),
                );
            }
        }
        if let InitializeAdmission::Rejected(error) = self
            .lifecycle
            .admit_initialize(now, self.client_hub.may_hold_server(&connection_id))
        {
            return self.error(connection_id, id, meta, error);
        }
        let projects_changed = self.project_roots.replace_client_workspace_roots(
            &params.client_instance_id,
            params.workspace_roots.iter().map(|root| root.path.clone()),
        );
        if projects_changed {
            // Published before this client is registered, so the other clients hear about its
            // Projects and the client itself gets them in its baseline, not as a change.
            self.publish_global_state(GlobalAreas::PROJECTS);
        }
        // Everything sent to this client from here on waits behind the reply.
        let opening = self
            .dispatcher
            .attach(&params.client_instance_id, &connection_id);
        let outcome = self
            .client_hub
            .initialize(connection_id.clone(), params, now);
        let (context, reattached) = match outcome {
            crate::client_lifecycle::InitializeClientOutcome::NewClient { context } => {
                (context, false)
            }
            crate::client_lifecycle::InitializeClientOutcome::ReattachedClient { context } => {
                (context, true)
            }
        };
        if reattached {
            self.attachments
                .keep_alive_for_client(&context.client_instance_id);
        } else {
            self.attachments
                .discard_resources_for_client(&context.client_instance_id);
        }
        let server_requests = self
            .server_requests
            .observe_client_initialized_or_reattached(
                self.client_hub
                    .delivery_for(&context.client_instance_id)
                    .expect("initialized client must have a delivery"),
                now,
            );
        let snapshot = self.global_state_for(&context).and_then(|global| {
            self.snapshots
                .client_snapshot(&context, context.requested_surface.clone(), global)
        });
        let outcome = match snapshot {
            Ok(snapshot) => responses::result_with_server_requests(
                connection_id,
                id,
                meta,
                InitializeResult { snapshot },
                server_requests,
            ),
            Err(error) => self.error(connection_id, id, meta, error),
        };
        outcome.completing(opening)
    }

    /// Opens a watch. The state is read without the protocol lock: from `open_watch` on, the
    /// dispatcher puts this watch's changes aside until the reply is queued.
    fn handle_subscribe(&mut self, request: Request, params: Value) -> Step {
        let params = match serde_json::from_value::<StateSubscribeParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return Step::Done(request.reply::<()>(Err(responses::invalid_params(error))))
            }
        };
        let client = self
            .client_hub
            .context_for_connection(&request.connection_id)
            .expect("routing admits only initialized clients");
        let opening = self
            .dispatcher
            .open_watch(&client.client_instance_id, &params.scope);
        let snapshots = self.snapshots.clone();
        let server_requests = self.server_requests.clone();
        let read = move |_: &_| {
            let mut snapshot = snapshots.snapshot(&client, &params.scope, params.known_version)?;
            if let SubscriptionSnapshot::Task { task, .. } = &mut snapshot {
                task.pending_requests = server_requests.pending_for_task(&task.task.task_id);
            }
            Ok(StateSubscribeResult {
                scope: params.scope,
                snapshot,
            })
        };
        Step::Outside(
            self.outside_prepared(request, read, |_, _, _| ())
                .completing(&self.dispatcher, opening),
        )
    }

    fn handle_unsubscribe(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<StateUnsubscribeParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let Some(ctx) = self.client_hub.context_for_connection(&connection_id) else {
            return self.error(
                connection_id,
                id,
                meta,
                responses::not_initialized(STATE_UNSUBSCRIBE.to_string()),
            );
        };
        self.dispatcher
            .unsubscribe(&ctx.client_instance_id, &params.scope);
        let result = StateUnsubscribeResult {
            scope: params.scope,
        };
        self.result::<StateUnsubscribeResult>(connection_id, id, meta, result)
    }

    fn result<T: serde::Serialize>(
        &self,
        connection_id: ConnectionId,
        id: String,
        meta: RequestMeta,
        result: T,
    ) -> GatewayOutcome {
        responses::result(connection_id, id, meta, result)
    }

    pub(super) fn error(
        &self,
        connection_id: ConnectionId,
        id: String,
        meta: RequestMeta,
        error: openaide_app_server_protocol::errors::ProtocolError,
    ) -> GatewayOutcome {
        responses::error(connection_id, id, meta, error)
    }
}

struct NoopTaskStorageMaintenance;

struct NoopNewTaskDefaults;

impl NewTaskDefaultsWorkflow for NoopNewTaskDefaults {
    fn update_defaults(
        &self,
        _params: openaide_app_server_protocol::settings::NewTaskDefaultsUpdateParams,
    ) -> Result<
        openaide_app_server_protocol::snapshot::NewTaskDefaultsSnapshot,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        unreachable!("New Task defaults workflow is not configured")
    }
}

impl TaskStorageMaintenanceWorkflow for NoopTaskStorageMaintenance {
    fn request_task_storage_maintenance(&self) {}
}

fn probe_lifecycle(state: LifecycleState) -> ClientProbeLifecycle {
    match state {
        LifecycleState::Running => ClientProbeLifecycle::Running,
        LifecycleState::Draining => ClientProbeLifecycle::Draining,
        LifecycleState::Stopping => ClientProbeLifecycle::Stopping,
    }
}

#[cfg(test)]
mod gateway_test_support;
#[cfg(test)]
pub(crate) use gateway_test_support::Published;
#[cfg(test)]
mod tests;

mod project_file_handlers;
