use super::*;
use crate::agent::acp_agent_status::agent_probe_result_from_initialize;
use crate::agent::acp_errors::acp_request_error;
use crate::agent::acp_host::{
    host_request, initialize_request, read_text_file_from_host, write_text_file_from_host,
};
use crate::agent::acp_runtime_threading::close_in_parallel;
use crate::agent::acp_schema::{
    AgentCapabilities, AudioContent, AuthMethod, AuthMethodAgent, AuthMethodTerminal,
    AuthenticateRequest, AuthenticateResponse, AvailableCommand, AvailableCommandInput,
    AvailableCommandsUpdate, BlobResourceContents, ContentBlock, ContentChunk,
    CreateTerminalRequest, CreateTerminalResponse, Diff, EmbeddedResource,
    EmbeddedResourceResource, ImageContent, Implementation, InitializeRequest, InitializeResponse,
    ListSessionsRequest, ListSessionsResponse, LoadSessionRequest, LoadSessionResponse,
    McpCapabilities, NewSessionRequest, NewSessionResponse, PermissionOption, PermissionOptionKind,
    Plan, PlanEntry, PlanEntryPriority, PlanEntryStatus, PromptCapabilities, ProtocolVersion,
    ReadTextFileRequest, RequestPermissionOutcome, RequestPermissionRequest, ResourceLink,
    SessionCapabilities, SessionCloseCapabilities, SessionConfigOption,
    SessionConfigOptionCategory as AcpConfigOptionCategory, SessionConfigSelectOption,
    SessionDeleteCapabilities, SessionInfo, SessionInfoUpdate, SessionListCapabilities,
    SessionNotification, SessionUpdate, TextContent, TextResourceContents, ToolCall,
    ToolCallContent, ToolCallLocation, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields,
    ToolKind, UnstructuredCommandInput, UsageUpdate, WaitForTerminalExitRequest,
    WaitForTerminalExitResponse, WriteTextFileRequest,
};
use crate::agent::acp_session_capabilities::{
    validate_auth_method, validate_initialize_protocol, validate_session_list_capability,
};
use crate::agent::acp_session_catalogs::{
    attach_session_event_sink_to_slot, deliver_session_commands_catalog,
    deliver_session_config_catalog, deliver_session_metadata_update,
    keep_unprojected_context_usage, session_catalogs_from_dispatch, PendingSessionCatalogs,
};
use crate::agent::acp_session_lifecycle::{
    agent_list_sessions_result_from_response, initialize_supports_session_close,
    initialize_supports_session_delete, load_active_session, request_session_list,
    start_active_session, validate_load_session_capability, LoadActiveSessionRequest,
    LoadReplayCapture,
};
use crate::agent::acp_session_paths::normalized_session_cwd;
use crate::agent::acp_update_projection::{LivePromptProjection, ReplayProjection};
use crate::agent::events::{
    AgentContextUsage, AgentEvent, AgentPermissionOutcome, AgentPermissionRequest,
    AgentToolCallStatus,
};
use crate::agent::prompt_content::{
    build_prompt_content_with_policy, PromptContentCapabilities, PromptContentPolicy,
};
use crate::agent::tool_details::tool_call_event;
use crate::agent::{AgentMetadataField, AgentSessionMetadataUpdate};
use crate::protocol::model::{
    ActivityStatus, ActivityToolContent, ActivityToolValue, AgentCommandsCatalog, AgentMessagePart,
    AgentMessageRole, Attachment, ConfigOption, ConfigOptionCategory, ConfigOptionCurrentValue,
    ConfigOptionKind, ConfigOptionValue, ConfigOptionsStatus, NormalizedMessage,
    ToolPresentationKind,
};
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::JsonRpcMessage;
use agent_client_protocol::{Agent, Client, Handled};
use std::collections::HashMap;
use std::env;
#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

mod active_session_runtime;
mod codex_collaboration;
mod compaction;
mod integration_release;
#[cfg(unix)]
mod process_idle_runtime;
mod replayed_user_media;
#[cfg(unix)]
mod session_release_runtime;
mod steering_runtime;
mod subagent_delegation_replay;
mod task_chat_runtime;

fn agent_message_text(message: &NormalizedMessage, role: AgentMessageRole) -> Option<&str> {
    match message {
        NormalizedMessage::AgentMessage {
            role: message_role,
            parts,
            ..
        } if *message_role == role => match parts.as_slice() {
            [AgentMessagePart::Text { text }] => Some(text),
            _ => None,
        },
        _ => None,
    }
}

#[derive(Default)]
struct CapturingSessionSink {
    events: Mutex<Vec<AgentEvent>>,
    catalogs: Mutex<Vec<ConfigOptionsCatalog>>,
    command_catalogs: Mutex<Vec<AgentCommandsCatalog>>,
    metadata_updates: Mutex<Vec<AgentSessionMetadataUpdate>>,
}

#[derive(Default)]
struct CapturingEventSink {
    events: Mutex<Vec<AgentEvent>>,
    permissions: Mutex<Vec<AgentPermissionRequest>>,
}

#[derive(Clone)]
struct AuthRequiredTestAgent {
    authenticated: Arc<AtomicBool>,
    authenticate_count: Arc<AtomicUsize>,
    new_session_count: Arc<AtomicUsize>,
}

#[derive(Clone)]
struct SessionListAuthTestAgent {
    authenticated: Arc<AtomicBool>,
    authenticate_count: Arc<AtomicUsize>,
    list_count: Arc<AtomicUsize>,
}

#[derive(Clone)]
struct LoadSessionReplayTestAgent;

