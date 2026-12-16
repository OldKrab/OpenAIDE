use std::sync::{mpsc, Arc};
use std::time::Duration;

use tokio::sync::mpsc as tokio_mpsc;

use crate::agent::acp_agent_process::{
    AcpAgentProcessOpen, AcpSessionOpenRequest, AcpStartedSession,
};
use crate::agent::acp_agent_process_pool::{AcpAgentProcessPool, ProcessStopReason};
use crate::agent::acp_auth_method_cache::AcpAuthMethodCache;
use crate::agent::acp_host_terminal_ownership::AcpTerminalOwnerId;
use crate::agent::acp_trace::{AcpTraceSession, AcpTraceState};
use crate::agent::attached_native_session::{
    session_snapshot_channel, AttachedNativeSession, AttachedNativeSessionChannels,
    SessionIdleTimeouts, SessionRelease,
};
use crate::agent::attached_native_session_registry::AttachedNativeSessionRegistry;
use crate::agent::managed_acp_provisioner::ManagedAcpProvisioner;
use crate::agent::registry_handle::AgentRegistryHandle;
use crate::agent::{
    AgentAuthenticateRequest, AgentEventSink, AgentForkedSession, AgentListSessionsRequest,
    AgentLoadedSession, AgentProcessRun, AgentPrompt, AgentPromptOutcome, AgentSession,
    AgentSessionDelete, AgentSessionEventSink, AgentSessionFork, AgentSessionHold, AgentSessionKey,
    AgentSessionLoad, AgentSessionResume, AgentSessionSetConfigOptionRequest, AgentSessionStart,
};
use crate::protocol::errors::RuntimeError;
use crate::protocol::host::HostBridge;
use crate::protocol::model::{
    AgentAuthenticateResult, AgentListSessionsResult, AgentProbeResult, ConfigOptionsCatalog,
};

const DEFAULT_START_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_SESSION_OPEN_ATTEMPTS: usize = 2;

pub(super) struct AcpActiveSessionManager {
    auth_method_cache: AcpAuthMethodCache,
    trace_state: AcpTraceState,
    start_timeout: Duration,
    session_idle: tokio::sync::watch::Sender<SessionIdleTimeouts>,
    sessions: AttachedNativeSessionRegistry,
    processes: AcpAgentProcessPool,
}

impl AcpActiveSessionManager {
    pub(super) fn new(
        registry: impl Into<AgentRegistryHandle>,
        host_bridge: HostBridge,
        auth_method_cache: AcpAuthMethodCache,
    ) -> Self {
        let registry = registry.into();
        Self {
            auth_method_cache,
            trace_state: AcpTraceState::disabled(std::path::Path::new(".")),
            start_timeout: DEFAULT_START_TIMEOUT,
            session_idle: tokio::sync::watch::Sender::new(SessionIdleTimeouts::default()),
            sessions: AttachedNativeSessionRegistry::new(),
            processes: AcpAgentProcessPool::new(registry, host_bridge),
        }
    }

    pub(super) fn with_trace_state(&mut self, trace_state: AcpTraceState) {
        self.trace_state = trace_state;
    }

    pub(super) fn with_managed_provisioner(&mut self, provisioner: ManagedAcpProvisioner) {
        self.processes.with_managed_provisioner(provisioner);
    }

    pub(super) fn with_account_limits(
        &mut self,
        statuses: crate::agent::status_cache::AgentStatusCache,
    ) {
        self.processes.with_account_limits(statuses);
    }

    #[cfg(test)]
    pub(super) fn with_start_timeout(&mut self, start_timeout: Duration) {
        self.start_timeout = start_timeout;
    }

    #[cfg(test)]
    pub(super) fn with_session_idle_timeout(&mut self, session_idle_timeout: Duration) {
        self.set_session_idle_timeout(session_idle_timeout);
    }

    /// Replaces the idle timeout for open and later attachments alike.
    #[cfg(test)]
    pub(super) fn set_session_idle_timeout(&self, session_idle_timeout: Duration) {
        self.session_idle
            .send_modify(|timeouts| timeouts.idle = session_idle_timeout);
    }

