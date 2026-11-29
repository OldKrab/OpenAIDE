use openaide_app_server_protocol::client::{
    ClientCapabilities, ClientCapabilitiesChangedParams, ClientProtocolCapability, ClientRole,
    ClientWorkspaceRoot, InitializeParams, RequestedSurface, ShellCapability, ShellDescriptor,
    ShellKind, UpdateShutdownAbortParams, UpdateShutdownCommitParams, UpdateShutdownPrepareParams,
};
use openaide_app_server_protocol::envelopes::{ErrorEnvelope, RequestMeta};
use openaide_app_server_protocol::errors::ProtocolErrorCode;
use openaide_app_server_protocol::events::{AppServerEventPayload, EventScope};
use openaide_app_server_protocol::ids::{
    AgentId, ClientInstanceId, ClientRequestId, ProjectId, StateRootId, TaskId,
};
use openaide_app_server_protocol::methods::{
    AGENT_AUTHENTICATE, AGENT_DELETE_CUSTOM, AGENT_LIST_SESSIONS, AGENT_LOGOUT,
    AGENT_REPLACE_CUSTOM, AGENT_SET_ENABLED, AGENT_UPDATE_CUSTOM_METADATA, ATTACHMENT_REVEAL,
    ATTACHMENT_REVEAL_SENT, CLIENT_CAPABILITIES_CHANGED, CLIENT_DETACH, CLIENT_HEARTBEAT,
    CLIENT_INITIALIZE, CLIENT_UPDATE_SHUTDOWN_ABORT, CLIENT_UPDATE_SHUTDOWN_COMMIT,
    CLIENT_UPDATE_SHUTDOWN_PREPARE, DIAGNOSTICS_GET_RUNTIME, MCP_CREATE_SERVER, MCP_DELETE_SERVER,
    MCP_GET_SERVER_DETAILS, MCP_SET_SERVER_ENABLED, MCP_UPDATE_SERVER, SETTINGS_GET_MCP_SERVERS,
    SETTINGS_GET_PREFERENCES, SETTINGS_GET_RUNTIME, SETTINGS_GET_SKILLS,
    SETTINGS_UPDATE_NEW_TASK_DEFAULTS, SETTINGS_UPDATE_PREFERENCES, SETTINGS_UPDATE_RUNTIME,
    SHELL_RESOLVE_FILE_REVEAL, STATE_SUBSCRIBE, STATE_UNSUBSCRIBE, TASK_CHAT_PAGE,
    TASK_COMPOSER_HISTORY, TASK_SET_CONFIG_OPTION,
};
use openaide_app_server_protocol::settings::{
    AppPreferencesPatch, AppPreferencesUpdateParams, ComposerSubmitShortcut,
    NewTaskDefaultsUpdateParams, RuntimeAcpTraceSettingsPatch, RuntimeDeveloperSettingsPatch,
    RuntimeSettingsUpdateParams,
};
use openaide_app_server_protocol::snapshot::PendingRequestScope;
use openaide_app_server_protocol::state::{
    StateSubscribeParams, StateUnsubscribeParams, SubscriptionScope,
};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::agent::product_api::{
    AgentAuthenticateWorkflow, AgentCatalogMutationWorkflow, AgentProbeWorkflow,
    AgentSettingsDetailsWorkflow,
};
use crate::app_lifecycle::{AppLifecycle, LifecycleState};
use crate::attachment_runtime::ResolvedRevealAttachment;
use crate::client_lifecycle::{
    AppServerTime, ClientExpiryOutcome, ClientHub, ClientLivenessPolicy, ConnectionId,
};
use crate::diagnostics::RuntimeDiagnosticsWorkflow;
use crate::server_requests::ServerRequestRuntime;
use crate::server_requests::{OpenRequestOutcome, ServerRequestAnswer, ServerRequestDraft};
use crate::settings::{
    AppPreferencesService, McpServersSettingsService, NewTaskDefaultsService,
    RuntimeSettingsService, SettingsCatalog, SkillsSettingsService,
};
use crate::shell_file_handles::ShellFileRevealRegistry;
use crate::snapshots::{
    AgentRegistrySnapshotSource, ProjectCollectionStore, SnapshotBuilder, SnapshotSources,
    TaskListSnapshot, TaskNavigationStore, TaskSnapshotSource, TaskSnapshotStore,
};
use crate::state_sync::StateStream;
use crate::storage::Store;
use crate::task_events::{
    CommittedChatChange, CommittedTaskChange, TaskUpdate, TaskUpdateKind, ToolDetailUpdate,
};
use crate::tasks::product_api::{
    AgentListSessionsWorkflow, AttachmentFileBrowserWorkflow, ResolvedSentFile,
    TaskAcquireWorkflow, TaskAdoptNativeSessionWorkflow, TaskArchiveWorkflow, TaskCancelWorkflow,
    TaskFileSearchWorkflow, TaskHistoryWorkflow, TaskMetadataWorkflow, TaskOpenWorkflow,
    TaskReleaseWorkflow, TaskSendAccepted, TaskSendWorkflow, TaskSetConfigOptionWorkflow,
};

use super::*;

mod client_probe;
mod devices;
mod gateway_lock_wait;
mod navigation_publication;
mod replacement_impact;
mod task_resume;
mod terminals;

#[test]
fn rejects_product_request_before_initialize() {
    let mut gateway = gateway();

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "1",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Projects,
                known_revision: None,
            },
        ),
        AppServerTime(1),
    );

    let error = response_error(outcome);
    assert_eq!(error.error.code, ProtocolErrorCode::NotInitialized);
    assert_eq!(
        error.error.message,
        "client/initialize must succeed before product requests"
    );
    assert!(error.error.recoverable);
    assert_eq!(
        error.error.target.and_then(|target| target.method),
        Some(STATE_SUBSCRIBE.to_string())
    );
}

#[test]
fn initialize_records_client_and_returns_snapshot_cursor() {
    let mut gateway = gateway();

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request("1", CLIENT_INITIALIZE, init_params("client-1")),
        AppServerTime(1),
    );

    let value = response_value(outcome);
    assert_eq!(value["result"]["snapshot"]["cursor"], json!("cursor-0"));
    assert_eq!(
        value["result"]["snapshot"]["client"]["clientInstanceId"],
        json!("client-1")
    );
    assert!(gateway
        .client_hub
        .context_for_connection(&ConnectionId::new("conn-1"))
        .is_some());
}

#[test]
fn update_shutdown_prepare_blocks_while_another_client_owns_the_server() {
    let mut gateway = gateway();
    initialize_client(&mut gateway, ConnectionId::new("conn-1"));
    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-2"),
        request("2", CLIENT_INITIALIZE, init_params("client-2")),
        AppServerTime(2),
    ));

    let prepared = response_value(gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "3",
            CLIENT_UPDATE_SHUTDOWN_PREPARE,
            UpdateShutdownPrepareParams {
                attempt_id: "update-1".to_string(),
                stop_active_work: true,
            },
        ),
        AppServerTime(3),
    ));

    assert_eq!(
        prepared["result"],
        json!({ "kind": "blocked", "reason": "otherClients" })
    );
}

#[test]
fn update_shutdown_prepare_is_not_blocked_by_a_shell_hold() {
    let mut gateway = gateway_with_window_and_hold();

    assert_eq!(
        prepare_update_from_window(&mut gateway)["result"],
        json!({ "kind": "ready" })
    );
}

#[test]
fn update_shutdown_prepare_says_which_clients_still_own_the_server() {
    let logs = crate::logging::capture_test_logs();
    let mut gateway = gateway_with_window_and_hold();
    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-3"),
        request("3", CLIENT_INITIALIZE, init_params("client-3")),
        AppServerTime(3),
    ));

    assert_eq!(
        prepare_update_from_window(&mut gateway)["result"],
        json!({ "kind": "blocked", "reason": "otherClients" })
    );
    let blocked = logs
        .snapshot()
        .into_iter()
        .find(|line| line["event"] == "update_shutdown_prepare_blocked")
        .expect("a refused update says what held the App Server");
    assert_eq!(blocked["fields"]["other_clients"], json!(1));
    assert_eq!(blocked["fields"]["other_shell_kinds"], json!(["web"]));
}

/// A Desktop window on conn-1 beside the Desktop's own shell-hold client on conn-2.
fn gateway_with_window_and_hold() -> RpcGateway {
    let mut gateway = gateway();
    initialize_client(&mut gateway, ConnectionId::new("conn-1"));
    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-2"),
        request(
            "2",
            CLIENT_INITIALIZE,
            InitializeParams {
                shell: ShellDescriptor {
                    kind: ShellKind::Desktop,
                    name: None,
                    version: None,
                },
                role: ClientRole::ShellHold,
                ..init_params("desktop-native-1")
            },
        ),
        AppServerTime(2),
    ));
    gateway
}

fn prepare_update_from_window(gateway: &mut RpcGateway) -> serde_json::Value {
    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "4",
            CLIENT_UPDATE_SHUTDOWN_PREPARE,
            UpdateShutdownPrepareParams {
                attempt_id: "update-1".to_string(),
                stop_active_work: true,
            },
        ),
        AppServerTime(4),
    ))
}

#[test]
fn update_shutdown_requires_confirmation_then_quiesces_until_abort() {
    let mut gateway = gateway();
    gateway.shutdown = Arc::new(FixedShutdownWithBlockers {
        active_turns: 1,
        pending_task_requests: 0,
    });
    initialize_client(&mut gateway, ConnectionId::new("conn-1"));

    let blocked = response_value(gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            CLIENT_UPDATE_SHUTDOWN_PREPARE,
            UpdateShutdownPrepareParams {
                attempt_id: "update-1".to_string(),
                stop_active_work: false,
            },
        ),
        AppServerTime(2),
    ));
    assert_eq!(
        blocked["result"],
        json!({ "kind": "blocked", "reason": "activeWork" })
    );

    let ready = response_value(gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "3",
            CLIENT_UPDATE_SHUTDOWN_PREPARE,
            UpdateShutdownPrepareParams {
                attempt_id: "update-1".to_string(),
                stop_active_work: true,
            },
        ),
        AppServerTime(3),
    ));
    assert_eq!(ready["result"], json!({ "kind": "ready" }));

    let rejected = response_error(gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "4",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Projects,
                known_revision: None,
            },
        ),
        AppServerTime(4),
    ));
    assert_eq!(rejected.error.code, ProtocolErrorCode::ServerStopping);

    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "5",
            CLIENT_UPDATE_SHUTDOWN_ABORT,
            UpdateShutdownAbortParams {
                attempt_id: "update-1".to_string(),
            },
        ),
        AppServerTime(5),
    ));
    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "6",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Projects,
                known_revision: None,
            },
        ),
        AppServerTime(6),
    ));
}

#[test]
fn update_shutdown_commit_is_idempotent_for_its_owner() {
    let mut gateway = gateway();
    initialize_client(&mut gateway, ConnectionId::new("conn-1"));
    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            CLIENT_UPDATE_SHUTDOWN_PREPARE,
            UpdateShutdownPrepareParams {
                attempt_id: "update-1".to_string(),
                stop_active_work: false,
            },
        ),
        AppServerTime(2),
    ));

    for id in ["3", "4"] {
        response_value(gateway.handle_inbound(
            ConnectionId::new("conn-1"),
            request(
                id,
                CLIENT_UPDATE_SHUTDOWN_COMMIT,
                UpdateShutdownCommitParams {
                    attempt_id: "update-1".to_string(),
                },
            ),
            AppServerTime(3),
        ));
    }
}

#[test]
fn update_shutdown_barrier_is_recovered_by_the_same_desktop_client() {
    let mut gateway = gateway();
    initialize_client(&mut gateway, ConnectionId::new("conn-1"));
    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            CLIENT_UPDATE_SHUTDOWN_PREPARE,
            UpdateShutdownPrepareParams {
                attempt_id: "abandoned-update".to_string(),
                stop_active_work: false,
            },
        ),
        AppServerTime(2),
    ));

    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-reloaded"),
        request("3", CLIENT_INITIALIZE, init_params("client-1")),
        AppServerTime(3),
    ));
    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-reloaded"),
        request(
            "4",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Projects,
                known_revision: None,
            },
        ),
        AppServerTime(4),
    ));
}

#[test]
fn initialize_unknown_task_route_keeps_the_client_usable() {
    let mut gateway = gateway();
    let missing_tasks = Arc::new(EmptyTaskSnapshots);
    gateway.snapshots =
        SnapshotBuilder::with_task_snapshots("server-1".into(), "root-1".into(), missing_tasks);
    let connection_id = ConnectionId::new("conn-1");
    let mut params = init_params("client-1");
    params.requested_surface = RequestedSurface::Task {
        task_id: TaskId::from("task-missing"),
    };

    let initialized = response_value(gateway.handle_inbound(
        connection_id.clone(),
        request("1", CLIENT_INITIALIZE, params),
        AppServerTime(1),
    ));

    assert!(initialized["result"]["snapshot"]["activeTask"].is_null());
    assert_eq!(
        initialized["result"]["snapshot"]["client"]["surface"],
        json!({ "kind": "task", "taskId": "task-missing" })
    );

    let subscribed = response_value(gateway.handle_inbound(
        connection_id,
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::TaskNavigation {
                    section: openaide_app_server_protocol::task::TaskNavigationSection::Tasks,
                    project_ids: None,
                },
                known_revision: None,
            },
        ),
        AppServerTime(2),
    ));
    assert_eq!(
        subscribed["result"]["snapshot"]["kind"],
        json!("taskNavigation")
    );
}

#[test]
fn client_capabilities_changed_replaces_reported_workspace_roots() {
    let mut gateway = gateway_with_project_context();
    let connection_id = ConnectionId::new("conn-1");
    let mut params = init_params("client-1");
    params.workspace_roots = vec![ClientWorkspaceRoot {
        path: "/workspace/alpha".to_string(),
    }];
    response_value(gateway.handle_inbound(
        connection_id.clone(),
        request("1", CLIENT_INITIALIZE, params),
        AppServerTime(1),
    ));

    let changed = response_value(gateway.handle_inbound(
        connection_id,
        request(
            "2",
            CLIENT_CAPABILITIES_CHANGED,
            ClientCapabilitiesChangedParams {
                capabilities: None,
                workspace_roots: Some(vec![ClientWorkspaceRoot {
                    path: "/workspace/beta".to_string(),
                }]),
            },
        ),
        AppServerTime(2),
    ));

    let projects = changed["result"]["projects"]["projects"]
        .as_array()
        .expect("Project collection");
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0]["label"], json!("beta"));
}

#[test]
fn project_add_publishes_project_without_task_history() {
    let (mut gateway, store) = gateway_with_project_context_and_store();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());
    let workspace_root = store.root().join("workspace/app");
    std::fs::create_dir_all(&workspace_root).unwrap();

    let added = response_value(gateway.handle_inbound(
        connection_id.clone(),
        request(
            "2",
            "project/add",
            json!({ "workspaceRoot": workspace_root }),
        ),
        AppServerTime(2),
    ));

    assert_eq!(added["result"]["project"]["label"], json!("app"));
    assert_eq!(
        added["result"]["project"]["workspaceRoot"],
        json!(workspace_root.to_string_lossy())
    );
    assert_eq!(added["result"]["project"]["available"], json!(true));

    let subscribed = response_value(gateway.handle_inbound(
        connection_id,
        request(
            "3",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Projects,
                known_revision: None,
            },
        ),
        AppServerTime(3),
    ));
    assert_eq!(
        subscribed["result"]["snapshot"]["projects"]["projects"][0]["label"],
        json!("app")
    );
}

#[test]
fn adding_a_project_asks_for_its_history() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path().to_path_buf()).unwrap();
    let workflow = Arc::new(RecordingCatalogRefresh::default());
    let mut gateway = gateway_with_project_store_and_listing(store, workflow.clone());
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());
    let workspace_root = root.path().join("workspace");
    std::fs::create_dir_all(&workspace_root).unwrap();

    let added = response_value(gateway.handle_inbound(
        connection_id.clone(),
        request(
            "2",
            "project/add",
            json!({ "workspaceRoot": workspace_root }),
        ),
        AppServerTime(2),
    ));
    let _rejected = gateway.handle_inbound(
        connection_id,
        request(
            "3",
            "project/add",
            json!({ "workspaceRoot": root.path().join("missing") }),
        ),
        AppServerTime(3),
    );

    assert_eq!(
        *workflow.added_projects.lock().unwrap(),
        [added["result"]["project"]["projectId"].as_str().unwrap()]
    );
}

#[test]
fn updating_new_task_project_default_persists_across_snapshot_reads() {
    let (mut gateway, store) = gateway_with_project_context_and_store();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let updated = response_value(gateway.handle_inbound(
        connection_id,
        request(
            "2",
            SETTINGS_UPDATE_NEW_TASK_DEFAULTS,
            NewTaskDefaultsUpdateParams {
                project_id: Some(ProjectId::from("project-api")),
                agent_id: None,
            },
        ),
        AppServerTime(2),
    ));

    assert_eq!(updated["result"]["projectId"], json!("project-api"));
    assert_eq!(
        store.read_new_task_defaults().unwrap().project_id,
        Some(ProjectId::from("project-api"))
    );
}

#[test]
fn updating_new_task_agent_default_persists_across_snapshot_reads() {
    let (mut gateway, store) = gateway_with_project_context_and_store();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let updated = response_value(gateway.handle_inbound(
        connection_id,
        request(
            "2",
            SETTINGS_UPDATE_NEW_TASK_DEFAULTS,
            NewTaskDefaultsUpdateParams {
                project_id: None,
                agent_id: Some(AgentId::from("cursor")),
            },
        ),
        AppServerTime(2),
    ));

    assert_eq!(updated["result"]["agentId"], json!("cursor"));
    assert_eq!(
        store.read_new_task_defaults().unwrap().agent_id,
        Some(AgentId::from("cursor"))
    );
}

#[test]
fn task_navigation_load_more_requests_bounded_discovery_for_one_project() {
    let root = tempfile::tempdir().unwrap().keep();
    let store = Store::open(root).unwrap();
    let listing = Arc::new(RecordingCatalogRefresh::default());
    let mut gateway = gateway_with_project_store_and_listing(store.clone(), listing.clone());
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());
    response_value(gateway.handle_inbound(
        connection_id,
        request(
            "2",
            "taskNavigation/loadMore",
            json!({ "projectId": "project-added", "targetRowCount": 7 }),
        ),
        AppServerTime(2),
    ));

    assert_eq!(
        listing.project_requests.lock().unwrap().as_slice(),
        [("project-added".to_string(), 7)]
    );
}

#[test]
fn project_add_survives_gateway_restart() {
    let (mut gateway, store) = gateway_with_project_context_and_store();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());
    let workspace_root = store.root().join("workspace/persistent-app");
    std::fs::create_dir_all(&workspace_root).unwrap();
    response_value(gateway.handle_inbound(
        connection_id,
        request(
            "2",
            "project/add",
            json!({ "workspaceRoot": workspace_root }),
        ),
        AppServerTime(2),
    ));
    drop(gateway);

    let mut restarted = gateway_with_project_store(store);
    let restarted_connection = ConnectionId::new("conn-2");
    initialize(&mut restarted, restarted_connection.clone());
    let subscribed = response_value(restarted.handle_inbound(
        restarted_connection,
        request(
            "3",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Projects,
                known_revision: None,
            },
        ),
        AppServerTime(3),
    ));

    assert_eq!(
        subscribed["result"]["snapshot"]["projects"]["projects"][0]["label"],
        json!("persistent-app")
    );
}

