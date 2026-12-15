use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::watch;

use crate::agent::events::{AgentEvent, AgentPermissionOutcome, AgentPermissionRequest};
use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{
    AgentAuthenticateResult, AgentCommandsCatalog, AgentListSessionsResult, AgentPlan,
    AgentProbeResult, Attachment, ConfigOptionCurrentValue, ConfigOptionsCatalog,
    NormalizedMessage,
};

/// Identifies a Native Session within the Agent that owns its identifier.
///
/// ACP only guarantees `session_id` uniqueness inside one Agent. Runtime
/// registries and lifecycle operations must therefore carry both fields.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AgentSessionKey {
    agent_id: String,
    session_id: String,
}

impl AgentSessionKey {
    pub fn new(agent_id: impl Into<String>, session_id: impl Into<String>) -> Self {
        Self {
            agent_id: agent_id.into(),
            session_id: session_id.into(),
        }
    }

    pub fn agent_id(&self) -> &str {
        &self.agent_id
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }
}

#[derive(Clone)]
pub struct AgentSession {
    pub agent_id: String,
    pub session_id: String,
    pub config_catalog: Option<ConfigOptionsCatalog>,
    pub commands_catalog: Option<AgentCommandsCatalog>,
    pub model_id: Option<String>,
    pub prompt_capabilities: AgentPromptCapabilities,
    /// False for identity-only handles returned when an ACP session is already active.
    /// Callers must not replace persisted capability state from such a handle.
    pub prompt_capabilities_authoritative: bool,
    /// Plan state reconstructed while `session/load` replay was isolated from live updates.
    pub replayed_plan: AgentReplayPlanState,
}

#[derive(Clone, Debug, Default)]
pub struct AgentReplayPlanState {
    pub current_plan: Option<AgentPlan>,
    pub completed_plan_message_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AgentPromptCapabilities {
    pub image: bool,
    pub audio: bool,
}

impl AgentSession {
    pub fn new(agent_id: impl Into<String>, session_id: impl Into<String>) -> Self {
        Self {
            agent_id: agent_id.into(),
            session_id: session_id.into(),
            config_catalog: None,
            commands_catalog: None,
            model_id: None,
            prompt_capabilities: AgentPromptCapabilities::default(),
            prompt_capabilities_authoritative: false,
            replayed_plan: AgentReplayPlanState::default(),
        }
    }

    pub fn key(&self) -> AgentSessionKey {
        AgentSessionKey::new(self.agent_id.clone(), self.session_id.clone())
    }

    pub fn with_config_options(mut self, catalog: &ConfigOptionsCatalog) -> Self {
        self.model_id = catalog.model_id();
        self.config_catalog = Some(catalog.clone());
        self
    }

    pub fn with_commands_catalog(mut self, catalog: Option<AgentCommandsCatalog>) -> Self {
        self.commands_catalog = catalog;
        self
    }

    pub fn with_prompt_capabilities(mut self, capabilities: AgentPromptCapabilities) -> Self {
        self.prompt_capabilities = capabilities;
        self.prompt_capabilities_authoritative = true;
        self
    }

    pub fn with_replayed_plan(mut self, plan: AgentReplayPlanState) -> Self {
        self.replayed_plan = plan;
        self
    }
}

#[derive(Clone)]
pub struct AgentLoadedSession {
    pub session: AgentSession,
    pub replayed_messages: Vec<NormalizedMessage>,
    /// The Subagents the replay reported. The caller restores them once it has
    /// committed `replayed_messages`.
    pub replayed_subagents: Vec<crate::agent::events::AgentReplayedSubagentEvent>,
}

/// Semantic result of one primary ACP prompt request.
///
/// Session updates have an independent lifetime; this value only explains why
/// the Agent stopped working on the request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentPromptOutcome {
    EndTurn,
    MaxTokens,
    MaxTurnRequests,
    Refusal,
    Cancelled,
    Other(String),
}

pub trait AgentSecretResolver: Send + Sync {
    fn resolve_secret_env(
        &self,
        agent_id: &str,
        names: &[String],
    ) -> Result<HashMap<String, String>, RuntimeError>;

    /// Resolves the effective MCP set only after Agent capabilities are known.
    /// Implementations without product-managed MCP settings keep the ACP list empty.
    fn resolve_mcp_servers(
        &self,
        _capabilities: &crate::agent::acp_schema::McpCapabilities,
    ) -> Result<Vec<crate::agent::acp_schema::McpServer>, RuntimeError> {
        Ok(Vec::new())
    }
}

#[derive(Clone)]
pub struct AgentSessionStart {
    pub agent_id: String,
    pub task_id: String,
    pub cwd: String,
    pub model_id: Option<String>,
    pub context: Vec<Attachment>,
    pub cancellation: TurnCancellation,
    pub secret_resolver: Option<Arc<dyn AgentSecretResolver>>,
}

