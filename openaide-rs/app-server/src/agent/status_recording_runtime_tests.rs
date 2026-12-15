use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use crate::agent::catalog_store::AgentCatalogStore;
use crate::agent::mock::MockAgent;
use crate::agent::product_api::{AgentProductApi, AgentSettingsDetailsWorkflow};
use crate::agent::registry::AgentRegistry;
use crate::agent::registry_handle::AgentRegistryHandle;
use crate::agent::runtime::{
    AgentEventSink, AgentListSessionsRequest, AgentPrompt, AgentRuntime, AgentSession,
    AgentSessionStart,
};
use crate::agent::status_cache::AgentStatusCache;
use crate::agent::status_recording_runtime::AgentStatusRecordingRuntime;
use crate::agent::{AgentProbeRequest, TurnCancellation};
use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{
    AgentAuthMethodSummary, AgentProbeCapabilities, AgentProbeResult, AgentProbeStatus,
};
use crate::storage::Store;
use openaide_app_server_protocol::agent::{AgentSettingsDetailsParams, AgentSettingsStatus};
use openaide_app_server_protocol::snapshot::{AgentSignInPhase, AgentStatus};

#[test]
fn catalog_list_finishing_after_sign_in_starts_preserves_the_running_flow() {
    for list_fails in [true, false] {
        let (started, observed) = std::sync::mpsc::channel();
        let (release, resumed) = std::sync::mpsc::channel();
        let statuses = AgentStatusCache::default();
        let runtime = AgentStatusRecordingRuntime::wrap(
            Arc::new(BlockedListRuntime {
                started,
                release: std::sync::Mutex::new(resumed),
                list_fails,
            }),
            statuses.clone(),
        );
        let listing = std::thread::spawn(move || {
            runtime.list_sessions(AgentListSessionsRequest {
                wakes_agent: true,
                operation_id: uuid::Uuid::new_v4().to_string(),
                agent_id: "codex".to_string(),
                cwd: Some("/fixture-workspace".to_string()),
                cursor: None,
            })
        });
        observed.recv_timeout(crate::test_sync::WATCHDOG).unwrap();
        statuses
            .begin_authentication("codex", "chatgpt", false)
            .unwrap();
        statuses.record_sign_in_awaiting_terminal("codex");
        let running = statuses.snapshot("codex");

        release.send(()).unwrap();
        assert_eq!(listing.join().unwrap().is_err(), list_fails);

        assert_eq!(statuses.snapshot("codex"), running);
        assert_eq!(running.status, AgentStatus::Authenticating);
        assert_eq!(
            running.sign_in.unwrap().phase,
            AgentSignInPhase::AwaitingTerminal
        );
        statuses.record_authentication_success("codex");
        assert_eq!(statuses.snapshot("codex").status, AgentStatus::Connected);
    }
}

struct BlockedListRuntime {
    started: std::sync::mpsc::Sender<()>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    list_fails: bool,
}

impl AgentRuntime for BlockedListRuntime {
    fn probe(&self, request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        AuthRequiredListRuntime.probe(request)
    }

    fn list_sessions(
        &self,
        request: AgentListSessionsRequest,
    ) -> Result<crate::protocol::model::AgentListSessionsResult, RuntimeError> {
        self.started.send(()).unwrap();
        self.release.lock().unwrap().recv().unwrap();
        if self.list_fails {
            AuthRequiredListRuntime.list_sessions(request)
        } else {
            Ok(crate::protocol::model::AgentListSessionsResult {
                agent_id: request.agent_id,
                sessions: Vec::new(),
                next_cursor: None,
            })
        }
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        unreachable!("catalog listing must not start sessions")
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        unreachable!("catalog listing must not prompt")
    }
}