#[test]
fn project_rename_updates_the_durable_display_name() {
    let (mut gateway, store) = gateway_with_project_context_and_store();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());
    let workspace_root = store.root().join("workspace/original-name");
    std::fs::create_dir_all(&workspace_root).unwrap();
    let added = response_value(gateway.handle_inbound(
        connection_id.clone(),
        request(
            "2",
            "project/add",
            json!({ "workspaceRoot": workspace_root }),
        ),
        AppServerTime(2),
    ));
    let project_id = added["result"]["project"]["projectId"].clone();

    let renamed = response_value(gateway.handle_inbound(
        connection_id,
        request(
            "3",
            "project/rename",
            json!({ "projectId": project_id, "label": "Product" }),
        ),
        AppServerTime(3),
    ));
    assert_eq!(renamed["result"]["project"]["label"], json!("Product"));

    drop(gateway);
    let project_roots = crate::projects::ConfiguredProjectRoots::default();
    project_roots.enable_persistence(store).unwrap();
    assert_eq!(project_roots.projects()[0].label, "Product");
}

#[test]
fn project_remove_hides_a_project_without_deleting_its_folder() {
    let (mut gateway, store) = gateway_with_project_context_and_store();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());
    let workspace_root = store.root().join("workspace/remove-me");
    std::fs::create_dir_all(&workspace_root).unwrap();
    let added = response_value(gateway.handle_inbound(
        connection_id.clone(),
        request(
            "2",
            "project/add",
            json!({ "workspaceRoot": workspace_root }),
        ),
        AppServerTime(2),
    ));

    let removed = response_value(gateway.handle_inbound(
        connection_id.clone(),
        request(
            "3",
            "project/remove",
            json!({ "projectId": added["result"]["project"]["projectId"] }),
        ),
        AppServerTime(3),
    ));
    assert_eq!(removed["result"]["removedTaskCount"], json!(0));
    assert!(workspace_root.is_dir());

    let subscribed = response_value(gateway.handle_inbound(
        connection_id,
        request(
            "4",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Projects,
                known_revision: None,
            },
        ),
        AppServerTime(4),
    ));
    assert_eq!(
        subscribed["result"]["snapshot"]["projects"]["projects"],
        json!([])
    );
}

#[test]
fn project_remove_tombstones_local_tasks_but_keeps_agent_sessions() {
    let (mut gateway, store) = gateway_with_project_context_and_store();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());
    let workspace_root = store.root().join("workspace/with-task");
    std::fs::create_dir_all(&workspace_root).unwrap();
    let added = response_value(gateway.handle_inbound(
        connection_id.clone(),
        request(
            "2",
            "project/add",
            json!({ "workspaceRoot": workspace_root }),
        ),
        AppServerTime(2),
    ));
    let mut task = client_new_task_record("task-in-project", "client-1");
    task.workspace_root = workspace_root.to_string_lossy().to_string();
    task.project_root = Some(task.workspace_root.clone());
    task.lifecycle = crate::storage::records::TaskLifecycle::Open;
    task.agent_session_id = Some("agent-session-kept".to_string());
    store.write_task(&task).unwrap();

    let removed = response_value(gateway.handle_inbound(
        connection_id,
        request(
            "3",
            "project/remove",
            json!({ "projectId": added["result"]["project"]["projectId"] }),
        ),
        AppServerTime(3),
    ));

    assert_eq!(removed["result"]["removedTaskCount"], json!(1));
    let stored = store.read_task("task-in-project").unwrap();
    assert!(stored.tombstoned);
    assert_eq!(
        stored.agent_session_id.as_deref(),
        Some("agent-session-kept")
    );
}

#[test]
fn project_refresh_rechecks_folder_availability() {
    let (mut gateway, store) = gateway_with_project_context_and_store();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());
    let workspace_root = store.root().join("workspace/availability");
    std::fs::create_dir_all(&workspace_root).unwrap();
    let added = response_value(gateway.handle_inbound(
        connection_id.clone(),
        request(
            "2",
            "project/add",
            json!({ "workspaceRoot": workspace_root }),
        ),
        AppServerTime(2),
    ));
    std::fs::remove_dir(&workspace_root).unwrap();

    let unavailable = response_value(gateway.handle_inbound(
        connection_id.clone(),
        request(
            "3",
            "project/refresh",
            json!({ "projectId": added["result"]["project"]["projectId"] }),
        ),
        AppServerTime(3),
    ));
    assert_eq!(unavailable["result"]["project"]["available"], json!(false));

    std::fs::create_dir_all(&workspace_root).unwrap();
    let restored = response_value(gateway.handle_inbound(
        connection_id,
        request(
            "4",
            "project/refresh",
            json!({ "projectId": added["result"]["project"]["projectId"] }),
        ),
        AppServerTime(4),
    ));
    assert_eq!(restored["result"]["project"]["available"], json!(true));
}

#[test]
fn workspace_root_change_replaces_both_navigation_sections() {
    let mut gateway = gateway_with_project_context();
    let connection_id = ConnectionId::new("conn-1");
    let mut params = init_params("client-1");
    params.workspace_roots = vec![ClientWorkspaceRoot {
        path: "/workspace/alpha".to_string(),
    }];
    response_value(gateway.handle_inbound(
        connection_id.clone(),
        request("1", CLIENT_INITIALIZE, params),
        AppServerTime(1),
    ));
    for (id, section) in [
        (
            "2",
            openaide_app_server_protocol::task::TaskNavigationSection::Tasks,
        ),
        (
            "3",
            openaide_app_server_protocol::task::TaskNavigationSection::Archive,
        ),
    ] {
        response_value(gateway.handle_inbound(
            connection_id.clone(),
            request(
                id,
                STATE_SUBSCRIBE,
                StateSubscribeParams {
                    scope: SubscriptionScope::TaskNavigation {
                        section,
                        project_ids: None,
                    },
                    known_revision: None,
                },
            ),
            AppServerTime(2),
        ));
    }

    let events = response_events(gateway.handle_inbound(
        connection_id,
        request(
            "4",
            CLIENT_CAPABILITIES_CHANGED,
            ClientCapabilitiesChangedParams {
                capabilities: None,
                workspace_roots: Some(vec![ClientWorkspaceRoot {
                    path: "/workspace/beta".to_string(),
                }]),
            },
        ),
        AppServerTime(3),
    ));

    let sections = events
        .iter()
        .filter_map(|delivery| match &delivery.event.payload {
            AppServerEventPayload::NavigationReplaced { navigation } => Some(navigation.section),
            _ => None,
        })
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(
        sections,
        std::collections::HashSet::from([
            openaide_app_server_protocol::task::TaskNavigationSection::Tasks,
            openaide_app_server_protocol::task::TaskNavigationSection::Archive,
        ])
    );
}

#[test]
fn workspace_root_replacement_preserves_other_clients_projects() {
    let mut gateway = gateway_with_project_context();
    let first_connection = ConnectionId::new("conn-1");
    let second_connection = ConnectionId::new("conn-2");
    let mut first = init_params("client-1");
    first.workspace_roots = vec![ClientWorkspaceRoot {
        path: "/workspace/alpha".to_string(),
    }];
    response_value(gateway.handle_inbound(
        first_connection.clone(),
        request("1", CLIENT_INITIALIZE, first),
        AppServerTime(1),
    ));
    let mut second = init_params("client-2");
    second.workspace_roots = vec![ClientWorkspaceRoot {
        path: "/workspace/beta".to_string(),
    }];
    response_value(gateway.handle_inbound(
        second_connection,
        request("2", CLIENT_INITIALIZE, second),
        AppServerTime(2),
    ));

    let changed = response_value(gateway.handle_inbound(
        first_connection,
        request(
            "3",
            CLIENT_CAPABILITIES_CHANGED,
            ClientCapabilitiesChangedParams {
                capabilities: None,
                workspace_roots: Some(vec![ClientWorkspaceRoot {
                    path: "/workspace/gamma".to_string(),
                }]),
            },
        ),
        AppServerTime(3),
    ));

    let labels = changed["result"]["projects"]["projects"]
        .as_array()
        .expect("Project collection")
        .iter()
        .map(|project| project["label"].as_str().expect("Project label"))
        .collect::<Vec<_>>();
    assert_eq!(labels, vec!["beta", "gamma"]);
}

#[test]
fn expired_client_workspace_roots_leave_the_project_collection() {
    let mut gateway = gateway_with_project_context();
    let first_connection = ConnectionId::new("conn-1");
    let second_connection = ConnectionId::new("conn-2");
    let mut first = init_params("client-1");
    first.workspace_roots = vec![ClientWorkspaceRoot {
        path: "/workspace/alpha".to_string(),
    }];
    response_value(gateway.handle_inbound(
        first_connection.clone(),
        request("1", CLIENT_INITIALIZE, first),
        AppServerTime(1),
    ));
    let mut second = init_params("client-2");
    second.workspace_roots = vec![ClientWorkspaceRoot {
        path: "/workspace/beta".to_string(),
    }];
    response_value(gateway.handle_inbound(
        second_connection.clone(),
        request("2", CLIENT_INITIALIZE, second),
        AppServerTime(2),
    ));
    gateway.handle_transport_closed(&first_connection, AppServerTime(3));

    assert!(matches!(
        gateway.expire_client_after_reconnect_grace(
            &ClientInstanceId::from("client-1"),
            AppServerTime(13),
        ),
        ClientExpiryOutcome::Expired { .. }
    ));
    let current = response_value(gateway.handle_inbound(
        second_connection,
        request(
            "3",
            CLIENT_CAPABILITIES_CHANGED,
            ClientCapabilitiesChangedParams::default(),
        ),
        AppServerTime(14),
    ));

    let projects = current["result"]["projects"]["projects"]
        .as_array()
        .expect("Project collection");
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0]["label"], json!("beta"));
}

#[test]
fn expired_client_workspace_roots_publish_projects_to_existing_subscribers() {
    let mut gateway = gateway_with_project_context();
    let host_connection = ConnectionId::new("conn-host");
    let webview_connection = ConnectionId::new("conn-webview");
    let mut host = init_params("client-host");
    host.workspace_roots = vec![ClientWorkspaceRoot {
        path: "/workspace/alpha".to_string(),
    }];
    response_value(gateway.handle_inbound(
        host_connection.clone(),
        request("1", CLIENT_INITIALIZE, host),
        AppServerTime(1),
    ));
    response_value(gateway.handle_inbound(
        webview_connection.clone(),
        request("2", CLIENT_INITIALIZE, init_params("client-webview")),
        AppServerTime(2),
    ));
    response_value(gateway.handle_inbound(
        webview_connection.clone(),
        request(
            "3",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Projects,
                known_revision: None,
            },
        ),
        AppServerTime(3),
    ));
    gateway.handle_transport_closed(&host_connection, AppServerTime(4));

    assert!(matches!(
        gateway.expire_client_after_reconnect_grace(
            &ClientInstanceId::from("client-host"),
            AppServerTime(14),
        ),
        ClientExpiryOutcome::Expired { .. }
    ));
    let events = response_events(gateway.handle_inbound(
        webview_connection,
        request("4", CLIENT_HEARTBEAT, serde_json::json!({})),
        AppServerTime(15),
    ));

    assert!(events.iter().any(|delivery| {
        delivery.delivery.client_instance_id == ClientInstanceId::from("client-webview")
            && matches!(
                &delivery.event.payload,
                AppServerEventPayload::ProjectCollectionUpdated { projects }
                    if projects.projects.is_empty()
            )
    }));
}

#[test]
fn workspace_root_changes_publish_projects_to_other_subscribed_clients() {
    let mut gateway = gateway_with_project_context();
    let host_connection = ConnectionId::new("conn-host");
    let webview_connection = ConnectionId::new("conn-webview");
    let mut host = init_params("client-host");
    host.workspace_roots = vec![ClientWorkspaceRoot {
        path: "/workspace/alpha".to_string(),
    }];
    response_value(gateway.handle_inbound(
        host_connection.clone(),
        request("1", CLIENT_INITIALIZE, host),
        AppServerTime(1),
    ));
    response_value(gateway.handle_inbound(
        webview_connection.clone(),
        request("2", CLIENT_INITIALIZE, init_params("client-webview")),
        AppServerTime(2),
    ));
    response_value(gateway.handle_inbound(
        webview_connection,
        request(
            "3",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Projects,
                known_revision: None,
            },
        ),
        AppServerTime(3),
    ));

    let events = response_events(gateway.handle_inbound(
        host_connection,
        request(
            "4",
            CLIENT_CAPABILITIES_CHANGED,
            ClientCapabilitiesChangedParams {
                capabilities: None,
                workspace_roots: Some(vec![ClientWorkspaceRoot {
                    path: "/workspace/beta".to_string(),
                }]),
            },
        ),
        AppServerTime(4),
    ));

    let project_update = events
        .into_iter()
        .find(|delivery| {
            delivery.delivery.client_instance_id == ClientInstanceId::from("client-webview")
                && matches!(
                    delivery.event.payload,
                    AppServerEventPayload::ProjectCollectionUpdated { .. }
                )
        })
        .expect("subscribed webview receives Project collection update");
    let AppServerEventPayload::ProjectCollectionUpdated { projects } = project_update.event.payload
    else {
        unreachable!("filtered to Project collection update")
    };
    assert_eq!(projects.projects.len(), 1);
    assert_eq!(projects.projects[0].label, "beta");
}

#[test]
fn initialize_workspace_roots_publish_projects_to_existing_subscribers() {
    let mut gateway = gateway_with_project_context();
    let webview_connection = ConnectionId::new("conn-webview");
    response_value(gateway.handle_inbound(
        webview_connection.clone(),
        request("1", CLIENT_INITIALIZE, init_params("client-webview")),
        AppServerTime(1),
    ));
    response_value(gateway.handle_inbound(
        webview_connection,
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Projects,
                known_revision: None,
            },
        ),
        AppServerTime(2),
    ));
    let mut host = init_params("client-host");
    host.workspace_roots = vec![ClientWorkspaceRoot {
        path: "/workspace/alpha".to_string(),
    }];

    let events = response_events(gateway.handle_inbound(
        ConnectionId::new("conn-host"),
        request("3", CLIENT_INITIALIZE, host),
        AppServerTime(3),
    ));

    assert!(events.iter().any(|delivery| {
        delivery.delivery.client_instance_id == ClientInstanceId::from("client-webview")
            && matches!(
                &delivery.event.payload,
                AppServerEventPayload::ProjectCollectionUpdated { projects }
                    if projects.projects.iter().any(|project| project.label == "alpha")
            )
    }));
}

#[test]
fn agent_list_sessions_returns_typed_result_without_workspace_paths() {
    let mut gateway = gateway_with_agent_session_listing(Arc::new(ListingAgentSessions));
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let outcome = gateway.handle_inbound(
        connection_id,
        request(
            "2",
            AGENT_LIST_SESSIONS,
            serde_json::json!({
                "agentId": "codex",
                "projectId": "project-1",
                "cursor": "cursor-1",
            }),
        ),
        AppServerTime(2),
    );

    let value = response_value(outcome);
    assert_eq!(value["result"]["agentId"], json!("codex"));
    assert_eq!(value["result"]["projectId"], json!("project-1"));
    assert_eq!(value["result"]["projectLabel"], json!("Workspace"));
    assert_eq!(value["result"]["nextCursor"], json!("cursor-2"));
    assert_eq!(
        value["result"]["sessions"][0]["sessionId"],
        json!("session-1")
    );
    assert!(value["result"]["sessions"][0].get("cwd").is_none());
}

#[test]
fn background_native_catalog_refresh_request_is_delegated() {
    let workflow = Arc::new(RecordingCatalogRefresh::default());
    let gateway = SharedRpcGateway::new(gateway_with_agent_session_listing(workflow.clone()));

    gateway.request_native_session_catalog_refresh(
        crate::tasks::product_api::NativeCatalogRefreshRequester::ClientRefresh,
    );

    assert_eq!(workflow.requests.load(Ordering::SeqCst), 1);
}

#[test]
fn background_agent_readiness_reconciles_once_without_retrying_setup_failures() {
    use crate::agent::registry_handle::AgentRegistryHandle;
    use crate::agent::status_cache::AgentStatusCache;
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path().to_path_buf()).unwrap();
    let workflow = Arc::new(RecordingCatalogRefresh::default());
    let statuses = AgentStatusCache::default();
    let mut gateway = gateway_with_project_store_and_listing(store.clone(), workflow.clone());
    gateway.snapshots = SnapshotBuilder::with_sources(
        "server-1".into(),
        "root-1".into(),
        SnapshotSources::new(
            Arc::new(store.clone()),
            Arc::new(AgentRegistrySnapshotSource::with_status_cache(
                AgentRegistryHandle::new(crate::agent::registry::AgentRegistry::default_built_ins()),
                statuses.clone(),
            )),
            Arc::new(ProjectCollectionStore::new_with_configured_roots(
                store.clone(),
                crate::projects::ConfiguredProjectRoots::default(),
            )),
            Arc::new(crate::worktrees::WorktreeManager::new(store.clone())),
            Arc::new(SettingsCatalog::default()),
            Arc::new(TaskNavigationStore::new(store.clone())),
            Arc::new(TaskSnapshotStore::new(store)),
        ),
    );
    statuses.begin_installation("codex");
    gateway.publish_background_agent_status_update(AppServerTime(1));
    statuses.record_probe_error(
        "codex",
        &RuntimeError::NodeJsRequired("npm unavailable".into()),
    );
    gateway.publish_background_agent_status_update(AppServerTime(2));
    assert_eq!(
        workflow.requests.load(Ordering::SeqCst),
        0,
        "setup failures must not request another installation through discovery"
    );
    statuses.record_launching("codex");
    gateway.publish_background_agent_status_update(AppServerTime(3));
    gateway.publish_background_agent_status_update(AppServerTime(4));
    assert_eq!(
        workflow.requests.load(Ordering::SeqCst),
        1,
        "readiness triggers one reconciliation, repeated status notifications do not"
    );
}

#[test]
fn background_agent_status_update_is_queued_for_local_http_subscribers() {
    let workflow = Arc::new(RecordingCatalogRefresh::default());
    let mut gateway = gateway_with_agent_session_listing(workflow);
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());
    response_value(gateway.handle_inbound(
        connection_id.clone(),
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Agents,
                known_revision: None,
            },
        ),
        AppServerTime(2),
    ));

    let published = gateway.publish_background_agent_status_update(AppServerTime(3));
    assert!(!published.is_empty());
    let queued = gateway.drain_event_deliveries_for_connection(&connection_id);

    assert_eq!(queued, published);
}

#[test]
fn repeated_task_navigation_subscription_does_not_restart_catalog_discovery() {
    let workflow = Arc::new(RecordingCatalogRefresh::default());
    let mut gateway = gateway_with_agent_session_listing(workflow.clone());
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());
    let params = StateSubscribeParams {
        scope: SubscriptionScope::TaskNavigation {
            section: openaide_app_server_protocol::task::TaskNavigationSection::Tasks,
            project_ids: None,
        },
        known_revision: None,
    };

    response_value(gateway.handle_inbound(
        connection_id.clone(),
        request("2", STATE_SUBSCRIBE, params.clone()),
        AppServerTime(2),
    ));
    response_value(gateway.handle_inbound(
        connection_id,
        request("3", STATE_SUBSCRIBE, params),
        AppServerTime(3),
    ));

    assert_eq!(workflow.requests.load(Ordering::SeqCst), 1);
}