#[derive(Clone)]
pub struct AgentSessionResume {
    pub agent_id: String,
    pub task_id: String,
    pub session_id: String,
    pub cwd: String,
    pub model_id: Option<String>,
    pub cancellation: TurnCancellation,
    pub secret_resolver: Option<Arc<dyn AgentSecretResolver>>,
}

impl AgentSessionResume {
    pub fn session_key(&self) -> AgentSessionKey {
        AgentSessionKey::new(self.agent_id.clone(), self.session_id.clone())
    }
}

#[derive(Clone)]
pub struct AgentSessionLoad {
    pub agent_id: String,
    pub task_id: String,
    pub session_id: String,
    pub cwd: String,
    pub model_id: Option<String>,
    pub cancellation: TurnCancellation,
    pub secret_resolver: Option<Arc<dyn AgentSecretResolver>>,
}

impl AgentSessionLoad {
    pub fn session_key(&self) -> AgentSessionKey {
        AgentSessionKey::new(self.agent_id.clone(), self.session_id.clone())
    }
}

#[derive(Clone)]
pub struct AgentPrompt {
    pub agent_id: String,
    pub task_id: String,
    pub session_id: String,
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub cancellation: TurnCancellation,
}

impl AgentPrompt {
    pub fn session_key(&self) -> AgentSessionKey {
        AgentSessionKey::new(self.agent_id.clone(), self.session_id.clone())
    }
}

#[derive(Clone)]
pub struct AgentSessionSetConfigOptionRequest {
    pub agent_id: String,
    pub session_id: String,
    pub config_id: String,
    pub value: ConfigOptionCurrentValue,
    /// Correlates timing diagnostics across product and ACP runtime boundaries.
    pub diagnostic_operation_id: Option<String>,
}

impl AgentSessionSetConfigOptionRequest {
    pub fn session_key(&self) -> AgentSessionKey {
        AgentSessionKey::new(self.agent_id.clone(), self.session_id.clone())
    }
}

#[derive(Clone)]
pub struct AgentProbeRequest {
    pub agent_id: String,
}

#[derive(Clone)]
pub struct AgentAuthenticateRequest {
    pub agent_id: String,
    pub method_id: String,
    pub env: HashMap<String, String>,
    pub secret_env: Vec<String>,
    pub secret_storage_agent_id: Option<String>,
    pub terminal_confirmed: bool,
    pub terminal_runner: Option<Arc<dyn super::auth_terminal::AuthTerminalRunner>>,
    /// Reads shell-owned values during process launch without moving them into protocol state.
    pub secret_resolver: Option<Arc<dyn AgentSecretResolver>>,
    /// The Agent last reported no credentials. Its process only reads its credentials at
    /// launch, so it is relaunched first, and a terminal sign-in ends as soon as the fresh
    /// process reports credentials that a login outside OpenAIDE already saved.
    pub recheck_sign_in: bool,
}

#[derive(Clone)]
pub struct AgentListSessionsRequest {
    /// Correlates queueing, process dispatch, and one page response without exposing cursors.
    pub operation_id: String,
    pub agent_id: String,
    /// Optional ACP cwd filter. `None` requests the Agent's global session catalog.
    pub cwd: Option<String>,
    pub cursor: Option<String>,
    /// Whether this listing may start the Agent's process. Otherwise a stopped Agent
    /// answers `RuntimeError::AgentStopped`, which is neither a failure nor a history.
    pub wakes_agent: bool,
}

#[derive(Clone)]
pub struct AgentSessionDelete {
    /// Correlates one explicit deletion attempt across product and ACP boundaries.
    pub operation_id: String,
    pub agent_id: String,
    pub session_id: String,
}

/// Requests an Agent-owned branch without creating or mutating an OpenAIDE Task.
#[derive(Clone)]
pub struct AgentSessionFork {
    pub agent_id: String,
    pub source_session_id: String,
    pub cwd: String,
    pub secret_resolver: Option<Arc<dyn AgentSecretResolver>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentForkedSession {
    pub session_id: String,
    /// Fork creation succeeded, but releasing its active Agent resources failed.
    pub close_warning: bool,
}

impl AgentSessionDelete {
    pub fn session_key(&self) -> AgentSessionKey {
        AgentSessionKey::new(self.agent_id.clone(), self.session_id.clone())
    }
}

#[derive(Clone)]
pub struct TurnCancellation {
    cancelled: watch::Sender<bool>,
}

impl Default for TurnCancellation {
    fn default() -> Self {
        let (cancelled, _receiver) = watch::channel(false);
        Self { cancelled }
    }
}

impl TurnCancellation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.cancelled.borrow()
    }

    /// Waits on the cancellation edge without adding polling latency.
    pub(crate) async fn cancelled(&self) {
        let mut cancelled = self.cancelled.subscribe();
        if *cancelled.borrow() {
            return;
        }
        while cancelled.changed().await.is_ok() {
            if *cancelled.borrow_and_update() {
                return;
            }
        }
    }
}

