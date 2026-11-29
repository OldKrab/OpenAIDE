use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use tokio::sync::mpsc as tokio_mpsc;

use crate::agent::acp_agent_process::{
    run_acp_agent_process, AcpAgentProcessControl, AcpAgentProcessInput, AcpAgentProcessList,
    AcpAgentProcessOpen,
};
use crate::agent::acp_early_exit_backoff::EarlyExitBackoff;
use crate::agent::acp_host_terminal_ownership::{AcpHostTerminalRegistry, AcpTerminalOwner};
use crate::agent::acp_npx_cache_repair::repair_after_early_exit;
use crate::agent::acp_process_diagnostics::process_exit_code;
use crate::agent::acp_process_lifetime::{
    AcpProcessLifetime, ProcessIdleTimeouts, ProcessOperation,
};
use crate::agent::acp_runtime_threading::block_on_new_runtime;
use crate::agent::attached_native_session::record_terminal_error;
use crate::agent::managed_acp_provisioner::{
    ManagedAcpProvisioner, ManagedAcpRuntime, PreparedManagedAcpLaunch,
};
use crate::agent::registry_handle::AgentRegistryHandle;
use crate::agent::{
    AgentAuthenticateRequest, AgentForkedSession, AgentListSessionsRequest, AgentProcessRun,
    AgentSecretResolver, AgentSessionDelete, AgentSessionFork,
};
use crate::logging;
use crate::protocol::errors::RuntimeError;
use crate::protocol::host::HostBridge;

const DEFAULT_LIST_TIMEOUT: Duration = Duration::from_secs(30);
const LIST_REPLY_TIMEOUT_GRACE: Duration = Duration::from_secs(1);
/// Outlasts the process's own bound on the request, so the process reports the timeout.
const ACCOUNT_LIMITS_REPLY_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a process that has not answered `initialize` survives request timeouts. A
/// first `npx -y` launch installs the Agent package before it can answer; stopping it
/// then kills npm mid-install and leaves a cache entry later launches cannot start.
const STARTUP_INSTALL_GRACE: Duration = Duration::from_secs(5 * 60);

/// Why App Server stops an Agent process; recorded so a stop can be traced to its cause.
#[derive(Clone, Copy)]
pub(super) enum ProcessStopReason {
    ProbeTimeout,
    SessionStartTimeout,
    SessionStartProcessEnded,
    AuthEnvironmentChanged,
    SignInRecheck,
    AuthFailed,
    AuthReconnect,
    AuthCancelled,
    Logout,
    AgentShutdown,
}

impl ProcessStopReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::ProbeTimeout => "probe_timeout",
            Self::SessionStartTimeout => "session_start_timeout",
            Self::SessionStartProcessEnded => "session_start_process_ended",
            Self::AuthEnvironmentChanged => "auth_environment_changed",
            Self::SignInRecheck => "sign_in_recheck",
            Self::AuthFailed => "auth_failed",
            Self::AuthReconnect => "auth_reconnect",
            Self::AuthCancelled => "auth_cancelled",
            Self::Logout => "logout",
            Self::AgentShutdown => "agent_shutdown",
        }
    }

    /// A request deadline, as opposed to an explicit user action or a process that ended.
    fn is_request_timeout(self) -> bool {
        matches!(self, Self::ProbeTimeout | Self::SessionStartTimeout)
    }
}

pub(super) struct AcpAgentProcessPool {
    registry: AgentRegistryHandle,
    host_bridge: HostBridge,
    processes: Arc<Mutex<HashMap<String, AcpAgentProcessClient>>>,
    idle_timeouts: tokio::sync::watch::Sender<ProcessIdleTimeouts>,
    auth_environments: Mutex<HashMap<String, AcpAuthEnvironment>>,
    list_timeout: Duration,
    startup_install_grace: Duration,
    early_exits: Arc<EarlyExitBackoff>,
    managed_provisioner: Option<ManagedAcpProvisioner>,
    /// Where a process's pushed Account Limits are recorded; absent in runtimes built without
    /// product state.
    account_limits: Option<crate::agent::status_cache::AgentStatusCache>,
}