#[test]
fn logout_reaches_the_wrapped_agent_runtime() {
    let calls = Arc::new(AtomicUsize::new(0));
    let runtime = AgentStatusRecordingRuntime::wrap(
        Arc::new(LogoutRuntime(calls.clone())),
        AgentStatusCache::default(),
    );

    runtime.logout("custom.test").unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn start_session_marks_enabled_agent_connected_in_settings_details() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let statuses = AgentStatusCache::default();
    let runtime = AgentStatusRecordingRuntime::wrap(Arc::new(MockAgent), statuses.clone());
    runtime
        .start_session(AgentSessionStart {
            agent_id: "codex".to_string(),
            task_id: "task-1".to_string(),
            cwd: "/tmp".to_string(),
            model_id: None,
            context: Vec::new(),
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
        .unwrap();

    let api = AgentProductApi::new(
        AgentRegistryHandle::new(AgentRegistry::default_built_ins()),
        AgentCatalogStore::new(store),
        runtime,
        statuses,
    );
    let result = api
        .agent_settings_details(AgentSettingsDetailsParams {})
        .unwrap();
    let codex = result
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == "codex")
        .unwrap();
    assert_eq!(codex.status, AgentSettingsStatus::Connected);
}

#[test]
fn list_sessions_auth_required_leaves_launching_and_keeps_advertised_methods() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let statuses = AgentStatusCache::default();
    statuses.record_launching("codex");
    let runtime =
        AgentStatusRecordingRuntime::wrap(Arc::new(AuthRequiredListRuntime), statuses.clone());

    let error = runtime
        .list_sessions(AgentListSessionsRequest {
            wakes_agent: true,
            operation_id: uuid::Uuid::new_v4().to_string(),
            agent_id: "codex".to_string(),
            cwd: Some("/tmp".to_string()),
            cursor: None,
        })
        .unwrap_err();
    assert!(matches!(
        error,
        crate::protocol::errors::RuntimeError::AuthRequired(_)
    ));

    let api = AgentProductApi::new(
        AgentRegistryHandle::new(AgentRegistry::default_built_ins()),
        AgentCatalogStore::new(store),
        runtime,
        statuses,
    );
    let result = api
        .agent_settings_details(AgentSettingsDetailsParams {})
        .unwrap();
    let codex = result
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == "codex")
        .unwrap();
    assert_eq!(codex.status, AgentSettingsStatus::AuthRequired);
    assert_eq!(
        codex
            .auth_methods
            .iter()
            .map(|method| method.label.as_str())
            .collect::<Vec<_>>(),
        ["ChatGPT"]
    );
}

struct AuthRequiredListRuntime;

struct LogoutRuntime(Arc<AtomicUsize>);

impl AgentRuntime for LogoutRuntime {
    fn logout(&self, _agent_id: &str) -> Result<(), RuntimeError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        unreachable!("logout must not start a session")
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        unreachable!("logout must not prompt")
    }
}

impl AgentRuntime for AuthRequiredListRuntime {
    fn probe(&self, request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        Ok(AgentProbeResult {
            agent_id: request.agent_id,
            status: AgentProbeStatus::Ready,
            protocol_version: "test".to_string(),
            implementation_name: Some("Codex".to_string()),
            implementation_version: None,
            capabilities: Vec::new(),
            typed_capabilities: AgentProbeCapabilities::default(),
            auth_methods: vec![AgentAuthMethodSummary {
                id: "chatgpt".to_string(),
                label: "ChatGPT".to_string(),
                kind: "agent".to_string(),
                description: None,
                variables: Vec::new(),
                link: None,
                terminal_args: Vec::new(),
                terminal_env: Default::default(),
            }],
            logout_supported: false,
        })
    }

    fn list_sessions(
        &self,
        _request: AgentListSessionsRequest,
    ) -> Result<crate::protocol::model::AgentListSessionsResult, RuntimeError> {
        Err(RuntimeError::AuthRequired(
            "Authentication required".to_string(),
        ))
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        unreachable!("list-session status recording must not start sessions")
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        unreachable!("list-session status recording must not prompt")
    }
}