/// Whether an Agent's process runs, and which run of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentProcessRun {
    /// The runtime has no process that stops on its own.
    Unmanaged,
    Stopped,
    /// Identifies one process from launch to exit.
    Running(String),
}

/// An opaque guard; see [`AgentRuntime::hold_session`].
pub type AgentSessionHold = Box<dyn Send>;

pub trait AgentRuntime: Send + Sync {
    /// Complete sign-in metadata after listing without launching a replacement process.
    fn probe_running(&self, request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        if self.process_run(&request.agent_id) == AgentProcessRun::Stopped {
            return Err(RuntimeError::AgentStopped(request.agent_id));
        }
        self.probe(request)
    }

    fn probe(&self, request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        Err(RuntimeError::CapabilityMissing(format!(
            "agent_probe:{}",
            request.agent_id
        )))
    }

    fn authenticate(
        &self,
        request: AgentAuthenticateRequest,
    ) -> Result<AgentAuthenticateResult, RuntimeError> {
        Err(RuntimeError::CapabilityMissing(format!(
            "agent_authenticate:{}:{}",
            request.agent_id, request.method_id
        )))
    }

    fn cancel_authentication(&self, agent_id: &str) -> Result<(), RuntimeError> {
        Err(RuntimeError::CapabilityMissing(format!(
            "agent_cancel_authenticate:{agent_id}"
        )))
    }

    fn logout(&self, agent_id: &str) -> Result<(), RuntimeError> {
        Err(RuntimeError::CapabilityMissing(format!(
            "agent_logout:{agent_id}"
        )))
    }

    /// Asks the Agent for its account's limits now, without a session or a turn. `None` means
    /// the Agent answered that it has none to report.
    fn read_account_limits(
        &self,
        agent_id: &str,
    ) -> Result<Option<crate::agent::events::AgentAccountLimitsChange>, RuntimeError> {
        Err(RuntimeError::CapabilityMissing(format!(
            "agent_account_limits:{agent_id}"
        )))
    }

    /// Stops the pooled Agent process for one Agent without ending the runtime.
    /// Any attached session ends; later work launches a fresh process. Runtimes
    /// that do not pool processes keep the default no-op.
    fn shutdown_agent(&self, _agent_id: &str) -> Result<(), RuntimeError> {
        Ok(())
    }

    /// The Agent's current process. It contacts no Agent and starts no process.
    fn process_run(&self, _agent_id: &str) -> AgentProcessRun {
        AgentProcessRun::Unmanaged
    }

    fn list_sessions(
        &self,
        request: AgentListSessionsRequest,
    ) -> Result<AgentListSessionsResult, RuntimeError> {
        Err(RuntimeError::CapabilityMissing(format!(
            "agent_list_sessions:{}:{}",
            request.agent_id,
            request.cwd.as_deref().unwrap_or("*")
        )))
    }

    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError>;

    fn load_session(&self, request: AgentSessionLoad) -> Result<AgentLoadedSession, RuntimeError> {
        Err(RuntimeError::CapabilityMissing(format!(
            "agent_load_session:{}:{}",
            request.task_id, request.session_id
        )))
    }

    fn set_session_config_option(
        &self,
        request: AgentSessionSetConfigOptionRequest,
    ) -> Result<ConfigOptionsCatalog, RuntimeError> {
        Err(RuntimeError::CapabilityMissing(format!(
            "agent_session_config_options:{}:{}:{}",
            request.agent_id, request.session_id, request.config_id
        )))
    }

    fn resume_session(&self, request: AgentSessionResume) -> Result<AgentSession, RuntimeError> {
        Err(RuntimeError::CapabilityMissing(format!(
            "agent_resume_session:{}:{}",
            request.task_id, request.session_id
        )))
    }

    /// Keeps a live attachment from being released while the caller is about to use it.
    /// `None` when there is no live attachment. It contacts no Agent. Runtimes whose
    /// sessions never end on their own keep the default.
    fn hold_session(&self, _session: &AgentSessionKey) -> Option<AgentSessionHold> {
        Some(Box::new(()))
    }

    fn attach_session_event_sink(
        &self,
        _session: &AgentSessionKey,
        _sink: Arc<dyn AgentSessionEventSink>,
    ) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn prompt(
        &self,
        prompt: AgentPrompt,
        sink: Arc<dyn AgentEventSink>,
    ) -> Result<AgentPromptOutcome, RuntimeError>;

    /// Sends an additional prompt to a Native Session without owning Task status.
    ///
    /// The runtime must consume any eventual protocol response, but the response
    /// cannot finish or otherwise change the primary prompt lifecycle.
    fn steer(&self, _prompt: AgentPrompt) -> Result<(), RuntimeError> {
        Err(RuntimeError::CapabilityMissing(
            "agent_session_steering".to_string(),
        ))
    }