impl agent_client_protocol::ConnectTo<Client> for AuthRequiredTestAgent {
    fn connect_to(
        self,
        client: impl agent_client_protocol::ConnectTo<Agent>,
    ) -> impl std::future::Future<Output = agent_client_protocol::Result<()>> + Send {
        let authenticated = self.authenticated.clone();
        let authenticate_count = self.authenticate_count.clone();
        let new_session_authenticated = self.authenticated.clone();
        let new_session_count = self.new_session_count.clone();

        Agent
            .v1()
            .name("auth-required-test-agent")
            .on_receive_request(
                async move |_request: InitializeRequest, responder, _connection| {
                    responder.respond(InitializeResponse::new(ProtocolVersion::V1).auth_methods(
                        vec![AuthMethod::Agent(AuthMethodAgent::new(
                            "codex-login",
                            "Codex login",
                        ))],
                    ))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |request: AuthenticateRequest, responder, _connection| {
                    assert_eq!(request.method_id.0.as_ref(), "codex-login");
                    authenticate_count.fetch_add(1, Ordering::SeqCst);
                    authenticated.store(true, Ordering::SeqCst);
                    responder.respond(AuthenticateResponse::new())
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |_request: NewSessionRequest, responder, _connection| {
                    new_session_count.fetch_add(1, Ordering::SeqCst);
                    if new_session_authenticated.load(Ordering::SeqCst) {
                        responder.respond(NewSessionResponse::new("session-authenticated"))
                    } else {
                        responder.respond_with_error(agent_client_protocol::Error::auth_required())
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(client)
    }
}

impl agent_client_protocol::ConnectTo<Client> for SessionListAuthTestAgent {
    fn connect_to(
        self,
        client: impl agent_client_protocol::ConnectTo<Agent>,
    ) -> impl std::future::Future<Output = agent_client_protocol::Result<()>> + Send {
        let authenticated = self.authenticated.clone();
        let authenticate_count = self.authenticate_count.clone();
        let list_authenticated = self.authenticated.clone();
        let list_count = self.list_count.clone();

        Agent
            .v1()
            .name("session-list-auth-test-agent")
            .on_receive_request(
                async move |_request: InitializeRequest, responder, _connection| {
                    responder.respond(
                        InitializeResponse::new(ProtocolVersion::V1)
                            .agent_capabilities(AgentCapabilities::new().session_capabilities(
                                SessionCapabilities::new().list(SessionListCapabilities::new()),
                            ))
                            .auth_methods(vec![AuthMethod::Agent(AuthMethodAgent::new(
                                "codex-login",
                                "Codex login",
                            ))]),
                    )
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |request: AuthenticateRequest, responder, _connection| {
                    assert_eq!(request.method_id.0.as_ref(), "codex-login");
                    authenticate_count.fetch_add(1, Ordering::SeqCst);
                    authenticated.store(true, Ordering::SeqCst);
                    responder.respond(AuthenticateResponse::new())
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |request: ListSessionsRequest, responder, _connection| {
                    list_count.fetch_add(1, Ordering::SeqCst);
                    if list_authenticated.load(Ordering::SeqCst) {
                        let cwd = request.cwd.unwrap_or_else(|| PathBuf::from("/workspace"));
                        responder.respond(ListSessionsResponse::new(vec![SessionInfo::new(
                            "session-listed",
                            cwd,
                        )]))
                    } else {
                        responder.respond_with_error(agent_client_protocol::Error::auth_required())
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(client)
    }
}

impl agent_client_protocol::ConnectTo<Client> for LoadSessionReplayTestAgent {
    fn connect_to(
        self,
        client: impl agent_client_protocol::ConnectTo<Agent>,
    ) -> impl std::future::Future<Output = agent_client_protocol::Result<()>> + Send {
        Agent
            .v1()
            .name("load-session-replay-test-agent")
            .on_receive_request(
                async move |_request: InitializeRequest, responder, _connection| {
                    responder.respond(
                        InitializeResponse::new(ProtocolVersion::V1)
                            .agent_capabilities(AgentCapabilities::new().load_session(true)),
                    )
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |request: LoadSessionRequest, responder, connection| {
                    assert_eq!(request.session_id.to_string(), "external-session");
                    assert!(request.cwd.is_absolute());
                    connection.send_notification(SessionNotification::new(
                        request.session_id.clone(),
                        SessionUpdate::UserMessageChunk(ContentChunk::new(ContentBlock::Text(
                            TextContent::new("Prior user question"),
                        ))),
                    ))?;
                    connection.send_notification(SessionNotification::new(
                        request.session_id.clone(),
                        SessionUpdate::AvailableCommandsUpdate(AvailableCommandsUpdate::new(vec![
                            AvailableCommand::new("web", "Search the web").input(
                                AvailableCommandInput::Unstructured(UnstructuredCommandInput::new(
                                    "query",
                                )),
                            ),
                        ])),
                    ))?;
                    connection.send_notification(SessionNotification::new(
                        request.session_id,
                        SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(
                            TextContent::new("Prior agent answer"),
                        ))),
                    ))?;
                    responder.respond(LoadSessionResponse::new().config_options(vec![
                            SessionConfigOption::select(
                                "model",
                                "Model",
                                "gpt-5.5",
                                vec![SessionConfigSelectOption::new("gpt-5.5", "GPT-5.5")],
                            )
                            .category(AcpConfigOptionCategory::Model),
                        ]))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(client)
    }
}

impl CapturingEventSink {
    fn events(&self) -> Vec<AgentEvent> {
        self.events
            .lock()
            .expect("captured event lock poisoned")
            .clone()
    }

    fn permissions(&self) -> Vec<AgentPermissionRequest> {
        self.permissions
            .lock()
            .expect("captured permission lock poisoned")
            .clone()
    }
}

impl AgentEventSink for CapturingEventSink {
    fn emit(&self, event: AgentEvent) -> Result<(), RuntimeError> {
        self.events
            .lock()
            .expect("captured event lock poisoned")
            .push(event);
        Ok(())
    }

    fn request_permission(
        &self,
        request: AgentPermissionRequest,
    ) -> Result<AgentPermissionOutcome, RuntimeError> {
        self.permissions
            .lock()
            .expect("captured permission lock poisoned")
            .push(request);
        Ok(AgentPermissionOutcome::Cancelled)
    }
}

fn session_update_dispatch(update: SessionUpdate) -> agent_client_protocol::Dispatch {
    agent_client_protocol::Dispatch::Notification(
        SessionNotification::new("session_1", update)
            .to_untyped_message()
            .unwrap(),
    )
}

#[test]
fn initialize_advertises_client_methods_only_when_host_bridge_is_enabled() {
    let disabled = initialize_request(&HostBridge::disabled());
    assert!(!disabled.client_capabilities.fs.read_text_file);
    assert!(!disabled.client_capabilities.fs.write_text_file);
    assert!(!disabled.client_capabilities.terminal);

    let (bridge, _requests) = HostBridge::channel();
    let enabled = initialize_request(&bridge);
    assert!(enabled.client_capabilities.fs.read_text_file);
    assert!(enabled.client_capabilities.fs.write_text_file);
    assert!(enabled.client_capabilities.terminal);
}

#[test]
fn read_text_file_request_round_trips_through_host_bridge() {
    let (bridge, requests) = HostBridge::channel_with_timeout(crate::test_sync::WATCHDOG);
    let request_bridge = bridge.clone();
    let pending = std::thread::spawn(move || {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(read_text_file_from_host(
                request_bridge,
                ReadTextFileRequest::new("session_1", "/workspace/app/src/main.rs")
                    .line(2)
                    .limit(3),
                None,
            ))
    });

    let outbound = requests
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("read request should be sent to host");
    assert_eq!(outbound.method, "fs/read_text_file");
    assert_eq!(outbound.params.as_ref().unwrap()["sessionId"], "session_1");
    assert_eq!(
        outbound.params.as_ref().unwrap()["path"],
        "/workspace/app/src/main.rs"
    );
    assert_eq!(outbound.params.as_ref().unwrap()["line"], 2);
    assert_eq!(outbound.params.as_ref().unwrap()["limit"], 3);

    assert!(bridge.try_handle_response(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": outbound.id,
        "result": { "content": "line 2\n" }
    })));
    assert_eq!(
        pending
            .join()
            .expect("host read thread should finish")
            .unwrap()
            .content,
        "line 2\n"
    );
}

#[test]
fn write_text_file_request_accepts_null_host_response() {
    let (bridge, requests) = HostBridge::channel_with_timeout(crate::test_sync::WATCHDOG);
    let request_bridge = bridge.clone();
    let pending = std::thread::spawn(move || {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(write_text_file_from_host(
                request_bridge,
                WriteTextFileRequest::new("session_1", "/workspace/app/src/main.rs", "updated\n"),
                None,
            ))
    });

    let outbound = requests
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("write request should be sent to host");
    assert_eq!(outbound.method, "fs/write_text_file");
    assert_eq!(outbound.params.as_ref().unwrap()["content"], "updated\n");

    assert!(bridge.try_handle_response(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": outbound.id,
        "result": null
    })));
    pending
        .join()
        .expect("host write thread should finish")
        .unwrap();
}

#[test]
fn terminal_create_request_round_trips_through_host_bridge() {
    let (bridge, requests) = HostBridge::channel_with_timeout(crate::test_sync::WATCHDOG);
    let request_bridge = bridge.clone();
    let pending = std::thread::spawn(move || {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(host_request::<_, CreateTerminalResponse>(
                request_bridge,
                "terminal/create",
                CreateTerminalRequest::new("session_1", "npm")
                    .args(vec!["test".to_string()])
                    .cwd(Some(PathBuf::from("/workspace/app"))),
                Some(crate::test_sync::WATCHDOG),
                || false,
                None,
            ))
    });

    let outbound = requests
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("terminal create request should be sent to host");
    assert_eq!(outbound.method, "terminal/create");
    assert_eq!(outbound.params.as_ref().unwrap()["command"], "npm");
    assert_eq!(outbound.params.as_ref().unwrap()["args"][0], "test");

    assert!(bridge.try_handle_response(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": outbound.id,
        "result": { "terminalId": "term_1" }
    })));
    assert_eq!(
        pending
            .join()
            .expect("terminal create thread should finish")
            .unwrap()
            .terminal_id
            .to_string(),
        "term_1"
    );
}

#[test]
fn terminal_wait_request_can_be_cancelled_without_deadline() {
    use std::sync::atomic::{AtomicBool, Ordering};

    // timing: expiry — the bridge default has long passed when the request is cancelled.
    let (bridge, requests) = HostBridge::channel_with_timeout(Duration::from_millis(1));
    let cancelled = Arc::new(AtomicBool::new(false));
    let request_bridge = bridge.clone();
    let request_cancelled = cancelled.clone();
    let pending = std::thread::spawn(move || {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(host_request::<_, WaitForTerminalExitResponse>(
                request_bridge,
                "terminal/wait_for_exit",
                WaitForTerminalExitRequest::new("session_1", "term_1"),
                None,
                move || request_cancelled.load(Ordering::SeqCst),
                None,
            ))
    });

    let outbound = requests
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("terminal wait request should be sent to host");
    assert_eq!(outbound.method, "terminal/wait_for_exit");
    cancelled.store(true, Ordering::SeqCst);

    let error = pending
        .join()
        .expect("terminal wait thread should finish")
        .expect_err("terminal wait should be cancelled");
    assert!(matches!(error, RuntimeError::NotReady(_)));
}

impl CapturingSessionSink {
    fn events(&self) -> Vec<AgentEvent> {
        self.events
            .lock()
            .expect("captured session event lock poisoned")
            .clone()
    }

    fn current_values(&self) -> Vec<String> {
        self.catalogs
            .lock()
            .expect("captured catalog lock poisoned")
            .iter()
            .filter_map(|catalog| catalog.options.first())
            .filter_map(|option| option.current_value.as_id().map(ToOwned::to_owned))
            .collect()
    }

    fn command_names(&self) -> Vec<String> {
        self.command_catalogs
            .lock()
            .expect("captured command catalog lock poisoned")
            .iter()
            .flat_map(|catalog| catalog.commands.iter())
            .map(|command| command.name.clone())
            .collect()
    }

    fn metadata_updates(&self) -> Vec<AgentSessionMetadataUpdate> {
        self.metadata_updates
            .lock()
            .expect("captured session metadata lock poisoned")
            .clone()
    }
}

impl AgentSessionEventSink for CapturingSessionSink {
    fn session_update(&self, event: AgentEvent) -> Result<(), RuntimeError> {
        self.events
            .lock()
            .expect("captured session event lock poisoned")
            .push(event);
        Ok(())
    }

    fn config_options_changed(&self, catalog: ConfigOptionsCatalog) -> Result<(), RuntimeError> {
        self.catalogs
            .lock()
            .expect("captured catalog lock poisoned")
            .push(catalog);
        Ok(())
    }

    fn commands_changed(&self, catalog: AgentCommandsCatalog) -> Result<(), RuntimeError> {
        self.command_catalogs
            .lock()
            .expect("captured command catalog lock poisoned")
            .push(catalog);
        Ok(())
    }

    fn metadata_changed(&self, update: AgentSessionMetadataUpdate) -> Result<(), RuntimeError> {
        self.metadata_updates
            .lock()
            .expect("captured session metadata lock poisoned")
            .push(update);
        Ok(())
    }
}

#[tokio::test]
async fn session_info_dispatch_preserves_agent_title_patch() {
    let dispatch = session_update_dispatch(SessionUpdate::SessionInfoUpdate(
        SessionInfoUpdate::new().title("Agent generated title"),
    ));

    let updates = session_catalogs_from_dispatch("codex", dispatch)
        .await
        .expect("project session metadata");

    assert_eq!(
        updates.metadata,
        Some(AgentSessionMetadataUpdate {
            title: AgentMetadataField::Value("Agent generated title".to_string()),
            updated_at: AgentMetadataField::Unchanged,
        })
    );

    let cleared = session_catalogs_from_dispatch(
        "codex",
        session_update_dispatch(SessionUpdate::SessionInfoUpdate(
            SessionInfoUpdate::new().title(None::<String>),
        )),
    )
    .await
    .expect("project cleared session title");
    assert_eq!(
        cleared.metadata,
        Some(AgentSessionMetadataUpdate {
            title: AgentMetadataField::Clear,
            updated_at: AgentMetadataField::Unchanged,
        })
    );

    let omitted = session_catalogs_from_dispatch(
        "codex",
        session_update_dispatch(SessionUpdate::SessionInfoUpdate(SessionInfoUpdate::new())),
    )
    .await
    .expect("project omitted session title");
    assert_eq!(
        omitted.metadata,
        Some(AgentSessionMetadataUpdate::default())
    );
}

#[test]
fn session_metadata_buffers_and_merges_partial_updates_until_sink_attaches() {
    let mut session_event_sink = None;
    let mut pending_catalogs = PendingSessionCatalogs::default();
    deliver_session_metadata_update(
        AgentSessionMetadataUpdate {
            title: AgentMetadataField::Value("Agent title".to_string()),
            updated_at: AgentMetadataField::Unchanged,
        },
        session_event_sink.as_ref(),
        &mut pending_catalogs,
    )
    .unwrap();
    deliver_session_metadata_update(
        AgentSessionMetadataUpdate {
            title: AgentMetadataField::Unchanged,
            updated_at: AgentMetadataField::Value("2026-07-10T10:00:00Z".to_string()),
        },
        session_event_sink.as_ref(),
        &mut pending_catalogs,
    )
    .unwrap();

    let sink = Arc::new(CapturingSessionSink::default());
    attach_session_event_sink_to_slot(&mut session_event_sink, &mut pending_catalogs, sink.clone())
        .unwrap();

    assert_eq!(
        sink.metadata_updates(),
        vec![AgentSessionMetadataUpdate {
            title: AgentMetadataField::Value("Agent title".to_string()),
            updated_at: AgentMetadataField::Value("2026-07-10T10:00:00Z".to_string()),
        }]
    );
}

#[test]
fn session_config_catalog_buffers_latest_update_until_sink_attaches() {
    let mut session_event_sink = None;
    let mut pending_catalogs = PendingSessionCatalogs::default();

    deliver_session_config_catalog(
        config_catalog("ask"),
        session_event_sink.as_ref(),
        &mut pending_catalogs,
    )
    .unwrap();
    deliver_session_config_catalog(
        config_catalog("code"),
        session_event_sink.as_ref(),
        &mut pending_catalogs,
    )
    .unwrap();

    let sink = Arc::new(CapturingSessionSink::default());
    attach_session_event_sink_to_slot(&mut session_event_sink, &mut pending_catalogs, sink.clone())
        .unwrap();

    assert_eq!(sink.current_values(), vec!["code"]);
}

#[test]
fn session_config_catalog_delivers_immediately_when_sink_is_attached() {
    let sink = Arc::new(CapturingSessionSink::default());
    let mut session_event_sink: Option<Arc<dyn AgentSessionEventSink>> = Some(sink.clone());
    let mut pending_catalogs = PendingSessionCatalogs::default();

    deliver_session_config_catalog(
        config_catalog("ask"),
        session_event_sink.as_ref(),
        &mut pending_catalogs,
    )
    .unwrap();

    assert_eq!(sink.current_values(), vec!["ask"]);
    session_event_sink.take();
}

#[test]
fn session_command_catalog_buffers_latest_update_until_sink_attaches() {
    let mut session_event_sink = None;
    let mut pending_catalogs = PendingSessionCatalogs::default();

    deliver_session_commands_catalog(
        command_catalog("old"),
        session_event_sink.as_ref(),
        &mut pending_catalogs,
    )
    .unwrap();
    deliver_session_commands_catalog(
        command_catalog("web"),
        session_event_sink.as_ref(),
        &mut pending_catalogs,
    )
    .unwrap();

    let sink = Arc::new(CapturingSessionSink::default());
    attach_session_event_sink_to_slot(&mut session_event_sink, &mut pending_catalogs, sink.clone())
        .unwrap();

    assert_eq!(sink.command_names(), vec!["web"]);
}

async fn context_usage_from_update(used: u64) -> Option<AgentContextUsage> {
    session_catalogs_from_dispatch(
        "claude",
        session_update_dispatch(SessionUpdate::UsageUpdate(UsageUpdate::new(used, 300_000))),
    )
    .await
    .expect("project context usage")
    .context_usage
}

#[tokio::test]
async fn context_usage_reported_before_a_sink_attaches_reaches_that_sink() {
    let mut session_event_sink = None;
    let mut pending_catalogs = PendingSessionCatalogs::default();

    for used in [9_000, 12_000] {
        keep_unprojected_context_usage(
            context_usage_from_update(used).await,
            false,
            &mut pending_catalogs,
        );
    }

    let sink = Arc::new(CapturingSessionSink::default());
    attach_session_event_sink_to_slot(&mut session_event_sink, &mut pending_catalogs, sink.clone())
        .unwrap();

    let events = sink.events.lock().unwrap();
    let [AgentEvent::ContextUsage(usage)] = events.as_slice() else {
        panic!("expected only the latest context reading, got {events:?}");
    };
    assert_eq!(
        *usage,
        AgentContextUsage {
            used_tokens: 12_000,
            capacity_tokens: 300_000,
            cost: None,
        }
    );
}

#[tokio::test]
async fn a_projected_context_reading_replaces_the_one_kept_for_the_next_sink() {
    let mut session_event_sink = None;
    let mut pending_catalogs = PendingSessionCatalogs::default();

    keep_unprojected_context_usage(
        context_usage_from_update(12_000).await,
        false,
        &mut pending_catalogs,
    );
    // A prompt's own projection consumed a newer reading; replaying the kept one
    // to a sink attached afterwards would move the Task back to a stale value.
    keep_unprojected_context_usage(
        context_usage_from_update(20_000).await,
        true,
        &mut pending_catalogs,
    );

    let sink = Arc::new(CapturingSessionSink::default());
    attach_session_event_sink_to_slot(&mut session_event_sink, &mut pending_catalogs, sink.clone())
        .unwrap();

    assert!(sink.events.lock().unwrap().is_empty());
}

#[test]
fn initialize_close_capability_requires_explicit_session_close_support() {
    let without_close = InitializeResponse::new(ProtocolVersion::V1);
    assert!(!initialize_supports_session_close(&without_close));

    let with_close = InitializeResponse::new(ProtocolVersion::V1).agent_capabilities(
        AgentCapabilities::new().session_capabilities(
            SessionCapabilities::new().close(SessionCloseCapabilities::new()),
        ),
    );
    assert!(initialize_supports_session_close(&with_close));
}

#[test]
fn initialize_delete_capability_requires_explicit_session_delete_support() {
    let without_delete = InitializeResponse::new(ProtocolVersion::V1);
    assert!(!initialize_supports_session_delete(&without_delete));

    let with_delete = InitializeResponse::new(ProtocolVersion::V1).agent_capabilities(
        AgentCapabilities::new().session_capabilities(
            SessionCapabilities::new().delete(SessionDeleteCapabilities::new()),
        ),
    );
    assert!(initialize_supports_session_delete(&with_delete));
}

#[test]
fn initialize_protocol_rejects_unsupported_major_version() {
    let unsupported = InitializeResponse::new(ProtocolVersion::from(2_u16));

    let error = validate_initialize_protocol(&unsupported).unwrap_err();

    assert!(matches!(error, RuntimeError::Unsupported(_)));
    assert!(error
        .to_string()
        .contains("unsupported ACP protocol version 2"));
}

#[test]
fn probe_result_normalizes_initialize_without_raw_payloads() {
    let initialize = InitializeResponse::new(ProtocolVersion::V1)
        .agent_info(Implementation::new("codex-acp", "1.2.3").title("Codex ACP"))
        .agent_capabilities(
            AgentCapabilities::new()
                .load_session(true)
                .prompt_capabilities(PromptCapabilities::new().image(true).embedded_context(true))
                .mcp_capabilities(McpCapabilities::new().http(true))
                .session_capabilities(
                    SessionCapabilities::new().close(SessionCloseCapabilities::new()),
                ),
        )
        .auth_methods(vec![AuthMethod::Agent(
            AuthMethodAgent::new("codex-login", "Codex login")
                .description("Sign in with the Agent."),
        )]);

    let result = agent_probe_result_from_initialize("codex".to_string(), &initialize);

    assert_eq!(result.agent_id, "codex");
    assert_eq!(result.protocol_version, "1");
    assert_eq!(result.implementation_name.as_deref(), Some("Codex ACP"));
    assert_eq!(result.implementation_version.as_deref(), Some("1.2.3"));
    assert!(result.capabilities.contains(&"Load sessions".to_string()));
    assert!(result.capabilities.contains(&"Image prompts".to_string()));
    assert!(result
        .capabilities
        .contains(&"Embedded context".to_string()));
    assert!(result.capabilities.contains(&"HTTP MCP".to_string()));
    assert!(result.capabilities.contains(&"Close sessions".to_string()));
    assert_eq!(result.auth_methods[0].id, "codex-login");
    assert_eq!(result.auth_methods[0].kind, "agent");
}

#[test]
fn probe_result_projects_api_key_metadata_as_a_secret_authentication_input() {
    let meta: serde_json::Map<String, serde_json::Value> =
        serde_json::from_value(serde_json::json!({
            "api-key": { "provider": "openai" }
        }))
        .expect("auth method metadata");
    let initialize =
        InitializeResponse::new(ProtocolVersion::V1).auth_methods(vec![AuthMethod::Agent(
            AuthMethodAgent::new("api-key", "API Key")
                .description("Use an API key to authenticate")
                .meta(meta),
        )]);

    let result = agent_probe_result_from_initialize("codex".to_string(), &initialize);

    let method = &result.auth_methods[0];
    assert_eq!(method.kind, "env_var");
    assert_eq!(method.variables.len(), 1);
    assert_eq!(method.variables[0].name, "OPENAI_API_KEY");
    assert_eq!(method.variables[0].label.as_deref(), Some("API Key"));
    assert!(method.variables[0].secret);
    assert!(!method.variables[0].optional);
}

#[test]
fn validate_auth_method_accepts_every_current_acp_v1_method_type() {
    let initialize = InitializeResponse::new(ProtocolVersion::V1).auth_methods(vec![
        AuthMethod::Agent(AuthMethodAgent::new("codex-login", "Codex login")),
        AuthMethod::Terminal(AuthMethodTerminal::new("terminal-login", "Terminal login")),
    ]);

    validate_auth_method(&initialize, "codex-login").unwrap();
    validate_auth_method(&initialize, "terminal-login").unwrap();
    assert!(matches!(
        validate_auth_method(&initialize, "missing").unwrap_err(),
        RuntimeError::InvalidParams(_)
    ));
}

#[test]
fn session_list_capability_requires_explicit_support() {
    let without_list = InitializeResponse::new(ProtocolVersion::V1);
    assert!(matches!(
        validate_session_list_capability(&without_list).unwrap_err(),
        RuntimeError::CapabilityMissing(_)
    ));

    let with_list = InitializeResponse::new(ProtocolVersion::V1).agent_capabilities(
        AgentCapabilities::new()
            .session_capabilities(SessionCapabilities::new().list(SessionListCapabilities::new())),
    );
    validate_session_list_capability(&with_list).unwrap();
}

#[test]
fn load_session_capability_requires_explicit_support() {
    let without_load = InitializeResponse::new(ProtocolVersion::V1);
    assert!(matches!(
        validate_load_session_capability(&without_load).unwrap_err(),
        RuntimeError::CapabilityMissing(_)
    ));

    let with_load = InitializeResponse::new(ProtocolVersion::V1)
        .agent_capabilities(AgentCapabilities::new().load_session(true));
    validate_load_session_capability(&with_load).unwrap();
}

#[test]
fn replay_accepts_only_known_codex_phases_and_never_invents_an_outcome() {
    use crate::protocol::model::AgentMessagePhase::*;
    let updates = [
        "commentary",
        "final_answer",
        "partial_answer",
        "completedAnswer",
    ]
    .into_iter()
    .map(|phase| {
        serde_json::from_value::<SessionUpdate>(serde_json::json!({
            "sessionUpdate": "agent_message_chunk", "messageId": phase,
            "content": {"type": "text", "text": "message"},
            "_meta": {"codex": {"phase": phase}}
        }))
        .unwrap()
    })
    .collect::<Vec<_>>();
    // The Codex adapter may also be launched as a custom Agent.
    for agent in ["codex", "custom.codex"] {
        let replay = ReplayProjection::for_agent(agent, "session")
            .project(updates.clone())
            .iter()
            .map(NormalizedMessage::agent_phase)
            .collect::<Vec<_>>();
        assert_eq!(replay, [Some(Commentary), Some(FinalAnswer), None, None]);
    }
}

#[test]
fn replayed_session_updates_are_normalized_as_chat_history() {
    let messages = ReplayProjection::for_agent("codex", "session-replay").project(vec![
        SessionUpdate::UserMessageChunk(ContentChunk::new(ContentBlock::Text(TextContent::new(
            "Prior user question",
        )))),
        SessionUpdate::AgentThoughtChunk(ContentChunk::new(ContentBlock::Text(TextContent::new(
            "private streamed thought",
        )))),
        SessionUpdate::ToolCall(
            ToolCall::new("tool_call_1", "Read file")
                .kind(ToolKind::Read)
                .status(ToolCallStatus::InProgress),
        ),
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            "tool_call_1",
            ToolCallUpdateFields::new()
                .status(ToolCallStatus::Completed)
                .content(vec![ToolCallContent::from(ContentBlock::Text(
                    TextContent::new("Read file output"),
                ))]),
        )),
        SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(TextContent::new(
            "Prior agent answer",
        )))),
    ]);

    assert_eq!(messages.len(), 4);
    match &messages[0] {
        NormalizedMessage::User {
            text, attachments, ..
        } => {
            assert_eq!(text, "Prior user question");
            assert!(attachments.is_empty());
        }
        other => panic!("expected user replay, got {other:?}"),
    }
    assert_eq!(
        agent_message_text(&messages[1], AgentMessageRole::Thought),
        Some("private streamed thought")
    );
    match &messages[2] {
        NormalizedMessage::Activity {
            title,
            status,
            steps,
            ..
        } => {
            assert_eq!(title, "Read file");
            assert_eq!(status, &ActivityStatus::Completed);
            assert_eq!(steps.len(), 1);
        }
        other => panic!("expected completed tool replay, got {other:?}"),
    }
    assert_eq!(
        agent_message_text(&messages[3], AgentMessageRole::Agent),
        Some("Prior agent answer")
    );
}

#[test]
fn replay_projects_each_recorded_codex_subagent_tool_with_agent_owned_copy() {
    let lifecycle = |tool_call_id: &str, title: &str, activity: &str| {
        serde_json::from_value::<SessionUpdate>(serde_json::json!({
            "sessionUpdate": "tool_call",
            "toolCallId": tool_call_id,
            "title": title,
            "status": "completed",
            "rawInput": {
                "agentThreadId": "thread_correctness",
                "agentPath": "/root/review/correctness",
                "activityKind": activity
            }
        }))
        .unwrap()
    };

    let messages = ReplayProjection::for_agent("codex", "session-replay").project(vec![
        lifecycle("call_start", "Start subagent correctness", "started"),
        lifecycle(
            "call_interact",
            "Interact with subagent correctness",
            "interacted",
        ),
        serde_json::from_value(serde_json::json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "call_wait",
            "title": "wait",
            "status": "in_progress",
            "rawInput": {
                "prompt": null,
                "senderThreadId": "parent_thread",
                "receiverThreadIds": [],
                "agentsStates": {},
                "status": "inProgress"
            },
            "_meta": {
                "codex": {
                    "collaboration": {
                        "tool": "wait",
                        "senderThreadId": "parent_thread",
                        "receiverThreadIds": []
                    }
                }
            }
        }))
        .unwrap(),
        serde_json::from_value(serde_json::json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "call_wait",
            "title": "wait",
            "status": "completed",
            "rawInput": {
                "senderThreadId": "parent_thread",
                "receiverThreadIds": [],
                "agentsStates": {},
                "status": "completed"
            }
        }))
        .unwrap(),
    ]);

    assert_eq!(messages.len(), 3);
    assert!(matches!(
        &messages[0],
        NormalizedMessage::Activity {
            id,
            title,
            status: ActivityStatus::Completed,
            steps,
            ..
        } if id == "acp_tool:call_start"
            && title == "Start subagent correctness"
            && matches!(
                steps.as_slice(),
                [crate::protocol::model::ActivityStep::Subagent {
                    subagent_id: None,
                    thread_id: Some(thread_id),
                    activity: Some(activity),
                    ..
                }] if thread_id == "thread_correctness" && activity == "started"
            )
    ));
    assert!(matches!(
        &messages[1],
        NormalizedMessage::Activity {
            id,
            title,
            steps,
            ..
        } if id == "acp_tool:call_interact"
            && title == "Interact with subagent correctness"
            && matches!(
                steps.as_slice(),
                [crate::protocol::model::ActivityStep::Subagent {
                    subagent_id: None,
                    activity: Some(activity),
                    ..
                }] if activity == "interacted"
            )
    ));
    assert!(matches!(
        &messages[2],
        NormalizedMessage::Activity { steps, .. }
            if matches!(
                steps.as_slice(),
                [crate::protocol::model::ActivityStep::Tool {
                    name,
                    status: ActivityStatus::Completed,
                    description: None,
                    input_summary: None,
                    details: None,
                    ..
                }] if name == "collaboration"
            )
    ));
}