    #[cfg(test)]
    pub(super) fn with_session_idle_close_timeout(&mut self, timeout: Duration) {
        self.session_idle
            .send_modify(|timeouts| timeouts.close = timeout);
    }

    #[cfg(test)]
    pub(super) fn with_startup_install_grace(&mut self, grace: Duration) {
        self.processes.with_startup_install_grace(grace);
    }

    #[cfg(test)]
    pub(super) fn with_process_idle_timeouts(&mut self, short: Duration, long: Duration) {
        self.processes.with_process_idle_timeouts(short, long);
    }

    #[cfg(test)]
    pub(super) fn set_process_idle_timeouts(&self, short: Duration, long: Duration) {
        self.processes.set_process_idle_timeouts(short, long);
    }

    #[cfg(test)]
    pub(super) fn with_list_timeout(&mut self, timeout: Duration) {
        self.processes.with_list_timeout(timeout);
    }

    pub(super) fn start_session(
        &self,
        request: AgentSessionStart,
    ) -> Result<AgentSession, RuntimeError> {
        if request.cancellation.is_cancelled() {
            return Err(RuntimeError::InvalidParams("session cancelled".to_string()));
        }

        let started = self.open_session(AcpSessionOpenRequest::Start(request))?;
        Ok(started.session)
    }

    pub(super) fn process_run(&self, agent_id: &str) -> AgentProcessRun {
        self.processes.process_run(agent_id)
    }

    pub(super) fn list_sessions(
        &self,
        request: AgentListSessionsRequest,
        process_operation: &std::sync::Mutex<()>,
    ) -> Result<AgentListSessionsResult, RuntimeError> {
        self.processes.list_sessions(
            request,
            self.auth_method_cache.preferred_method(),
            process_operation,
        )
    }

    pub(super) fn allows_passive_session_discovery(&self, agent_id: &str) -> bool {
        self.processes.allows_passive_session_discovery(agent_id)
    }

    pub(super) fn begin_probe(
        &self,
        agent_id: &str,
        wakes_agent: bool,
    ) -> Result<crate::agent::acp_agent_process_pool::PendingProbe, RuntimeError> {
        self.processes.begin_probe(agent_id, wakes_agent)
    }

    pub(super) fn wait_probe(
        &self,
        pending: crate::agent::acp_agent_process_pool::PendingProbe,
        timeout: Duration,
    ) -> Result<AgentProbeResult, RuntimeError> {
        self.processes.wait_probe(pending, timeout)
    }

    pub(super) fn authenticate(
        &self,
        request: AgentAuthenticateRequest,
    ) -> Result<AgentAuthenticateResult, RuntimeError> {
        let result = self.processes.authenticate(request)?;
        self.auth_method_cache
            .record_authenticated_method(result.method_id.clone());
        Ok(result)
    }

    pub(super) fn cancel_authentication(&self, agent_id: &str) {
        self.processes.cancel_authentication(agent_id);
    }

    pub(super) fn logout(&self, agent_id: &str) -> Result<(), RuntimeError> {
        self.processes.logout(agent_id)
    }

    pub(super) fn begin_account_limits_read(
        &self,
        agent_id: &str,
    ) -> Result<crate::agent::acp_agent_process_pool::AccountLimitsRead, RuntimeError> {
        self.processes.begin_account_limits_read(agent_id)
    }

    /// Ends this Agent's pooled process and every session attached to it.
    pub(super) fn shutdown_agent(&self, agent_id: &str) {
        self.processes.shutdown_agent(agent_id);
    }

    pub(super) fn load_session(
        &self,
        request: AgentSessionLoad,
    ) -> Result<AgentLoadedSession, RuntimeError> {
        if request.cancellation.is_cancelled() {
            return Err(RuntimeError::InvalidParams("session cancelled".to_string()));
        }

        let session = request.session_key();
        if self.sessions.contains(&session) {
            return self.sessions.load_session(&session, request);
        }

        let started = self.open_session(AcpSessionOpenRequest::Load(request))?;
        Ok(AgentLoadedSession {
            session: started.session,
            replayed_messages: started.replayed_messages,
            replayed_subagents: started.replayed_subagents,
        })
    }