#[test]
fn agent_authenticate_returns_typed_result() {
    let mut gateway = gateway_with_agent_authenticate(Arc::new(AuthenticatingAgent));
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let outcome = gateway.handle_inbound(
        connection_id,
        request(
            "2",
            AGENT_AUTHENTICATE,
            serde_json::json!({
                "agentId": "codex",
                "methodId": "codex-login",
            }),
        ),
        AppServerTime(2),
    );

    let value = response_value(outcome);
    assert_eq!(value["result"]["agentId"], json!("codex"));
    assert_eq!(value["result"]["methodId"], json!("codex-login"));
    assert_eq!(value["result"]["status"], json!("authenticated"));
}

#[test]
fn agent_logout_returns_typed_result() {
    let mut gateway = gateway_with_agent_authenticate(Arc::new(LoggingOutAgent));
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let outcome = SharedRpcGateway::new(gateway).handle_inbound(
        connection_id,
        request(
            "2",
            AGENT_LOGOUT,
            serde_json::json!({
                "agentId": "codex",
                "expectedMethodId": "api-key",
            }),
        ),
        AppServerTime(2),
    );

    let value = response_value(outcome);
    assert_eq!(value["result"]["agents"]["agents"], json!([]));
}

#[test]
fn agent_authenticate_does_not_block_other_protocol_requests() {
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let mut raw = gateway_with_agent_authenticate(Arc::new(BlockingAuthenticate {
        started: started_tx,
        release: Mutex::new(Some(release_rx)),
    }));
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut raw, connection_id.clone());
    let gateway = SharedRpcGateway::new(raw);

    let authenticate_gateway = gateway.clone();
    let authenticate_connection = connection_id.clone();
    let authenticate = std::thread::spawn(move || {
        authenticate_gateway.handle_inbound(
            authenticate_connection,
            request(
                "2",
                AGENT_AUTHENTICATE,
                serde_json::json!({
                    "agentId": "codex",
                    "methodId": "chat-gpt",
                }),
            ),
            AppServerTime(2),
        )
    });
    started_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("authenticate started");

    let heartbeat_gateway = gateway.clone();
    let heartbeat_connection = connection_id;
    let (heartbeat_tx, heartbeat_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let outcome = heartbeat_gateway.handle_inbound(
            heartbeat_connection,
            request("3", CLIENT_HEARTBEAT, json!({})),
            AppServerTime(3),
        );
        let _ = heartbeat_tx.send(outcome);
    });
    let heartbeat = heartbeat_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("heartbeat completed while ChatGPT authentication was still running");
    release_tx.send(()).expect("release authenticate");

    let authenticate_outcome = authenticate.join().expect("authenticate thread");
    let _ = response_value(heartbeat);
    assert_eq!(
        response_value(authenticate_outcome)["result"]["status"],
        json!("authenticated")
    );
}

#[test]
fn local_http_authentication_reads_secrets_from_the_initiating_client() {
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (resolved_tx, resolved_rx) = std::sync::mpsc::channel();
    let mut raw = gateway_with_agent_authenticate(Arc::new(ResolvingAuthenticationSecret {
        started: started_tx,
        resolved: resolved_tx,
    }));
    let connection_id = ConnectionId::new("local-http:client-1");
    initialize(&mut raw, connection_id.clone());
    let gateway = SharedRpcGateway::new(raw);
    let authenticate_gateway = gateway.clone();
    let authenticate_connection = connection_id.clone();
    let authenticate = std::thread::spawn(move || {
        authenticate_gateway.handle_inbound(
            authenticate_connection,
            request(
                "2",
                AGENT_AUTHENTICATE,
                serde_json::json!({
                    "agentId": "codex",
                    "methodId": "api-key",
                    "secretEnv": ["OPENAI_API_KEY"],
                    "secretStorageAgentId": "codex.auth.api-key",
                }),
            ),
            AppServerTime(2),
        )
    });
    started_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("secret resolution started");

    let deadline = std::time::Instant::now() + crate::test_sync::WATCHDOG;
    let deliveries = loop {
        let deliveries =
            gateway.drain_server_requests_for_connection(&connection_id, AppServerTime(3));
        if !deliveries.is_empty() {
            break deliveries;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "secret request delivered"
        );
        std::thread::yield_now();
    };
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].envelope.method, "secret/read");
    assert_eq!(
        deliveries[0].envelope.params["key"],
        "openaide.agent.codex.auth.api-key.env.OPENAI_API_KEY"
    );
    gateway.handle_inbound(
        connection_id,
        InboundProtocolMessage::ClientResponse {
            request_id: deliveries[0].envelope.request_id.as_str().to_string(),
            answer: ServerRequestAnswer::Result(json!({ "value": "secure-token" })),
        },
        AppServerTime(4),
    );

    assert_eq!(
        resolved_rx
            .recv_timeout(crate::test_sync::WATCHDOG)
            .expect("secret resolved"),
        "secure-token"
    );
    let value = response_value(authenticate.join().expect("authentication thread"));
    assert_eq!(value["result"]["status"], "authenticated");
}

#[test]
fn sign_in_url_host_request_becomes_sign_in_flow_state_instead_of_a_client_request() {
    let recorder = Arc::new(RecordingSignInUrls::default());
    let mut raw = gateway_with_agent_authenticate(recorder.clone());
    let browser = ConnectionId::new("conn-browser");
    let mut params = init_params("browser-1");
    params.capabilities.shell = vec![ShellCapability::OpenExternal];
    response_value(raw.handle_inbound(
        browser.clone(),
        request("1", CLIENT_INITIALIZE, params),
        AppServerTime(1),
    ));
    let gateway = SharedRpcGateway::new(raw);

    let response = gateway.respond_to_acp_host_request(&crate::protocol::host::HostRequest {
        jsonrpc: "2.0",
        id: crate::protocol::jsonrpc::RpcId::Number(9),
        method: "shell/openExternal".to_string(),
        params: Some(json!({
            "agentId": "codex",
            "url": "https://auth.openai.com/device",
            "message": "Sign in to ChatGPT and enter this code: ABCD-EFGH",
        })),
    });

    assert_eq!(response["result"]["opened"], json!(true));
    assert_eq!(
        recorder
            .recorded
            .lock()
            .expect("recorded sign-in urls")
            .as_slice(),
        &[(
            "codex".to_string(),
            "https://auth.openai.com/device".to_string(),
            Some("Sign in to ChatGPT and enter this code: ABCD-EFGH".to_string()),
        )]
    );
    // No client is singled out: the URL is published through the Agent Sign-in Flow instead.
    assert!(gateway
        .drain_server_requests_for_connection(&browser, AppServerTime(2))
        .is_empty());
}

#[test]
fn sign_in_url_host_request_without_a_running_flow_is_not_opened() {
    let recorder = Arc::new(RecordingSignInUrls {
        accept: false,
        ..Default::default()
    });
    let raw = gateway_with_agent_authenticate(recorder.clone());
    let gateway = SharedRpcGateway::new(raw);

    let response = gateway.respond_to_acp_host_request(&crate::protocol::host::HostRequest {
        jsonrpc: "2.0",
        id: crate::protocol::jsonrpc::RpcId::Number(9),
        method: "shell/openExternal".to_string(),
        params: Some(json!({ "agentId": "codex", "url": "https://auth.openai.com/device" })),
    });
    assert_eq!(response["result"]["opened"], json!(false));

    let missing_agent = gateway.respond_to_acp_host_request(&crate::protocol::host::HostRequest {
        jsonrpc: "2.0",
        id: crate::protocol::jsonrpc::RpcId::Number(10),
        method: "shell/openExternal".to_string(),
        params: Some(json!({ "url": "https://auth.openai.com/device" })),
    });
    assert_eq!(missing_agent["error"]["code"], json!(-32602));
}

#[test]
fn deleting_an_agent_acknowledges_the_catalog_commit_when_prepared_cleanup_fails() {
    let task_release = Arc::new(FailingPreparedTaskDisposal::default());
    let mut gateway = gateway_with_agent_mutations_and_task_release(
        Arc::new(SuccessfulAgentCatalogMutations),
        task_release.clone(),
    );
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let outcome = gateway.handle_inbound(
        connection_id,
        request(
            "2",
            AGENT_DELETE_CUSTOM,
            serde_json::json!({
                "agentId": "custom.local",
                "expectedSecretEnv": [],
            }),
        ),
        AppServerTime(2),
    );

    assert_eq!(response_value(outcome)["result"]["agentId"], "custom.local");
    wait_for_prepared_cleanup(&task_release);
}

#[test]
fn disabling_an_agent_acknowledges_the_catalog_commit_when_prepared_cleanup_fails() {
    let task_release = Arc::new(FailingPreparedTaskDisposal::default());
    let mut gateway = gateway_with_agent_mutations_and_task_release(
        Arc::new(SuccessfulAgentCatalogMutations),
        task_release.clone(),
    );
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let outcome = gateway.handle_inbound(
        connection_id,
        request(
            "2",
            AGENT_SET_ENABLED,
            serde_json::json!({
                "agentId": "custom.local",
                "enabled": false,
            }),
        ),
        AppServerTime(2),
    );

    assert!(response_value(outcome)["result"]["agents"].is_object());
    wait_for_prepared_cleanup(&task_release);
}

#[test]
fn replacing_an_agent_acknowledges_the_catalog_commit_when_prepared_cleanup_fails() {
    let task_release = Arc::new(FailingPreparedTaskDisposal::default());
    let mut gateway = gateway_with_agent_mutations_and_task_release(
        Arc::new(SuccessfulAgentCatalogMutations),
        task_release.clone(),
    );
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let outcome = gateway.handle_inbound(
        connection_id,
        request(
            "2",
            AGENT_REPLACE_CUSTOM,
            serde_json::json!({
                "sourceAgentId": "custom.local",
                "targetAgentId": "custom.replacement",
                "expectedSourceSecretEnv": [],
                "label": "Replacement",
                "icon": "bot",
                "commandLine": "replacement-agent",
                "command": "replacement-agent",
                "args": [],
                "env": {},
                "secretEnv": [],
                "enabled": true,
                "confirmation": { "acceptedLaunchIdentityChange": true },
            }),
        ),
        AppServerTime(2),
    );

    let value = response_value(outcome);
    assert_eq!(value["result"]["oldAgentId"], "custom.local");
    assert_eq!(value["result"]["newAgentId"], "custom.replacement");
    wait_for_prepared_cleanup(&task_release);
}

#[test]
fn replacing_an_agent_acknowledges_before_prepared_cleanup_finishes() {
    let task_release = Arc::new(BlockingPreparedTaskDisposal::default());
    let mut gateway = gateway_with_agent_mutations_and_task_release(
        Arc::new(SuccessfulAgentCatalogMutations),
        task_release.clone(),
    );
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());
    let (response_tx, response_rx) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        let outcome = gateway.handle_inbound(
            connection_id,
            request(
                "2",
                AGENT_REPLACE_CUSTOM,
                serde_json::json!({
                    "sourceAgentId": "custom.local",
                    "targetAgentId": "custom.replacement",
                    "expectedSourceSecretEnv": [],
                    "label": "Replacement",
                    "icon": "bot",
                    "commandLine": "replacement-agent",
                    "command": "replacement-agent",
                    "args": [],
                    "env": {},
                    "secretEnv": [],
                    "enabled": true,
                    "confirmation": { "acceptedLaunchIdentityChange": true },
                }),
            ),
            AppServerTime(2),
        );
        response_tx
            .send(response_value(outcome)["result"]["newAgentId"].clone())
            .unwrap();
    });

    assert_eq!(
        response_rx
            .recv_timeout(crate::test_sync::WATCHDOG)
            .unwrap(),
        "custom.replacement"
    );
    task_release.release.store(true, Ordering::SeqCst);
}

#[test]
fn disabling_a_custom_agent_through_metadata_cleans_up_prepared_tasks() {
    let task_release = Arc::new(FailingPreparedTaskDisposal::default());
    let mut gateway = gateway_with_agent_mutations_and_task_release(
        Arc::new(SuccessfulAgentCatalogMutations),
        task_release.clone(),
    );
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let outcome = gateway.handle_inbound(
        connection_id,
        request(
            "2",
            AGENT_UPDATE_CUSTOM_METADATA,
            serde_json::json!({
                "agentId": "custom.local",
                "label": "Local Agent",
                "icon": "bot",
                "enabled": false,
            }),
        ),
        AppServerTime(2),
    );

    assert_eq!(response_value(outcome)["result"]["agentId"], "custom.local");
    wait_for_prepared_cleanup(&task_release);
}

#[test]
fn runtime_diagnostics_returns_typed_app_server_result() {
    let mut gateway = gateway();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let outcome = gateway.handle_inbound(
        connection_id,
        request("2", DIAGNOSTICS_GET_RUNTIME, serde_json::json!({})),
        AppServerTime(2),
    );

    let value = response_value(outcome);
    assert_eq!(value["result"]["status"], json!("ready"));
    assert_eq!(
        value["result"]["methodCount"],
        json!(openaide_app_server_protocol::methods::CLIENT_METHODS.len())
    );
    assert_eq!(value["result"]["tasks"]["visibleCount"], json!(2));
    assert_eq!(
        value["result"]["redaction"],
        json!("prompt_text_file_contents_terminal_output_and_secrets_removed")
    );
}

#[test]
fn task_chat_page_returns_protocol_chat_items() {
    let mut gateway = gateway();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let outcome = gateway.handle_inbound(
        connection_id,
        request(
            "2",
            TASK_CHAT_PAGE,
            serde_json::json!({
                "taskId": "task-1",
                "beforeCursor": "msg-2",
                "limit": 25,
            }),
        ),
        AppServerTime(2),
    );

    let value = response_value(outcome);
    assert_eq!(value["result"]["taskId"], json!("task-1"));
    assert_eq!(value["result"]["items"][0]["messageId"], json!("msg-1"));
    assert_eq!(
        value["result"]["items"][0]["parts"][0]["text"],
        json!("older")
    );
    assert_eq!(value["result"]["hasBefore"], json!(false));
}

#[test]
fn task_composer_history_returns_typed_entries() {
    let mut gateway = gateway();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let outcome = gateway.handle_inbound(
        connection_id,
        request(
            "2",
            TASK_COMPOSER_HISTORY,
            serde_json::json!({
                "scope": { "kind": "task", "taskId": "task-1" },
            }),
        ),
        AppServerTime(2),
    );

    let value = response_value(outcome);
    assert_eq!(value["result"]["entries"][0]["entryId"], json!("history-1"));
    assert_eq!(
        value["result"]["entries"][0]["text"],
        json!("Earlier prompt")
    );
}

#[test]
fn runtime_settings_get_and_update_use_app_server_protocol() {
    let mut gateway = gateway();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let initial = gateway.handle_inbound(
        connection_id.clone(),
        request("2", SETTINGS_GET_RUNTIME, serde_json::json!({})),
        AppServerTime(2),
    );
    assert_eq!(
        response_value(initial)["result"]["developer"]["acpTrace"]["enabled"],
        json!(false)
    );

    let updated = gateway.handle_inbound(
        connection_id,
        request(
            "3",
            SETTINGS_UPDATE_RUNTIME,
            RuntimeSettingsUpdateParams {
                developer: RuntimeDeveloperSettingsPatch {
                    acp_trace: RuntimeAcpTraceSettingsPatch {
                        enabled: Some(true),
                    },
                },
            },
        ),
        AppServerTime(3),
    );

    let value = response_value(updated);
    assert_eq!(
        value["result"]["developer"]["acpTrace"]["enabled"],
        json!(true)
    );
    assert!(value["result"]["developer"]["acpTrace"]["directory"]
        .as_str()
        .unwrap()
        .ends_with("diagnostics/acp-traces"));
}

#[test]
fn non_agent_settings_reads_report_each_discovery_capability_independently() {
    let mut gateway = gateway();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let mcp = gateway.handle_inbound(
        connection_id.clone(),
        request("2", SETTINGS_GET_MCP_SERVERS, serde_json::json!({})),
        AppServerTime(2),
    );
    let mcp = response_value(mcp);
    assert!(mcp["result"]["generatedAt"].as_str().is_some());
    assert_eq!(mcp["result"]["availability"], json!("available"));
    assert_eq!(mcp["result"]["servers"], json!([]));
    assert!(mcp["result"].get("notices").is_none());

    let skills = gateway.handle_inbound(
        connection_id,
        request("3", SETTINGS_GET_SKILLS, serde_json::json!({})),
        AppServerTime(3),
    );
    let skills = response_value(skills);
    assert!(skills["result"]["generatedAt"].as_str().is_some());
    assert_eq!(skills["result"]["availability"], json!("available"));
    assert!(skills["result"]["skills"].is_array());
    assert!(skills["result"].get("notices").is_none());
}

#[test]
fn mcp_definition_methods_use_the_app_server_protocol() {
    let mut gateway = gateway();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());
    let server = json!({
        "id": "mcp-files",
        "label": "Filesystem",
        "description": "Approved files",
        "enabled": true,
        "scope": { "kind": "global" },
        "configuration": {
            "transport": "stdio",
            "commandLine": "/usr/bin/npx filesystem",
            "command": "/usr/bin/npx",
            "args": ["filesystem"],
            "secretEnv": ["TOKEN"]
        }
    });

    let created = response_value(gateway.handle_inbound(
        connection_id.clone(),
        request("2", MCP_CREATE_SERVER, json!({ "server": server })),
        AppServerTime(2),
    ));
    assert_eq!(created["result"]["serverId"], json!("mcp-files"));
    assert_eq!(
        created["result"]["servers"]["servers"][0]["status"],
        json!("configured")
    );

    let details = response_value(gateway.handle_inbound(
        connection_id.clone(),
        request("3", MCP_GET_SERVER_DETAILS, json!({ "id": "mcp-files" })),
        AppServerTime(3),
    ));
    assert_eq!(details["result"]["server"]["label"], json!("Filesystem"));

    let mut updated_server = details["result"]["server"].clone();
    updated_server["label"] = json!("Local files");
    let updated = response_value(gateway.handle_inbound(
        connection_id.clone(),
        request(
            "4",
            MCP_UPDATE_SERVER,
            json!({
                "server": updated_server,
                "expectedSecretNames": ["TOKEN"]
            }),
        ),
        AppServerTime(4),
    ));
    assert_eq!(
        updated["result"]["servers"]["servers"][0]["label"],
        json!("Local files")
    );

    let disabled = response_value(gateway.handle_inbound(
        connection_id.clone(),
        request(
            "5",
            MCP_SET_SERVER_ENABLED,
            json!({ "id": "mcp-files", "enabled": false }),
        ),
        AppServerTime(5),
    ));
    assert_eq!(
        disabled["result"]["servers"]["servers"][0]["status"],
        json!("disabled")
    );

    let deleted = response_value(gateway.handle_inbound(
        connection_id,
        request(
            "6",
            MCP_DELETE_SERVER,
            json!({ "id": "mcp-files", "expectedSecretNames": ["TOKEN"] }),
        ),
        AppServerTime(6),
    ));
    assert_eq!(deleted["result"]["servers"]["servers"], json!([]));
}