#[test]
fn replayed_plan_updates_restore_completed_chat_and_the_latest_current_plan() {
    let entry = |content: &str, status| PlanEntry::new(content, PlanEntryPriority::Medium, status);
    let replay = ReplayProjection::new("session-plan").project_with_plan(vec![
        SessionUpdate::Plan(Plan::new(vec![entry(
            "First plan",
            PlanEntryStatus::InProgress,
        )])),
        SessionUpdate::Plan(Plan::new(vec![entry(
            "First plan",
            PlanEntryStatus::Completed,
        )])),
        SessionUpdate::Plan(Plan::new(vec![entry(
            "First plan revised",
            PlanEntryStatus::Completed,
        )])),
        SessionUpdate::Plan(Plan::new(vec![entry(
            "Second plan",
            PlanEntryStatus::InProgress,
        )])),
    ]);

    assert_eq!(
        replay.plan.current_plan.expect("current plan").entries[0].content,
        "Second plan"
    );
    assert!(replay.plan.completed_plan_message_id.is_none());
    let completed = replay
        .messages
        .iter()
        .filter_map(|message| match message {
            NormalizedMessage::CompletedPlan { entries, .. } => Some(entries),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(completed.len(), 1);
    assert_eq!(completed[0][0].content, "First plan revised");
}

#[test]
fn replayed_text_without_source_ids_has_restart_stable_identity() {
    let updates = || {
        vec![SessionUpdate::AgentMessageChunk(ContentChunk::new(
            ContentBlock::Text(TextContent::new("Stable replay")),
        ))]
    };

    let first = ReplayProjection::new("session-stable").project(updates());
    let second = ReplayProjection::new("session-stable").project(updates());

    assert_eq!(first[0].identity(), second[0].identity());
    assert!(first[0]
        .identity()
        .starts_with("acp:session-stable:replay:agent:"));
}

#[test]
fn codex_replay_discards_anonymous_copies_of_sourced_thought_chunks() {
    let thought = |text: &str, source_id: Option<&str>| {
        let chunk = ContentChunk::new(ContentBlock::Text(TextContent::new(text)));
        SessionUpdate::AgentThoughtChunk(match source_id {
            Some(source_id) => chunk.message_id(source_id),
            None => chunk,
        })
    };
    let messages = ReplayProjection::for_agent("codex", "session-duplicate-thought").project(vec![
        thought("**Assessing signing**", Some("item-90")),
        thought("**Deferring signing**", Some("item-90")),
        thought("**Assessing signing**", None),
        thought("**Deferring signing**", None),
    ]);

    assert_eq!(messages.len(), 1);
    assert_eq!(
        agent_message_text(&messages[0], AgentMessageRole::Thought),
        Some("**Assessing signing****Deferring signing**")
    );
}

#[test]
fn replay_continues_a_sourced_message_across_tool_activity() {
    let messages = ReplayProjection::new("session-source-tool-source").project(vec![
        SessionUpdate::AgentMessageChunk(
            ContentChunk::new(ContentBlock::Text(TextContent::new("Before")))
                .message_id("agent-message-1"),
        ),
        SessionUpdate::ToolCall(
            ToolCall::new("tool_call_1", "Read file")
                .kind(ToolKind::Read)
                .status(ToolCallStatus::InProgress),
        ),
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            "tool_call_1",
            ToolCallUpdateFields::new().status(ToolCallStatus::Completed),
        )),
        SessionUpdate::AgentMessageChunk(
            ContentChunk::new(ContentBlock::Text(TextContent::new(" after")))
                .message_id("agent-message-1"),
        ),
    ]);

    assert_eq!(messages.len(), 2);
    assert_eq!(
        messages[0].identity(),
        "acp:session-source-tool-source:message:agent-message-1"
    );
    assert_eq!(
        agent_message_text(&messages[0], AgentMessageRole::Agent),
        Some("Before after")
    );
    assert!(matches!(
        &messages[1],
        NormalizedMessage::Activity {
            status: ActivityStatus::Completed,
            ..
        }
    ));
}

