use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use openaide_app_server_protocol::snapshot::{
    AgentAccountLimits, AgentCapabilities, AgentSetupReason, AgentSignInFlow, AgentSignInPhase,
    AgentStatus,
};
use serde_json::json;

use crate::agent::account_limits::{apply_account_limits_change, worst_status_name};
use crate::agent::events::AgentAccountLimitsChange;
use crate::logging;
use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{AgentAuthMethodSummary, AgentProbeResult};

/// In-memory truth for one Agent's status and its Sign-in Flow. `sign_in` is the only
/// representation of a running or failed sign-in; clients never keep their own copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentStatusSnapshot {
    pub(crate) status: AgentStatus,
    pub(crate) setup_reason: Option<AgentSetupReason>,
    pub(crate) capabilities: AgentCapabilities,
    pub(crate) auth_methods: Vec<AgentAuthMethodSummary>,
    pub(crate) logout_supported: bool,
    pub(crate) sign_in: Option<AgentSignInFlow>,
    pub(crate) status_before_authentication: Option<AgentStatus>,
}

impl Default for AgentStatusSnapshot {
    fn default() -> Self {
        Self {
            status: AgentStatus::Disconnected,
            setup_reason: None,
            capabilities: AgentCapabilities::default(),
            auth_methods: Vec::new(),
            logout_supported: false,
            sign_in: None,
            status_before_authentication: None,
        }
    }
}