    /// Asks the Agent to stop one background command it reported, leaving
    /// the active prompt running.
    fn stop_background_command(
        &self,
        _session: &AgentSessionKey,
        _command_id: &str,
    ) -> Result<(), RuntimeError> {
        Err(RuntimeError::CapabilityMissing(
            "agent_background_command_stop".to_string(),
        ))
    }

    /// Asks the Agent to stop one Native Subagent of this session. Success
    /// means the request was sent; the Subagent's status changes only through
    /// the Agent's later report.
    fn stop_subagent(
        &self,
        _session: &AgentSessionKey,
        _native_session_id: &str,
    ) -> Result<(), RuntimeError> {
        Err(RuntimeError::CapabilityMissing(
            "agent_subagent_stop".to_string(),
        ))
    }

    fn cancel_session(&self, _session: &AgentSessionKey) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn close_session(&self, _session: &AgentSessionKey) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn delete_session(&self, _request: AgentSessionDelete) -> Result<(), RuntimeError> {
        Err(RuntimeError::CapabilityMissing(
            "agent_session_delete".to_string(),
        ))
    }

    fn fork_session(&self, _request: AgentSessionFork) -> Result<AgentForkedSession, RuntimeError> {
        Err(RuntimeError::CapabilityMissing(
            "agent session fork is not available".to_string(),
        ))
    }

    fn shutdown(&self) -> Result<(), RuntimeError> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;

pub trait AgentEventSink: Send + Sync {
    fn emit(&self, event: AgentEvent) -> Result<(), RuntimeError>;

    fn request_permission(
        &self,
        request: AgentPermissionRequest,
    ) -> Result<AgentPermissionOutcome, RuntimeError>;
}

/// A partial Agent-owned metadata field. ACP distinguishes omission from an
/// explicit clear, so runtime integrations must preserve all three states.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AgentMetadataField<T> {
    #[default]
    Unchanged,
    Clear,
    Value(T),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentSessionMetadataUpdate {
    pub title: AgentMetadataField<String>,
    pub updated_at: AgentMetadataField<String>,
}

pub trait AgentSessionEventSink: Send + Sync {
    /// Receives normalized session/update content independently from any prompt request.
    fn session_update(&self, _event: AgentEvent) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn config_options_changed(&self, catalog: ConfigOptionsCatalog) -> Result<(), RuntimeError>;

    fn commands_changed(&self, catalog: AgentCommandsCatalog) -> Result<(), RuntimeError>;

    fn metadata_changed(&self, _update: AgentSessionMetadataUpdate) -> Result<(), RuntimeError> {
        Ok(())
    }

    /// Reports an App Server-initiated lifecycle request on this session. Agents may
    /// rewrite session bookkeeping for it and advance their listed timestamp without
    /// changing history, so the owner needs the time to explain that activity.
    fn own_session_operation(&self, _operation: &'static str) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn subagent_spawned(
        &self,
        _event: crate::agent::events::AgentNativeSubagentSpawned,
    ) -> Result<(), RuntimeError> {
        Ok(())
    }

    /// The identity the Task stores for a child, when it has one.
    fn stored_subagent_identity(
        &self,
        _native_session_id: &str,
    ) -> Result<Option<crate::agent::events::AgentNativeSubagentStoredIdentity>, RuntimeError> {
        Ok(None)
    }

    fn subagent_session_update(
        &self,
        _native_session_id: &str,
        _event: AgentEvent,
    ) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn subagent_state_changed(
        &self,
        _event: crate::agent::events::AgentNativeSubagentStateUpdate,
    ) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn subagent_details_changed(
        &self,
        _event: crate::agent::events::AgentNativeSubagentDetailsUpdate,
    ) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn subagent_identity_changed(
        &self,
        _event: crate::agent::events::AgentNativeSubagentIdentityUpdate,
    ) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn request_subagent_permission(
        &self,
        _native_session_id: &str,
        _request: AgentPermissionRequest,
    ) -> Result<AgentPermissionOutcome, RuntimeError> {
        Ok(AgentPermissionOutcome::Cancelled)
    }

    /// Presents an Agent-owned session question, including while no prompt turn is active.
    fn request_question(
        &self,
        _form: openaide_app_server_protocol::server_requests::QuestionRequestParams,
        _cancellation: TurnCancellation,
    ) -> Result<openaide_app_server_protocol::server_requests::QuestionRequestResponse, RuntimeError>
    {
        Ok(openaide_app_server_protocol::server_requests::QuestionRequestResponse::Cancel)
    }

    fn record_question_error(&self, _message: String) -> Result<(), RuntimeError> {
        Ok(())
    }
}