#[test]
fn replay_preserves_mixed_content_as_one_ordered_agent_message() {
    let messages = ReplayProjection::new("session-mixed-content").project(vec![
        SessionUpdate::AgentMessageChunk(
            ContentChunk::new(ContentBlock::Text(TextContent::new("Before")))
                .message_id("agent-message-1"),
        ),
        SessionUpdate::AgentMessageChunk(
            ContentChunk::new(ContentBlock::Image(ImageContent::new(
                "aW1hZ2U=",
                "image/png",
            )))
            .message_id("agent-message-1"),
        ),
        SessionUpdate::AgentMessageChunk(
            ContentChunk::new(ContentBlock::Text(TextContent::new("After")))
                .message_id("agent-message-1"),
        ),
    ]);

    assert_eq!(messages.len(), 1);
    match &messages[0] {
        NormalizedMessage::AgentMessage {
            id, role, parts, ..
        } => {
            assert_eq!(id, "acp:session-mixed-content:message:agent-message-1");
            assert_eq!(role, &crate::protocol::model::AgentMessageRole::Agent);
            assert!(matches!(
                parts.as_slice(),
                [
                    crate::protocol::model::AgentMessagePart::Text { text: before },
                    crate::protocol::model::AgentMessagePart::Image { media_type, .. },
                    crate::protocol::model::AgentMessagePart::Text { text: after },
                ] if before == "Before" && media_type == "image/png" && after == "After"
            ));
        }
        other => panic!("expected one mixed-content Agent message, got {other:?}"),
    }
}

#[test]
fn replay_continues_each_sourced_message_across_interleaved_messages() {
    let messages = ReplayProjection::new("session-interleaved-sources").project(vec![
        SessionUpdate::AgentMessageChunk(
            ContentChunk::new(ContentBlock::Text(TextContent::new("First")))
                .message_id("agent-message-a"),
        ),
        SessionUpdate::AgentMessageChunk(
            ContentChunk::new(ContentBlock::Text(TextContent::new("Second")))
                .message_id("agent-message-b"),
        ),
        SessionUpdate::AgentMessageChunk(
            ContentChunk::new(ContentBlock::Text(TextContent::new(" continued")))
                .message_id("agent-message-a"),
        ),
    ]);

    assert_eq!(messages.len(), 2);
    assert_eq!(
        messages[0].identity(),
        "acp:session-interleaved-sources:message:agent-message-a"
    );
    assert_eq!(
        agent_message_text(&messages[0], AgentMessageRole::Agent),
        Some("First continued")
    );
    assert_eq!(
        messages[1].identity(),
        "acp:session-interleaved-sources:message:agent-message-b"
    );
    assert_eq!(
        agent_message_text(&messages[1], AgentMessageRole::Agent),
        Some("Second")
    );
}

#[test]
fn replay_ends_anonymous_text_at_tool_activity() {
    let messages = ReplayProjection::new("session-anonymous-tool-boundary").project(vec![
        SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(TextContent::new(
            "Before",
        )))),
        SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(TextContent::new(
            " tool",
        )))),
        SessionUpdate::ToolCall(
            ToolCall::new("tool_call_1", "Read file")
                .kind(ToolKind::Read)
                .status(ToolCallStatus::Completed),
        ),
        SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(TextContent::new(
            "After tool",
        )))),
    ]);

    assert_eq!(messages.len(), 3);
    assert!(matches!(
        &messages[0],
        message if agent_message_text(message, AgentMessageRole::Agent) == Some("Before tool")
    ));
    assert!(matches!(&messages[1], NormalizedMessage::Activity { .. }));
    assert!(matches!(
        &messages[2],
        message if agent_message_text(message, AgentMessageRole::Agent) == Some("After tool")
    ));
    assert_ne!(messages[0].identity(), messages[2].identity());
}

#[test]
fn replay_keeps_anonymous_text_distinct_when_the_next_chunk_has_a_source_id() {
    let updates = || {
        vec![
            SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(
                TextContent::new("Anonymous message"),
            ))),
            SessionUpdate::AgentMessageChunk(
                ContentChunk::new(ContentBlock::Text(TextContent::new("Sourced message")))
                    .message_id("source-message-1"),
            ),
        ]
    };

    let first = ReplayProjection::new("session-identity-boundary").project(updates());
    let second = ReplayProjection::new("session-identity-boundary").project(updates());

    assert_eq!(first.len(), 2);
    assert_eq!(
        first
            .iter()
            .map(NormalizedMessage::identity)
            .collect::<Vec<_>>(),
        second
            .iter()
            .map(NormalizedMessage::identity)
            .collect::<Vec<_>>()
    );
    assert!(first[0]
        .identity()
        .starts_with("acp:session-identity-boundary:replay:agent:"));
    assert_eq!(
        agent_message_text(&first[0], AgentMessageRole::Agent),
        Some("Anonymous message")
    );
    assert_eq!(
        first[1].identity(),
        "acp:session-identity-boundary:message:source-message-1"
    );
    assert_eq!(
        agent_message_text(&first[1], AgentMessageRole::Agent),
        Some("Sourced message")
    );
}

#[test]
fn replay_keeps_sourced_text_distinct_when_the_next_chunk_is_anonymous() {
    let updates = || {
        vec![
            SessionUpdate::AgentMessageChunk(
                ContentChunk::new(ContentBlock::Text(TextContent::new("Sourced message")))
                    .message_id("source-message-1"),
            ),
            SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(
                TextContent::new("Anonymous message"),
            ))),
        ]
    };

    let first = ReplayProjection::new("session-reverse-identity-boundary").project(updates());
    let second = ReplayProjection::new("session-reverse-identity-boundary").project(updates());

    assert_eq!(first.len(), 2);
    assert_eq!(
        first
            .iter()
            .map(NormalizedMessage::identity)
            .collect::<Vec<_>>(),
        second
            .iter()
            .map(NormalizedMessage::identity)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        first[0].identity(),
        "acp:session-reverse-identity-boundary:message:source-message-1"
    );
    assert_eq!(
        agent_message_text(&first[0], AgentMessageRole::Agent),
        Some("Sourced message")
    );
    assert!(first[1]
        .identity()
        .starts_with("acp:session-reverse-identity-boundary:replay:agent:"));
    assert_eq!(
        agent_message_text(&first[1], AgentMessageRole::Agent),
        Some("Anonymous message")
    );
}

#[test]
fn live_agent_thought_chunks_emit_thought_events_not_tool_activity() {
    let capture = Arc::new(CapturingEventSink::default());
    let sink: Arc<dyn AgentEventSink> = capture.clone();
    let projection = LivePromptProjection::for_native_subagent("codex", sink, true);

    projection
        .emit(SessionUpdate::AgentThoughtChunk(ContentChunk::new(
            ContentBlock::Text(TextContent::new("one")),
        )))
        .unwrap();
    projection
        .emit(SessionUpdate::AgentThoughtChunk(ContentChunk::new(
            ContentBlock::Text(TextContent::new(" more")),
        )))
        .unwrap();

    let events = capture.events();
    assert_eq!(events.len(), 2);
    match &events[0] {
        AgentEvent::MessageChunk {
            role: AgentMessageRole::Thought,
            part: AgentMessagePart::Text { text },
            ..
        } => assert_eq!(text, "one"),
        other => panic!("expected thought event, got {other:?}"),
    }
    match &events[1] {
        AgentEvent::MessageChunk {
            role: AgentMessageRole::Thought,
            part: AgentMessagePart::Text { text },
            ..
        } => assert_eq!(text, " more"),
        other => panic!("expected thought event, got {other:?}"),
    }
}

#[test]
fn codex_child_user_chunks_do_not_invent_visible_prompts() {
    let capture = Arc::new(CapturingEventSink::default());
    let sink: Arc<dyn AgentEventSink> = capture.clone();
    let projection = LivePromptProjection::for_native_subagent("codex", sink, true);

    projection
        .emit(SessionUpdate::UserMessageChunk(
            ContentChunk::new(ContentBlock::Text(TextContent::new("Follow up")))
                .message_id("child-user-1"),
        ))
        .unwrap();

    assert!(capture.events().is_empty());
}

#[test]
fn session_list_result_is_workspace_scoped_and_normalized() {
    let requested_cwd = PathBuf::from("/workspace/app");
    let other_cwd = PathBuf::from("/workspace/other");
    let response = ListSessionsResponse::new(vec![
        SessionInfo::new("prepared-session", requested_cwd.clone()).title("Prepared"),
        SessionInfo::new("session-one", requested_cwd.clone())
            .title("Implement list")
            .updated_at("2026-05-18T10:00:00Z"),
        SessionInfo::new("session-two", other_cwd).title("Ignore other project"),
    ])
    .next_cursor("opaque-cursor");

    let result = agent_list_sessions_result_from_response(
        "codex".to_string(),
        response,
        Some(&requested_cwd),
        Some("prepared-session"),
    );

    assert_eq!(result.agent_id, "codex");
    assert_eq!(result.next_cursor.as_deref(), Some("opaque-cursor"));
    assert_eq!(result.sessions.len(), 1);
    assert_eq!(result.sessions[0].session_id, "session-one");
    assert_eq!(result.sessions[0].cwd, "/workspace/app");
    assert_eq!(result.sessions[0].title.as_deref(), Some("Implement list"));
    assert_eq!(
        result.sessions[0].last_activity.as_deref(),
        Some("2026-05-18T10:00:00Z")
    );
    assert_eq!(
        result.sessions[0].updated_at.as_deref(),
        Some("2026-05-18T10:00:00Z")
    );
}

#[test]
fn session_list_result_without_a_cwd_keeps_sessions_from_nested_workspaces() {
    let parent = PathBuf::from("/workspace/projects");
    let child = parent.join("app");
    let response = ListSessionsResponse::new(vec![
        SessionInfo::new("parent-session", parent),
        SessionInfo::new("child-session", child.clone()),
    ]);

    let result =
        agent_list_sessions_result_from_response("codex".to_string(), response, None, None);

    assert_eq!(result.sessions.len(), 2);
    assert_eq!(result.sessions[1].cwd, child.to_string_lossy());
}

#[test]
fn start_active_session_does_not_implicitly_authenticate_or_retry() {
    let authenticated = Arc::new(AtomicBool::new(false));
    let authenticate_count = Arc::new(AtomicUsize::new(0));
    let new_session_count = Arc::new(AtomicUsize::new(0));
    let agent = AuthRequiredTestAgent {
        authenticated,
        authenticate_count: authenticate_count.clone(),
        new_session_count: new_session_count.clone(),
    };

    tokio::runtime::Runtime::new().unwrap().block_on(async {
        Client
            .v1()
            .connect_with(agent, |connection: ConnectionTo<Agent>| async move {
                let initialize = connection
                    .send_request(InitializeRequest::new(ProtocolVersion::V1))
                    .block_task()
                    .await?;
                let result = start_active_session(
                    &connection,
                    "codex",
                    env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
                    &initialize,
                    Some("codex-login"),
                    Vec::new(),
                    None,
                )
                .await;

                assert!(matches!(
                    result,
                    Err(ref error)
                        if matches!(acp_request_error(error), RuntimeError::AuthRequired(_))
                ));
                Ok(())
            })
            .await
            .unwrap();
    });

    assert_eq!(authenticate_count.load(Ordering::SeqCst), 0);
    assert_eq!(new_session_count.load(Ordering::SeqCst), 1);
}

#[test]
fn session_list_does_not_implicitly_authenticate_or_retry() {
    let authenticated = Arc::new(AtomicBool::new(false));
    let authenticate_count = Arc::new(AtomicUsize::new(0));
    let list_count = Arc::new(AtomicUsize::new(0));
    let requested_cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let agent = SessionListAuthTestAgent {
        authenticated,
        authenticate_count: authenticate_count.clone(),
        list_count: list_count.clone(),
    };

    tokio::runtime::Runtime::new().unwrap().block_on(async {
        Client
            .v1()
            .connect_with(agent, |connection: ConnectionTo<Agent>| async move {
                let initialize = connection
                    .send_request(InitializeRequest::new(ProtocolVersion::V1))
                    .block_task()
                    .await?;
                let result = request_session_list(
                    &connection,
                    Some(requested_cwd.clone()),
                    None,
                    &initialize,
                    Some("codex-login"),
                )
                .await;

                assert!(matches!(
                    result,
                    Err(ref error)
                        if matches!(acp_request_error(error), RuntimeError::AuthRequired(_))
                ));
                Ok(())
            })
            .await
            .unwrap();
    });

    assert_eq!(authenticate_count.load(Ordering::SeqCst), 0);
    assert_eq!(list_count.load(Ordering::SeqCst), 1);
}