    /// Reuses a live attachment without acquiring or replacing its Agent process.
    pub(super) fn snapshot_attached_session(
        &self,
        session: &AgentSessionKey,
    ) -> Option<Result<AgentSession, RuntimeError>> {
        self.sessions.snapshot_attached_session(session)
    }

    pub(super) fn resume_session(
        &self,
        request: AgentSessionResume,
    ) -> Result<AgentSession, RuntimeError> {
        let session = request.session_key();
        if let Some(snapshot) = self.snapshot_attached_session(&session) {
            return snapshot;
        }
        if request.cancellation.is_cancelled() {
            return Err(RuntimeError::InvalidParams("session cancelled".to_string()));
        }
        let started = self.open_session(AcpSessionOpenRequest::Resume(request))?;
        Ok(started.session)
    }

    pub(super) fn hold_session(&self, session: &AgentSessionKey) -> Option<AgentSessionHold> {
        self.sessions.hold_session(session)
    }

    pub(super) fn attach_session_event_sink(
        &self,
        session: &AgentSessionKey,
        sink: Arc<dyn AgentSessionEventSink>,
    ) -> Result<(), RuntimeError> {
        self.sessions.attach_session_event_sink(session, sink)
    }

    pub(super) fn set_session_config_option(
        &self,
        request: AgentSessionSetConfigOptionRequest,
    ) -> Result<ConfigOptionsCatalog, RuntimeError> {
        let session = request.session_key();
        let operation_id = request
            .diagnostic_operation_id
            .unwrap_or_else(|| format!("config-option-{}", uuid::Uuid::new_v4()));
        self.sessions
            .set_config_option(&session, request.config_id, request.value, operation_id)
    }

    pub(super) fn prompt(
        &self,
        prompt: AgentPrompt,
        sink: Arc<dyn AgentEventSink>,
    ) -> Result<AgentPromptOutcome, RuntimeError> {
        self.sessions.prompt(prompt, sink)
    }

    pub(super) fn steer(&self, prompt: AgentPrompt) -> Result<(), RuntimeError> {
        self.sessions.steer(prompt)
    }

    pub(super) fn stop_background_command(
        &self,
        session: &AgentSessionKey,
        command_id: &str,
    ) -> Result<(), RuntimeError> {
        self.sessions.stop_background_command(session, command_id)
    }

    pub(super) fn stop_subagent(
        &self,
        session: &AgentSessionKey,
        native_session_id: &str,
    ) -> Result<(), RuntimeError> {
        self.sessions.stop_subagent(session, native_session_id)
    }

    pub(super) fn cancel_session(&self, session: &AgentSessionKey) -> Result<(), RuntimeError> {
        self.sessions.cancel_session(session)
    }

    pub(super) fn close_session(&self, session: &AgentSessionKey) -> Result<(), RuntimeError> {
        self.sessions.close_session(session)
    }

    pub(super) fn fork_session(
        &self,
        request: AgentSessionFork,
    ) -> Result<AgentForkedSession, RuntimeError> {
        self.processes.fork_session(request)
    }

    pub(super) fn delete_session(&self, request: AgentSessionDelete) -> Result<(), RuntimeError> {
        if self.sessions.contains(&request.session_key()) {
            self.sessions.delete_session(request)
        } else {
            // Deletion addresses persisted Agent history; it must not require loading it.
            self.processes.delete_session(request)
        }
    }