impl AgentStatusSnapshot {
    /// Method id of the flow currently running (not a failed leftover).
    pub(crate) fn running_sign_in_method_id(&self) -> Option<&str> {
        self.sign_in
            .as_ref()
            .filter(|flow| flow.phase != AgentSignInPhase::Failed)
            .map(|flow| flow.method_id.as_str())
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct AgentStatusCache {
    entries: Arc<Mutex<HashMap<String, AgentStatusSnapshot>>>,
    /// Kept beside the status entries because probes and session outcomes replace a whole
    /// status snapshot, while account limits only change when the Agent reports them.
    account_limits: Arc<Mutex<HashMap<String, AgentAccountLimits>>>,
    account_limit_reads: Arc<Mutex<AccountLimitReads>>,
    /// Agents whose process reported that it holds no credentials. Kept apart from the
    /// status entries because a successful probe or session says nothing about sign-in:
    /// many Agents open sessions signed out and refuse only the prompt.
    reported_signed_out: Arc<Mutex<HashSet<String>>>,
    updates: Option<mpsc::Sender<()>>,
    integrations:
        Arc<Mutex<HashMap<String, openaide_app_server_protocol::snapshot::AgentIntegrationUpdate>>>,
    check_finished: Arc<Condvar>,
    updater: Arc<Mutex<Weak<super::managed_acp_provisioner::ManagedAcpProvisioner>>>,
}

/// When each Agent's limits were last read or asked for, so on-demand reads stay rare.
#[derive(Debug, Default)]
struct AccountLimitReads {
    last: HashMap<String, Instant>,
    /// Agents whose process refused the read; asking again cannot succeed in this run.
    unsupported: HashSet<String>,
}

/// Records what one Agent process reports about itself (limits, sign-in) under the Agent's
/// catalog identity, which the process's own launch configuration does not always carry.
#[derive(Debug, Clone)]
pub(crate) struct AgentReportRecorder {
    statuses: AgentStatusCache,
    agent_id: String,
    /// This process's latest sign-in report. Scoped to one process, unlike the cache entry, so
    /// a sign-in that relaunched the process waits for the new process's own report.
    sign_in: Arc<tokio::sync::watch::Sender<Option<bool>>>,
}

impl AgentReportRecorder {
    pub(crate) fn record(&self, change: AgentAccountLimitsChange) {
        self.statuses.record_account_limits(&self.agent_id, change);
    }

    pub(crate) fn record_signed_in(&self, signed_in: bool) {
        self.statuses
            .record_reported_sign_in(&self.agent_id, signed_in);
        self.sign_in.send_replace(Some(signed_in));
    }

    /// Follows this process's sign-in reports; `None` until the process reports.
    pub(crate) fn sign_in_reports(&self) -> tokio::sync::watch::Receiver<Option<bool>> {
        self.sign_in.subscribe()
    }
}

pub(crate) type AgentStatusUpdateReceiver = mpsc::Receiver<()>;

impl AgentStatusCache {
    pub(crate) fn channel() -> (Self, AgentStatusUpdateReceiver) {
        let (sender, receiver) = mpsc::channel();
        (
            Self {
                entries: Arc::default(),
                account_limits: Arc::default(),
                account_limit_reads: Arc::default(),
                reported_signed_out: Arc::default(),
                updates: Some(sender),
                ..Default::default()
            },
            receiver,
        )
    }
    pub(super) fn register_updater(
        &self,
        updater: std::sync::Weak<super::managed_acp_provisioner::ManagedAcpProvisioner>,
    ) {
        *self.updater.lock().unwrap() = updater;
    }

    pub(super) fn updater(
        &self,
    ) -> Option<Arc<super::managed_acp_provisioner::ManagedAcpProvisioner>> {
        self.updater.lock().unwrap().upgrade()
    }

    pub(crate) fn integration(
        &self,
        id: &str,
    ) -> Option<openaide_app_server_protocol::snapshot::AgentIntegrationUpdate> {
        self.integrations.lock().unwrap().get(id).cloned()
    }

    /// Explicit first use joins a check already in flight before choosing a
    /// baseline. Background and manual callers never block on this condition.
    pub(super) fn wait_for_check(&self, id: &str, timeout: Duration) -> bool {
        let (entries, _) = self
            .check_finished
            .wait_timeout_while(self.integrations.lock().unwrap(), timeout, |all| {
                all.get(id).is_some_and(|info| info.checking)
            })
            .unwrap();
        !entries.get(id).is_some_and(|info| info.checking)
    }

    pub(super) fn claim_check(&self, id: &str) -> bool {
        let mut claimed = false;
        self.update_integration(id, |info| {
            if !info.checking {
                info.checking = true;
                claimed = true;
            }
        });
        claimed
    }

    pub(super) fn update_integration(
        &self,
        id: &str,
        change: impl FnOnce(&mut openaide_app_server_protocol::snapshot::AgentIntegrationUpdate),
    ) {
        let mut entries = self.integrations.lock().unwrap();
        let previous = entries.get(id).cloned();
        let current = entries.entry(id.to_owned()).or_insert_with(|| {
            openaide_app_server_protocol::snapshot::AgentIntegrationUpdate {
                runtime_version: String::new(),
                checking: false,
                failed: false,
                minimum_open_aide_version: None,
            }
        });
        change(current);
        if !current.checking && previous.as_ref().is_some_and(|info| info.checking) {
            self.check_finished.notify_all();
        }
        if previous.as_ref() != Some(current) {
            drop(entries);
            self.notify();
        }
    }

    pub(crate) fn record_connected(&self, agent_id: &str) {
        let mut entries = self.entries.lock().expect("agent status cache poisoned");
        let snapshot = entries.entry(agent_id.to_string()).or_default();
        if snapshot.status == AgentStatus::Authenticating {
            return;
        }
        if snapshot.status == AgentStatus::Connected {
            return;
        }
        // A session that opened does not overrule the Agent's own report that it is signed out.
        if snapshot.status == AgentStatus::AuthRequired && self.reported_signed_out(agent_id) {
            return;
        }
        snapshot.status = AgentStatus::Connected;
        snapshot.setup_reason = None;
        drop(entries);
        self.notify();
    }

    /// Applies the Agent's own report of whether it holds credentials. Signed out asks for
    /// sign-in before any prompt is refused; signed in ends a sign-in request that a login
    /// made outside OpenAIDE has already satisfied.
    pub(crate) fn record_reported_sign_in(&self, agent_id: &str, signed_in: bool) {
        let changed = {
            let mut reported = self
                .reported_signed_out
                .lock()
                .expect("agent sign-in reports poisoned");
            if signed_in {
                reported.remove(agent_id)
            } else {
                reported.insert(agent_id.to_string())
            }
        };
        logging::info(
            "agent_sign_in_reported",
            json!({ "agent_id": agent_id, "signed_in": signed_in, "changed": changed }),
        );
        if !signed_in {
            self.record_error(
                agent_id,
                &RuntimeError::AuthRequired("Agent reported no credentials".to_string()),
                None,
            );
            return;
        }
        let mut entries = self.entries.lock().expect("agent status cache poisoned");
        let snapshot = entries.entry(agent_id.to_string()).or_default();
        if snapshot.status != AgentStatus::AuthRequired {
            return;
        }
        snapshot.status = AgentStatus::Connected;
        snapshot.setup_reason = None;
        drop(entries);
        self.notify();
    }

    /// Drops the Agent's signed-out report before an explicit re-check or after a sign-in
    /// OpenAIDE ran itself. A still signed-out Agent is found again by its next report or
    /// refused prompt.
    pub(crate) fn forget_reported_sign_out(&self, agent_id: &str) {
        self.reported_signed_out
            .lock()
            .expect("agent sign-in reports poisoned")
            .remove(agent_id);
    }

    pub(crate) fn reported_signed_out(&self, agent_id: &str) -> bool {
        self.reported_signed_out
            .lock()
            .expect("agent sign-in reports poisoned")
            .contains(agent_id)
    }

    /// Publishes the shared prerequisite without treating it as Agent process launch.
    pub(crate) fn begin_installation(&self, agent_id: &str) -> AgentStatus {
        let mut entries = self.entries.lock().expect("agent status cache poisoned");
        let snapshot = entries.entry(agent_id.to_string()).or_default();
        let previous = snapshot.status;
        snapshot.status = AgentStatus::Installing;
        drop(entries);
        self.notify();
        previous
    }

    pub(crate) fn complete_installation(&self, agent_id: &str, previous: AgentStatus) {
        let mut entries = self.entries.lock().expect("agent status cache poisoned");
        let snapshot = entries.entry(agent_id.to_string()).or_default();
        snapshot.status = if previous == AgentStatus::Authenticating {
            AgentStatus::Authenticating
        } else {
            AgentStatus::Launching
        };
        drop(entries);
        self.notify();
    }

    pub(crate) fn record_launching(&self, agent_id: &str) {
        let mut entries = self.entries.lock().expect("agent status cache poisoned");
        let snapshot = entries.entry(agent_id.to_string()).or_default();
        if snapshot.status != AgentStatus::Authenticating {
            snapshot.status = AgentStatus::Launching;
        }
        drop(entries);
        self.notify();
    }

    /// Enriches a failed session observation with Initialize's sign-in choices
    /// without publishing its Ready handshake as a successful session outcome.
    pub(crate) fn record_session_error(
        &self,
        agent_id: &str,
        error: &RuntimeError,
        probe: Option<&AgentProbeResult>,
    ) {
        if !session_error_updates_agent_status(error) {
            return;
        }
        self.record_error(agent_id, error, probe);
    }

    pub(crate) fn record_probe_success(&self, result: &AgentProbeResult) {
        // Initialize answers for a signed-out process too, and its sign-in report can
        // arrive before this result does.
        let status = if self.reported_signed_out(&result.agent_id) {
            AgentStatus::AuthRequired
        } else {
            AgentStatus::Connected
        };
        self.record(
            result.agent_id.clone(),
            AgentStatusSnapshot {
                status,
                setup_reason: None,
                capabilities: capabilities_from_probe(result),
                auth_methods: result.auth_methods.clone(),
                logout_supported: result.logout_supported,
                sign_in: None,
                status_before_authentication: None,
            },
        );
    }

    pub(crate) fn record_probe_error(&self, agent_id: &str, error: &RuntimeError) {
        self.record_error(agent_id, error, None);
    }

    fn record_error(&self, agent_id: &str, error: &RuntimeError, probe: Option<&AgentProbeResult>) {
        let mut entries = self.entries.lock().expect("agent status cache poisoned");
        let previous = entries.entry(agent_id.to_string()).or_default();
        // Passive work may finish after Sign-in starts. Only the flow's own
        // completion/cancellation may release its status and continuation data.
        if previous.status == AgentStatus::Authenticating {
            return;
        }
        let snapshot = AgentStatusSnapshot {
            status: status_from_probe_error(error),
            setup_reason: setup_reason_from_probe_error(error),
            capabilities: AgentCapabilities::default(),
            // ACP Authentication Methods are available choices, not proof of current
            // authentication. Keep the last advertised choices actionable during recovery.
            auth_methods: probe
                .map(|probe| &probe.auth_methods)
                .unwrap_or(&previous.auth_methods)
                .clone(),
            logout_supported: probe
                .map_or(previous.logout_supported, |probe| probe.logout_supported),
            // A probe failure explains the Agent, not the user's last sign-in attempt.
            sign_in: previous
                .sign_in
                .clone()
                .filter(|flow| flow.phase == AgentSignInPhase::Failed),
            status_before_authentication: None,
        };
        if *previous == snapshot {
            return;
        }
        *previous = snapshot;
        drop(entries);
        self.notify();
    }

    pub(crate) fn account_limits(&self, agent_id: &str) -> Option<AgentAccountLimits> {
        self.account_limits
            .lock()
            .expect("agent account limits poisoned")
            .get(agent_id)
            .cloned()
    }

    /// Applies one Agent report and publishes only when the visible value changed, so a turn
    /// that leaves usage where it was does not wake every client.
    pub(crate) fn record_account_limits(&self, agent_id: &str, change: AgentAccountLimitsChange) {
        let source = match &change {
            AgentAccountLimitsChange::Usage { .. } => "usage",
            AgentAccountLimitsChange::Signal { .. } => "signal",
        };
        if source == "usage" {
            // A full reading is fresh even when it changes nothing.
            self.account_limit_reads
                .lock()
                .expect("agent account limit reads poisoned")
                .last
                .insert(agent_id.to_string(), Instant::now());
        }
        let mut limits = self
            .account_limits
            .lock()
            .expect("agent account limits poisoned");
        let previous = limits.get(agent_id);
        let next = apply_account_limits_change(previous, change);
        if previous == next.as_ref() {
            return;
        }
        logging::info(
            "agent_account_limits_changed",
            json!({
                "agent_id": agent_id,
                "source": source,
                "previous_status": worst_status_name(previous),
                "status": worst_status_name(next.as_ref()),
                "window_count": next.as_ref().map_or(0, |limits| limits.windows.len()),
            }),
        );
        match next {
            Some(next) => limits.insert(agent_id.to_string(), next),
            None => limits.remove(agent_id),
        };
        drop(limits);
        self.notify();
    }

    pub(crate) fn report_recorder(&self, agent_id: &str) -> AgentReportRecorder {
        AgentReportRecorder {
            statuses: self.clone(),
            agent_id: agent_id.to_string(),
            sign_in: Arc::new(tokio::sync::watch::channel(None).0),
        }
    }

    /// Claims the next on-demand read. False while a reading or an attempt is younger than
    /// `min_interval`, which also keeps overlapping callers down to one read.
    pub(crate) fn claim_account_limits_read(&self, agent_id: &str, min_interval: Duration) -> bool {
        let mut reads = self
            .account_limit_reads
            .lock()
            .expect("agent account limit reads poisoned");
        if reads.unsupported.contains(agent_id) {
            return false;
        }
        let now = Instant::now();
        if reads
            .last
            .get(agent_id)
            .is_some_and(|last| now.duration_since(*last) < min_interval)
        {
            return false;
        }
        reads.last.insert(agent_id.to_string(), now);
        true
    }

    pub(crate) fn record_account_limits_unsupported(&self, agent_id: &str) {
        self.account_limit_reads
            .lock()
            .expect("agent account limit reads poisoned")
            .unsupported
            .insert(agent_id.to_string());
    }

    /// The limits describe the signed-in account, so they end with it.
    fn forget_account_limits(&self, agent_id: &str) -> bool {
        {
            let mut reads = self
                .account_limit_reads
                .lock()
                .expect("agent account limit reads poisoned");
            reads.last.remove(agent_id);
            reads.unsupported.remove(agent_id);
        }
        self.account_limits
            .lock()
            .expect("agent account limits poisoned")
            .remove(agent_id)
            .is_some()
    }

    pub(crate) fn snapshot(&self, agent_id: &str) -> AgentStatusSnapshot {
        self.entries
            .lock()
            .expect("agent status cache poisoned")
            .get(agent_id)
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn begin_authentication(
        &self,
        agent_id: &str,
        method_id: &str,
        continuing: bool,
    ) -> Result<(), RuntimeError> {
        let mut entries = self.entries.lock().expect("agent status cache poisoned");
        let snapshot = entries.entry(agent_id.to_string()).or_default();
        if snapshot.status == AgentStatus::Authenticating {
            if continuing && snapshot.running_sign_in_method_id() == Some(method_id) {
                return Ok(());
            }
            return Err(RuntimeError::Conflict(format!(
                "Authentication is already in progress for Agent {agent_id}"
            )));
        }
        snapshot.status_before_authentication = Some(snapshot.status);
        snapshot.status = AgentStatus::Authenticating;
        snapshot.sign_in = Some(AgentSignInFlow {
            method_id: method_id.to_string(),
            phase: AgentSignInPhase::Starting,
            url: None,
            hint: None,
            failure: None,
        });
        drop(entries);
        self.notify();
        Ok(())
    }

    /// The Agent asked the user to open `url` (with an optional hint such as a device code).
    /// Ignored unless a flow is running: a late URL from a cancelled flow must not resurrect it.
    pub(crate) fn record_sign_in_awaiting_user(
        &self,
        agent_id: &str,
        url: String,
        hint: Option<String>,
    ) -> bool {
        self.update_running_flow(agent_id, |flow| {
            flow.phase = AgentSignInPhase::AwaitingUser;
            flow.url = Some(url);
            flow.hint = hint;
        })
    }

    /// A terminal-kind method opened its terminal and waits for the user's confirmation.
    pub(crate) fn record_sign_in_awaiting_terminal(&self, agent_id: &str) -> bool {
        self.update_running_flow(agent_id, |flow| {
            flow.phase = AgentSignInPhase::AwaitingTerminal;
        })
    }

    pub(crate) fn record_authentication_success(&self, agent_id: &str) {
        self.forget_reported_sign_out(agent_id);
        self.update_authentication_result(agent_id, AgentStatus::Connected);
    }

    pub(crate) fn record_logout_success(&self, agent_id: &str) {
        let mut entries = self.entries.lock().expect("agent status cache poisoned");
        let snapshot = entries.entry(agent_id.to_string()).or_default();
        snapshot.status = AgentStatus::AuthRequired;
        snapshot.sign_in = None;
        snapshot.status_before_authentication = None;
        drop(entries);
        self.forget_account_limits(agent_id);
        self.notify();
    }

    /// Ends the running flow. `failure` keeps a product-safe summary visible until the user
    /// starts another flow or dismisses it; `None` (cancellation) leaves no trace.
    pub(crate) fn record_authentication_error(
        &self,
        agent_id: &str,
        error: &RuntimeError,
        failure: Option<String>,
    ) {
        let mut entries = self.entries.lock().expect("agent status cache poisoned");
        let snapshot = entries.entry(agent_id.to_string()).or_default();
        if snapshot.status != AgentStatus::Authenticating {
            return;
        }
        snapshot.status = snapshot
            .status_before_authentication
            .take()
            .unwrap_or_else(|| status_from_probe_error(error));
        snapshot.sign_in = match (snapshot.sign_in.take(), failure) {
            (Some(flow), Some(failure)) => Some(AgentSignInFlow {
                method_id: flow.method_id,
                phase: AgentSignInPhase::Failed,
                url: None,
                hint: None,
                failure: Some(failure),
            }),
            _ => None,
        };
        drop(entries);
        self.notify();
    }

    /// Removes a failed flow the user acknowledged. No-op while a flow is running.
    pub(crate) fn dismiss_failed_sign_in(&self, agent_id: &str) -> bool {
        let mut entries = self.entries.lock().expect("agent status cache poisoned");
        let Some(snapshot) = entries.get_mut(agent_id) else {
            return false;
        };
        if snapshot.status == AgentStatus::Authenticating
            || snapshot
                .sign_in
                .as_ref()
                .is_none_or(|flow| flow.phase != AgentSignInPhase::Failed)
        {
            return false;
        }
        snapshot.sign_in = None;
        drop(entries);
        self.notify();
        true
    }

    fn update_running_flow(
        &self,
        agent_id: &str,
        update: impl FnOnce(&mut AgentSignInFlow),
    ) -> bool {
        let mut entries = self.entries.lock().expect("agent status cache poisoned");
        let Some(snapshot) = entries.get_mut(agent_id) else {
            return false;
        };
        if snapshot.status != AgentStatus::Authenticating {
            return false;
        }
        let Some(flow) = snapshot.sign_in.as_mut() else {
            return false;
        };
        update(flow);
        drop(entries);
        self.notify();
        true
    }

    pub(crate) fn clear(&self, agent_id: &str) -> bool {
        self.forget_reported_sign_out(agent_id);
        let forgot_limits = self.forget_account_limits(agent_id);
        self.entries
            .lock()
            .expect("agent status cache poisoned")
            .remove(agent_id)
            .is_some()
            || forgot_limits
    }

    fn record(&self, agent_id: String, snapshot: AgentStatusSnapshot) {
        let mut entries = self.entries.lock().expect("agent status cache poisoned");
        if entries
            .get(&agent_id)
            .is_some_and(|previous| previous.status == AgentStatus::Authenticating)
        {
            return;
        }
        // Observations wake catalog discovery through the status receiver. Only
        // changed product state may publish, or listing feeds its own next scan.
        if entries.get(&agent_id) == Some(&snapshot) {
            return;
        }
        let previous = entries.get(&agent_id).map(|previous| previous.status);
        if previous.as_ref() != Some(&snapshot.status) {
            // The Agent states the user sees: one line per change explains a passing
            // "needs setup" or "sign in" without replaying every observation.
            logging::info(
                "agent_status_changed",
                json!({
                    "agent_id": agent_id,
                    "from": previous.map(|status| format!("{status:?}")),
                    "to": format!("{:?}", snapshot.status),
                }),
            );
        }
        entries.insert(agent_id, snapshot);
        drop(entries);
        self.notify();
    }

    fn notify(&self) {
        if let Some(updates) = &self.updates {
            let _ = updates.send(());
        }
    }

    fn update_authentication_result(&self, agent_id: &str, status: AgentStatus) {
        let mut entries = self.entries.lock().expect("agent status cache poisoned");
        let snapshot = entries.entry(agent_id.to_string()).or_default();
        snapshot.status = status;
        snapshot.setup_reason = None;
        snapshot.sign_in = None;
        snapshot.status_before_authentication = None;
        drop(entries);
        self.notify();
    }

    #[cfg(test)]
    pub(crate) fn record_for_test(&self, agent_id: String, snapshot: AgentStatusSnapshot) {
        self.record(agent_id, snapshot);
    }
}

fn capabilities_from_probe(result: &AgentProbeResult) -> AgentCapabilities {
    AgentCapabilities {
        resume_tasks: result.typed_capabilities.resume_sessions,
        delete_native_sessions: result.typed_capabilities.delete_sessions,
        fork_native_sessions: result.typed_capabilities.fork_sessions,
    }
}

fn status_from_probe_error(error: &RuntimeError) -> AgentStatus {
    match error {
        RuntimeError::AuthRequired(_) => AgentStatus::AuthRequired,
        RuntimeError::SetupRequired(_) | RuntimeError::NodeJsRequired(_) => {
            AgentStatus::SetupRequired
        }
        RuntimeError::Unsupported(_) => AgentStatus::Unsupported,
        RuntimeError::CapabilityMissing(_) | RuntimeError::MethodNotFound(_) => {
            AgentStatus::Unsupported
        }
        RuntimeError::NotReady(_)
        | RuntimeError::AgentStopped(_)
        | RuntimeError::Internal(_)
        | RuntimeError::AgentReported(_)
        | RuntimeError::InvalidParams(_)
        | RuntimeError::TaskNotFound(_)
        | RuntimeError::NativeSessionMissing(_)
        | RuntimeError::Storage(_)
        | RuntimeError::OutcomeUnknown(_)
        | RuntimeError::Conflict(_) => AgentStatus::Failed,
    }
}

fn setup_reason_from_probe_error(error: &RuntimeError) -> Option<AgentSetupReason> {
    match error {
        RuntimeError::NodeJsRequired(_) => Some(AgentSetupReason::NodeJsRequired),
        // A missing command is the only cause of this error.
        RuntimeError::SetupRequired(_) => Some(AgentSetupReason::CommandNotFound),
        _ => None,
    }
}

fn session_error_updates_agent_status(error: &RuntimeError) -> bool {
    matches!(
        error,
        RuntimeError::AuthRequired(_)
            | RuntimeError::SetupRequired(_)
            | RuntimeError::NodeJsRequired(_)
            | RuntimeError::Unsupported(_)
            | RuntimeError::CapabilityMissing(_)
            | RuntimeError::MethodNotFound(_)
            | RuntimeError::NotReady(_)
            | RuntimeError::Internal(_)
    )
}

#[cfg(test)]
#[path = "status_cache_tests.rs"]
mod tests;