#[test]
fn load_active_session_captures_replayed_updates_before_response() {
    let requested_cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let load_replay: Arc<Mutex<HashMap<String, LoadReplayCapture>>> = Arc::default();
    let notification_load_replay = load_replay.clone();

    tokio::runtime::Runtime::new().unwrap().block_on(async {
        Client
            .v1()
            .on_receive_notification(
                async move |notification: SessionNotification, cx| {
                    let mut active = notification_load_replay
                        .lock()
                        .expect("ACP load replay capture lock poisoned");
                    if let Some(capture) = active.get_mut(&notification.session_id.to_string()) {
                        if notification.session_id == capture.session_id {
                            capture.updates.push(notification.update);
                            return Ok(Handled::Yes);
                        }
                    }
                    Ok(Handled::No {
                        message: (notification, cx),
                        retry: false,
                    })
                },
                agent_client_protocol::on_receive_notification!(),
            )
            .connect_with(
                LoadSessionReplayTestAgent,
                |connection: ConnectionTo<Agent>| async move {
                    let initialize = connection
                        .send_request(InitializeRequest::new(ProtocolVersion::V1))
                        .block_task()
                        .await?;
                    let (active_session, catalog, command_catalog, replay) = load_active_session(
                        &connection,
                        &initialize,
                        &load_replay,
                        None,
                        LoadActiveSessionRequest {
                            agent_id: "codex",
                            session_id: "external-session".to_string(),
                            cwd: requested_cwd,
                            mcp_servers: Vec::new(),
                            preferred_auth_method_id: None,
                        },
                    )
                    .await
                    .map_err(|error| crate::agent::acp_errors::internal_error(error.to_string()))?;

                    assert_eq!(active_session.session_id().to_string(), "external-session");
                    assert_eq!(catalog.model_id().as_deref(), Some("gpt-5.5"));
                    let command_catalog = command_catalog.expect("replayed command catalog");
                    assert_eq!(command_catalog.commands[0].name, "web");
                    assert_eq!(
                        command_catalog.commands[0].input_hint.as_deref(),
                        Some("query")
                    );
                    assert_eq!(replay.messages.len(), 2);
                    match &replay.messages[0] {
                        NormalizedMessage::User { text, .. } => {
                            assert_eq!(text, "Prior user question");
                        }
                        other => panic!("expected replayed user message, got {other:?}"),
                    }
                    assert_eq!(
                        agent_message_text(&replay.messages[1], AgentMessageRole::Agent),
                        Some("Prior agent answer")
                    );
                    Ok(())
                },
            )
            .await
            .unwrap();
    });
}

#[test]
fn normalized_session_cwd_uses_absolute_fallback_for_no_workspace() {
    assert!(normalized_session_cwd("").is_absolute());
}

#[test]
fn probe_reports_missing_agent_command_as_setup_error() {
    let runtime = AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "definitely-missing-openaide-agent".to_string(),
        args: Vec::new(),
        env: Vec::new(),
        secret_env: Vec::new(),
    });

    let error = runtime
        .probe_with_timeout(
            AgentProbeRequest {
                agent_id: "codex".to_string(),
            },
            crate::test_sync::WATCHDOG,
        )
        .unwrap_err()
        .to_string();

    assert!(
        error.contains("Agent command not found: definitely-missing-openaide-agent"),
        "{error}"
    );
    assert!(!error.contains("ACP error"), "{error}");
}

#[test]
fn close_tasks_run_in_parallel() {
    // Each task finishes only once all three have started, which sequential
    // execution can never satisfy.
    let started = Arc::new((Mutex::new(0_usize), std::sync::Condvar::new()));
    let completed = Arc::new(AtomicUsize::new(0));
    close_in_parallel(
        (0..3)
            .map(|_| {
                let started = started.clone();
                let completed = completed.clone();
                Box::new(move || {
                    let (count, changed) = &*started;
                    let mut count = count.lock().unwrap();
                    *count += 1;
                    changed.notify_all();
                    let (_count, wait) = changed
                        .wait_timeout_while(count, crate::test_sync::WATCHDOG, |count| *count < 3)
                        .unwrap();
                    if !wait.timed_out() {
                        completed.fetch_add(1, Ordering::SeqCst);
                    }
                }) as Box<dyn FnOnce() + Send + 'static>
            })
            .collect(),
    );

    assert_eq!(completed.load(Ordering::SeqCst), 3);
}

#[test]
fn tool_call_update_keeps_partial_fields_from_existing_call() {
    let capture = Arc::new(CapturingEventSink::default());
    let sink: Arc<dyn AgentEventSink> = capture.clone();
    let projection =
        LivePromptProjection::new("codex", sink, crate::agent::TurnCancellation::new());

    projection
        .emit(SessionUpdate::ToolCall(
            ToolCall::new("tool_call_1", "Read configuration")
                .kind(ToolKind::Read)
                .status(ToolCallStatus::InProgress),
        ))
        .unwrap();
    projection
        .emit(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            "tool_call_1",
            ToolCallUpdateFields::new()
                .status(ToolCallStatus::Completed)
                .content(vec![ToolCallContent::from(ContentBlock::Text(
                    TextContent::new("Found configuration"),
                ))]),
        )))
        .unwrap();

    let events = capture.events();
    assert_eq!(events.len(), 2);
    match &events[1] {
        AgentEvent::ToolCall(tool_call) => {
            assert_eq!(tool_call.tool_call_id, "tool_call_1");
            assert_eq!(tool_call.title, "Read configuration");
            assert_eq!(tool_call.kind, "read");
            assert_eq!(tool_call.status, AgentToolCallStatus::Completed);
            assert_eq!(
                tool_call.output_preview.as_deref(),
                Some("Found configuration")
            );
        }
        other => panic!("expected tool call event, got {other:?}"),
    }
}

#[test]
fn tool_call_update_preserves_cursor_input_summary_when_output_arrives() {
    let capture = Arc::new(CapturingEventSink::default());
    let sink: Arc<dyn AgentEventSink> = capture.clone();
    let projection =
        LivePromptProjection::new("cursor", sink, crate::agent::TurnCancellation::new());

    projection
        .emit(SessionUpdate::ToolCall(
            ToolCall::new("cursor_read", "Read File")
                .kind(ToolKind::Read)
                .status(ToolCallStatus::InProgress)
                .raw_input(serde_json::json!({ "path": "/workspace/src/main.rs" })),
        ))
        .unwrap();
    projection
        .emit(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            "cursor_read",
            ToolCallUpdateFields::new()
                .status(ToolCallStatus::Completed)
                .raw_output(serde_json::json!({ "content": "fn main() {}" })),
        )))
        .unwrap();

    let events = capture.events();
    assert_eq!(events.len(), 2);
    match &events[1] {
        AgentEvent::ToolCall(tool_call) => {
            assert_eq!(tool_call.input_summary.as_deref(), Some("main.rs"));
            assert_eq!(tool_call.output_preview.as_deref(), Some("fn main() {}"));
            assert_eq!(
                tool_call
                    .details
                    .as_ref()
                    .and_then(|details| details.input.as_ref())
                    .and_then(|input| input.path.as_deref()),
                Some("/workspace/src/main.rs")
            );
        }
        other => panic!("expected tool call event, got {other:?}"),
    }
}

#[test]
fn every_running_tool_output_update_reaches_the_session_sink() {
    let capture = Arc::new(CapturingEventSink::default());
    let sink: Arc<dyn AgentEventSink> = capture.clone();
    let projection =
        LivePromptProjection::new("codex", sink, crate::agent::TurnCancellation::new());

    projection
        .emit(SessionUpdate::ToolCall(
            ToolCall::new("tool_call_burst", "Run tests")
                .kind(ToolKind::Execute)
                .status(ToolCallStatus::InProgress),
        ))
        .unwrap();
    for index in 0..100 {
        projection
            .emit(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                "tool_call_burst",
                ToolCallUpdateFields::new()
                    .status(ToolCallStatus::InProgress)
                    .raw_output(serde_json::json!({ "formatted_output": format!("line {index}") })),
            )))
            .unwrap();
    }
    projection
        .emit(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            "tool_call_burst",
            ToolCallUpdateFields::new().status(ToolCallStatus::Completed),
        )))
        .unwrap();

    let events = capture.events();
    assert_eq!(events.len(), 102);
    assert!(matches!(
        &events[100],
        AgentEvent::ToolCall(tool_call)
            if tool_call.status == AgentToolCallStatus::InProgress
                && tool_call.details.as_ref()
                    .and_then(|details| details.output.as_ref())
                    .and_then(|output| output.formatted_output.as_deref()) == Some("line 99")
    ));
    assert!(matches!(
        events.last(),
        Some(AgentEvent::ToolCall(tool_call))
            if tool_call.status == AgentToolCallStatus::Completed
    ));
}

#[test]
fn codex_terminal_metadata_survives_as_typed_delta_without_republishing_summary() {
    let capture = Arc::new(CapturingEventSink::default());
    let sink: Arc<dyn AgentEventSink> = capture.clone();
    let projection =
        LivePromptProjection::new("codex", sink, crate::agent::TurnCancellation::new());

    projection
        .emit(SessionUpdate::ToolCall(
            ToolCall::new("tool_call_burst", "Run tests")
                .kind(ToolKind::Execute)
                .status(ToolCallStatus::InProgress),
        ))
        .unwrap();
    for _ in 0..100 {
        let update: ToolCallUpdate = serde_json::from_value(serde_json::json!({
            "toolCallId": "tool_call_burst",
            "_meta": {
                "terminal_output_delta": {
                    "terminal_id": "terminal_1",
                    "data": "x"
                }
            }
        }))
        .expect("deserialize metadata extension fixture");
        projection
            .emit(SessionUpdate::ToolCallUpdate(update))
            .unwrap();
    }

    let events = capture.events();
    assert_eq!(events.len(), 101);
    assert!(events[1..].iter().all(|event| matches!(
        event,
        AgentEvent::ToolUpdate(update)
            if update.summary.is_none()
                && update.terminal_appends.as_slice() == [crate::agent::events::AgentTerminalAppend {
                    tool_call_id: "tool_call_burst".to_string(),
                    terminal_id: "terminal_1".to_string(),
                    data: "x".to_string(),
                }]
    )));
}

#[test]
fn codex_mixed_tool_update_emits_one_ordered_envelope() {
    let capture = Arc::new(CapturingEventSink::default());
    let sink: Arc<dyn AgentEventSink> = capture.clone();
    let projection =
        LivePromptProjection::new("codex", sink, crate::agent::TurnCancellation::new());
    projection
        .emit(SessionUpdate::ToolCall(
            ToolCall::new("tool_call_burst", "Run tests")
                .kind(ToolKind::Execute)
                .status(ToolCallStatus::InProgress),
        ))
        .unwrap();
    let update: ToolCallUpdate = serde_json::from_value(serde_json::json!({
        "toolCallId": "tool_call_burst",
        "status": "completed",
        "_meta": {
            "terminal_output_delta": {
                "terminal_id": "terminal_1",
                "data": "done\n"
            }
        }
    }))
    .unwrap();
    projection
        .emit(SessionUpdate::ToolCallUpdate(update))
        .unwrap();

    let events = capture.events();
    assert_eq!(events.len(), 2);
    assert!(matches!(
        &events[1],
        AgentEvent::ToolUpdate(update)
            if update.summary.as_ref().is_some_and(|summary| summary.status == AgentToolCallStatus::Completed)
                && update.terminal_appends.len() == 1
                && update.terminal_appends[0].data == "done\n"
    ));
}

#[test]
fn terminal_metadata_is_ignored_for_non_codex_and_when_malformed() {
    for (agent_id, delta) in [
        (
            "custom",
            serde_json::json!({ "terminal_id": "terminal_1", "data": "secret" }),
        ),
        (
            "codex",
            serde_json::json!({ "terminal_id": "terminal_1", "data": 42 }),
        ),
        (
            "codex",
            serde_json::json!({ "terminal_id": "", "data": "secret" }),
        ),
        (
            "codex",
            serde_json::json!({ "terminal_id": "terminal_1", "data": "" }),
        ),
        (
            "codex",
            serde_json::json!({ "terminal_id": "terminal_1", "data": "secret", "unknown": true }),
        ),
        (
            "codex",
            serde_json::json!({ "terminal_id": "terminal_1", "data": "x".repeat(1024 * 1024 + 1) }),
        ),
    ] {
        let capture = Arc::new(CapturingEventSink::default());
        let sink: Arc<dyn AgentEventSink> = capture.clone();
        let projection =
            LivePromptProjection::new(agent_id, sink, crate::agent::TurnCancellation::new());
        let update: ToolCallUpdate = serde_json::from_value(serde_json::json!({
            "toolCallId": "tool_call_burst",
            "_meta": { "terminal_output_delta": delta }
        }))
        .unwrap();
        projection
            .emit(SessionUpdate::ToolCallUpdate(update))
            .unwrap();
        assert!(capture.events().iter().all(|event| !matches!(
            event,
            AgentEvent::ToolUpdate(update) if !update.terminal_appends.is_empty()
        )));
    }
}

#[test]
fn codex_subagent_start_is_projected_as_product_activity() {
    let capture = Arc::new(CapturingEventSink::default());
    let sink: Arc<dyn AgentEventSink> = capture.clone();
    let projection =
        LivePromptProjection::new("codex", sink, crate::agent::TurnCancellation::new());
    let update: SessionUpdate = serde_json::from_value(serde_json::json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "call_spawn_correctness",
        "title": "Start subagent correctness",
        "status": "completed",
        "rawInput": {
            "agentThreadId": "thread_correctness",
            "agentPath": "/root/review/correctness",
            "activityKind": "started"
        },
        "_meta": {
            "codex": {
                "subagent": {
                    "threadId": "thread_correctness",
                    "path": "/root/review/correctness",
                    "activity": "started"
                }
            }
        }
    }))
    .expect("deserialize recorded Codex subagent activity");

    projection.emit(update).unwrap();

    assert!(matches!(
        capture.events().as_slice(),
        [AgentEvent::Subagent(subagent)]
            if subagent.tool_call_id == "call_spawn_correctness"
                && subagent.title == "Start subagent correctness"
                && subagent.thread_id == "thread_correctness"
                && subagent.path == "/root/review/correctness"
                && subagent.activity == "started"
                && subagent.status == ActivityStatus::Completed
    ));
}