#[test]
fn app_preferences_get_and_update_use_app_server_protocol() {
    let mut gateway = gateway();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());

    let initial = gateway.handle_inbound(
        connection_id.clone(),
        request("2", SETTINGS_GET_PREFERENCES, serde_json::json!({})),
        AppServerTime(2),
    );
    assert_eq!(
        response_value(initial)["result"]["preferences"]["composerSubmitShortcut"],
        json!("enter")
    );

    let updated = gateway.handle_inbound(
        connection_id,
        request(
            "3",
            SETTINGS_UPDATE_PREFERENCES,
            AppPreferencesUpdateParams {
                preferences: AppPreferencesPatch {
                    composer_submit_shortcut: ComposerSubmitShortcut::ModEnter,
                },
            },
        ),
        AppServerTime(3),
    );

    assert_eq!(
        response_value(updated)["result"]["preferences"]["composerSubmitShortcut"],
        json!("modEnter")
    );
}

#[test]
fn response_envelope_preserves_client_request_meta() {
    let mut gateway = gateway();

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request_with_meta(
            "1",
            CLIENT_INITIALIZE,
            init_params("client-1"),
            RequestMeta {
                client_request_id: Some(ClientRequestId::from("client-request-1")),
            },
        ),
        AppServerTime(1),
    );

    let value = response_value(outcome);
    assert_eq!(value["meta"]["clientRequestId"], json!("client-request-1"));
}

#[test]
fn error_envelope_preserves_client_request_meta_and_invalid_params_details() {
    let mut gateway = gateway();

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        InboundProtocolMessage::ClientRequest {
            id: "1".to_string(),
            method: CLIENT_INITIALIZE.to_string(),
            params: json!({ "clientInstanceId": 7 }),
            meta: RequestMeta {
                client_request_id: Some(ClientRequestId::from("client-request-2")),
            },
        },
        AppServerTime(1),
    );

    let error = response_error(outcome);
    assert_eq!(
        error.meta.client_request_id,
        Some(ClientRequestId::from("client-request-2"))
    );
    assert_eq!(error.error.code, ProtocolErrorCode::InvalidRequest);
    assert!(!error.error.recoverable);
    assert_eq!(
        error.error.target.and_then(|target| target.field),
        Some("params".to_string())
    );
    assert!(error.error.message.starts_with("Invalid params:"));
}

#[test]
fn initialize_after_event_uses_state_stream_cursor() {
    let mut gateway = gateway();
    gateway.state_stream.publish_committed(
        EventScope::StateRoot {
            state_root_id: StateRootId::from("root-1"),
        },
        AppServerEventPayload::RefreshStateChanged {
            refresh: openaide_app_server_protocol::snapshot::TaskNavigationRefreshState::Refreshing,
        },
        |_| None,
        AppServerTime(1),
    );

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request("1", CLIENT_INITIALIZE, init_params("client-1")),
        AppServerTime(2),
    );

    let value = response_value(outcome);
    assert_eq!(value["result"]["snapshot"]["cursor"], json!("cursor-1"));
}

#[test]
fn initialize_during_stopping_returns_server_stopping() {
    let mut gateway = gateway();
    gateway.lifecycle.begin_stopping();

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request("1", CLIENT_INITIALIZE, init_params("client-1")),
        AppServerTime(1),
    );

    let error = response_error(outcome);
    assert_eq!(error.error.code, ProtocolErrorCode::ServerStopping);
}

#[test]
fn subscribe_after_initialize_returns_snapshot_and_stores_subscription() {
    let mut gateway = initialized_gateway("client-1", "conn-1");

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::TaskNavigation {
                    section: openaide_app_server_protocol::task::TaskNavigationSection::Tasks,
                    project_ids: None,
                },
                known_revision: None,
            },
        ),
        AppServerTime(2),
    );

    let value = response_value(outcome);
    assert_eq!(value["result"]["cursor"], json!("cursor-0"));
    assert_eq!(value["result"]["snapshot"]["kind"], json!("taskNavigation"));
    assert_eq!(gateway.state_stream.subscription_count(), 1);
}

#[test]
fn tool_detail_subscription_receives_only_changes_for_its_artifact() {
    use openaide_app_server_protocol::ids::MessageId;
    use openaide_app_server_protocol::snapshot::{ChatItem, ChatItemStatus, ChatRole};

    let mut gateway = initialized_gateway("client-1", "conn-1");
    let task_snapshots = Arc::new(EmptyTaskSnapshots);
    gateway.snapshots = SnapshotBuilder::with_task_snapshots(
        "server-1".into(),
        "root-1".into(),
        task_snapshots.clone(),
    );
    gateway.task_snapshots = task_snapshots;
    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-2"),
        request("2", CLIENT_INITIALIZE, init_params("client-2")),
        AppServerTime(2),
    ));
    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "3",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::ToolDetail {
                    task_id: TaskId::from("task-1"),
                    artifact_id: "artifact-2".to_string(),
                },
                known_revision: None,
            },
        ),
        AppServerTime(3),
    ));
    let baseline = response_value(gateway.handle_inbound(
        ConnectionId::new("conn-2"),
        request(
            "4",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::ToolDetail {
                    task_id: TaskId::from("task-1"),
                    artifact_id: "artifact-1".to_string(),
                },
                known_revision: None,
            },
        ),
        AppServerTime(4),
    ));
    assert_eq!(
        baseline["result"]["snapshot"]["details"]["content"][0]["text"],
        json!("details")
    );

    let update = committed_task_update(
        "task-1",
        2,
        vec![CommittedChatChange::Upsert {
            item: ChatItem {
                message_id: MessageId::from("tool-1"),
                turn_id: None,
                role: ChatRole::System,
                status: ChatItemStatus::Complete,
                parts: Vec::new(),
                timing: None,
            },
        }],
        vec![ToolDetailUpdate {
            artifact_id: "artifact-1".to_string(),
            details: fixed_tool_detail(),
            terminal_appends: Vec::new(),
        }],
        TestNavigationChange::None,
    );
    let deliveries = gateway.publish_task_update(&update, AppServerTime(5));

    assert_eq!(deliveries.len(), 1);
    assert_eq!(
        deliveries[0].delivery.client_instance_id.as_str(),
        "client-2"
    );
    assert!(matches!(
        deliveries[0].event.payload,
        AppServerEventPayload::ToolDetailChanged { ref deltas, .. }
            if matches!(deltas.as_slice(), [
                openaide_app_server_protocol::events::ToolDetailDelta::ReplaceDetails { .. }
            ])
    ));

    let delta = TaskUpdate {
        task_id: "task-1".to_string(),
        revision: 3,
        kind: TaskUpdateKind::ToolDetailChanged {
            artifact_id: "artifact-1".to_string(),
            deltas: vec![
                openaide_app_server_protocol::events::ToolDetailDelta::AppendTerminal {
                    terminal_id: "terminal-1".to_string(),
                    data: "done".to_string(),
                },
            ],
        },
    };
    let deliveries = gateway.publish_task_update(&delta, AppServerTime(6));
    assert_eq!(deliveries.len(), 1);
    assert_eq!(
        deliveries[0].delivery.client_instance_id.as_str(),
        "client-2"
    );
    assert!(matches!(
        &deliveries[0].event.payload,
        AppServerEventPayload::ToolDetailChanged { artifact_id, deltas, .. }
            if artifact_id == "artifact-1" && deltas.len() == 1
    ));
}

#[test]
fn task_subscription_delivers_pending_server_request() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    let opened = gateway.open_server_request(task_secret_request("task-1"), AppServerTime(2));
    assert!(matches!(
        opened,
        OpenRequestOutcome::Opened {
            deliveries,
            ..
        } if deliveries.is_empty()
    ));

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "3",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Task {
                    task_id: TaskId::from("task-1"),
                },
                known_revision: None,
            },
        ),
        AppServerTime(3),
    );

    let (value, server_requests) = response_value_and_server_requests(outcome);
    assert_eq!(
        value["result"]["snapshot"]["task"]["pendingRequests"][0]["requestId"],
        "server-request-1"
    );
    assert_eq!(server_requests.len(), 1);
    assert_eq!(server_requests[0].envelope.method, "secret/read");
}

#[test]
fn task_request_waits_when_subscribed_client_lacks_response_capability() {
    let mut gateway = gateway();
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "1",
            CLIENT_INITIALIZE,
            init_params_without_request_responses("client-1"),
        ),
        AppServerTime(1),
    );
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Task {
                    task_id: TaskId::from("task-1"),
                },
                known_revision: None,
            },
        ),
        AppServerTime(2),
    );

    assert!(matches!(
        gateway.open_server_request(task_server_request("task-1"), AppServerTime(3)),
        OpenRequestOutcome::Opened { deliveries, .. } if deliveries.is_empty()
    ));
}

#[test]
fn task_request_opened_after_subscription_is_delivered_immediately() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Task {
                    task_id: TaskId::from("task-1"),
                },
                known_revision: None,
            },
        ),
        AppServerTime(2),
    );

    let opened = gateway
        .server_requests
        .open_task_secret_read_request(
            TaskId::from("task-1"),
            "agent.secret".to_string(),
            Some("Agent secret".to_string()),
            AppServerTime(3),
        )
        .expect("open task secret request");
    assert_eq!(opened.deliveries.len(), 1);
    assert_eq!(opened.deliveries[0].envelope.request_id, opened.request_id);
    assert_eq!(opened.deliveries[0].envelope.method, "secret/read");

    let server_requests = gateway
        .drain_server_requests_for_connection(&ConnectionId::new("conn-1"), AppServerTime(4));

    assert!(server_requests.is_empty());
}

#[test]
fn task_permission_routes_to_all_connected_capable_clients_without_subscription_authority() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    gateway.handle_inbound(
        ConnectionId::new("conn-2"),
        request("2", CLIENT_INITIALIZE, init_params("client-2")),
        AppServerTime(2),
    );
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "3",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Task {
                    task_id: TaskId::from("task-1"),
                },
                known_revision: None,
            },
        ),
        AppServerTime(3),
    );

    let opened = gateway.open_server_request(task_server_request("task-1"), AppServerTime(4));

    let OpenRequestOutcome::Opened { deliveries, .. } = opened else {
        panic!("connected capable clients must make the permission answerable");
    };
    let mut client_ids = deliveries
        .iter()
        .map(|delivery| delivery.delivery.client_instance_id.as_str())
        .collect::<Vec<_>>();
    client_ids.sort_unstable();
    assert_eq!(client_ids, vec!["client-1", "client-2"]);
}

#[test]
fn opening_task_permission_publishes_pending_request_in_task_state_stream() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Task {
                    task_id: TaskId::from("task-1"),
                },
                known_revision: None,
            },
        ),
        AppServerTime(2),
    );
    gateway
        .server_requests
        .open(task_server_request("task-1"), Vec::new(), AppServerTime(3));

    let deliveries = gateway.publish_task_update(
        &committed_task_update(
            "task-1",
            2,
            Vec::new(),
            Vec::new(),
            TestNavigationChange::None,
        ),
        AppServerTime(4),
    );

    assert!(deliveries.iter().any(|delivery| matches!(
        &delivery.event.payload,
        AppServerEventPayload::TaskRequestsUpdated { requests, .. }
            if requests.iter().any(|request| request.request_id.as_str() == "server-request-1")
    )));
}

#[test]
fn stopping_task_publishes_empty_request_set_after_pending_question_is_interrupted() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Task {
                    task_id: TaskId::from("task-1"),
                },
                known_revision: None,
            },
        ),
        AppServerTime(2),
    );
    gateway.server_requests.open(
        task_question_request("task-1"),
        Vec::new(),
        AppServerTime(3),
    );
    let opened = gateway.publish_task_update(
        &committed_task_update(
            "task-1",
            1,
            Vec::new(),
            Vec::new(),
            TestNavigationChange::None,
        ),
        AppServerTime(4),
    );
    assert!(opened.iter().any(|delivery| matches!(
        &delivery.event.payload,
        AppServerEventPayload::TaskRequestsUpdated { requests, .. }
            if requests.iter().any(|request| request.request_id.as_str() == "server-request-1")
    )));
    gateway
        .server_requests
        .interrupt_task_requests(&TaskId::from("task-1"), AppServerTime(5));

    let update = committed_task_status_update(
        "task-1",
        2,
        openaide_app_server_protocol::snapshot::TaskStatus::Stopping,
    );
    let deliveries = gateway.publish_task_update(&update, AppServerTime(6));

    assert!(deliveries.iter().any(|delivery| matches!(
        delivery.event.payload,
        AppServerEventPayload::TaskRequestsUpdated { ref requests, .. } if requests.is_empty()
    )));
}

#[test]
fn auto_approved_permission_seen_by_task_stream_is_cleared_by_next_task_update() {
    // A Task update published between opening and auto-approving a permission exposes it;
    // the update committed by the resolution must withdraw it while the Task keeps running.
    let mut gateway = initialized_gateway("client-1", "conn-1");
    subscribe_to_task(&mut gateway, "task-1");
    let request_id = gateway
        .server_requests
        .open_permission_request(
            "task-1",
            &auto_approvable_permission("agent-request-1"),
            Vec::new(),
            AppServerTime(3),
        )
        .expect("open permission")
        .expect("permission opened");
    let exposed = gateway.publish_task_update(
        &committed_task_update(
            "task-1",
            1,
            Vec::new(),
            Vec::new(),
            TestNavigationChange::None,
        ),
        AppServerTime(4),
    );
    assert!(published_request_sets(&exposed)
        .iter()
        .any(|requests| requests.contains(&request_id.as_str().to_string())));
    assert!(gateway.server_requests.auto_approve_permission(
        &request_id,
        "allow",
        AppServerTime(5)
    ));

    let deliveries = gateway.publish_task_update(
        &committed_task_update(
            "task-1",
            2,
            Vec::new(),
            Vec::new(),
            TestNavigationChange::None,
        ),
        AppServerTime(6),
    );

    assert_eq!(
        published_request_sets(&deliveries),
        vec![Vec::<String>::new()]
    );
}

#[test]
fn auto_approved_permission_seen_in_subscription_snapshot_is_cleared_by_next_task_update() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    let request_id = gateway
        .server_requests
        .open_permission_request(
            "task-1",
            &auto_approvable_permission("agent-request-1"),
            Vec::new(),
            AppServerTime(2),
        )
        .expect("open permission")
        .expect("permission opened");
    subscribe_to_task(&mut gateway, "task-1");
    assert!(gateway.server_requests.auto_approve_permission(
        &request_id,
        "allow",
        AppServerTime(4)
    ));

    let deliveries = gateway.publish_task_update(
        &committed_task_update(
            "task-1",
            1,
            Vec::new(),
            Vec::new(),
            TestNavigationChange::None,
        ),
        AppServerTime(5),
    );

    assert_eq!(
        published_request_sets(&deliveries),
        vec![Vec::<String>::new()]
    );
}

#[test]
fn task_update_without_exposed_requests_publishes_no_request_set() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    subscribe_to_task(&mut gateway, "task-1");

    let deliveries = gateway.publish_task_update(
        &committed_task_update(
            "task-1",
            1,
            Vec::new(),
            Vec::new(),
            TestNavigationChange::None,
        ),
        AppServerTime(3),
    );

    assert!(published_request_sets(&deliveries).is_empty());
}

fn subscribe_to_task(gateway: &mut RpcGateway, task_id: &str) {
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "subscribe-task",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Task {
                    task_id: TaskId::from(task_id),
                },
                known_revision: None,
            },
        ),
        AppServerTime(2),
    );
}

fn published_request_sets(deliveries: &[GatewayEventDelivery]) -> Vec<Vec<String>> {
    deliveries
        .iter()
        .filter_map(|delivery| match &delivery.event.payload {
            AppServerEventPayload::TaskRequestsUpdated { requests, .. } => Some(
                requests
                    .iter()
                    .map(|request| request.request_id.as_str().to_string())
                    .collect(),
            ),
            _ => None,
        })
        .collect()
}

fn auto_approvable_permission(request_id: &str) -> crate::agent::events::AgentPermissionRequest {
    use crate::agent::events::{
        AgentPermissionOption, AgentPermissionOptionKind, AgentPermissionRequest, AgentToolCallRef,
    };
    AgentPermissionRequest {
        request_id: request_id.to_string(),
        title: "Allow action?".to_string(),
        description: None,
        scope: None,
        risk: None,
        tool_call: AgentToolCallRef {
            tool_call_id: "tool-1".to_string(),
            title: "Tool".to_string(),
            kind: Some("execute".to_string()),
        },
        subagent_native_session_id: None,
        options: vec![AgentPermissionOption {
            option_id: "allow".to_string(),
            name: "Allow".to_string(),
            kind: AgentPermissionOptionKind::AllowOnce,
        }],
    }
}

#[test]
fn current_task_subscriber_can_answer_before_server_request_delivery_drains() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Task {
                    task_id: TaskId::from("task-1"),
                },
                known_revision: None,
            },
        ),
        AppServerTime(2),
    );
    gateway
        .server_requests
        .open(task_server_request("task-1"), Vec::new(), AppServerTime(3));

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        InboundProtocolMessage::ClientResponse {
            request_id: "server-request-1".to_string(),
            answer: ServerRequestAnswer::Result(json!({ "decision": "allow" })),
        },
        AppServerTime(4),
    );

    let events = response_events(outcome);
    assert!(events.iter().any(|delivery| matches!(
        delivery.event.payload,
        AppServerEventPayload::TaskRequestsUpdated { ref requests, .. } if requests.is_empty()
    )));
    assert!(gateway
        .server_requests
        .pending_for_task(&TaskId::from("task-1"))
        .is_empty());
}

#[test]
fn task_config_mutation_returns_only_agent_config() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    gateway.task_set_config_option = Arc::new(FixedTaskSetConfigOption);

    let response = response_value(gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            TASK_SET_CONFIG_OPTION,
            json!({
                "taskId": "task-1",
                "configId": "brave_mode",
                "value": { "type": "boolean", "value": true },
                "clientMutationId": "mutation-1"
            }),
        ),
        AppServerTime(2),
    ));

    assert_eq!(response["result"]["agentConfig"]["state"], "ready");
    assert!(response["result"].get("task").is_none());
}

#[test]
fn client_response_resolves_pending_server_request() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Task {
                    task_id: TaskId::from("task-1"),
                },
                known_revision: None,
            },
        ),
        AppServerTime(2),
    );
    let opened = gateway.open_server_request(task_server_request("task-1"), AppServerTime(3));
    assert!(matches!(
        opened,
        OpenRequestOutcome::Opened {
            deliveries,
            ..
        } if deliveries.len() == 1
    ));

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        InboundProtocolMessage::ClientResponse {
            request_id: "server-request-1".to_string(),
            answer: ServerRequestAnswer::Result(json!({ "decision": "allow" })),
        },
        AppServerTime(4),
    );

    let events = response_events(outcome);
    assert!(events.iter().any(|delivery| matches!(
        delivery.event.payload,
        AppServerEventPayload::TaskRequestsUpdated { ref requests, .. } if requests.is_empty()
    )));
    assert!(gateway
        .server_requests
        .pending_for_task(&TaskId::from("task-1"))
        .is_empty());
}

#[test]
fn unknown_client_response_returns_permission_error() {
    let mut gateway = initialized_gateway("client-1", "conn-1");

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        InboundProtocolMessage::ClientResponse {
            request_id: "server-request-1".to_string(),
            answer: ServerRequestAnswer::Result(json!({ "optionId": "allow-once" })),
        },
        AppServerTime(2),
    );

    let error = response_error(outcome);
    assert_eq!(error.error.code, ProtocolErrorCode::RequestAlreadyResolved);
    assert_eq!(
        error.error.message,
        "Permission request is no longer answerable."
    );
}