#[test]
fn history_listing_failure_keeps_started_agent_connected_in_settings() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let statuses = AgentStatusCache::default();
    let runtime =
        AgentStatusRecordingRuntime::wrap(Arc::new(UnavailableHistoryRuntime), statuses.clone());
    runtime
        .start_session(AgentSessionStart {
            agent_id: "codex".to_string(),
            task_id: "task-1".to_string(),
            cwd: "/fixture-workspace".to_string(),
            model_id: None,
            context: Vec::new(),
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
        .unwrap();
    let error = runtime
        .list_sessions(AgentListSessionsRequest {
            wakes_agent: true,
            operation_id: uuid::Uuid::new_v4().to_string(),
            agent_id: "codex".to_string(),
            cwd: Some("/fixture-workspace".to_string()),
            cursor: None,
        })
        .unwrap_err();
    assert!(matches!(error, RuntimeError::NotReady(_)));

    let api = AgentProductApi::new(
        AgentRegistryHandle::new(AgentRegistry::default_built_ins()),
        AgentCatalogStore::new(store),
        runtime,
        statuses,
    );
    let result = api
        .agent_settings_details(AgentSettingsDetailsParams {})
        .unwrap();
    let codex = result
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == "codex")
        .unwrap();
    assert_eq!(codex.status, AgentSettingsStatus::Connected);
}

struct UnavailableHistoryRuntime;

impl AgentRuntime for UnavailableHistoryRuntime {
    fn probe(&self, request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        AuthRequiredListRuntime.probe(request)
    }

    fn list_sessions(
        &self,
        _request: AgentListSessionsRequest,
    ) -> Result<crate::protocol::model::AgentListSessionsResult, RuntimeError> {
        Err(RuntimeError::NotReady(
            "ACP session listing timed out".to_string(),
        ))
    }

    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        MockAgent.start_session(request)
    }

    fn prompt(
        &self,
        prompt: AgentPrompt,
        sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        MockAgent.prompt(prompt, sink)
    }
}

/// Discovery skipped a stopped Agent; learning its sign-in choices must not start it.
#[test]
fn a_listing_that_found_the_agent_stopped_does_not_probe_it() {
    let statuses = AgentStatusCache::default();
    let runtime = AgentStatusRecordingRuntime::wrap(Arc::new(StoppedRuntime), statuses.clone());
    let before = statuses.snapshot("codex");

    let error = runtime
        .list_sessions(AgentListSessionsRequest {
            wakes_agent: false,
            operation_id: uuid::Uuid::new_v4().to_string(),
            agent_id: "codex".to_string(),
            cwd: Some("/fixture-workspace".to_string()),
            cursor: None,
        })
        .unwrap_err();

    assert!(matches!(error, RuntimeError::AgentStopped(_)));
    assert_eq!(statuses.snapshot("codex"), before);
}

struct StoppedRuntime;

impl AgentRuntime for StoppedRuntime {
    fn probe(&self, _request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        unreachable!("a probe would start the stopped Agent")
    }

    fn process_run(&self, _agent_id: &str) -> crate::agent::AgentProcessRun {
        crate::agent::AgentProcessRun::Stopped
    }

    fn list_sessions(
        &self,
        request: AgentListSessionsRequest,
    ) -> Result<crate::protocol::model::AgentListSessionsResult, RuntimeError> {
        Err(RuntimeError::AgentStopped(request.agent_id))
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        unreachable!("catalog listing must not start sessions")
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        unreachable!("catalog listing must not prompt")
    }
}

/// An Agent that opens sessions while signed out and refuses only the prompt.
struct PromptRefusingRuntime(RuntimeError);

impl AgentRuntime for PromptRefusingRuntime {
    fn probe(&self, request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        AuthRequiredListRuntime.probe(request)
    }

    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        MockAgent.start_session(request)
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Err(self.0.clone())
    }
}

struct IgnoredEvents;