    pub(super) fn take_shutdown_close_tasks(&self) -> Vec<Box<dyn FnOnce() + Send + 'static>> {
        self.sessions.take_shutdown_close_tasks()
    }

    fn open_session(
        &self,
        request: AcpSessionOpenRequest,
    ) -> Result<AcpStartedSession, RuntimeError> {
        let agent_id = request.agent_id().to_string();
        for attempt in 1..=MAX_SESSION_OPEN_ATTEMPTS {
            let (command_tx, command_rx) = tokio_mpsc::unbounded_channel();
            let (config_tx, config_rx) = tokio_mpsc::unbounded_channel();
            let (cancel_tx, cancel_rx) = tokio_mpsc::unbounded_channel();
            let (close_tx, close_rx) = tokio_mpsc::unbounded_channel();
            let (started_tx, started_rx) = mpsc::channel();
            let (snapshot_publisher, snapshot_reader) = session_snapshot_channel();
            let release = SessionRelease::default();
            let trace = Some(AcpTraceSession::new(
                self.trace_state.clone(),
                request.task_id(),
                request.operation_name(),
            ));
            let startup_cancellation = request.cancellation();
            let auth_method_id = self.auth_method_cache.preferred_method();
            let process_open = AcpAgentProcessOpen {
                request: request.clone(),
                command_rx,
                config_rx,
                cancel_rx,
                close_rx,
                started_tx,
                auth_method_id,
                trace,
                terminal_owner_id: AcpTerminalOwnerId::next(),
                session_idle: self.session_idle.subscribe(),
                snapshot: snapshot_publisher,
                release: release.clone(),
            };
            let process_session = self.processes.open_session(&agent_id, process_open)?;

            let started_result = match started_rx.recv_timeout(self.start_timeout) {
                Ok(result) => result.map_err(normalize_startup_error),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    crate::logging::warn(
                        "acp_session_start_timeout",
                        serde_json::json!({
                            "agent_id": agent_id,
                            "task_id": request.task_id(),
                            "operation": request.operation_name(),
                            "operation_id": process_session.lifetime.operation_id(),
                            "attempt": attempt,
                            "timeout_ms": self.start_timeout.as_millis(),
                        }),
                    );
                    startup_cancellation.cancel();
                    let _ = process_session.terminal_owner.close();
                    close_starting_session(&close_tx);
                    // The pool may retire a stuck process for retry, but must
                    // preserve other sessions sharing this connection.
                    self.processes.stop_session_process(
                        &agent_id,
                        &process_session,
                        ProcessStopReason::SessionStartTimeout,
                    );
                    Err(RuntimeError::NotReady(
                        "ACP session start timed out".to_string(),
                    ))
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    // A shared process can terminate after accepting this open
                    // request. Remove it immediately and retry once so a dead
                    // process cannot turn a transient switch into a hard failure.
                    let _ = process_session.terminal_owner.close();
                    self.processes.stop_session_process(
                        &agent_id,
                        &process_session,
                        ProcessStopReason::SessionStartProcessEnded,
                    );
                    if attempt < MAX_SESSION_OPEN_ATTEMPTS {
                        crate::logging::info(
                            "acp_session_start_retry",
                            serde_json::json!({
                                "operation": request.operation_name(),
                                "task_id": request.task_id(),
                                "agent_id": agent_id,
                                "attempt": attempt + 1,
                                "reason": "process_ended",
                            }),
                        );
                        continue;
                    }
                    Err(RuntimeError::NotReady(
                        "ACP session ended before startup completed".to_string(),
                    ))
                }
            };
            let started = match started_result {
                Ok(started) => started,
                Err(error) => {
                    let _ = process_session.terminal_owner.close();
                    return Err(error);
                }
            };

            let session_attachment = AttachedNativeSession::new(
                AttachedNativeSessionChannels {
                    command_tx,
                    config_tx,
                    cancel_tx,
                    close_tx,
                    snapshot: snapshot_reader,
                    release,
                },
                process_session.terminal_error,
                process_session.terminal_owner,
                process_session.lifetime,
            );
            self.sessions
                .insert_started_session(started.session.key(), session_attachment)?;

            return Ok(started);
        }
        unreachable!("ACP session open attempts are bounded")
    }
}

fn normalize_startup_error(error: RuntimeError) -> RuntimeError {
    match error {
        RuntimeError::Internal(message) => RuntimeError::NotReady(message),
        error => error,
    }
}

fn close_starting_session(
    close_tx: &tokio_mpsc::UnboundedSender<mpsc::Sender<Result<(), RuntimeError>>>,
) {
    let (reply_tx, reply_rx) = mpsc::channel();
    if close_tx.send(reply_tx).is_ok() {
        let _ = reply_rx.recv_timeout(Duration::from_secs(2));
    }
}