#[test]
fn heartbeat_delivers_a_queued_navigation_change_once() {
    let mut gateway = initialized_gateway("client-1", "local-http:client-1");
    gateway.handle_inbound(
        ConnectionId::new("local-http:client-1"),
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::TaskNavigation {
                    section: openaide_app_server_protocol::task::TaskNavigationSection::Tasks,
                    project_ids: None,
                },
                known_revision: None,
            },
        ),
        AppServerTime(2),
    );

    let published = gateway.publish_task_update(
        &committed_task_update(
            "task-1",
            2,
            Vec::new(),
            Vec::new(),
            TestNavigationChange::Upsert,
        ),
        AppServerTime(3),
    );

    assert_eq!(published.len(), 1);

    let outcome = gateway.handle_inbound(
        ConnectionId::new("local-http:client-1"),
        request("3", CLIENT_HEARTBEAT, serde_json::json!({})),
        AppServerTime(4),
    );

    let events = response_events(outcome);
    assert_eq!(events.len(), 1);
    assert!(matches!(
        &events[0].event.payload,
        AppServerEventPayload::TaskUpdated { .. }
    ));

    let second = gateway.handle_inbound(
        ConnectionId::new("local-http:client-1"),
        request("4", CLIENT_HEARTBEAT, serde_json::json!({})),
        AppServerTime(5),
    );
    assert!(response_events(second).is_empty());
}

#[test]
fn committed_task_summary_change_publishes_task_updated_to_navigation() {
    let mut gateway = initialized_gateway("client-1", "local-http:client-1");
    gateway.handle_inbound(
        ConnectionId::new("local-http:client-1"),
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::TaskNavigation {
                    section: openaide_app_server_protocol::task::TaskNavigationSection::Tasks,
                    project_ids: None,
                },
                known_revision: None,
            },
        ),
        AppServerTime(2),
    );

    let published = gateway.publish_task_update(
        &committed_task_update(
            "task-1",
            2,
            Vec::new(),
            Vec::new(),
            TestNavigationChange::Upsert,
        ),
        AppServerTime(3),
    );

    assert_eq!(published.len(), 1);
    assert!(matches!(
        &published[0].event.payload,
        AppServerEventPayload::TaskUpdated { task, .. }
            if task.task_id == TaskId::from("task-1")
    ));
}

#[test]
fn new_task_update_is_delivered_only_to_its_owner_task_subscription() {
    let (mut gateway, store) = gateway_with_project_context_and_store();
    store
        .write_task(&client_new_task_record("task-new", "client-1"))
        .unwrap();
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request("1", CLIENT_INITIALIZE, init_params("client-1")),
        AppServerTime(1),
    );
    gateway.handle_inbound(
        ConnectionId::new("conn-2"),
        request("2", CLIENT_INITIALIZE, init_params("client-2")),
        AppServerTime(2),
    );
    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "3",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Task {
                    task_id: TaskId::from("task-new"),
                },
                known_revision: None,
            },
        ),
        AppServerTime(3),
    ));
    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-2"),
        request(
            "4",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::TaskNavigation {
                    section: openaide_app_server_protocol::task::TaskNavigationSection::Tasks,
                    project_ids: None,
                },
                known_revision: None,
            },
        ),
        AppServerTime(4),
    ));

    let events = gateway.publish_task_update(
        &committed_task_update(
            "task-new",
            1,
            vec![CommittedChatChange::Replace],
            Vec::new(),
            TestNavigationChange::None,
        ),
        AppServerTime(5),
    );

    assert_eq!(events.len(), 1);
    assert_eq!(events[0].delivery.client_instance_id.as_str(), "client-1");
    assert!(matches!(
        events[0].event.payload,
        AppServerEventPayload::TaskChanged { .. }
    ));
}

#[test]
fn shared_gateway_distinguishes_initialized_event_stream_connections() {
    let gateway = SharedRpcGateway::new(initialized_gateway("client-1", "local-http:client-1"));

    assert!(gateway.connection_is_initialized(&ConnectionId::new("local-http:client-1")));
    assert!(!gateway.connection_is_initialized(&ConnectionId::new("local-http:unknown")));
}

#[test]
fn committed_agent_text_deltas_publish_append_and_chunk_in_order() {
    use openaide_app_server_protocol::ids::MessageId;
    use openaide_app_server_protocol::snapshot::{ChatItem, ChatItemStatus, ChatRole, MessagePart};

    let mut gateway = initialized_gateway("client-1", "conn-1");
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Task {
                    task_id: TaskId::from("task-1"),
                },
                known_revision: None,
            },
        ),
        AppServerTime(2),
    );
    let item = ChatItem {
        message_id: MessageId::from("message-1"),
        turn_id: None,
        role: ChatRole::Agent,
        status: ChatItemStatus::Complete,
        parts: vec![MessagePart::Text {
            text: "first".to_string(),
        }],
        timing: None,
    };
    let updates = [
        committed_task_update(
            "task-1",
            2,
            vec![CommittedChatChange::Append { item }],
            Vec::new(),
            TestNavigationChange::None,
        ),
        committed_task_update(
            "task-1",
            3,
            vec![CommittedChatChange::AppendText {
                message_id: MessageId::from("message-1"),
                text: " second".to_string(),
            }],
            Vec::new(),
            TestNavigationChange::None,
        ),
    ];

    let payloads = updates
        .iter()
        .flat_map(|update| gateway.publish_task_update(update, AppServerTime(update.revision)))
        .map(|delivery| delivery.event.payload)
        .collect::<Vec<_>>();

    assert!(
        matches!(
            &payloads[0],
            AppServerEventPayload::TaskChanged { revision, changes, .. }
                if *revision == 2 && matches!(changes.chat.as_slice(),
                    [openaide_app_server_protocol::events::TaskChatChange::Append { item }]
                        if item.status == ChatItemStatus::Complete)
        ),
        "payloads: {payloads:?}"
    );
    assert!(matches!(
        &payloads[1],
        AppServerEventPayload::TaskChanged { revision, changes, .. }
            if *revision == 3 && matches!(changes.chat.as_slice(),
                [openaide_app_server_protocol::events::TaskChatChange::AppendText { text, .. }]
                    if text == " second")
    ));
}

#[test]
fn client_response_error_keeps_pending_server_request() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::Task {
                    task_id: TaskId::from("task-1"),
                },
                known_revision: None,
            },
        ),
        AppServerTime(2),
    );
    gateway.open_server_request(task_server_request("task-1"), AppServerTime(3));

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        InboundProtocolMessage::ClientResponse {
            request_id: "server-request-1".to_string(),
            answer: ServerRequestAnswer::Invalid("denied".to_string()),
        },
        AppServerTime(4),
    );

    let error = response_error(outcome);
    assert_eq!(error.error.code, ProtocolErrorCode::ValidationFailed);
    assert_eq!(error.error.message, "denied");
    assert_eq!(
        gateway
            .server_requests
            .pending_for_task(&TaskId::from("task-1"))
            .len(),
        1
    );
}

#[test]
fn unsubscribe_after_initialize_removes_subscription() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    let scope = SubscriptionScope::TaskNavigation {
        section: openaide_app_server_protocol::task::TaskNavigationSection::Tasks,
        project_ids: None,
    };
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: scope.clone(),
                known_revision: None,
            },
        ),
        AppServerTime(2),
    );

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request("3", STATE_UNSUBSCRIBE, StateUnsubscribeParams { scope }),
        AppServerTime(3),
    );

    response_value(outcome);
    assert_eq!(gateway.state_stream.subscription_count(), 0);
}

#[test]
fn reinitialized_client_receives_later_events_on_new_connection() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            STATE_SUBSCRIBE,
            StateSubscribeParams {
                scope: SubscriptionScope::TaskNavigation {
                    section: openaide_app_server_protocol::task::TaskNavigationSection::Tasks,
                    project_ids: None,
                },
                known_revision: None,
            },
        ),
        AppServerTime(2),
    );
    gateway.handle_transport_closed(&ConnectionId::new("conn-1"), AppServerTime(3));
    gateway.handle_inbound(
        ConnectionId::new("conn-2"),
        request("3", CLIENT_INITIALIZE, init_params("client-1")),
        AppServerTime(4),
    );

    let publish = gateway.state_stream.publish_committed(
        EventScope::StateRoot {
            state_root_id: StateRootId::from("root-1"),
        },
        AppServerEventPayload::RefreshStateChanged {
            refresh: openaide_app_server_protocol::snapshot::TaskNavigationRefreshState::Refreshing,
        },
        |client_id| gateway.client_hub.delivery_for(client_id),
        AppServerTime(5),
    );

    assert_eq!(publish.deliveries.len(), 1);
    assert_eq!(
        publish.deliveries[0].delivery.connection_id,
        ConnectionId::new("conn-2")
    );
}

#[test]
fn last_client_expiry_after_reconnect_grace_begins_draining() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    let opened = gateway.open_server_request(client_server_request("client-1"), AppServerTime(2));
    assert!(matches!(opened, OpenRequestOutcome::Opened { .. }));

    gateway.handle_transport_closed(&ConnectionId::new("conn-1"), AppServerTime(3));
    let outcome = gateway.expire_client_after_reconnect_grace(
        &ClientInstanceId::from("client-1"),
        AppServerTime(13),
    );

    assert!(matches!(
        outcome,
        ClientExpiryOutcome::Expired {
            client_instance_id,
            last_client: true,
        } if client_instance_id == ClientInstanceId::from("client-1")
    ));
    assert_eq!(gateway.lifecycle.state(), LifecycleState::Draining);
    assert!(gateway
        .server_requests
        .pending_for_client(&ClientInstanceId::from("client-1"))
        .is_empty());
}

#[test]
fn reattached_client_is_not_expired_by_old_grace_timer() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    gateway.handle_transport_closed(&ConnectionId::new("conn-1"), AppServerTime(3));
    gateway.handle_inbound(
        ConnectionId::new("conn-2"),
        request("2", CLIENT_INITIALIZE, init_params("client-1")),
        AppServerTime(4),
    );

    let outcome = gateway.expire_client_after_reconnect_grace(
        &ClientInstanceId::from("client-1"),
        AppServerTime(13),
    );

    assert_eq!(outcome, ClientExpiryOutcome::ClientConnected);
    assert_eq!(gateway.lifecycle.state(), LifecycleState::Running);
    assert!(gateway
        .client_hub
        .context_for_connection(&ConnectionId::new("conn-2"))
        .is_some());
}

#[test]
fn heartbeat_refreshes_client_liveness() {
    let mut gateway = initialized_gateway("client-1", "conn-1");

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request("2", CLIENT_HEARTBEAT, json!({})),
        AppServerTime(9),
    );

    response_value(outcome);
    assert!(gateway
        .expire_inactive_clients(AppServerTime(10))
        .is_empty());
    assert!(gateway
        .expire_inactive_clients(AppServerTime(19))
        .is_empty());
    assert_eq!(
        gateway.expire_inactive_clients(AppServerTime(29)),
        vec![ClientExpiryOutcome::Expired {
            client_instance_id: ClientInstanceId::from("client-1"),
            last_client: true,
        }]
    );
    assert_eq!(gateway.lifecycle.state(), LifecycleState::Draining);
}

#[test]
fn explicit_detach_removes_only_that_vscode_host_and_identifies_zero_hosts() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    gateway.handle_inbound(
        ConnectionId::new("conn-2"),
        request("init-2", CLIENT_INITIALIZE, init_params("client-2")),
        AppServerTime(2),
    );

    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request("detach-1", CLIENT_DETACH, json!({})),
        AppServerTime(3),
    ));
    assert!(gateway.client_hub.has_initialized_clients());
    assert!(gateway
        .client_hub
        .context_for_connection(&ConnectionId::new("conn-2"))
        .is_some());

    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-2"),
        request("detach-2", CLIENT_DETACH, json!({})),
        AppServerTime(4),
    ));
    assert!(!gateway.client_hub.has_initialized_clients());
    assert!(gateway.client_hub.has_ever_initialized_clients());
}

#[test]
fn authenticated_transport_activity_refreshes_client_liveness() {
    let mut gateway = initialized_gateway("client-1", "conn-1");

    assert!(gateway.observe_connection_activity(&ConnectionId::new("conn-1"), AppServerTime(9),));

    assert!(gateway
        .expire_inactive_clients(AppServerTime(10))
        .is_empty());
    assert!(gateway
        .expire_inactive_clients(AppServerTime(19))
        .is_empty());
    assert_eq!(
        gateway.expire_inactive_clients(AppServerTime(29)),
        vec![ClientExpiryOutcome::Expired {
            client_instance_id: ClientInstanceId::from("client-1"),
            last_client: true,
        }]
    );
}

#[test]
fn a_silent_client_logs_entering_reconnect_grace_and_its_expiry() {
    let logs = crate::logging::capture_test_logs();
    let mut gateway = initialized_gateway("client-silent", "conn-silent");

    assert!(gateway
        .expire_inactive_clients(AppServerTime(11))
        .is_empty());
    assert_eq!(gateway.expire_inactive_clients(AppServerTime(21)).len(), 1);

    let events = logs
        .snapshot()
        .into_iter()
        .filter(|entry| entry.to_string().contains("client-silent"))
        .collect::<Vec<_>>();
    let event = |name: &str| {
        events
            .iter()
            .find(|entry| entry["event"] == name)
            .unwrap_or_else(|| panic!("missing {name} in {events:?}"))
            .clone()
    };
    let entered = event("client_reconnect_grace_entered");
    assert_eq!(entered["fields"]["reason"], "heartbeat_timeout");
    assert_eq!(entered["fields"]["grace_ms"], 10);
    assert_eq!(
        event("client_liveness_expired")["fields"]["client_instance_ids"],
        json!(["client-silent"])
    );
}

#[test]
fn completed_request_refreshes_liveness_after_a_stale_request_start() {
    let gateway = SharedRpcGateway::new(initialized_gateway("client-1", "conn-1"));

    response_value(gateway.handle_inbound_completed_at(
        ConnectionId::new("conn-1"),
        request("heartbeat", CLIENT_HEARTBEAT, json!({})),
        AppServerTime(2),
        AppServerTime(20),
    ));

    assert!(gateway
        .expire_inactive_clients(AppServerTime(25))
        .is_empty());
    assert!(gateway.connection_is_initialized(&ConnectionId::new("conn-1")));
}

#[test]
fn inactive_expiry_interrupts_client_scoped_requests() {
    let mut gateway = initialized_gateway("client-1", "conn-1");
    gateway.open_server_request(client_server_request("client-1"), AppServerTime(2));

    assert!(gateway
        .expire_inactive_clients(AppServerTime(11))
        .is_empty());
    let expired = gateway.expire_inactive_clients(AppServerTime(21));

    assert_eq!(
        expired,
        vec![ClientExpiryOutcome::Expired {
            client_instance_id: ClientInstanceId::from("client-1"),
            last_client: true,
        }]
    );
    assert!(gateway
        .server_requests
        .pending_for_client(&ClientInstanceId::from("client-1"))
        .is_empty());
}

#[test]
fn attachment_reveal_opens_same_client_shell_reveal_request_with_opaque_handle() {
    let mut gateway = gateway_with_attachments(Arc::new(RevealAttachments));
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request("1", CLIENT_INITIALIZE, init_params("client-1")),
        AppServerTime(1),
    );

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            ATTACHMENT_REVEAL,
            openaide_app_server_protocol::attachment::AttachmentRevealParams {
                task_id: TaskId::from("task-1"),
                handle_id: "attachment-handle-1".into(),
            },
        ),
        AppServerTime(2),
    );

    let (value, server_requests) = response_value_and_server_requests(outcome);
    assert_eq!(value["result"]["requested"], json!(true));
    assert_eq!(server_requests.len(), 1);
    assert_eq!(
        server_requests[0].delivery.connection_id,
        ConnectionId::new("conn-1")
    );
    assert_eq!(server_requests[0].envelope.method, "shell/revealFile");
    assert_eq!(server_requests[0].envelope.params["label"], "notes.md");
    assert_eq!(
        server_requests[0].envelope.params["originatingClientInstanceId"],
        "client-1"
    );
    let file_handle_id = server_requests[0].envelope.params["fileHandleId"]
        .as_str()
        .unwrap();
    let token = file_handle_id.strip_prefix("file-reveal-").unwrap();
    assert!(uuid::Uuid::parse_str(token).is_ok());
    assert!(server_requests[0].envelope.params.get("path").is_none());
}

#[test]
fn sent_attachment_reveal_resolves_the_durable_message_before_opening_the_shell_request() {
    let mut gateway = gateway_with_attachments(Arc::new(RevealAttachments));
    gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request("1", CLIENT_INITIALIZE, init_params("client-1")),
        AppServerTime(1),
    );

    let outcome = gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request(
            "2",
            ATTACHMENT_REVEAL_SENT,
            openaide_app_server_protocol::attachment::AttachmentRevealSentParams {
                task_id: TaskId::from("task-1"),
                message_id: "message-1".to_string(),
                attachment_index: 0,
            },
        ),
        AppServerTime(2),
    );

    let (value, server_requests) = response_value_and_server_requests(outcome);
    assert_eq!(value["result"]["requested"], json!(true));
    assert_eq!(server_requests[0].envelope.method, "shell/revealFile");
    assert_eq!(server_requests[0].envelope.params["label"], "notes.md");
    assert!(server_requests[0].envelope.params.get("path").is_none());
}

#[test]
fn native_shell_resolves_only_the_originating_clients_reveal_handle_once() {
    let mut gateway = gateway_with_attachments(Arc::new(RevealAttachments));
    let origin_connection = ConnectionId::new("origin-connection");
    gateway.handle_inbound(
        origin_connection.clone(),
        request("1", CLIENT_INITIALIZE, init_params("origin-client")),
        AppServerTime(1),
    );
    let reveal = gateway.handle_inbound(
        origin_connection.clone(),
        request(
            "2",
            ATTACHMENT_REVEAL,
            openaide_app_server_protocol::attachment::AttachmentRevealParams {
                task_id: TaskId::from("task-1"),
                handle_id: "attachment-handle-1".into(),
            },
        ),
        AppServerTime(2),
    );
    let (_, server_requests) = response_value_and_server_requests(reveal);
    let reveal_params = server_requests[0].envelope.params.clone();

    let denied = gateway.handle_inbound(
        origin_connection,
        request("3", SHELL_RESOLVE_FILE_REVEAL, reveal_params.clone()),
        AppServerTime(3),
    );
    assert_eq!(
        response_error(denied).error.code,
        ProtocolErrorCode::CapabilityUnavailable
    );

    let mut web_resolver = init_params("web-resolver");
    web_resolver.capabilities.shell = vec![ShellCapability::ResolveFileReveal];
    let web_resolver_connection = ConnectionId::new("web-resolver-connection");
    gateway.handle_inbound(
        web_resolver_connection.clone(),
        request("4", CLIENT_INITIALIZE, web_resolver),
        AppServerTime(4),
    );
    let denied = gateway.handle_inbound(
        web_resolver_connection,
        request("5", SHELL_RESOLVE_FILE_REVEAL, reveal_params.clone()),
        AppServerTime(5),
    );
    assert_eq!(
        response_error(denied).error.code,
        ProtocolErrorCode::CapabilityUnavailable
    );

    let mut native_host = init_params("native-host");
    native_host.shell.kind = ShellKind::VscodeExtension;
    native_host.capabilities.shell = vec![ShellCapability::ResolveFileReveal];
    let host_connection = ConnectionId::new("host-connection");
    gateway.handle_inbound(
        host_connection.clone(),
        request("6", CLIENT_INITIALIZE, native_host),
        AppServerTime(6),
    );
    let wrong_origin = gateway.handle_inbound(
        host_connection.clone(),
        request(
            "7",
            SHELL_RESOLVE_FILE_REVEAL,
            json!({
                "originatingClientInstanceId": "another-client",
                "fileHandleId": reveal_params["fileHandleId"],
            }),
        ),
        AppServerTime(7),
    );
    assert_eq!(
        response_error(wrong_origin).error.code,
        ProtocolErrorCode::CapabilityUnavailable
    );

    let resolved = response_value(gateway.handle_inbound(
        host_connection.clone(),
        request("8", SHELL_RESOLVE_FILE_REVEAL, reveal_params.clone()),
        AppServerTime(8),
    ));
    assert_eq!(resolved["result"]["path"], "/workspace/app/notes.md");
    assert_eq!(resolved["result"]["label"], "notes.md");

    let consumed = gateway.handle_inbound(
        host_connection,
        request("9", SHELL_RESOLVE_FILE_REVEAL, reveal_params),
        AppServerTime(9),
    );
    assert_eq!(
        response_error(consumed).error.code,
        ProtocolErrorCode::CapabilityUnavailable
    );
}