impl AgentEventSink for IgnoredEvents {
    fn emit(&self, _event: crate::agent::events::AgentEvent) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn request_permission(
        &self,
        _request: crate::agent::events::AgentPermissionRequest,
    ) -> Result<crate::agent::events::AgentPermissionOutcome, RuntimeError> {
        Ok(crate::agent::events::AgentPermissionOutcome::Cancelled)
    }
}

fn status_after_refused_prompt(error: RuntimeError) -> AgentStatus {
    let statuses = AgentStatusCache::default();
    let runtime =
        AgentStatusRecordingRuntime::wrap(Arc::new(PromptRefusingRuntime(error)), statuses.clone());
    runtime
        .start_session(AgentSessionStart {
            agent_id: "codex".to_string(),
            task_id: "task-1".to_string(),
            cwd: "/fixture-workspace".to_string(),
            model_id: None,
            context: Vec::new(),
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
        .unwrap();
    assert_eq!(statuses.snapshot("codex").status, AgentStatus::Connected);
    runtime
        .prompt(
            AgentPrompt {
                agent_id: "codex".to_string(),
                task_id: "task-1".to_string(),
                session_id: "session-1".to_string(),
                text: "hello".to_string(),
                attachments: Vec::new(),
                cancellation: TurnCancellation::new(),
            },
            Arc::new(IgnoredEvents),
        )
        .unwrap_err();
    statuses.snapshot("codex").status
}

#[test]
fn prompt_refused_for_sign_in_marks_the_agent_as_needing_it() {
    assert_eq!(
        status_after_refused_prompt(RuntimeError::AuthRequired(
            "Authentication required".to_string()
        )),
        AgentStatus::AuthRequired
    );
}

#[test]
fn ordinary_prompt_failure_leaves_the_agent_connected() {
    assert_eq!(
        status_after_refused_prompt(RuntimeError::Internal("turn failed".to_string())),
        AgentStatus::Connected
    );
}

#[test]
fn skipped_listing_of_an_uninstalled_managed_runtime_keeps_agent_status() {
    let storage = tempfile::tempdir().unwrap();
    let capture = crate::logging::capture_test_logs();
    let statuses = AgentStatusCache::default();
    // Known sign-in choices and a connected Agent: the listing has no reason to probe.
    statuses.record_for_test(
        "claude-code".to_string(),
        crate::agent::status_cache::AgentStatusSnapshot {
            status: AgentStatus::Connected,
            auth_methods: vec![AgentAuthMethodSummary {
                id: "claude-login".to_string(),
                label: "Claude".to_string(),
                kind: "agent".to_string(),
                description: None,
                variables: Vec::new(),
                link: None,
                terminal_args: Vec::new(),
                terminal_env: Default::default(),
            }],
            ..Default::default()
        },
    );
    let runtime = AgentStatusRecordingRuntime::wrap(
        Arc::new(
            crate::agent::acp::AcpAgentRuntime::new_with_managed_runtimes(
                AgentRegistryHandle::new(AgentRegistry::default_built_ins()),
                crate::protocol::host::HostBridge::default(),
                storage.path().to_path_buf(),
                statuses.clone(),
            ),
        ),
        statuses.clone(),
    );

    let error = runtime
        .list_sessions(AgentListSessionsRequest {
            wakes_agent: true,
            operation_id: "list-1".to_string(),
            agent_id: "claude-code".to_string(),
            cwd: None,
            cursor: None,
        })
        .unwrap_err();

    // The first real use installs the runtime, so the skip is not a setup problem.
    assert!(matches!(error, RuntimeError::AgentStopped(_)));
    assert_eq!(
        statuses.snapshot("claude-code").status,
        AgentStatus::Connected
    );
    let logs = capture.snapshot();
    assert!(logs.iter().any(|entry| {
        entry["event"] == "acp_session_list_skipped"
            && entry["fields"]["reason"] == "managed_runtime_not_installed"
    }));
}