#[test]
fn codex_subagent_calls_remain_distinct_and_partial_updates_do_not_leak_as_tools() {
    let capture = Arc::new(CapturingEventSink::default());
    let sink: Arc<dyn AgentEventSink> = capture.clone();
    let projection =
        LivePromptProjection::new("codex", sink, crate::agent::TurnCancellation::new());
    let lifecycle = |tool_call_id: &str, activity: &str| {
        serde_json::from_value::<SessionUpdate>(serde_json::json!({
            "sessionUpdate": "tool_call",
            "toolCallId": tool_call_id,
            "title": "Subagent lifecycle",
            "status": "completed",
            "rawInput": {
                "agentThreadId": "thread_correctness",
                "agentPath": "/root/review/correctness",
                "activityKind": activity
            }
        }))
        .unwrap()
    };

    projection.emit(lifecycle("call_start", "started")).unwrap();
    projection
        .emit(SessionUpdate::ToolCallUpdate(
            serde_json::from_value(serde_json::json!({
                "toolCallId": "call_start",
                "status": "completed",
                "rawOutput": { "output": "{\"task_name\":\"/root/review/correctness\"}" }
            }))
            .unwrap(),
        ))
        .unwrap();
    projection
        .emit(lifecycle("call_interact", "interacted"))
        .unwrap();

    let events = capture.events();
    assert_eq!(events.len(), 2);
    assert!(matches!(
        events.as_slice(),
        [
            AgentEvent::Subagent(started),
            AgentEvent::Subagent(interacted),
        ]
            if started.tool_call_id == "call_start"
                && interacted.tool_call_id == "call_interact"
                && started.activity == "started"
                && interacted.activity == "interacted"
                && started.thread_id == interacted.thread_id
    ));
}

#[test]
fn permission_tool_call_update_seeds_later_partial_tool_updates() {
    let capture = Arc::new(CapturingEventSink::default());
    let sink: Arc<dyn AgentEventSink> = capture.clone();
    let projection =
        LivePromptProjection::new("codex", sink, crate::agent::TurnCancellation::new());
    let request = RequestPermissionRequest::new(
        "session_1",
        ToolCallUpdate::new(
            "tool_call_perm",
            ToolCallUpdateFields::new()
                .title("Allow file write".to_string())
                .kind(ToolKind::Edit)
                .status(ToolCallStatus::Pending),
        ),
        vec![PermissionOption::new(
            "allow-once",
            "Allow once",
            PermissionOptionKind::AllowOnce,
        )],
    );

    projection.merge_tool_call_update(request.tool_call.clone());
    projection
        .emit(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            "tool_call_perm",
            ToolCallUpdateFields::new().status(ToolCallStatus::InProgress),
        )))
        .unwrap();

    let events = capture.events();
    assert_eq!(events.len(), 1);
    match &events[0] {
        AgentEvent::ToolCall(tool_call) => {
            assert_eq!(tool_call.title, "Allow file write");
            assert_eq!(tool_call.kind, "edit");
            assert_eq!(tool_call.status, AgentToolCallStatus::InProgress);
        }
        other => panic!("expected tool call event, got {other:?}"),
    }
}

#[test]
fn minimal_permission_uses_existing_tool_call_attribution() {
    let capture = Arc::new(CapturingEventSink::default());
    let sink: Arc<dyn AgentEventSink> = capture.clone();
    let projection =
        LivePromptProjection::new("codex", sink, crate::agent::TurnCancellation::new());
    projection.remember_tool_call(
        ToolCall::new("tool_call_perm", "Allow file write")
            .kind(ToolKind::Edit)
            .status(ToolCallStatus::Pending),
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();

    let response = runtime
        .block_on(
            projection.permission_response(RequestPermissionRequest::new(
                "session_1",
                ToolCallUpdate::new("tool_call_perm", ToolCallUpdateFields::new()),
                vec![PermissionOption::new(
                    "allow-once",
                    "Allow once",
                    PermissionOptionKind::AllowOnce,
                )],
            )),
        )
        .unwrap();

    assert_eq!(response.outcome, RequestPermissionOutcome::Cancelled);
    let permissions = capture.permissions();
    assert_eq!(permissions.len(), 1);
    assert_eq!(permissions[0].title, "Allow file write");
    assert_eq!(permissions[0].tool_call.title, "Allow file write");
    assert_eq!(permissions[0].tool_call.kind.as_deref(), Some("edit"));
    assert!(matches!(
        capture.events().as_slice(),
        [AgentEvent::ToolCall(tool_call)]
            if tool_call.title == "Allow file write"
                && tool_call.kind == "edit"
                && tool_call.status == AgentToolCallStatus::Pending
    ));
}

#[test]
fn prompt_content_includes_text_and_resource_links_for_path_attachments() {
    let blocks = build_prompt_content_with_policy(
        "Use attached context".to_string(),
        vec![
            Attachment {
                kind: "file".to_string(),
                label: "main #1.rs".to_string(),
                path: Some("/workspace/src/main #1.rs".to_string()),
                payload: None,
            },
            Attachment {
                kind: "file".to_string(),
                label: "windows.rs".to_string(),
                path: Some("C:\\Users\\Ada\\file 50%.rs".to_string()),
                payload: None,
            },
            Attachment {
                kind: "file".to_string(),
                label: "encoded.rs".to_string(),
                path: Some("file:///workspace/src/already%20encoded.rs".to_string()),
                payload: None,
            },
            Attachment {
                kind: "file".to_string(),
                label: "literal-percent.rs".to_string(),
                path: Some("/workspace/src/literal 50%.rs".to_string()),
                payload: None,
            },
        ],
        PromptContentPolicy::new(PromptContentCapabilities::default()),
    )
    .unwrap();

    assert_eq!(blocks.len(), 5);
    match &blocks[0] {
        ContentBlock::Text(text) => assert_eq!(text.text, "Use attached context"),
        other => panic!("expected text block, got {other:?}"),
    }
    match &blocks[1] {
        ContentBlock::ResourceLink(resource) => {
            assert_eq!(resource.name, "main #1.rs");
            assert_eq!(resource.uri, "file:///workspace/src/main%20%231.rs");
        }
        other => panic!("expected resource link, got {other:?}"),
    }
    match &blocks[2] {
        ContentBlock::ResourceLink(resource) => {
            assert_eq!(resource.name, "windows.rs");
            assert_eq!(resource.uri, "file:///C%3A/Users/Ada/file%2050%25.rs");
        }
        other => panic!("expected resource link, got {other:?}"),
    }
    match &blocks[3] {
        ContentBlock::ResourceLink(resource) => {
            assert_eq!(resource.name, "encoded.rs");
            assert_eq!(resource.uri, "file:///workspace/src/already%20encoded.rs");
        }
        other => panic!("expected resource link, got {other:?}"),
    }
    match &blocks[4] {
        ContentBlock::ResourceLink(resource) => {
            assert_eq!(resource.name, "literal-percent.rs");
            assert_eq!(resource.uri, "file:///workspace/src/literal%2050%25.rs");
        }
        other => panic!("expected resource link, got {other:?}"),
    }
}

#[test]
fn tool_call_preview_does_not_expose_raw_fields_or_full_diff_paths() {
    let raw = tool_call_event(
        &ToolCall::new("tool_call_raw", "Raw output")
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({"path":"/secret/input"}))
            .raw_output(serde_json::json!({"token":"secret"})),
    );
    match raw {
        AgentEvent::ToolCall(tool_call) => {
            assert_eq!(tool_call.input_summary.as_deref(), Some("input"));
            assert_eq!(tool_call.output_preview, None);
        }
        other => panic!("expected tool call event, got {other:?}"),
    }

    let command = tool_call_event(
        &ToolCall::new("tool_call_command", "Shell command")
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({
                "cmd":"printf token=secret /workspace/project/.env"
            })),
    );
    match command {
        AgentEvent::ToolCall(tool_call) => {
            let summary = tool_call.input_summary.unwrap();
            assert!(summary.contains("printf"));
            assert!(summary.contains("token=[redacted]"));
            assert!(summary.contains(".env"));
            assert!(!summary.contains("secret"));
            assert!(!summary.contains("/workspace/project"));
            let details = tool_call.details.expect("command details");
            let input = details.input.expect("command input");
            assert_eq!(
                input.command,
                ["printf token=[redacted] /workspace/project/.env"]
            );
        }
        other => panic!("expected tool call event, got {other:?}"),
    }

    let command_array = tool_call_event(
        &ToolCall::new("tool_call_command_array", "Search files")
            .kind(ToolKind::Search)
            .raw_input(serde_json::json!({
                "command":["zsh", "-lc", "find . -name 'index.md' -print"],
                "cwd":"/workspace/sample-project"
            })),
    );
    match command_array {
        AgentEvent::ToolCall(tool_call) => {
            assert_eq!(
                tool_call.input_summary.as_deref(),
                Some("find . -name 'index.md' -print")
            );
        }
        other => panic!("expected tool call event, got {other:?}"),
    }

    let edit = tool_call_event(
        &ToolCall::new("tool_call_edit", "Edit file")
            .kind(ToolKind::Edit)
            .raw_input(serde_json::json!({
                "filePath": "/workspace/sample-project/packages/frontend/src/stateIngestionTask.ts",
                "oldString": "previous contents",
                "newString": "next contents",
                "replaceAll": false
            })),
    );
    match edit {
        AgentEvent::ToolCall(tool_call) => {
            assert_eq!(
                tool_call.input_summary.as_deref(),
                Some("stateIngestionTask.ts")
            );
        }
        other => panic!("expected tool call event, got {other:?}"),
    }

    let secret_argument = tool_call_event(
        &ToolCall::new("tool_call_secret_argument", "Authenticated request")
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({
                "command": ["curl", "--token", "secret", "/workspace/result.json"]
            })),
    );
    match secret_argument {
        AgentEvent::ToolCall(tool_call) => {
            assert!(!tool_call
                .input_summary
                .as_deref()
                .unwrap_or_default()
                .contains("secret"));
            let command = &tool_call
                .details
                .expect("command details")
                .input
                .expect("command input")
                .command;
            assert_eq!(command, &["curl --token [redacted] /workspace/result.json"]);
        }
        other => panic!("expected tool call event, got {other:?}"),
    }

    let long_text = "a".repeat(181);
    let long_output = tool_call_event(
        &ToolCall::new("tool_call_long_output", "Long output").content(vec![
            ToolCallContent::from(ContentBlock::Text(TextContent::new(long_text))),
        ]),
    );
    match long_output {
        AgentEvent::ToolCall(tool_call) => {
            let expected_preview = format!("{}...", "a".repeat(180));
            assert_eq!(
                tool_call.output_preview.as_deref(),
                Some(expected_preview.as_str())
            );
        }
        other => panic!("expected tool call event, got {other:?}"),
    }

    let diff = tool_call_event(&ToolCall::new("tool_call_diff", "Edit file").content(vec![
        ToolCallContent::from(Diff::new("/secret/path/config.toml", "new")),
    ]));
    match diff {
        AgentEvent::ToolCall(tool_call) => {
            assert_eq!(tool_call.output_preview.as_deref(), Some("Changed file"));
            let details = tool_call.details.expect("diff details");
            match &details.content[0] {
                ActivityToolContent::Diff { path, new_text, .. } => {
                    assert_eq!(path, "/secret/path/config.toml");
                    assert_eq!(new_text, "new");
                }
                other => panic!("expected diff content, got {other:?}"),
            }
        }
        other => panic!("expected tool call event, got {other:?}"),
    }
}

#[test]
fn tool_call_preview_reads_inputs_from_a_structured_tool_envelope() {
    let event = tool_call_event(
        &ToolCall::new("tool_call_view_image", "View image")
            .kind(ToolKind::Read)
            .raw_input(serde_json::json!({
                "name": "view_image",
                "arguments": {
                    "path": "/tmp/context-usage-live-animation.png",
                    "detail": "original"
                }
            })),
    );

    match event {
        AgentEvent::ToolCall(tool_call) => {
            assert_eq!(
                tool_call.input_summary.as_deref(),
                Some("context-usage-live-animation.png")
            );
            let presentation = tool_call.presentation.expect("view presentation");
            let [action] = presentation.actions.as_slice() else {
                panic!("expected one view action");
            };
            assert_eq!(
                action.kind(),
                crate::protocol::model::ToolPresentationKind::View
            );
            assert_eq!(
                action.subjects().expect("view subjects"),
                ["context-usage-live-animation.png"]
            );
            assert_eq!(
                tool_call
                    .details
                    .and_then(|details| details.input)
                    .and_then(|input| input.path)
                    .as_deref(),
                Some("/tmp/context-usage-live-animation.png")
            );
        }
        other => panic!("expected tool call event, got {other:?}"),
    }
}

#[test]
fn tool_call_preview_reads_cursor_raw_output() {
    let read = tool_call_event(
        &ToolCall::new("cursor_read", "Read File")
            .kind(ToolKind::Read)
            .raw_input(serde_json::json!({ "path": "/workspace/src/main.rs" }))
            .raw_output(serde_json::json!({ "content": "fn main() {}" })),
    );
    let search = tool_call_event(
        &ToolCall::new("cursor_search", "Find")
            .kind(ToolKind::Search)
            .raw_input(serde_json::json!({ "pattern": "ToolCall", "path": "/workspace/src" }))
            .raw_output(serde_json::json!({ "totalMatches": 3, "truncated": false })),
    );
    let command = tool_call_event(
        &ToolCall::new("cursor_command", "Run command")
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "command": "printf ok" }))
            .raw_output(serde_json::json!({ "exitCode": 0, "stdout": "ok" })),
    );

    match read {
        AgentEvent::ToolCall(tool_call) => {
            assert_eq!(tool_call.input_summary.as_deref(), Some("main.rs"));
            assert_eq!(tool_call.output_preview.as_deref(), Some("fn main() {}"));
        }
        other => panic!("expected read tool call event, got {other:?}"),
    }
    match search {
        AgentEvent::ToolCall(tool_call) => {
            assert_eq!(tool_call.input_summary.as_deref(), Some("ToolCall"));
            assert_eq!(tool_call.output_preview.as_deref(), Some("3 matches"));
        }
        other => panic!("expected search tool call event, got {other:?}"),
    }
    match command {
        AgentEvent::ToolCall(tool_call) => {
            assert_eq!(tool_call.input_summary.as_deref(), Some("printf ok"));
            assert_eq!(tool_call.output_preview.as_deref(), Some("ok"));
        }
        other => panic!("expected command tool call event, got {other:?}"),
    }
}