/// An account limits read already sent to the Agent process. Holding the operation keeps the
/// process from retiring while its answer is awaited.
pub(super) struct AccountLimitsRead {
    reply_rx: std::sync::mpsc::Receiver<
        Result<Option<crate::agent::events::AgentAccountLimitsChange>, RuntimeError>,
    >,
    _operation: ProcessOperation,
}

impl AccountLimitsRead {
    pub(super) fn wait(
        self,
    ) -> Result<Option<crate::agent::events::AgentAccountLimitsChange>, RuntimeError> {
        self.reply_rx
            .recv_timeout(ACCOUNT_LIMITS_REPLY_TIMEOUT)
            .map_err(|_| {
                RuntimeError::NotReady("ACP account limits read did not answer".to_string())
            })?
    }
}

#[derive(Clone)]
struct AcpAuthEnvironment {
    env: HashMap<String, String>,
    secret_env: Vec<String>,
    secret_storage_agent_id: String,
    secret_resolver: Option<Arc<dyn AgentSecretResolver>>,
}

#[derive(Clone)]
struct AcpAgentProcessClient {
    open_tx: tokio_mpsc::UnboundedSender<AcpAgentProcessOpen>,
    list_tx: tokio_mpsc::UnboundedSender<AcpAgentProcessList>,
    control_tx: tokio_mpsc::UnboundedSender<AcpAgentProcessControl>,
    terminal_error: Arc<Mutex<Option<String>>>,
    terminal_registry: AcpHostTerminalRegistry,
    shutdown_tx: tokio::sync::watch::Sender<bool>,
    _runtime_lease: Option<Arc<std::fs::File>>,
    lifetime: AcpProcessLifetime,
}

pub(super) struct AcpAgentProcessSession {
    pub(super) lifetime: AcpProcessLifetime,
    _startup_operation: ProcessOperation,
    process: AcpAgentProcessClient,
    pub(super) terminal_error: Arc<Mutex<Option<String>>>,
    pub(super) terminal_owner: AcpTerminalOwner,
}

impl AcpAgentProcessPool {
    pub(super) fn new(registry: AgentRegistryHandle, host_bridge: HostBridge) -> Self {
        Self {
            registry,
            host_bridge,
            processes: Arc::default(),
            idle_timeouts: tokio::sync::watch::Sender::new(ProcessIdleTimeouts::default()),
            auth_environments: Mutex::new(HashMap::new()),
            list_timeout: DEFAULT_LIST_TIMEOUT,
            startup_install_grace: STARTUP_INSTALL_GRACE,
            early_exits: Arc::default(),
            managed_provisioner: None,
            account_limits: None,
        }
    }

    pub(super) fn with_account_limits(
        &mut self,
        statuses: crate::agent::status_cache::AgentStatusCache,
    ) {
        self.account_limits = Some(statuses);
    }

    pub(super) fn with_managed_provisioner(&mut self, provisioner: ManagedAcpProvisioner) {
        self.managed_provisioner = Some(provisioner);
    }

    /// Passive discovery must not start a managed install; only a user action does.
    pub(super) fn allows_passive_session_discovery(&self, agent_id: &str) -> bool {
        let Some(runtime) = ManagedAcpRuntime::for_agent(agent_id) else {
            return true;
        };
        self.managed_provisioner
            .as_ref()
            .is_none_or(|provisioner| provisioner.is_provisioned(runtime))
    }

    #[cfg(test)]
    pub(super) fn with_process_idle_timeouts(&mut self, short: Duration, long: Duration) {
        self.set_process_idle_timeouts(short, long);
    }

    /// Replaces retention for running and later processes alike.
    #[cfg(test)]
    pub(super) fn set_process_idle_timeouts(&self, short: Duration, long: Duration) {
        self.idle_timeouts
            .send_replace(ProcessIdleTimeouts { short, long });
    }

    #[cfg(test)]
    pub(super) fn with_startup_install_grace(&mut self, grace: Duration) {
        self.startup_install_grace = grace;
    }

    #[cfg(test)]
    pub(super) fn with_list_timeout(&mut self, timeout: Duration) {
        self.list_timeout = timeout;
    }

    pub(super) fn process_run(&self, agent_id: &str) -> AgentProcessRun {
        self.existing_process(agent_id)
            .map_or(AgentProcessRun::Stopped, |process| {
                AgentProcessRun::Running(process.lifetime.operation_id().to_string())
            })
    }