fn gateway() -> RpcGateway {
    gateway_with_attachments(Arc::new(RejectingAttachments))
}

fn gateway_with_project_context() -> RpcGateway {
    gateway_with_project_context_and_store().0
}

fn gateway_with_project_context_and_store() -> (RpcGateway, Store) {
    let root = tempfile::tempdir().unwrap().keep();
    let store = Store::open(root).unwrap();
    let gateway = gateway_with_project_store(store.clone());
    (gateway, store)
}

fn gateway_with_project_store(store: Store) -> RpcGateway {
    gateway_with_project_store_and_listing(store, Arc::new(RejectingAgentListSessions))
}

fn gateway_with_project_store_and_listing(
    store: Store,
    agent_list_sessions: Arc<dyn AgentListSessionsWorkflow>,
) -> RpcGateway {
    let project_roots = crate::projects::ConfiguredProjectRoots::default();
    project_roots.enable_persistence(store.clone()).unwrap();
    let task_snapshots = Arc::new(TaskSnapshotStore::new(store.clone()));
    let snapshots = SnapshotBuilder::with_sources(
        "server-1".into(),
        "root-1".into(),
        SnapshotSources::new(
            Arc::new(store.clone()),
            Arc::new(AgentRegistrySnapshotSource::new(
                crate::agent::registry::AgentRegistry::default_built_ins(),
            )),
            Arc::new(ProjectCollectionStore::new_with_configured_roots(
                store.clone(),
                project_roots.clone(),
            )),
            Arc::new(crate::worktrees::WorktreeManager::new(store.clone())),
            Arc::new(SettingsCatalog::default()),
            Arc::new(TaskNavigationStore::new(store.clone())),
            task_snapshots.clone(),
        ),
    );
    RpcGateway::new(
        ClientHub::new(ClientLivenessPolicy::new(10, 10)),
        AppLifecycle::new(),
        StateStream::new(StateRootId::from("root-1")),
        ServerRequestRuntime::new(),
        ShellFileRevealRegistry::new(),
        snapshots,
        task_snapshots,
        project_roots,
        AppServerProbeFacts::new("root-1"),
        runtime_diagnostics(),
        Arc::new(RejectingAgentProbe),
        Arc::new(RejectingAgentAuthenticate),
        Arc::new(RejectingAgentCatalogMutations),
        Arc::new(RejectingAgentSettingsDetails),
        mcp_servers(),
        Arc::new(SkillsSettingsService::new()),
        app_preferences(),
        runtime_settings(),
        agent_list_sessions,
        Arc::new(RejectingAttachments),
        Arc::new(RejectingTaskAcquire),
        Arc::new(RejectingTaskFileSearch),
        Arc::new(RejectingTaskAdoptNativeSession),
        Arc::new(RejectingTaskSend),
        Arc::new(RejectingTaskCancel),
        Arc::new(RejectingTaskOpen),
        Arc::new(RejectingTaskHistory),
        Arc::new(RejectingTaskSetConfigOption),
        Arc::new(RejectingTaskSetTitle),
        Arc::new(RejectingTaskSetTitle),
        Arc::new(RejectingTaskRelease),
        Arc::new(RejectingTaskArchive),
        Arc::new(crate::worktrees::WorktreeManager::new(store.clone())),
        Arc::new(FixedShutdown),
    )
    .with_new_task_defaults(Arc::new(NewTaskDefaultsService::new(store)))
}

fn gateway_with_attachments(attachments: Arc<dyn AttachmentFileBrowserWorkflow>) -> RpcGateway {
    RpcGateway::new(
        ClientHub::new(ClientLivenessPolicy::new(10, 10)),
        AppLifecycle::new(),
        StateStream::new(StateRootId::from("root-1")),
        ServerRequestRuntime::new(),
        ShellFileRevealRegistry::new(),
        SnapshotBuilder::new("server-1".into(), "root-1".into()),
        std::sync::Arc::new(EmptyTaskSnapshots),
        crate::projects::ConfiguredProjectRoots::default(),
        AppServerProbeFacts::new("root-1"),
        runtime_diagnostics(),
        std::sync::Arc::new(RejectingAgentProbe),
        std::sync::Arc::new(RejectingAgentAuthenticate),
        std::sync::Arc::new(RejectingAgentCatalogMutations),
        std::sync::Arc::new(RejectingAgentSettingsDetails),
        mcp_servers(),
        std::sync::Arc::new(SkillsSettingsService::new()),
        app_preferences(),
        runtime_settings(),
        std::sync::Arc::new(RejectingAgentListSessions),
        attachments,
        std::sync::Arc::new(RejectingTaskAcquire),
        std::sync::Arc::new(RejectingTaskFileSearch),
        std::sync::Arc::new(RejectingTaskAdoptNativeSession),
        std::sync::Arc::new(RejectingTaskSend),
        std::sync::Arc::new(RejectingTaskCancel),
        std::sync::Arc::new(RejectingTaskOpen),
        std::sync::Arc::new(FixedTaskHistory),
        std::sync::Arc::new(RejectingTaskSetConfigOption),
        std::sync::Arc::new(RejectingTaskSetTitle),
        std::sync::Arc::new(RejectingTaskSetTitle),
        std::sync::Arc::new(RejectingTaskRelease),
        std::sync::Arc::new(RejectingTaskArchive),
        test_worktrees(),
        Arc::new(FixedShutdown),
    )
}

fn gateway_with_agent_mutations_and_task_release(
    agent_catalog_mutations: Arc<dyn AgentCatalogMutationWorkflow>,
    task_release: Arc<dyn TaskReleaseWorkflow>,
) -> RpcGateway {
    RpcGateway::new(
        ClientHub::new(ClientLivenessPolicy::new(10, 10)),
        AppLifecycle::new(),
        StateStream::new(StateRootId::from("root-1")),
        ServerRequestRuntime::new(),
        ShellFileRevealRegistry::new(),
        SnapshotBuilder::new("server-1".into(), "root-1".into()),
        Arc::new(EmptyTaskSnapshots),
        crate::projects::ConfiguredProjectRoots::default(),
        AppServerProbeFacts::new("root-1"),
        runtime_diagnostics(),
        Arc::new(RejectingAgentProbe),
        Arc::new(RejectingAgentAuthenticate),
        agent_catalog_mutations,
        Arc::new(RejectingAgentSettingsDetails),
        mcp_servers(),
        Arc::new(SkillsSettingsService::new()),
        app_preferences(),
        runtime_settings(),
        Arc::new(RejectingAgentListSessions),
        Arc::new(RejectingAttachments),
        Arc::new(RejectingTaskAcquire),
        Arc::new(RejectingTaskFileSearch),
        Arc::new(RejectingTaskAdoptNativeSession),
        Arc::new(RejectingTaskSend),
        Arc::new(RejectingTaskCancel),
        Arc::new(RejectingTaskOpen),
        Arc::new(RejectingTaskHistory),
        Arc::new(RejectingTaskSetConfigOption),
        Arc::new(RejectingTaskSetTitle),
        Arc::new(RejectingTaskSetTitle),
        task_release,
        Arc::new(RejectingTaskArchive),
        test_worktrees(),
        Arc::new(FixedShutdown),
    )
}

fn runtime_settings() -> Arc<RuntimeSettingsService> {
    let dir = tempfile::tempdir().unwrap().keep();
    let store = crate::storage::Store::open(dir).unwrap();
    Arc::new(RuntimeSettingsService::new(
        store,
        crate::agent::acp_trace::AcpTraceState::disabled(std::path::Path::new(".")),
    ))
}

fn app_preferences() -> Arc<AppPreferencesService> {
    let dir = tempfile::tempdir().unwrap().keep();
    let store = crate::storage::Store::open(dir).unwrap();
    Arc::new(AppPreferencesService::new(store))
}

fn mcp_servers() -> Arc<McpServersSettingsService> {
    let dir = tempfile::tempdir().unwrap().keep();
    let store = crate::storage::Store::open(dir).unwrap();
    Arc::new(McpServersSettingsService::new(store))
}

fn test_worktrees() -> Arc<crate::worktrees::WorktreeManager> {
    let dir = tempfile::tempdir().unwrap().keep();
    Arc::new(crate::worktrees::WorktreeManager::new(
        crate::storage::Store::open(dir).unwrap(),
    ))
}

fn runtime_diagnostics() -> Arc<FixedRuntimeDiagnostics> {
    Arc::new(FixedRuntimeDiagnostics)
}

struct FixedRuntimeDiagnostics;

impl RuntimeDiagnosticsWorkflow for FixedRuntimeDiagnostics {
    fn runtime_diagnostics(
        &self,
    ) -> Result<
        openaide_app_server_protocol::diagnostics::RuntimeDiagnosticsResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Ok(openaide_app_server_protocol::diagnostics::RuntimeDiagnosticsResult {
            status: openaide_app_server_protocol::diagnostics::RuntimeDiagnosticsStatus::Ready,
            version: Some("0.1.0-test".to_string()),
            method_count: openaide_app_server_protocol::methods::CLIENT_METHODS.len(),
            tasks: openaide_app_server_protocol::diagnostics::TaskDiagnosticsResult {
                visible_count: 2,
                total_count: 3,
                active_count: 1,
                active_tasks: Vec::new(),
                revision: 9,
            },
            redaction: openaide_app_server_protocol::diagnostics::DiagnosticsRedaction::PromptTextFileContentsTerminalOutputAndSecretsRemoved,
        })
    }
}

fn gateway_with_agent_session_listing(
    agent_list_sessions: Arc<dyn AgentListSessionsWorkflow>,
) -> RpcGateway {
    RpcGateway::new(
        ClientHub::new(ClientLivenessPolicy::new(10, 10)),
        AppLifecycle::new(),
        StateStream::new(StateRootId::from("root-1")),
        ServerRequestRuntime::new(),
        ShellFileRevealRegistry::new(),
        SnapshotBuilder::new("server-1".into(), "root-1".into()),
        std::sync::Arc::new(EmptyTaskSnapshots),
        crate::projects::ConfiguredProjectRoots::default(),
        AppServerProbeFacts::new("root-1"),
        runtime_diagnostics(),
        std::sync::Arc::new(RejectingAgentProbe),
        std::sync::Arc::new(RejectingAgentAuthenticate),
        std::sync::Arc::new(RejectingAgentCatalogMutations),
        std::sync::Arc::new(RejectingAgentSettingsDetails),
        mcp_servers(),
        std::sync::Arc::new(SkillsSettingsService::new()),
        app_preferences(),
        runtime_settings(),
        agent_list_sessions,
        Arc::new(RejectingAttachments),
        std::sync::Arc::new(RejectingTaskAcquire),
        std::sync::Arc::new(RejectingTaskFileSearch),
        std::sync::Arc::new(RejectingTaskAdoptNativeSession),
        std::sync::Arc::new(RejectingTaskSend),
        std::sync::Arc::new(RejectingTaskCancel),
        std::sync::Arc::new(RejectingTaskOpen),
        std::sync::Arc::new(RejectingTaskHistory),
        std::sync::Arc::new(RejectingTaskSetConfigOption),
        std::sync::Arc::new(RejectingTaskSetTitle),
        std::sync::Arc::new(RejectingTaskSetTitle),
        std::sync::Arc::new(RejectingTaskRelease),
        std::sync::Arc::new(RejectingTaskArchive),
        test_worktrees(),
        Arc::new(FixedShutdown),
    )
}

pub(super) fn gateway_with_agent_authenticate(
    agent_authenticate: Arc<dyn AgentAuthenticateWorkflow>,
) -> RpcGateway {
    RpcGateway::new(
        ClientHub::new(ClientLivenessPolicy::new(10, 10)),
        AppLifecycle::new(),
        StateStream::new(StateRootId::from("root-1")),
        ServerRequestRuntime::new(),
        ShellFileRevealRegistry::new(),
        SnapshotBuilder::new("server-1".into(), "root-1".into()),
        std::sync::Arc::new(EmptyTaskSnapshots),
        crate::projects::ConfiguredProjectRoots::default(),
        AppServerProbeFacts::new("root-1"),
        runtime_diagnostics(),
        std::sync::Arc::new(RejectingAgentProbe),
        agent_authenticate,
        std::sync::Arc::new(RejectingAgentCatalogMutations),
        std::sync::Arc::new(RejectingAgentSettingsDetails),
        mcp_servers(),
        std::sync::Arc::new(SkillsSettingsService::new()),
        app_preferences(),
        runtime_settings(),
        Arc::new(RejectingAgentListSessions),
        Arc::new(RejectingAttachments),
        std::sync::Arc::new(RejectingTaskAcquire),
        std::sync::Arc::new(RejectingTaskFileSearch),
        std::sync::Arc::new(RejectingTaskAdoptNativeSession),
        std::sync::Arc::new(RejectingTaskSend),
        std::sync::Arc::new(RejectingTaskCancel),
        std::sync::Arc::new(RejectingTaskOpen),
        std::sync::Arc::new(RejectingTaskHistory),
        std::sync::Arc::new(RejectingTaskSetConfigOption),
        std::sync::Arc::new(RejectingTaskSetTitle),
        std::sync::Arc::new(RejectingTaskSetTitle),
        std::sync::Arc::new(RejectingTaskRelease),
        std::sync::Arc::new(RejectingTaskArchive),
        test_worktrees(),
        Arc::new(FixedShutdown),
    )
}

struct FixedShutdown;

impl AppServerShutdownWorkflow for FixedShutdown {
    fn shutdown(&self) -> Result<(), crate::protocol::errors::RuntimeError> {
        Ok(())
    }

    fn shutdown_blockers(
        &self,
    ) -> Result<crate::protocol_edge::ShutdownBlockers, crate::protocol::errors::RuntimeError> {
        Ok(crate::protocol_edge::ShutdownBlockers::default())
    }
}

struct FixedShutdownWithBlockers {
    active_turns: usize,
    pending_task_requests: usize,
}

impl AppServerShutdownWorkflow for FixedShutdownWithBlockers {
    fn shutdown(&self) -> Result<(), crate::protocol::errors::RuntimeError> {
        Ok(())
    }

    fn shutdown_blockers(
        &self,
    ) -> Result<crate::protocol_edge::ShutdownBlockers, crate::protocol::errors::RuntimeError> {
        Ok(crate::protocol_edge::ShutdownBlockers {
            active_turns: self.active_turns,
            pending_task_requests: self.pending_task_requests,
        })
    }
}

struct RejectingAgentProbe;

impl AgentProbeWorkflow for RejectingAgentProbe {
    fn probe(
        &self,
        _params: openaide_app_server_protocol::agent::AgentProbeParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentProbeResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "agent probe unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }
}

struct RejectingAgentAuthenticate;

struct LoggingOutAgent;

impl AgentAuthenticateWorkflow for LoggingOutAgent {
    fn authenticate(
        &self,
        _params: openaide_app_server_protocol::agent::AgentAuthenticateParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentAuthenticateResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable(
            "authentication unavailable in logout test",
        ))
    }

    fn logout(
        &self,
        params: openaide_app_server_protocol::agent::AgentLogoutParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentLogoutResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        assert_eq!(params.agent_id.as_str(), "codex");
        assert_eq!(params.expected_method_id.as_deref(), Some("api-key"));
        Ok(openaide_app_server_protocol::agent::AgentLogoutResult {
            agents: openaide_app_server_protocol::snapshot::AgentCollectionSnapshot {
                agents: Vec::new(),
            },
        })
    }
}

impl AgentAuthenticateWorkflow for RejectingAgentAuthenticate {
    fn authenticate(
        &self,
        _params: openaide_app_server_protocol::agent::AgentAuthenticateParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentAuthenticateResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable(
            "agent authentication unavailable in test gateway",
        ))
    }
}

struct RejectingAgentSettingsDetails;

impl AgentSettingsDetailsWorkflow for RejectingAgentSettingsDetails {
    fn agent_settings_details(
        &self,
        _params: openaide_app_server_protocol::agent::AgentSettingsDetailsParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentSettingsDetailsResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "agent settings details unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }
}

struct RejectingAgentListSessions;

impl AgentListSessionsWorkflow for RejectingAgentListSessions {
    fn list_agent_sessions(
        &self,
        _params: openaide_app_server_protocol::agent::AgentListSessionsParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentListSessionsResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable(
            "agent session listing unavailable in test gateway",
        ))
    }
}

struct ListingAgentSessions;

impl AgentListSessionsWorkflow for ListingAgentSessions {
    fn list_agent_sessions(
        &self,
        params: openaide_app_server_protocol::agent::AgentListSessionsParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentListSessionsResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Ok(
            openaide_app_server_protocol::agent::AgentListSessionsResult {
                agent_id: params.agent_id,
                project_id: params.project_id,
                project_label: "Workspace".to_string(),
                sessions: vec![openaide_app_server_protocol::agent::AgentListedSession {
                    session_id: "session-1".to_string(),
                    title: Some("Session".to_string()),
                    last_activity: Some("2026-05-18T00:00:00Z".to_string()),
                    updated_at: Some("2026-05-18T00:00:00Z".to_string()),
                }],
                next_cursor: params.cursor.map(|_| "cursor-2".to_string()),
            },
        )
    }
}

#[derive(Default)]
struct RecordingCatalogRefresh {
    requests: AtomicUsize,
    project_requests: Mutex<Vec<(String, usize)>>,
    added_projects: Mutex<Vec<String>>,
}

impl AgentListSessionsWorkflow for RecordingCatalogRefresh {
    fn list_agent_sessions(
        &self,
        _params: openaide_app_server_protocol::agent::AgentListSessionsParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentListSessionsResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable("interactive listing is not used"))
    }

    fn request_native_session_catalog_refresh(
        &self,
        _requester: crate::tasks::product_api::NativeCatalogRefreshRequester,
    ) {
        self.requests.fetch_add(1, Ordering::SeqCst);
    }

    fn request_native_session_catalog_load_more(&self, project_id: &str, target_row_count: usize) {
        self.project_requests
            .lock()
            .unwrap()
            .push((project_id.to_string(), target_row_count));
    }

    fn request_added_project_native_session_catalog(&self, project_id: &str) {
        self.added_projects
            .lock()
            .unwrap()
            .push(project_id.to_string());
    }
}