#[test]
fn tool_call_details_preserve_typed_acp_content_and_nested_safe_fields() {
    let event = tool_call_event(
        &ToolCall::new("tool_call_typed_content", "Fetch context")
            .kind(ToolKind::Fetch)
            .content(vec![
                ToolCallContent::from(ContentBlock::Image(
                    ImageContent::new("aW1hZ2U=", "image/png").uri("file:///preview.png"),
                )),
                ToolCallContent::from(ContentBlock::Audio(AudioContent::new(
                    "YXVkaW8=",
                    "audio/wav",
                ))),
                ToolCallContent::from(ContentBlock::ResourceLink(
                    ResourceLink::new("Guide", "https://example.test/guide")
                        .description("Reference guide")
                        .mime_type("text/html")
                        .size(42),
                )),
                ToolCallContent::from(ContentBlock::Resource(EmbeddedResource::new(
                    EmbeddedResourceResource::TextResourceContents(
                        TextResourceContents::new("embedded text", "file:///guide.txt")
                            .mime_type("text/plain"),
                    ),
                ))),
                ToolCallContent::from(ContentBlock::Resource(EmbeddedResource::new(
                    EmbeddedResourceResource::BlobResourceContents(
                        BlobResourceContents::new("YmxvYg==", "file:///archive.bin")
                            .mime_type("application/octet-stream"),
                    ),
                ))),
            ])
            .raw_input(serde_json::json!({
                "url": "https://example.test/guide",
                "filters": {"languages": ["rust", "typescript"], "limit": 10},
                "api_token": "do-not-project"
            }))
            .raw_output(serde_json::json!({
                "result": {"cached": false, "pages": [1, 2]},
                "authorization": "do-not-project"
            })),
    );

    let AgentEvent::ToolCall(tool_call) = event else {
        panic!("expected tool call event");
    };
    let details = tool_call.details.expect("typed details");
    assert!(matches!(
        &details.content[0],
        ActivityToolContent::Image { media_type, data, uri }
            if media_type == "image/png" && data == "aW1hZ2U=" && uri.as_deref() == Some("file:///preview.png")
    ));
    assert!(matches!(
        &details.content[1],
        ActivityToolContent::Audio { media_type, data }
            if media_type == "audio/wav" && data == "YXVkaW8="
    ));
    assert!(matches!(
        &details.content[2],
        ActivityToolContent::Resource { uri, name, text, .. }
            if uri == "https://example.test/guide" && name.as_deref() == Some("Guide") && text.is_none()
    ));
    assert!(matches!(
        &details.content[3],
        ActivityToolContent::Resource { uri, text, .. }
            if uri == "file:///guide.txt" && text.as_deref() == Some("embedded text")
    ));
    assert!(matches!(
        &details.content[4],
        ActivityToolContent::Unsupported { content_type, media_type, uri }
            if content_type == "resource_blob"
                && media_type.as_deref() == Some("application/octet-stream")
                && uri.as_deref() == Some("file:///archive.bin")
    ));

    let input = details.input.expect("nested input");
    let filters = input
        .fields
        .iter()
        .find(|field| field.name == "filters")
        .expect("filters field");
    assert!(matches!(filters.value, ActivityToolValue::Object { .. }));
    assert!(matches!(
        input
            .fields
            .iter()
            .find(|field| field.name == "api_token")
            .map(|field| &field.value),
        Some(ActivityToolValue::Redacted)
    ));
    let output = details.output.expect("nested output");
    assert!(matches!(
        output
            .fields
            .iter()
            .find(|field| field.name == "result")
            .map(|field| &field.value),
        Some(ActivityToolValue::Object { .. })
    ));
    assert!(matches!(
        output
            .fields
            .iter()
            .find(|field| field.name == "authorization")
            .map(|field| &field.value),
        Some(ActivityToolValue::Redacted)
    ));
}

#[test]
fn tool_call_event_identifies_skill_instruction_reads() {
    let skill = tool_call_event(
        &ToolCall::new("tool_call_skill", "Read file")
            .kind(ToolKind::Read)
            .locations(vec![ToolCallLocation::new(
                "/home/user/.agents/skills/tdd/SKILL.md",
            )]),
    );
    match skill {
        AgentEvent::ToolCall(tool_call) => {
            assert_eq!(tool_call.kind, "skill");
            assert_eq!(tool_call.input_summary.as_deref(), Some("tdd"));
        }
        other => panic!("expected tool call event, got {other:?}"),
    }

    let ordinary = tool_call_event(
        &ToolCall::new("tool_call_ordinary_skill_file", "Read file")
            .kind(ToolKind::Read)
            .locations(vec![ToolCallLocation::new("/workspace/SKILL.md")]),
    );
    match ordinary {
        AgentEvent::ToolCall(tool_call) => assert_eq!(tool_call.kind, "read"),
        other => panic!("expected tool call event, got {other:?}"),
    }
}

#[test]
fn execute_tool_call_presents_canonical_skill_reads_without_changing_execute_identity() {
    let command = "/usr/bin/zsh -lc \"sed -n '1,260p' /home/user/.agents/skills/tdd/SKILL.md && sed -n '1,300p' /home/user/.agents/skills/diagnosing-bugs/SKILL.md && sed -n '1,300p' /home/user/.agents/skills/impeccable/SKILL.md\"";
    let event = tool_call_event(
        &ToolCall::new("tool_call_execute_skills", command)
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "cmd": command })),
    );

    let AgentEvent::ToolCall(tool_call) = event else {
        panic!("expected tool call event");
    };
    assert_eq!(tool_call.kind, "execute");
    let presentation = tool_call.presentation.expect("skill presentation");
    let [action] = presentation.actions.as_slice() else {
        panic!("expected one skill action");
    };
    assert_eq!(action.kind(), ToolPresentationKind::Skill);
    assert_eq!(
        action.subjects().expect("skill subjects"),
        ["tdd", "diagnosing-bugs", "impeccable"]
    );
    let details = tool_call.details.expect("execute details");
    assert_eq!(
        details.input.expect("execute input").command,
        [command.to_string()]
    );
}

#[test]
fn execute_tool_call_presents_wrapped_semicolon_separated_sed_reads() {
    let command = "zsh -lc \"sed -n '45,75p' openaide-rs/app-server/examples/runtime_contract_fixtures.rs; sed -n '42,55p' openaide-rs/app-server/src/agent/command_presentation/shell.rs; sed -n '400,414p' openaide-rs/app-server/src/agent/command_presentation/mod.rs\"";
    let event = tool_call_event(
        &ToolCall::new("tool_call_execute_sed_reads", command)
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "cmd": command })),
    );

    let AgentEvent::ToolCall(tool_call) = event else {
        panic!("expected tool call event");
    };
    assert_eq!(tool_call.kind, "execute");
    assert_eq!(
        tool_call.presentation,
        Some(crate::protocol::model::ToolPresentation::single(
            ToolPresentationKind::Read,
            vec![
                "runtime_contract_fixtures.rs".to_string(),
                "shell.rs".to_string(),
                "mod.rs".to_string(),
            ],
        ))
    );
}

#[test]
fn execute_tool_call_presents_proven_read_then_search_commands() {
    let command = "/usr/bin/zsh -lc \"sed -n '1,130p' packages/frontend/src/styles/app/agent-settings-catalog.css && sed -n '1,75p' packages/frontend/src/styles/app/mcp-settings.css && sed -n '480,545p' packages/frontend/src/styles/app/mcp-settings.css && rg -n \\\"skill\\\" packages/frontend/src/styles/app/part-09.css packages/frontend/src/styles/app/part-10.css packages/frontend/src/styles/app/settings-shell.css\"";
    let event = tool_call_event(
        &ToolCall::new("tool_call_execute_read_search", command)
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "cmd": command })),
    );

    let AgentEvent::ToolCall(tool_call) = event else {
        panic!("expected tool call event");
    };
    assert_eq!(tool_call.kind, "execute");
    let presentation = tool_call
        .presentation
        .expect("proven read + search commands should receive semantic presentation");
    assert_eq!(presentation.actions.len(), 2);
    assert_eq!(presentation.actions[0].kind(), ToolPresentationKind::Read);
    assert_eq!(
        presentation.actions[0].subjects().expect("read subjects"),
        ["agent-settings-catalog.css", "mcp-settings.css",]
    );
    assert_eq!(
        presentation.actions[1],
        crate::protocol::model::ToolPresentationAction::Search {
            query: "skill".to_string(),
            scopes: vec![
                "packages/frontend/src/styles/app/part-09.css".to_string(),
                "packages/frontend/src/styles/app/part-10.css".to_string(),
                "packages/frontend/src/styles/app/settings-shell.css".to_string(),
            ],
            target: crate::protocol::model::ToolSearchTarget::Contents,
        }
    );
}

#[test]
fn execute_tool_call_preserves_skill_identity_in_read_then_search_commands() {
    let command = "/usr/bin/zsh -lc \"sed -n '1,240p' /home/user/.agents/skills/diagnosing-bugs/SKILL.md && rg -n \\\"parse.*command|command.*parse|shell.*parser|ParsedCommand|parse_command\\\" . --glob '!node_modules' --glob '!target'\"";
    let event = tool_call_event(
        &ToolCall::new("tool_call_execute_skill_search", command)
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "cmd": command })),
    );

    let AgentEvent::ToolCall(tool_call) = event else {
        panic!("expected tool call event");
    };
    let presentation = tool_call
        .presentation
        .expect("proven skill read + search should receive semantic presentation");
    assert_eq!(presentation.actions.len(), 2);
    assert_eq!(presentation.actions[0].kind(), ToolPresentationKind::Skill);
    assert_eq!(
        presentation.actions[0].subjects().expect("skill subjects"),
        ["diagnosing-bugs"]
    );
    assert_eq!(
        presentation.actions[1],
        crate::protocol::model::ToolPresentationAction::Search {
            query: "parse.*command|command.*parse|shell.*parser|ParsedCommand|parse_command"
                .to_string(),
            scopes: vec![".".to_string()],
            target: crate::protocol::model::ToolSearchTarget::Contents,
        }
    );
}

#[test]
fn execute_tool_call_does_not_present_mutating_or_mixed_sed_commands() {
    for command in [
        "sed -i -n '1,20p' /workspace/file.md",
        "sed -n '1,20p' /workspace/file.md > /workspace/copy.md",
        "sed -n '1,20p' /workspace/file.md | sh",
        "sed -n '1,20p' /workspace/file.md && npm test",
        "sed -n '1,20p' /workspace/file.md; npm test",
    ] {
        let event = tool_call_event(
            &ToolCall::new("tool_call_execute_unsafe_sed", command)
                .kind(ToolKind::Execute)
                .raw_input(serde_json::json!({ "cmd": command })),
        );
        let AgentEvent::ToolCall(tool_call) = event else {
            panic!("expected tool call event");
        };
        assert_eq!(tool_call.kind, "execute");
        assert_eq!(tool_call.presentation, None, "{command}");
    }
}

#[test]
fn execute_tool_call_presents_single_file_cat_as_read() {
    let event = tool_call_event(
        &ToolCall::new("tool_call_execute_cat", "cat PRODUCT.md")
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "command": ["cat", "PRODUCT.md"] })),
    );

    let AgentEvent::ToolCall(tool_call) = event else {
        panic!("expected tool call event");
    };
    assert_eq!(
        tool_call.presentation,
        Some(crate::protocol::model::ToolPresentation::single(
            ToolPresentationKind::Read,
            vec!["PRODUCT.md".to_string()],
        ))
    );
}

#[test]
fn execute_tool_call_rejects_conflicting_command_fields() {
    let event = tool_call_event(
        &ToolCall::new("tool_call_execute_conflicting_command", "cat PRODUCT.md")
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({
                "command": "cat PRODUCT.md",
                "cmd": "npm test"
            })),
    );

    let AgentEvent::ToolCall(tool_call) = event else {
        panic!("expected tool call event");
    };
    assert_eq!(tool_call.kind, "execute");
    assert_eq!(tool_call.presentation, None);
}

#[test]
fn execute_tool_call_does_not_treat_traversal_paths_as_skills() {
    let command = "cat /tmp/skills/tdd/../../../etc/SKILL.md";
    let event = tool_call_event(
        &ToolCall::new("tool_call_execute_traversal_skill", command)
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "command": command })),
    );

    let AgentEvent::ToolCall(tool_call) = event else {
        panic!("expected tool call event");
    };
    assert_eq!(tool_call.kind, "execute");
    assert_eq!(
        tool_call.presentation,
        Some(crate::protocol::model::ToolPresentation::single(
            ToolPresentationKind::Read,
            vec!["SKILL.md".to_string()],
        ))
    );
}

#[test]
fn execute_tool_call_sanitizes_presentation_subjects() {
    let read_command = "cat /home/alice/private/notes.md";
    let AgentEvent::ToolCall(read) = tool_call_event(
        &ToolCall::new("tool_call_execute_sanitized_read", read_command)
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "command": read_command })),
    ) else {
        panic!("expected tool call event");
    };
    let read_presentation = read.presentation.expect(read_command);
    let [read_action] = read_presentation.actions.as_slice() else {
        panic!("expected one read action");
    };
    assert_eq!(read_action.subjects().expect("read subjects"), ["notes.md"]);

    let search_command = "rg token=secret /home/alice/project";
    let AgentEvent::ToolCall(search) = tool_call_event(
        &ToolCall::new("tool_call_execute_sanitized_search", search_command)
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "command": search_command })),
    ) else {
        panic!("expected tool call event");
    };
    assert_eq!(
        search.presentation.expect(search_command).actions,
        [crate::protocol::model::ToolPresentationAction::Search {
            query: "token=[redacted]".to_string(),
            scopes: vec!["project".to_string()],
            target: crate::protocol::model::ToolSearchTarget::Contents,
        }]
    );
}