    pub(super) fn open_session(
        &self,
        agent_id: &str,
        mut open: AcpAgentProcessOpen,
    ) -> Result<AcpAgentProcessSession, RuntimeError> {
        if let Ok((process, operation)) = self.running_process(agent_id) {
            let owner_id = open.terminal_owner_id;
            match process.open_tx.send(open) {
                Ok(()) => {
                    return Ok(AcpAgentProcessSession {
                        lifetime: process.lifetime.clone(),
                        _startup_operation: operation,
                        process: process.clone(),
                        terminal_error: process.terminal_error.clone(),
                        terminal_owner: process.terminal_registry.owner(owner_id),
                    });
                }
                Err(error) => {
                    open = error.0;
                }
            }
            self.remove_process(agent_id);
        }

        let owner_id = open.terminal_owner_id;
        let (process, operation) = self.launch_process(agent_id, Some(open))?;
        Ok(AcpAgentProcessSession {
            lifetime: process.lifetime.clone(),
            _startup_operation: operation,
            process: process.clone(),
            terminal_error: process.terminal_error.clone(),
            terminal_owner: process.terminal_registry.owner(owner_id),
        })
    }

    pub(super) fn stop_session_process(
        &self,
        agent_id: &str,
        session: &AcpAgentProcessSession,
        reason: ProcessStopReason,
    ) {
        self.stop_process(agent_id, &session.process, reason);
    }