struct BlockingAuthenticate {
    started: std::sync::mpsc::Sender<()>,
    release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

struct ResolvingAuthenticationSecret {
    started: std::sync::mpsc::Sender<()>,
    resolved: std::sync::mpsc::Sender<String>,
}

impl AgentAuthenticateWorkflow for ResolvingAuthenticationSecret {
    fn authenticate(
        &self,
        params: openaide_app_server_protocol::agent::AgentAuthenticateParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentAuthenticateResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        AuthenticatingAgent.authenticate(params)
    }

    fn authenticate_with_secret_resolver(
        &self,
        params: openaide_app_server_protocol::agent::AgentAuthenticateParams,
        resolver: Option<Arc<dyn crate::agent::AgentSecretResolver>>,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentAuthenticateResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        let _ = self.started.send(());
        let values = resolver
            .expect("client secret resolver")
            .resolve_secret_env("codex.auth.api-key", &["OPENAI_API_KEY".to_string()])
            .expect("resolve auth secret");
        let _ = self.resolved.send(values["OPENAI_API_KEY"].clone());
        AuthenticatingAgent.authenticate(params)
    }
}

impl AgentAuthenticateWorkflow for BlockingAuthenticate {
    fn authenticate(
        &self,
        params: openaide_app_server_protocol::agent::AgentAuthenticateParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentAuthenticateResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        let _ = self.started.send(());
        if let Some(release) = self
            .release
            .lock()
            .expect("authenticate release lock poisoned")
            .take()
        {
            release.recv().expect("authenticate released");
        }
        AuthenticatingAgent.authenticate(params)
    }
}

/// Records Sign-in URLs the way `AgentProductApi` would write them onto the Sign-in Flow.
struct RecordingSignInUrls {
    accept: bool,
    recorded: Mutex<Vec<(String, String, Option<String>)>>,
}

impl Default for RecordingSignInUrls {
    fn default() -> Self {
        Self {
            accept: true,
            recorded: Mutex::default(),
        }
    }
}

impl AgentAuthenticateWorkflow for RecordingSignInUrls {
    fn authenticate(
        &self,
        params: openaide_app_server_protocol::agent::AgentAuthenticateParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentAuthenticateResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        AuthenticatingAgent.authenticate(params)
    }

    fn record_sign_in_url(&self, agent_id: &str, url: String, hint: Option<String>) -> bool {
        self.recorded.lock().expect("recorded sign-in urls").push((
            agent_id.to_string(),
            url,
            hint,
        ));
        self.accept
    }
}

struct AuthenticatingAgent;

impl AgentAuthenticateWorkflow for AuthenticatingAgent {
    fn authenticate(
        &self,
        params: openaide_app_server_protocol::agent::AgentAuthenticateParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentAuthenticateResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Ok(
            openaide_app_server_protocol::agent::AgentAuthenticateResult {
                agent_id: params.agent_id,
                method_id: params.method_id,
                status: openaide_app_server_protocol::agent::AgentAuthenticateStatus::Authenticated,
                agents: openaide_app_server_protocol::snapshot::AgentCollectionSnapshot {
                    agents: Vec::new(),
                },
            },
        )
    }
}

struct RejectingAttachments;

impl AttachmentFileBrowserWorkflow for RejectingAttachments {
    fn keep_alive_for_client(&self, _client_instance_id: &ClientInstanceId) {}

    fn discard_resources_for_client(&self, _client_instance_id: &ClientInstanceId) {}

    fn list_roots(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::attachment::AttachmentListRootsParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentListRootsResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable(
            "attachment roots unavailable in test gateway",
        ))
    }

    fn list_directory(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::attachment::AttachmentListDirectoryParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentListDirectoryResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable(
            "attachment directory unavailable in test gateway",
        ))
    }

    fn create_file_reference(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::attachment::AttachmentCreateFileReferenceParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentCreateFileReferenceResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable(
            "attachment file reference unavailable in test gateway",
        ))
    }

    fn create_pasted_image(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::attachment::AttachmentCreatePastedImageParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentCreatePastedImageResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable(
            "attachment pasted image unavailable in test gateway",
        ))
    }

    fn create_embedded_candidate(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::attachment::AttachmentCreateEmbeddedCandidateParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentCreateEmbeddedCandidateResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable(
            "attachment embedded candidate unavailable in test gateway",
        ))
    }

    fn confirm_embedded(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::attachment::AttachmentConfirmEmbeddedParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentConfirmEmbeddedResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable(
            "attachment embedded confirmation unavailable in test gateway",
        ))
    }

    fn refresh_handles(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::attachment::AttachmentRefreshHandlesParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentRefreshHandlesResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable(
            "attachment refresh unavailable in test gateway",
        ))
    }

    fn release_resources(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::attachment::AttachmentReleaseParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentReleaseResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable(
            "attachment release unavailable in test gateway",
        ))
    }

    fn resolve_reveal_target(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::attachment::AttachmentRevealParams,
    ) -> Result<ResolvedRevealAttachment, openaide_app_server_protocol::errors::ProtocolError> {
        Err(test_unavailable(
            "attachment reveal unavailable in test gateway",
        ))
    }

    fn workspace_roots(
        &self,
        _params: openaide_app_server_protocol::workspace::WorkspaceListRootsParams,
    ) -> Result<
        openaide_app_server_protocol::workspace::WorkspaceListRootsResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable(
            "workspace roots unavailable in test gateway",
        ))
    }

    fn workspace_directory(
        &self,
        _params: openaide_app_server_protocol::workspace::WorkspaceListDirectoryParams,
    ) -> Result<
        openaide_app_server_protocol::workspace::WorkspaceListDirectoryResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable(
            "workspace directory unavailable in test gateway",
        ))
    }

    fn create_workspace_directory(
        &self,
        _params: openaide_app_server_protocol::workspace::WorkspaceCreateDirectoryParams,
    ) -> Result<
        openaide_app_server_protocol::workspace::WorkspaceListDirectoryResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(test_unavailable(
            "workspace directory creation unavailable in test gateway",
        ))
    }
}

struct RevealAttachments;

impl AttachmentFileBrowserWorkflow for RevealAttachments {
    fn keep_alive_for_client(&self, client_instance_id: &ClientInstanceId) {
        RejectingAttachments.keep_alive_for_client(client_instance_id);
    }

    fn discard_resources_for_client(&self, client_instance_id: &ClientInstanceId) {
        RejectingAttachments.discard_resources_for_client(client_instance_id);
    }

    fn resolve_sent_file(
        &self,
        _client_instance_id: &ClientInstanceId,
        _task_id: &TaskId,
        _message_id: &str,
        _attachment_index: usize,
    ) -> Result<ResolvedSentFile, openaide_app_server_protocol::errors::ProtocolError> {
        Ok(ResolvedSentFile {
            path: PathBuf::from("/workspace/app/notes.md"),
            label: "notes.md".to_string(),
        })
    }

    fn list_roots(
        &self,
        client_instance_id: &ClientInstanceId,
        params: openaide_app_server_protocol::attachment::AttachmentListRootsParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentListRootsResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        RejectingAttachments.list_roots(client_instance_id, params)
    }

    fn list_directory(
        &self,
        client_instance_id: &ClientInstanceId,
        params: openaide_app_server_protocol::attachment::AttachmentListDirectoryParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentListDirectoryResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        RejectingAttachments.list_directory(client_instance_id, params)
    }

    fn create_file_reference(
        &self,
        client_instance_id: &ClientInstanceId,
        params: openaide_app_server_protocol::attachment::AttachmentCreateFileReferenceParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentCreateFileReferenceResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        RejectingAttachments.create_file_reference(client_instance_id, params)
    }

    fn create_pasted_image(
        &self,
        client_instance_id: &ClientInstanceId,
        params: openaide_app_server_protocol::attachment::AttachmentCreatePastedImageParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentCreatePastedImageResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        RejectingAttachments.create_pasted_image(client_instance_id, params)
    }

    fn create_embedded_candidate(
        &self,
        client_instance_id: &ClientInstanceId,
        params: openaide_app_server_protocol::attachment::AttachmentCreateEmbeddedCandidateParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentCreateEmbeddedCandidateResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        RejectingAttachments.create_embedded_candidate(client_instance_id, params)
    }

    fn confirm_embedded(
        &self,
        client_instance_id: &ClientInstanceId,
        params: openaide_app_server_protocol::attachment::AttachmentConfirmEmbeddedParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentConfirmEmbeddedResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        RejectingAttachments.confirm_embedded(client_instance_id, params)
    }

    fn refresh_handles(
        &self,
        client_instance_id: &ClientInstanceId,
        params: openaide_app_server_protocol::attachment::AttachmentRefreshHandlesParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentRefreshHandlesResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        RejectingAttachments.refresh_handles(client_instance_id, params)
    }

    fn release_resources(
        &self,
        client_instance_id: &ClientInstanceId,
        params: openaide_app_server_protocol::attachment::AttachmentReleaseParams,
    ) -> Result<
        openaide_app_server_protocol::attachment::AttachmentReleaseResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        RejectingAttachments.release_resources(client_instance_id, params)
    }

    fn resolve_reveal_target(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::attachment::AttachmentRevealParams,
    ) -> Result<ResolvedRevealAttachment, openaide_app_server_protocol::errors::ProtocolError> {
        Ok(ResolvedRevealAttachment {
            path: PathBuf::from("/workspace/app/notes.md"),
            label: "notes.md".to_string(),
        })
    }

    fn workspace_roots(
        &self,
        params: openaide_app_server_protocol::workspace::WorkspaceListRootsParams,
    ) -> Result<
        openaide_app_server_protocol::workspace::WorkspaceListRootsResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        RejectingAttachments.workspace_roots(params)
    }

    fn workspace_directory(
        &self,
        params: openaide_app_server_protocol::workspace::WorkspaceListDirectoryParams,
    ) -> Result<
        openaide_app_server_protocol::workspace::WorkspaceListDirectoryResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        RejectingAttachments.workspace_directory(params)
    }

    fn create_workspace_directory(
        &self,
        params: openaide_app_server_protocol::workspace::WorkspaceCreateDirectoryParams,
    ) -> Result<
        openaide_app_server_protocol::workspace::WorkspaceListDirectoryResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        RejectingAttachments.create_workspace_directory(params)
    }
}

fn test_unavailable(message: &str) -> openaide_app_server_protocol::errors::ProtocolError {
    openaide_app_server_protocol::errors::ProtocolError {
        code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
        message: message.to_string(),
        recoverable: true,
        target: None,
    }
}

struct RejectingAgentCatalogMutations;

impl AgentCatalogMutationWorkflow for RejectingAgentCatalogMutations {
    fn create_custom(
        &self,
        _params: openaide_app_server_protocol::agent::AgentCreateCustomParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentCreateCustomResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(rejecting_agent_catalog_error())
    }

    fn update_custom_metadata(
        &self,
        _params: openaide_app_server_protocol::agent::AgentUpdateCustomMetadataParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentUpdateCustomMetadataResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(rejecting_agent_catalog_error())
    }

    fn replace_custom(
        &self,
        _params: openaide_app_server_protocol::agent::AgentReplaceCustomParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentReplaceCustomResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(rejecting_agent_catalog_error())
    }

    fn delete_custom(
        &self,
        _params: openaide_app_server_protocol::agent::AgentDeleteCustomParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentDeleteCustomResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(rejecting_agent_catalog_error())
    }

    fn set_enabled(
        &self,
        _params: openaide_app_server_protocol::agent::AgentSetEnabledParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentSetEnabledResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(rejecting_agent_catalog_error())
    }
}

struct SuccessfulAgentCatalogMutations;

impl AgentCatalogMutationWorkflow for SuccessfulAgentCatalogMutations {
    fn create_custom(
        &self,
        params: openaide_app_server_protocol::agent::AgentCreateCustomParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentCreateCustomResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Ok(
            openaide_app_server_protocol::agent::AgentCreateCustomResult {
                agent_id: params.agent_id.unwrap_or_else(|| "custom.created".into()),
                agents: empty_agent_collection(),
            },
        )
    }

    fn update_custom_metadata(
        &self,
        params: openaide_app_server_protocol::agent::AgentUpdateCustomMetadataParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentUpdateCustomMetadataResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Ok(
            openaide_app_server_protocol::agent::AgentUpdateCustomMetadataResult {
                agent_id: params.agent_id,
                agents: empty_agent_collection(),
            },
        )
    }

    fn replace_custom(
        &self,
        params: openaide_app_server_protocol::agent::AgentReplaceCustomParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentReplaceCustomResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Ok(openaide_app_server_protocol::agent::AgentReplaceCustomResult {
            old_agent_id: params.source_agent_id,
            new_agent_id: params
                .target_agent_id
                .unwrap_or_else(|| "custom.replacement".into()),
            cleanup: openaide_app_server_protocol::agent::AgentReplaceCustomCleanup {
                removed_catalog_record: true,
                removed_cached_status: false,
                removed_settings_overlay: false,
                removed_secret_env: Vec::new(),
                history_policy: openaide_app_server_protocol::agent::AgentReplaceCustomHistoryPolicy::PreserveHistoricalTasks,
            },
            agents: empty_agent_collection(),
        })
    }

    fn delete_custom(
        &self,
        params: openaide_app_server_protocol::agent::AgentDeleteCustomParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentDeleteCustomResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Ok(
            openaide_app_server_protocol::agent::AgentDeleteCustomResult {
                agent_id: params.agent_id,
                removed_secret_env: Vec::new(),
                agents: empty_agent_collection(),
            },
        )
    }

    fn set_enabled(
        &self,
        _params: openaide_app_server_protocol::agent::AgentSetEnabledParams,
    ) -> Result<
        openaide_app_server_protocol::agent::AgentSetEnabledResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Ok(openaide_app_server_protocol::agent::AgentSetEnabledResult {
            agents: empty_agent_collection(),
        })
    }
}

fn empty_agent_collection() -> openaide_app_server_protocol::snapshot::AgentCollectionSnapshot {
    openaide_app_server_protocol::snapshot::AgentCollectionSnapshot { agents: Vec::new() }
}

fn rejecting_agent_catalog_error() -> openaide_app_server_protocol::errors::ProtocolError {
    openaide_app_server_protocol::errors::ProtocolError {
        code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
        message: "agent catalog mutations unavailable in test gateway".to_string(),
        recoverable: true,
        target: None,
    }
}

struct EmptyTaskSnapshots;

impl TaskSnapshotSource for EmptyTaskSnapshots {
    fn list(
        &self,
        _lifecycle: openaide_app_server_protocol::task::TaskListLifecycle,
        _project_id: Option<&openaide_app_server_protocol::ids::ProjectId>,
        _cursor: Option<&openaide_app_server_protocol::ids::TaskListCursor>,
    ) -> Result<TaskListSnapshot, openaide_app_server_protocol::errors::ProtocolError> {
        Ok(TaskListSnapshot {
            tasks: Vec::new(),
            revision: 0,
            next_cursor: None,
        })
    }

    fn open_internal(
        &self,
        task_id: &openaide_app_server_protocol::ids::TaskId,
    ) -> Result<
        openaide_app_server_protocol::snapshot::TaskSnapshot,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::NotFound,
            message: format!("task not found: {}", task_id.as_str()),
            recoverable: false,
            target: None,
        })
    }

    fn open_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        task_id: &openaide_app_server_protocol::ids::TaskId,
    ) -> Result<
        openaide_app_server_protocol::snapshot::TaskSnapshot,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        self.open_internal(task_id)
    }

    fn tool_detail_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _task_id: &TaskId,
        _artifact_id: &str,
    ) -> Result<
        openaide_app_server_protocol::task::ToolDetailSnapshot,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Ok(fixed_tool_detail())
    }
}

struct RejectingTaskAcquire;

impl TaskAcquireWorkflow for RejectingTaskAcquire {
    fn acquire_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskAcquireParams,
    ) -> Result<
        openaide_app_server_protocol::snapshot::TaskSnapshot,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task acquire unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }
}

struct RejectingTaskFileSearch;

impl TaskFileSearchWorkflow for RejectingTaskFileSearch {
    fn search_files_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskSearchFilesParams,
    ) -> Result<
        openaide_app_server_protocol::task::TaskSearchFilesResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task file search unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }
}

struct RejectingTaskSend;

impl TaskSendWorkflow for RejectingTaskSend {
    fn send_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskSendParams,
    ) -> Result<TaskSendAccepted, openaide_app_server_protocol::errors::ProtocolError> {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task send unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }
}

struct RejectingTaskCancel;

struct RejectingTaskAdoptNativeSession;

impl TaskAdoptNativeSessionWorkflow for RejectingTaskAdoptNativeSession {
    fn adopt_native_session(
        &self,
        _params: openaide_app_server_protocol::task::TaskAdoptNativeSessionParams,
    ) -> Result<
        openaide_app_server_protocol::snapshot::TaskSnapshot,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task native session adoption unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }
}

impl TaskCancelWorkflow for RejectingTaskCancel {
    fn cancel_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskCancelParams,
    ) -> Result<
        openaide_app_server_protocol::snapshot::TaskSnapshot,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task cancel unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }

    fn stop_subagent_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskStopSubagentParams,
    ) -> Result<(), openaide_app_server_protocol::errors::ProtocolError> {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "Subagent stop unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }

    fn stop_background_command_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskStopBackgroundCommandParams,
    ) -> Result<(), openaide_app_server_protocol::errors::ProtocolError> {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "background command stop unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }

    fn recover_stuck_sessions(
        &self,
        _params: openaide_app_server_protocol::support::SupportRecoverStuckSessionsParams,
    ) -> Result<
        openaide_app_server_protocol::support::SupportRecoverStuckSessionsResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "support recovery unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }
}

struct RejectingTaskOpen;

impl TaskOpenWorkflow for RejectingTaskOpen {
    fn mark_read_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskMarkReadParams,
    ) -> Result<(), openaide_app_server_protocol::errors::ProtocolError> {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task mark-read unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }

    fn open_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskOpenParams,
    ) -> Result<(), openaide_app_server_protocol::errors::ProtocolError> {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task open unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }
}

struct FixedTaskHistory;

impl TaskHistoryWorkflow for FixedTaskHistory {
    fn composer_history_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::ComposerHistoryParams,
    ) -> Result<
        openaide_app_server_protocol::task::ComposerHistoryResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Ok(openaide_app_server_protocol::task::ComposerHistoryResult {
            entries: vec![openaide_app_server_protocol::task::ComposerHistoryEntry {
                entry_id: "history-1".to_string(),
                text: "Earlier prompt".to_string(),
                accepted_at: "1".to_string(),
            }],
        })
    }

    fn chat_page_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskChatPageParams,
    ) -> Result<
        openaide_app_server_protocol::task::TaskChatPageResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Ok(openaide_app_server_protocol::task::TaskChatPageResult {
            task_id: "task-1".into(),
            subagent_id: None,
            items: vec![openaide_app_server_protocol::snapshot::ChatItem {
                message_id: "msg-1".into(),
                turn_id: None,
                role: openaide_app_server_protocol::snapshot::ChatRole::Agent,
                status: openaide_app_server_protocol::snapshot::ChatItemStatus::Complete,
                parts: vec![openaide_app_server_protocol::snapshot::MessagePart::Text {
                    text: "older".to_string(),
                }],
                timing: None,
            }],
            has_before: false,
            total_count: 1,
            revision: 7,
            start_cursor: Some("msg-1".into()),
            end_cursor: Some("msg-1".into()),
        })
    }
}