#[test]
fn execute_tool_call_presents_supported_read_list_and_search_commands() {
    let cases = [
        (
            "head -n 20 PRODUCT.md",
            ToolPresentationKind::Read,
            vec!["PRODUCT.md"],
        ),
        (
            "ls -la packages/frontend",
            ToolPresentationKind::List,
            vec!["packages/frontend"],
        ),
        (
            "rg --files packages/frontend",
            ToolPresentationKind::List,
            vec!["packages/frontend"],
        ),
        ("git ls-files", ToolPresentationKind::List, vec!["."]),
    ];

    for (command, kind, subjects) in cases {
        let event = tool_call_event(
            &ToolCall::new("tool_call_execute_semantic", command)
                .kind(ToolKind::Execute)
                .raw_input(serde_json::json!({ "cmd": command })),
        );
        let AgentEvent::ToolCall(tool_call) = event else {
            panic!("expected tool call event");
        };
        let presentation = tool_call.presentation.expect(command);
        let [action] = presentation.actions.as_slice() else {
            panic!("expected one semantic action for {command}");
        };
        assert_eq!(action.kind(), kind, "{command}");
        assert_eq!(
            action.subjects().expect("subject-based action"),
            subjects,
            "{command}"
        );
    }

    let search_cases = [
        (
            "rg -n activityLabels packages/frontend",
            "activityLabels",
            vec!["packages/frontend"],
        ),
        ("grep -R TODO src", "TODO", vec!["src"]),
        ("git grep ToolPresentation", "ToolPresentation", vec![]),
        ("find . -name '*.md' -print", "*.md", vec!["."]),
    ];
    for (command, query, scopes) in search_cases {
        let AgentEvent::ToolCall(tool_call) = tool_call_event(
            &ToolCall::new("tool_call_execute_search", command)
                .kind(ToolKind::Execute)
                .raw_input(serde_json::json!({ "cmd": command })),
        ) else {
            panic!("expected tool call event");
        };
        assert_eq!(
            tool_call.presentation.expect(command).actions,
            [crate::protocol::model::ToolPresentationAction::Search {
                query: query.to_string(),
                scopes: scopes.into_iter().map(str::to_string).collect(),
                target: crate::protocol::model::ToolSearchTarget::Contents,
            }],
            "{command}"
        );
    }
}

#[test]
fn execute_tool_call_preserves_structured_search_facts() {
    let command = "rg -n \"presentationAction|presentationProgressAction\" packages/frontend/src/state/activityLabels.ts";
    let event = tool_call_event(
        &ToolCall::new("tool_call_execute_structured_search", command)
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "cmd": command })),
    );

    let AgentEvent::ToolCall(tool_call) = event else {
        panic!("expected tool call event");
    };
    assert_eq!(
        serde_json::to_value(tool_call.presentation.expect("search presentation")).unwrap(),
        serde_json::json!({
            "actions": [{
                "kind": "search",
                "query": "presentationAction|presentationProgressAction",
                "scopes": ["packages/frontend/src/state/activityLabels.ts"],
                "target": "contents"
            }]
        })
    );
}

#[test]
fn execute_tool_call_presents_search_through_a_proven_head_limiter() {
    let command = "/usr/bin/zsh -lc \"sed -n '390,455p' packages/frontend/src/state/activityLabels.ts && rg -n \\\"semantic-title|activity-step-title|subjects\\\" packages/frontend/src/components packages/frontend/src/styles --glob '*.tsx' --glob '*.css' | head -120\"";
    let AgentEvent::ToolCall(tool_call) = tool_call_event(
        &ToolCall::new("tool_call_execute_limited_search", command)
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "cmd": command })),
    ) else {
        panic!("expected tool call event");
    };

    assert_eq!(
        serde_json::to_value(
            tool_call
                .presentation
                .expect("read + limited search presentation")
        )
        .unwrap(),
        serde_json::json!({
            "actions": [
                {
                    "kind": "read",
                    "subjects": ["activityLabels.ts"]
                },
                {
                    "kind": "search",
                    "query": "semantic-title|activity-step-title|subjects",
                    "scopes": [
                        "packages/frontend/src/components",
                        "packages/frontend/src/styles"
                    ],
                    "target": "contents"
                }
            ]
        })
    );
}

#[test]
fn execute_tool_call_presents_numbered_read_slice_pipelines() {
    let command = "/usr/bin/zsh -lc \"nl -ba crates/core/src/context/layer/mcp/layer.rs | sed -n '80,155p' && nl -ba crates/core/src/context/manager/mcp/mod.rs | sed -n '75,150p' && nl -ba crates/core/src/session/agent_environment/registry.rs | sed -n '90,180p'\"";
    let AgentEvent::ToolCall(tool_call) = tool_call_event(
        &ToolCall::new("tool_call_execute_numbered_read_slices", command)
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "cmd": command })),
    ) else {
        panic!("expected tool call event");
    };

    assert_eq!(
        tool_call.presentation,
        Some(crate::protocol::model::ToolPresentation::single(
            ToolPresentationKind::Read,
            vec![
                "layer.rs".to_string(),
                "mod.rs".to_string(),
                "registry.rs".to_string(),
            ],
        ))
    );
}

#[test]
fn execute_tool_call_presents_multi_range_numbered_reads_with_search() {
    let command = "/usr/bin/zsh -lc \"nl -ba crates/core/src/tools/layer/event.rs | sed -n '1,90p' && nl -ba crates/core/src/tools/mod.rs | sed -n '30,100p;780,860p' && rg -n \\\"enum ToolOutput|enum ToolArguments\\\" crates/core/src/tools/mod.rs\"";
    let AgentEvent::ToolCall(tool_call) = tool_call_event(
        &ToolCall::new("tool_call_execute_multi_range_read_search", command)
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "cmd": command })),
    ) else {
        panic!("expected tool call event");
    };

    assert_eq!(
        serde_json::to_value(
            tool_call
                .presentation
                .expect("multi-range read + search presentation")
        )
        .unwrap(),
        serde_json::json!({
            "actions": [
                {
                    "kind": "read",
                    "subjects": ["event.rs", "mod.rs"]
                },
                {
                    "kind": "search",
                    "query": "enum ToolOutput|enum ToolArguments",
                    "scopes": ["crates/core/src/tools/mod.rs"],
                    "target": "contents"
                }
            ]
        })
    );
}

#[test]
fn execute_tool_call_presents_proven_file_name_search_pipeline() {
    let command = "rg --files openaide-rs/app-server/src/agent/command_presentation openaide-rs/app-server/tests packages/frontend | rg '(test|command)'";
    let AgentEvent::ToolCall(tool_call) = tool_call_event(
        &ToolCall::new("tool_call_execute_file_name_search", command)
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "cmd": command })),
    ) else {
        panic!("expected tool call event");
    };

    assert_eq!(
        serde_json::to_value(
            tool_call
                .presentation
                .expect("file-name search presentation")
        )
        .unwrap(),
        serde_json::json!({
            "actions": [{
                "kind": "search",
                "query": "(test|command)",
                "scopes": [
                    "openaide-rs/app-server/src/agent/command_presentation",
                    "openaide-rs/app-server/tests",
                    "packages/frontend"
                ],
                "target": "paths"
            }]
        })
    );
}

#[test]
fn execute_tool_call_preserves_ordered_path_and_content_searches() {
    let command = "/usr/bin/zsh -lc \"rg --files openaide-rs/app-server/src/agent/command_presentation openaide-rs/app-server/tests packages/frontend | rg '(test|command)' && rg -n \\\"infer_execute_presentation|ToolPresentationKind::(Read|Search)|zsh -lc|sed -n\\\" openaide-rs/app-server/src/agent openaide-rs/app-server/tests packages/frontend --glob '*.rs' --glob '*.ts'\"";
    let AgentEvent::ToolCall(tool_call) = tool_call_event(
        &ToolCall::new("tool_call_execute_two_searches", command)
            .kind(ToolKind::Execute)
            .raw_input(serde_json::json!({ "cmd": command })),
    ) else {
        panic!("expected tool call event");
    };

    assert_eq!(
        serde_json::to_value(tool_call.presentation.expect("ordered search presentation")).unwrap(),
        serde_json::json!({
            "actions": [
                {
                    "kind": "search",
                    "query": "(test|command)",
                    "scopes": [
                        "openaide-rs/app-server/src/agent/command_presentation",
                        "openaide-rs/app-server/tests",
                        "packages/frontend"
                    ],
                    "target": "paths"
                },
                {
                    "kind": "search",
                    "query": "infer_execute_presentation|ToolPresentationKind::(Read|Search)|zsh -lc|sed -n",
                    "scopes": [
                        "openaide-rs/app-server/src/agent",
                        "openaide-rs/app-server/tests",
                        "packages/frontend"
                    ],
                    "target": "contents"
                }
            ]
        })
    );
}

#[test]
fn execute_tool_call_falls_back_for_ambiguous_or_effectful_commands() {
    for command in [
        "cat first.md second.md",
        "/tmp/cat PRODUCT.md",
        "cat *.md",
        "cat file.md | tee copy.md",
        "cat PRODUCT.md && ls src",
        "rg TODO src | sh",
        "rg TODO src | head -n nope",
        "rg TODO src | head -10 file",
        "rg --files src | grep test",
        "rg TODO src | head -80 && git status --short",
        "nl -w 4 file.rs | sed -n '1,20p'",
        "nl -ba file.rs | sed -n '1,20p' other.rs",
        "nl -ba file.rs | sed -n '1,20w copy.rs'",
        "nl -ba file.rs | sed -n '1,20p;e id'",
        "nl -ba file.rs | sed -n '1,20p' | head",
        "rg TODO src && npm test",
        "rg TODO src && ls src",
        "find . -delete",
        "find . -exec printf '%s\\n' '{}' ';'",
        "xargs cat",
        "awk '{ print $1 }' file",
    ] {
        let event = tool_call_event(
            &ToolCall::new("tool_call_execute_fallback", command)
                .kind(ToolKind::Execute)
                .raw_input(serde_json::json!({ "cmd": command })),
        );
        let AgentEvent::ToolCall(tool_call) = event else {
            panic!("expected tool call event");
        };
        assert_eq!(tool_call.presentation, None, "{command}");
    }
}

#[test]
fn tool_call_event_identifies_web_search_rows() {
    let event = tool_call_event(
        &ToolCall::new("tool_call_web_search", "Web search")
            .kind(ToolKind::Search)
            .raw_input(serde_json::json!({
                "id": "ws_internal_id",
                "type": "webSearch",
                "query": "Saint Petersburg weather tomorrow ...",
                "action": {
                    "type": "search",
                    "queries": [
                        "Saint Petersburg weather tomorrow",
                        "Санкт-Петербург погода завтра"
                    ]
                }
            })),
    );

    match event {
        AgentEvent::ToolCall(tool_call) => {
            assert_eq!(tool_call.kind, "web_search");
            assert_eq!(
                tool_call.input_summary.as_deref(),
                Some("Saint Petersburg weather tomorrow ...")
            );
            let details = serde_json::to_value(tool_call.details.expect("web search details"))
                .expect("serialize web search details");
            assert_eq!(
                details.pointer("/input/queries"),
                Some(&serde_json::json!([
                    "Saint Petersburg weather tomorrow",
                    "Санкт-Петербург погода завтра"
                ]))
            );
        }
        other => panic!("expected tool call event, got {other:?}"),
    }

    let id_only_event = tool_call_event(
        &ToolCall::new("tool_call_web_search_update", "Web search")
            .kind(ToolKind::Search)
            .raw_input(serde_json::json!({
                "id": "ws_internal_id",
                "type": "webSearch"
            })),
    );
    match id_only_event {
        AgentEvent::ToolCall(tool_call) => {
            assert_eq!(tool_call.kind, "web_search");
            assert_eq!(tool_call.input_summary, None);
        }
        other => panic!("expected tool call event, got {other:?}"),
    }
}

fn config_catalog(current_value: &str) -> ConfigOptionsCatalog {
    ConfigOptionsCatalog {
        agent_id: "codex".to_string(),
        status: ConfigOptionsStatus::Ready,
        options: vec![ConfigOption {
            id: "mode".to_string(),
            label: "Mode".to_string(),
            description: None,
            category: Some(ConfigOptionCategory::Mode),
            kind: ConfigOptionKind::Select,
            current_value: ConfigOptionCurrentValue::id(current_value),
            values: vec![
                ConfigOptionValue {
                    id: "ask".to_string(),
                    label: "Ask".to_string(),
                    description: None,
                    group_id: None,
                    group_label: None,
                    input_modalities: None,
                },
                ConfigOptionValue {
                    id: "code".to_string(),
                    label: "Code".to_string(),
                    description: None,
                    group_id: None,
                    group_label: None,
                    input_modalities: None,
                },
            ],
        }],
    }
}

fn command_catalog(command_name: &str) -> AgentCommandsCatalog {
    crate::agent::acp_commands_projection::normalize_available_commands(
        AvailableCommandsUpdate::new(vec![AvailableCommand::new(command_name, "Search the web")
            .input(AvailableCommandInput::Unstructured(
                UnstructuredCommandInput::new("query"),
            ))]),
    )
}