    pub(super) fn list_sessions(
        &self,
        request: AgentListSessionsRequest,
        preferred_auth_method_id: Option<String>,
        process_operation: &Mutex<()>,
    ) -> Result<crate::protocol::model::AgentListSessionsResult, RuntimeError> {
        let agent_id = request.agent_id.clone();
        let operation_id = request.operation_id.clone();
        let started_at = Instant::now();
        let mut attempts = 0;
        // The last attempt's dispatch timings, reported with the terminal event.
        let mut lock_wait_ms = 0;
        let mut dispatch_ms = 0;
        logging::info(
            "acp_session_list_started",
            serde_json::json!({
                "operation": "agent/list_sessions/page", "operation_id": operation_id,
                "agent_id": agent_id, "attempt": 1,
            }),
        );
        let result = (|| {
            for attempt in 1..=2 {
                attempts = attempt;
                // Serialize process launch/dispatch with lifecycle mutations, then release
                // before the reply. Independent history reads share one live Agent process.
                let queued_at = Instant::now();
                let dispatch = lock_listing_dispatch(process_operation, self.list_timeout)?;
                lock_wait_ms = queued_at.elapsed().as_millis();
                let dispatch_started = Instant::now();
                // Decided under the lifecycle gate, so a process that is still being
                // launched counts as running.
                let (process, _operation) = if request.wakes_agent {
                    self.get_or_launch_process(&agent_id)?
                } else {
                    self.running_process(&agent_id)?
                };
                let (reply_tx, reply_rx) = std::sync::mpsc::channel();
                let sent = process.list_tx.send(AcpAgentProcessList {
                    request: request.clone(),
                    preferred_auth_method_id: preferred_auth_method_id.clone(),
                    timeout: self.list_timeout,
                    reply_tx,
                });
                drop(dispatch);
                dispatch_ms = dispatch_started.elapsed().as_millis();
                if sent.is_err() {
                    self.remove_process_if_current(&agent_id, &process);
                    if attempt == 1 {
                        logging::info(
                            "acp_session_list_retry",
                            serde_json::json!({
                                "operation": "agent/list_sessions",
                                "operation_id": operation_id,
                                "agent_id": agent_id,
                                "attempt": 2,
                                "reason": "process_ended",
                            }),
                        );
                        continue;
                    }
                    return Err(RuntimeError::NotReady(
                        "ACP agent process ended before session listing".to_string(),
                    ));
                }
                match reply_rx
                    .recv_timeout(self.list_timeout.saturating_add(LIST_REPLY_TIMEOUT_GRACE))
                {
                    Ok(result) => return result,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        self.remove_process_if_current(&agent_id, &process);
                        if attempt == 1 {
                            logging::info(
                                "acp_session_list_retry",
                                serde_json::json!({
                                    "operation": "agent/list_sessions",
                                    "operation_id": operation_id,
                                    "agent_id": agent_id,
                                    "attempt": 2,
                                    "reason": "process_ended",
                                }),
                            );
                            continue;
                        }
                        return Err(RuntimeError::NotReady(
                            "ACP agent process ended during session listing".to_string(),
                        ));
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        // The async ACP request owns the listing deadline. This receiver is only a
                        // worker watchdog and must never terminate a process with live attachments.
                        return Err(RuntimeError::NotReady(
                            "ACP session listing timed out".to_string(),
                        ));
                    }
                }
            }
            unreachable!("ACP session listing attempts are bounded")
        })();
        let fields = serde_json::json!({
            "operation": "agent/list_sessions/page", "operation_id": operation_id,
            "agent_id": agent_id, "attempt": attempts,
            "outcome": match &result {
                Ok(_) => "completed",
                Err(RuntimeError::AgentStopped(_)) => "skipped",
                Err(_) => "failed",
            },
            "duration_ms": started_at.elapsed().as_millis(),
            "lock_wait_ms": lock_wait_ms, "dispatch_ms": dispatch_ms,
            "error_kind": result.as_ref().err().map(RuntimeError::reason),
        });
        if matches!(result, Ok(_) | Err(RuntimeError::AgentStopped(_))) {
            logging::info("acp_session_list_completed", fields);
        } else {
            logging::warn("acp_session_list_failed", fields);
        }
        result
    }

    pub(super) fn fork_session(
        &self,
        request: AgentSessionFork,
    ) -> Result<AgentForkedSession, RuntimeError> {
        let (process, _operation) = self.get_or_launch_process(&request.agent_id)?;
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        process
            .control_tx
            .send(AcpAgentProcessControl::Fork { request, reply_tx })
            .map_err(|_| {
                RuntimeError::NotReady("ACP agent process ended before session fork".to_string())
            })?;
        reply_rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .map_err(|_| RuntimeError::NotReady("ACP session fork timed out".to_string()))?
    }

    pub(super) fn delete_session(&self, request: AgentSessionDelete) -> Result<(), RuntimeError> {
        let (process, _operation) = self.get_or_launch_process(&request.agent_id)?;
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        process
            .control_tx
            .send(AcpAgentProcessControl::Delete { request, reply_tx })
            .map_err(|_| {
                RuntimeError::NotReady("ACP process ended before session deletion".to_string())
            })?;
        // Never replay a mutation after losing its reply: the Agent may have applied it.
        reply_rx
            .recv_timeout(Duration::from_secs(31))
            .map_err(|_| {
                RuntimeError::OutcomeUnknown(
                    "Session deletion outcome is unknown; retry explicitly".to_string(),
                )
            })?
    }

    pub(super) fn probe(
        &self,
        agent_id: &str,
        timeout: std::time::Duration,
    ) -> Result<crate::protocol::model::AgentProbeResult, RuntimeError> {
        let (process, _operation) = self.get_or_launch_process(agent_id)?;
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        process
            .control_tx
            .send(AcpAgentProcessControl::Probe {
                agent_id: agent_id.to_string(),
                reply_tx,
            })
            .map_err(|_| {
                RuntimeError::NotReady("ACP agent process ended before probe".to_string())
            })?;
        match reply_rx.recv_timeout(timeout) {
            Ok(result) => result,
            Err(_) => {
                self.stop_process(agent_id, &process, ProcessStopReason::ProbeTimeout);
                Err(RuntimeError::NotReady(
                    "ACP Agent probe timed out".to_string(),
                ))
            }
        }
    }

    pub(super) fn authenticate(
        &self,
        request: AgentAuthenticateRequest,
    ) -> Result<crate::protocol::model::AgentAuthenticateResult, RuntimeError> {
        let agent_id = request.agent_id.clone();
        let has_auth_environment = request.secret_storage_agent_id.is_some();
        let auth_environment =
            request
                .secret_storage_agent_id
                .clone()
                .map(|storage_id| AcpAuthEnvironment {
                    env: request.env.clone(),
                    secret_env: request.secret_env.clone(),
                    secret_storage_agent_id: storage_id,
                    secret_resolver: request.secret_resolver.clone(),
                });
        let previous_environment = if let Some(environment) = auth_environment {
            let previous = self
                .auth_environments
                .lock()
                .expect("ACP auth environment registry poisoned")
                .insert(agent_id.clone(), environment);
            if let Some(process) = self.existing_process(&agent_id) {
                self.stop_process(
                    &agent_id,
                    &process,
                    ProcessStopReason::AuthEnvironmentChanged,
                );
            }
            previous
        } else {
            None
        };
        if request.recheck_sign_in && !has_auth_environment {
            if let Some(process) = self.existing_process(&agent_id) {
                self.stop_process(&agent_id, &process, ProcessStopReason::SignInRecheck);
            }
        }
        let (process, _operation) = match self.get_or_launch_process(&request.agent_id) {
            Ok(process) => process,
            Err(error) => {
                if has_auth_environment {
                    self.restore_auth_environment(&agent_id, previous_environment);
                }
                return Err(error);
            }
        };
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        process
            .control_tx
            .send(AcpAgentProcessControl::Authenticate { request, reply_tx })
            .map_err(|_| {
                RuntimeError::NotReady("ACP agent process ended before authentication".to_string())
            })?;
        let result = reply_rx.recv().map_err(|_| {
            RuntimeError::NotReady("ACP agent process ended during authentication".to_string())
        })?;
        if result.is_err() && has_auth_environment {
            self.restore_auth_environment(&agent_id, previous_environment);
            if let Some(process) = self.existing_process(&agent_id) {
                self.stop_process(&agent_id, &process, ProcessStopReason::AuthFailed);
            }
        }
        let (result, reconnect) = result?;
        if reconnect {
            self.stop_process(&agent_id, &process, ProcessStopReason::AuthReconnect);
            self.probe(&agent_id, Duration::from_secs(30))?;
        }
        Ok(result)
    }

    fn restore_auth_environment(&self, agent_id: &str, previous: Option<AcpAuthEnvironment>) {
        let mut environments = self
            .auth_environments
            .lock()
            .expect("ACP auth environment registry poisoned");
        match previous {
            Some(previous) => {
                environments.insert(agent_id.to_string(), previous);
            }
            None => {
                environments.remove(agent_id);
            }
        }
    }

    fn existing_process(&self, agent_id: &str) -> Option<AcpAgentProcessClient> {
        self.processes
            .lock()
            .expect("ACP process registry poisoned")
            .get(agent_id)
            .filter(|process| !process.lifetime.is_stopping() && !process.open_tx.is_closed())
            .cloned()
    }

    fn remove_process(&self, agent_id: &str) {
        self.processes
            .lock()
            .expect("ACP process registry poisoned")
            .remove(agent_id);
    }

    /// A failed client must not evict a replacement installed by another caller.
    fn remove_process_if_current(&self, agent_id: &str, process: &AcpAgentProcessClient) -> bool {
        let mut processes = self
            .processes
            .lock()
            .expect("ACP process registry poisoned");
        let is_current = processes
            .get(agent_id)
            .is_some_and(|current| current.list_tx.same_channel(&process.list_tx));
        if is_current {
            processes.remove(agent_id);
        }
        is_current
    }

    pub(super) fn cancel_authentication(&self, agent_id: &str) {
        if let Some(process) = self.existing_process(agent_id) {
            self.stop_process(agent_id, &process, ProcessStopReason::AuthCancelled);
        }
    }

    pub(super) fn logout(&self, agent_id: &str) -> Result<(), RuntimeError> {
        let (process, _operation) = self.get_or_launch_process(agent_id)?;
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        process
            .control_tx
            .send(AcpAgentProcessControl::Logout {
                agent_id: agent_id.to_string(),
                reply_tx,
            })
            .map_err(|_| {
                RuntimeError::NotReady("ACP agent process ended before logout".to_string())
            })?;
        let result = reply_rx.recv().map_err(|_| {
            RuntimeError::NotReady("ACP agent process ended during logout".to_string())
        })?;
        if result.is_ok() {
            self.auth_environments
                .lock()
                .expect("ACP auth environment registry poisoned")
                .remove(agent_id);
            self.stop_process(agent_id, &process, ProcessStopReason::Logout);
        }
        result
    }

    /// Sends the read to this Agent's process, launching one when none is alive.
    pub(super) fn begin_account_limits_read(
        &self,
        agent_id: &str,
    ) -> Result<AccountLimitsRead, RuntimeError> {
        let (process, operation) = self.running_process(agent_id)?;
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        process
            .control_tx
            .send(AcpAgentProcessControl::ReadAccountLimits {
                agent_id: agent_id.to_string(),
                reply_tx,
            })
            .map_err(|_| {
                RuntimeError::NotReady(
                    "ACP agent process ended before account limits read".to_string(),
                )
            })?;
        Ok(AccountLimitsRead {
            reply_rx,
            _operation: operation,
        })
    }

    /// A request timeout leaves a process that has not answered `initialize` running for
    /// the startup install grace: the caller still fails, and a retry reuses the process
    /// once its launcher finishes installing. Explicit stops always apply.
    fn stop_process(
        &self,
        agent_id: &str,
        process: &AcpAgentProcessClient,
        reason: ProcessStopReason,
    ) {
        let initialized = process.lifetime.is_initialized();
        let age = process.lifetime.age();
        let deferred =
            reason.is_request_timeout() && !initialized && age < self.startup_install_grace;
        let stopped = !deferred && self.remove_process_if_current(agent_id, process);
        if stopped {
            let _ = process.shutdown_tx.send(true);
        }
        logging::info(
            if deferred {
                "acp_agent_process_stop_deferred"
            } else {
                "acp_agent_process_stop_requested"
            },
            serde_json::json!({
                "operation": "agent/process_lifetime",
                "operation_id": process.lifetime.operation_id(),
                "agent_id": agent_id,
                "stop_reason": reason.as_str(),
                "initialized": initialized,
                "process_age_ms": age.as_millis(),
                "stopped": stopped,
            }),
        );
    }

    /// Stops the pooled process for one Agent so a later launch is a new process.
    /// A missing process already satisfies the request.
    pub(super) fn shutdown_agent(&self, agent_id: &str) {
        self.early_exits.clear(agent_id);
        if let Some(process) = self.existing_process(agent_id) {
            self.stop_process(agent_id, &process, ProcessStopReason::AgentShutdown);
        }
    }

    fn get_or_launch_process(
        &self,
        agent_id: &str,
    ) -> Result<(AcpAgentProcessClient, ProcessOperation), RuntimeError> {
        match self.running_process(agent_id) {
            Err(RuntimeError::AgentStopped(_)) => self.launch_process(agent_id, None),
            running => running,
        }
    }

    /// The Agent's current process, held for the caller. Reads that must not start an
    /// Agent use this instead of `get_or_launch_process`.
    fn running_process(
        &self,
        agent_id: &str,
    ) -> Result<(AcpAgentProcessClient, ProcessOperation), RuntimeError> {
        self.existing_process(agent_id)
            .and_then(|process| {
                let operation = process.lifetime.acquire()?;
                Some((process, operation))
            })
            .ok_or_else(|| RuntimeError::AgentStopped(agent_id.to_string()))
    }

    fn launch_process(
        &self,
        agent_id: &str,
        first_open: Option<AcpAgentProcessOpen>,
    ) -> Result<(AcpAgentProcessClient, ProcessOperation), RuntimeError> {
        self.early_exits.admit(agent_id, Instant::now())?;
        let config = self.registry.require_acp_config(agent_id)?;
        // Resolve the managed installation from the declared launch before the auth
        // environment replaces the Agent identity with its secret storage identity.
        let prepared = match &self.managed_provisioner {
            Some(provisioner) => provisioner.prepare(config)?,
            None => PreparedManagedAcpLaunch {
                config,
                lease: None,
            },
        };
        let mut config = prepared.config;
        let mut secret_resolver = None;
        if let Some(auth) = self
            .auth_environments
            .lock()
            .expect("ACP auth environment registry poisoned")
            .get(agent_id)
            .cloned()
        {
            config.env.extend(auth.env);
            config.secret_env = auth.secret_env;
            // Secret storage is namespaced by Agent identity and auth method. The
            // launch identity remains the process-pool key, not this lookup key.
            config.agent_id = auth.secret_storage_agent_id;
            secret_resolver = auth.secret_resolver;
        }
        config.ensure_command_available()?;
        let host_bridge = self.host_bridge.clone();
        let terminal_registry = AcpHostTerminalRegistry::new(host_bridge.clone());
        let (open_tx, open_rx) = tokio_mpsc::unbounded_channel();
        let (list_tx, list_rx) = tokio_mpsc::unbounded_channel();
        let (control_tx, control_rx) = tokio_mpsc::unbounded_channel();
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        let terminal_error = Arc::new(Mutex::new(None));
        let lifetime = AcpProcessLifetime::following(self.idle_timeouts.subscribe());
        let operation = lifetime.acquire().expect("new process admits startup");
        let process = AcpAgentProcessClient {
            open_tx: open_tx.clone(),
            list_tx: list_tx.clone(),
            control_tx: control_tx.clone(),
            terminal_error: terminal_error.clone(),
            terminal_registry: terminal_registry.clone(),
            shutdown_tx,
            _runtime_lease: prepared.lease.clone(),
            lifetime: lifetime.clone(),
        };
        self.processes
            .lock()
            .expect("ACP process registry poisoned")
            .insert(agent_id.to_string(), process.clone());

        let agent_reports = self
            .account_limits
            .as_ref()
            .map(|statuses| statuses.report_recorder(agent_id));
        let worker_agent_id = agent_id.to_string();
        let worker_terminal_error = terminal_error.clone();
        let launcher_kind = if prepared.lease.is_some() {
            "managed_package"
        } else {
            "configured_command"
        };
        let worker_runtime_lease = prepared.lease;
        let processes = Arc::downgrade(&self.processes);
        let launch_config = config.clone();
        let early_exits = self.early_exits.clone();
        thread::spawn(move || {
            let _runtime_lease = worker_runtime_lease;
            let result = block_on_new_runtime(run_acp_agent_process(AcpAgentProcessInput {
                config,
                launcher_kind,
                first_open,
                open_rx,
                list_rx,
                control_rx,
                shutdown_rx,
                host_bridge,
                terminal_registry,
                secret_resolver,
                lifetime: lifetime.clone(),
                agent_reports,
            }))
            .and_then(|result| result);
            // Remove only this generation; a concurrent demand may already have replaced it.
            if let Some(processes) = processes.upgrade() {
                let mut processes = processes.lock().expect("ACP process registry poisoned");
                if processes
                    .get(&worker_agent_id)
                    .is_some_and(|process| process.lifetime.same_process(&lifetime))
                {
                    processes.remove(&worker_agent_id);
                }
            }
            if lifetime.is_initialized() {
                early_exits.clear(&worker_agent_id);
            }
            if let Err(error) = result {
                record_terminal_error(&worker_terminal_error, &error);
                let exit_code = process_exit_code(&error);
                let initialized = lifetime.is_initialized();
                logging::warn(
                    "acp_agent_process_ended",
                    serde_json::json!({
                        "operation": "agent/process_lifetime",
                        "operation_id": lifetime.operation_id(),
                        "agent_id": worker_agent_id,
                        "error_kind": error.reason(),
                        "exit_code": exit_code,
                        "initialized": initialized,
                        "process_age_ms": lifetime.age().as_millis(),
                    }),
                );
                if exit_code.is_some() && !initialized {
                    early_exits.record_exit(&worker_agent_id, Instant::now());
                    repair_after_early_exit(
                        &worker_agent_id,
                        &launch_config,
                        lifetime.operation_id(),
                    );
                }
            }
        });
        drop(open_tx);
        drop(list_tx);
        drop(control_tx);
        Ok((process, operation))
    }
}

/// User authentication can hold the lifecycle gate indefinitely; passive discovery
/// must settle within its own deadline so Navigation can expose a retry.
fn lock_listing_dispatch(
    gate: &Mutex<()>,
    timeout: Duration,
) -> Result<std::sync::MutexGuard<'_, ()>, RuntimeError> {
    let started = Instant::now();
    loop {
        match gate.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Err(RuntimeError::Internal(
                    "ACP Agent process operation lock poisoned".into(),
                ))
            }
            Err(std::sync::TryLockError::WouldBlock) if started.elapsed() < timeout => {
                thread::sleep(
                    Duration::from_millis(10).min(timeout.saturating_sub(started.elapsed())),
                );
            }
            Err(_) => {
                return Err(RuntimeError::NotReady(
                    "Agent is busy; retry history refresh".into(),
                ))
            }
        }
    }
}

#[cfg(test)]
#[path = "acp_agent_process_pool_tests.rs"]
mod tests;