struct RejectingTaskSetConfigOption;

struct FixedTaskSetConfigOption;

impl TaskSetConfigOptionWorkflow for FixedTaskSetConfigOption {
    fn set_config_option_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskSetConfigOptionParams,
    ) -> Result<
        openaide_app_server_protocol::snapshot::TaskAgentConfigSnapshot,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Ok(
            openaide_app_server_protocol::snapshot::TaskAgentConfigSnapshot {
                state: openaide_app_server_protocol::snapshot::LiveSessionDataState::Ready,
                options: Vec::new(),
                pending_change: None,
                preferences: None,
                error: None,
            },
        )
    }
}

struct RejectingTaskHistory;

impl TaskHistoryWorkflow for RejectingTaskHistory {
    fn composer_history_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::ComposerHistoryParams,
    ) -> Result<
        openaide_app_server_protocol::task::ComposerHistoryResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "Composer History unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }

    fn chat_page_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskChatPageParams,
    ) -> Result<
        openaide_app_server_protocol::task::TaskChatPageResult,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task chat page unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }
}

fn fixed_tool_detail() -> openaide_app_server_protocol::task::ToolDetailSnapshot {
    openaide_app_server_protocol::task::ToolDetailSnapshot {
        revision: 1,
        terminal_outputs: Vec::new(),
        locations: vec![openaide_app_server_protocol::task::ActivityToolLocation {
            path: "src/main.rs".to_string(),
            line: Some(12),
        }],
        content: vec![
            openaide_app_server_protocol::task::ActivityToolContent::Text {
                text: "details".to_string(),
            },
        ],
        input: Some(openaide_app_server_protocol::task::ActivityToolInput {
            command: vec!["cargo".to_string(), "test".to_string()],
            cwd: Some("workspace".to_string()),
            query: None,
            queries: None,
            url: None,
            path: None,
            fields: vec![openaide_app_server_protocol::task::ActivityToolField {
                name: "mode".to_string(),
                value: openaide_app_server_protocol::task::ActivityToolValue::String {
                    value: "check".to_string(),
                },
            }],
        }),
        output: Some(openaide_app_server_protocol::task::ActivityToolOutput {
            stdout: Some("ok".to_string()),
            stderr: None,
            formatted_output: None,
            aggregated_output: None,
            exit_code: Some(0),
            success: Some(true),
            fields: Vec::new(),
        }),
    }
}

impl TaskSetConfigOptionWorkflow for RejectingTaskSetConfigOption {
    fn set_config_option_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskSetConfigOptionParams,
    ) -> Result<
        openaide_app_server_protocol::snapshot::TaskAgentConfigSnapshot,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task set config option unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }
}

struct RejectingTaskSetTitle;

impl TaskMetadataWorkflow for RejectingTaskSetTitle {
    fn set_permission_policy_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskSetPermissionPolicyParams,
    ) -> Result<
        openaide_app_server_protocol::snapshot::TaskSnapshot,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task permission handling unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }

    fn set_title_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskSetTitleParams,
    ) -> Result<
        openaide_app_server_protocol::snapshot::TaskSummary,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task set title unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }

    fn set_pinned_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskSetPinnedParams,
    ) -> Result<
        openaide_app_server_protocol::snapshot::TaskSummary,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task set pinned unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }
}

impl TaskPlanWorkflow for RejectingTaskSetTitle {
    fn close_plan_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskClosePlanParams,
    ) -> Result<
        openaide_app_server_protocol::snapshot::TaskSnapshot,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task close Plan unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }
}

struct RejectingTaskRelease;

impl TaskReleaseWorkflow for RejectingTaskRelease {
    fn release_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskReleaseParams,
    ) -> Result<(), openaide_app_server_protocol::errors::ProtocolError> {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task release unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }

    fn release_expired_client(
        &self,
        _client_instance_id: &ClientInstanceId,
    ) -> Result<(), openaide_app_server_protocol::errors::ProtocolError> {
        Ok(())
    }

    fn dispose_prepared_tasks_for_agent(
        &self,
        _agent_id: &str,
    ) -> Result<(), openaide_app_server_protocol::errors::ProtocolError> {
        Ok(())
    }
}

#[derive(Default)]
struct FailingPreparedTaskDisposal {
    calls: AtomicUsize,
}

fn wait_for_prepared_cleanup(task_release: &FailingPreparedTaskDisposal) {
    crate::test_sync::wait_until("prepared task cleanup", || {
        task_release.calls.load(Ordering::SeqCst) > 0
    });
    assert_eq!(task_release.calls.load(Ordering::SeqCst), 1);
}

impl TaskReleaseWorkflow for FailingPreparedTaskDisposal {
    fn release_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskReleaseParams,
    ) -> Result<(), openaide_app_server_protocol::errors::ProtocolError> {
        unreachable!("this test only disposes prepared Tasks by Agent")
    }

    fn release_expired_client(
        &self,
        _client_instance_id: &ClientInstanceId,
    ) -> Result<(), openaide_app_server_protocol::errors::ProtocolError> {
        Ok(())
    }

    fn dispose_prepared_tasks_for_agent(
        &self,
        _agent_id: &str,
    ) -> Result<(), openaide_app_server_protocol::errors::ProtocolError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "prepared task disposal unavailable".to_string(),
            recoverable: true,
            target: None,
        })
    }
}

#[derive(Default)]
struct BlockingPreparedTaskDisposal {
    release: std::sync::atomic::AtomicBool,
}

impl TaskReleaseWorkflow for BlockingPreparedTaskDisposal {
    fn release_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskReleaseParams,
    ) -> Result<(), openaide_app_server_protocol::errors::ProtocolError> {
        unreachable!("this test only disposes prepared Tasks by Agent")
    }

    fn release_expired_client(
        &self,
        _client_instance_id: &ClientInstanceId,
    ) -> Result<(), openaide_app_server_protocol::errors::ProtocolError> {
        Ok(())
    }

    fn dispose_prepared_tasks_for_agent(
        &self,
        _agent_id: &str,
    ) -> Result<(), openaide_app_server_protocol::errors::ProtocolError> {
        crate::test_sync::wait_until("the test to release disposal", || {
            self.release.load(Ordering::SeqCst)
        });
        Ok(())
    }
}

struct RejectingTaskArchive;

impl TaskArchiveWorkflow for RejectingTaskArchive {
    fn archive_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskArchiveParams,
    ) -> Result<
        openaide_app_server_protocol::task::TaskLifecycleChanged,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task archive unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }

    fn restore_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: openaide_app_server_protocol::task::TaskRestoreParams,
    ) -> Result<
        openaide_app_server_protocol::task::TaskLifecycleChanged,
        openaide_app_server_protocol::errors::ProtocolError,
    > {
        Err(openaide_app_server_protocol::errors::ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::Internal,
            message: "task archive unavailable in test gateway".to_string(),
            recoverable: true,
            target: None,
        })
    }
}

pub(super) fn initialized_gateway(client_id: &str, connection_id: &str) -> RpcGateway {
    let mut gateway = gateway();
    gateway.handle_inbound(
        ConnectionId::new(connection_id),
        request("1", CLIENT_INITIALIZE, init_params(client_id)),
        AppServerTime(1),
    );
    gateway
}

/// Initialized gateway whose `agent/authenticate` blocks until `release` fires, for
/// transport tests that must observe the request while sign-in is still running.
fn client_new_task_record(
    task_id: &str,
    owner_client_instance_id: &str,
) -> crate::storage::records::TaskRecord {
    crate::storage::records::TaskRecord {
        task_id: task_id.to_string(),
        title: Default::default(),
        status: crate::protocol::model::TaskStatus::Inactive,
        task_version: 1,
        message_history_version: 0,
        unread: false,
        pinned: false,
        attention: None,
        created_at: "2026-01-01T00:00:00.000Z".to_string(),
        updated_at: "2026-01-01T00:00:00.000Z".to_string(),
        last_activity: "2026-01-01T00:00:00.000Z".to_string(),
        permission_policy: Default::default(),
        composer_history: Default::default(),
        message_queue: Default::default(),
        agent_id: "codex".to_string(),
        agent_name: "Codex".to_string(),
        isolation: crate::protocol::model::IsolationKind::Local,
        workspace_root: "/workspace/app".to_string(),
        project_root: None,
        worktree_id: None,
        lifecycle: crate::storage::records::TaskLifecycle::Prepared {
            lease: Some(ClientInstanceId::from(owner_client_instance_id)),
        },
        agent_session_id: None,
        active_turn_id: None,
        active_turn_started_at: None,
        background_work: None,
        tombstoned: false,
        revision: 1,
        config_options_catalog: None,
        native_session_data_freshness: Default::default(),
        native_session_reload_requirement: None,
        native_session_own_activity_at: None,
        config_mutation: Default::default(),
        agent_commands_catalog: None,
        context_usage: None,
        current_plan: None,
        completed_plan_message_id: None,
        last_turn_usage: None,
        model_id: None,
        supports_image_input: false,
        preparation: crate::storage::records::TaskPreparationRecord::Ready,
    }
}

fn initialize(gateway: &mut RpcGateway, connection_id: ConnectionId) {
    gateway.handle_inbound(
        connection_id,
        request("1", CLIENT_INITIALIZE, init_params("client-1")),
        AppServerTime(1),
    );
}

fn request<T: serde::Serialize>(id: &str, method: &str, params: T) -> InboundProtocolMessage {
    request_with_meta(id, method, params, RequestMeta::default())
}

fn initialize_client(gateway: &mut RpcGateway, connection_id: ConnectionId) {
    response_value(gateway.handle_inbound(
        connection_id,
        request("1", CLIENT_INITIALIZE, init_params("client-1")),
        AppServerTime(1),
    ));
}

fn request_with_meta<T: serde::Serialize>(
    id: &str,
    method: &str,
    params: T,
    meta: RequestMeta,
) -> InboundProtocolMessage {
    InboundProtocolMessage::ClientRequest {
        id: id.to_string(),
        method: method.to_string(),
        params: serde_json::to_value(params).unwrap(),
        meta,
    }
}

pub(super) fn init_params(client_id: &str) -> InitializeParams {
    InitializeParams {
        client_instance_id: ClientInstanceId::from(client_id),
        shell: ShellDescriptor {
            kind: ShellKind::Web,
            name: None,
            version: None,
        },
        requested_surface: RequestedSurface::Home,
        capabilities: ClientCapabilities {
            protocol: vec![
                ClientProtocolCapability::PermissionResponses,
                ClientProtocolCapability::QuestionResponses,
            ],
            shell: Vec::new(),
        },
        workspace_roots: Vec::new(),
        protocol_version: None,
        role: Default::default(),
    }
}

fn init_params_without_request_responses(client_id: &str) -> InitializeParams {
    InitializeParams {
        capabilities: ClientCapabilities::default(),
        ..init_params(client_id)
    }
}

fn response_value(outcome: GatewayOutcome) -> serde_json::Value {
    match outcome {
        GatewayOutcome::Respond {
            response: GatewayResponse::Result(value),
            ..
        } => value,
        other => panic!("expected result response, got {other:?}"),
    }
}

fn response_value_and_server_requests(
    outcome: GatewayOutcome,
) -> (
    serde_json::Value,
    Vec<crate::server_requests::ServerRequestDelivery>,
) {
    match outcome {
        GatewayOutcome::Respond {
            response: GatewayResponse::Result(value),
            server_requests,
            ..
        } => (value, server_requests),
        other => panic!("expected result response, got {other:?}"),
    }
}

fn response_events(outcome: GatewayOutcome) -> Vec<GatewayEventDelivery> {
    match outcome {
        GatewayOutcome::Respond { events, .. } => events,
        other => panic!("expected response, got {other:?}"),
    }
}

fn response_error(outcome: GatewayOutcome) -> ErrorEnvelope {
    match outcome {
        GatewayOutcome::Respond {
            response: GatewayResponse::Error(error),
            ..
        } => *error,
        other => panic!("expected error response, got {other:?}"),
    }
}

fn committed_task_update(
    task_id: &str,
    revision: u64,
    chat: Vec<CommittedChatChange>,
    tool_details: Vec<ToolDetailUpdate>,
    navigation: TestNavigationChange,
) -> TaskUpdate {
    use openaide_app_server_protocol::events::{TaskChanges, TaskChatChange};
    use openaide_app_server_protocol::snapshot::{ChatSnapshot, TaskStatus, TaskSummary};

    let chat = chat
        .into_iter()
        .map(|change| match change {
            CommittedChatChange::Append { item } => TaskChatChange::Append { item },
            CommittedChatChange::Upsert { item } => TaskChatChange::Upsert { item },
            CommittedChatChange::AppendText { message_id, text } => {
                TaskChatChange::AppendText { message_id, text }
            }
            CommittedChatChange::Replace => TaskChatChange::Replace {
                chat: ChatSnapshot {
                    items: Vec::new(),
                    has_more_before: false,
                    has_messages: false,
                    start_cursor: None,
                    end_cursor: None,
                },
            },
        })
        .collect();
    let navigation = match navigation {
        TestNavigationChange::None => None,
        TestNavigationChange::Upsert => Some(
            crate::task_events::CommittedNavigationChange::TaskUpdated(Box::new(TaskSummary {
                task_id: task_id.into(),
                project_id: "project-1".into(),
                agent_id: "codex".into(),
                lifecycle: openaide_app_server_protocol::snapshot::TaskLifecycle::Open,
                title: None,
                status: TaskStatus::Idle,
                updated_at: "2026-01-01T00:00:00Z".to_string(),
                last_activity: "2026-01-01T00:00:00Z".to_string(),
                unread: false,
                pinned: false,
                attention: None,
                has_messages: true,
                worktree_id: None,
                workspace_available: true,
            })),
        ),
    };
    TaskUpdate {
        task_id: task_id.to_string(),
        revision,
        kind: TaskUpdateKind::Changed(Box::new(CommittedTaskChange {
            changes: TaskChanges {
                chat,
                ..TaskChanges::default()
            },
            tool_details,
            navigation,
        })),
    }
}

fn committed_task_status_update(
    task_id: &str,
    revision: u64,
    status: openaide_app_server_protocol::snapshot::TaskStatus,
) -> TaskUpdate {
    use openaide_app_server_protocol::events::TaskChanges;
    use openaide_app_server_protocol::snapshot::{TaskLifecycle, TaskSummary};

    TaskUpdate {
        task_id: task_id.to_string(),
        revision,
        kind: TaskUpdateKind::Changed(Box::new(CommittedTaskChange {
            changes: TaskChanges {
                task: Some(TaskSummary {
                    task_id: task_id.into(),
                    project_id: "project-1".into(),
                    agent_id: "codex".into(),
                    lifecycle: TaskLifecycle::Open,
                    title: None,
                    status,
                    updated_at: "2026-01-01T00:00:00Z".to_string(),
                    last_activity: "2026-01-01T00:00:00Z".to_string(),
                    unread: false,
                    pinned: false,
                    attention: None,
                    has_messages: true,
                    worktree_id: None,
                    workspace_available: true,
                }),
                ..TaskChanges::default()
            },
            tool_details: Vec::new(),
            navigation: None,
        })),
    }
}

enum TestNavigationChange {
    None,
    Upsert,
}

fn task_server_request(task_id: &str) -> ServerRequestDraft {
    ServerRequestDraft {
        scope: PendingRequestScope::Task {
            task_id: TaskId::from(task_id),
        },
        method: "permission/request".to_string(),
        title: "Permission needed".to_string(),
        params: json!({ "prompt": "Allow?" }),
    }
}

fn task_question_request(task_id: &str) -> ServerRequestDraft {
    ServerRequestDraft {
        scope: PendingRequestScope::Task {
            task_id: TaskId::from(task_id),
        },
        method: openaide_app_server_protocol::server_requests::QUESTION_REQUEST.to_string(),
        title: "Question".to_string(),
        params: json!({ "message": "Choose a test seam.", "fields": [] }),
    }
}

fn task_secret_request(task_id: &str) -> ServerRequestDraft {
    ServerRequestDraft {
        scope: PendingRequestScope::Task {
            task_id: TaskId::from(task_id),
        },
        method: "secret/read".to_string(),
        title: "Secret needed".to_string(),
        params: json!({ "key": "agent.secret" }),
    }
}

fn client_server_request(client_id: &str) -> ServerRequestDraft {
    ServerRequestDraft {
        scope: PendingRequestScope::Client {
            client_instance_id: ClientInstanceId::from(client_id),
        },
        method: "shell/readSecret".to_string(),
        title: "Secret needed".to_string(),
        params: json!({ "key": "agent.secret" }),
    }
}

fn file_access_git(root: &std::path::Path, args: &[&str]) {
    assert!(std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid"
        ])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap()
        .status
        .success());
}

#[test]
fn file_access_resolves_a_project_and_only_its_own_worktrees() {
    let (mut gateway, store) = gateway_with_project_context_and_store();
    let connection_id = ConnectionId::new("conn-1");
    initialize(&mut gateway, connection_id.clone());
    let mut add_project = |name: &str, request_id: &str| {
        let root = store.root().join("workspace").join(name);
        std::fs::create_dir_all(&root).unwrap();
        file_access_git(&root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("file.txt"), name).unwrap();
        file_access_git(&root, &["add", "."]);
        file_access_git(&root, &["commit", "-qm", "initial"]);
        let added = response_value(gateway.handle_inbound(
            connection_id.clone(),
            request(request_id, "project/add", json!({ "workspaceRoot": root })),
            AppServerTime(2),
        ));
        let project_id: openaide_app_server_protocol::ids::ProjectId =
            serde_json::from_value(added["result"]["project"]["projectId"].clone()).unwrap();
        (root, project_id)
    };
    let (first_root, first) = add_project("first", "2");
    let (second_root, second) = add_project("second", "3");
    let linked = store.root().join("workspace/first-linked");
    file_access_git(
        &first_root,
        &["worktree", "add", "-qb", "review", linked.to_str().unwrap()],
    );
    let linked_id = gateway
        .worktrees
        .refresh_project(&first_root)
        .unwrap()
        .unwrap()
        .repository
        .worktrees
        .into_iter()
        .find(|worktree| !worktree.is_main)
        .unwrap()
        .worktree_id;
    gateway.worktrees.refresh_project(&second_root).unwrap();
    let client = ClientInstanceId::from("client-1");

    let (root, kind) = gateway
        .file_workspace_root(&client, None, Some(&first), None)
        .unwrap();
    assert_eq!(std::path::Path::new(&root), first_root);
    assert_eq!(kind, "projectRoot");

    let (root, kind) = gateway
        .file_workspace_root(&client, None, Some(&first), Some(&linked_id))
        .unwrap();
    assert_eq!(
        std::fs::canonicalize(root).unwrap(),
        std::fs::canonicalize(&linked).unwrap()
    );
    assert_eq!(kind, "worktree");

    // A worktree identifier from another repository does not widen a Project's reach.
    assert!(gateway
        .file_workspace_root(&client, None, Some(&second), Some(&linked_id))
        .is_err());
    // The scope must be exactly one of a Task and a Project.
    assert!(gateway
        .file_workspace_root(&client, None, None, None)
        .is_err());
    assert!(gateway
        .file_workspace_root(&client, Some(&"task-1".into()), Some(&first), None)
        .is_err());
}
