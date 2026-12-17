use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::{
    AcpAgent, Agent, Channel, Client, ConnectTo, RawJsonRpcId, RawJsonRpcMessage,
    RawJsonRpcResponse,
};
use tokio::sync::{watch, Notify};
use tokio::time::Instant;

/// Retention policy shared by every process of a pool. It is a live value so
/// a change applies to running processes as well as later ones.
///
/// Launch starts the short clock. Only session work renews it and promotes it to
/// long retention. Operation guards protect in-flight reads without moving either deadline.
#[derive(Clone, Copy)]
pub(super) struct ProcessIdleTimeouts {
    pub(super) short: Duration,
    pub(super) long: Duration,
}

impl Default for ProcessIdleTimeouts {
    fn default() -> Self {
        Self {
            short: Duration::from_secs(60),
            long: Duration::from_secs(30 * 60),
        }
    }
}

/// One process owns retention, independent of session count and UI visibility. Only
/// envelope metadata is retained: payloads never enter lifetime state or diagnostics.
#[derive(Clone)]
pub(super) struct AcpProcessLifetime(Arc<Lifetime>);

struct Lifetime {
    state: Mutex<State>,
    // The connection registers a session before the caller drops its startup guard.
    active_session_ids: super::acp_session_connection::AcpActiveSessionIds,
    changed: Notify,
    timeouts: watch::Receiver<ProcessIdleTimeouts>,
    operation_id: String,
    launched_at: Instant,
}

struct State {
    /// The last message that renewed the retention in force.
    renewed_at: Instant,
    /// The message kind behind `renewed_at` once the process did session work.
    last_session_work: Option<&'static str>,
    /// Client requests for session work, so their answers count as that work too.
    /// They renew retention only; an unanswered one never holds the process.
    session_requests: HashMap<RawJsonRpcId, &'static str>,
    messages: MessageCounts,
    stopping: bool,
    /// Set once ACP `initialize` answers. Before that a launcher such as `npx -y`
    /// may still be installing the Agent package.
    initialized: bool,
    admitted_operations: usize,
    agent_requests: HashSet<RawJsonRpcId>,
}

/// What the process carried since it launched, for the retention diagnostics.
#[derive(Default)]
struct MessageCounts {
    session_work: u64,
    other_client: u64,
    other_agent: u64,
}

impl State {
    /// Names the session work a message belongs to, if any. Only these bounded method
    /// names reach diagnostics.
    fn session_work(
        &mut self,
        message: &RawJsonRpcMessage,
        from_client: bool,
    ) -> Option<&'static str> {
        match message {
            RawJsonRpcMessage::Request(request) if from_client => {
                let work = client_session_work(request.method.as_ref())?;
                self.session_requests.insert(request.id.clone(), work);
                Some(work)
            }
            RawJsonRpcMessage::Request(request) => {
                self.agent_requests.insert(request.id.clone());
                Some("agent_request")
            }
            RawJsonRpcMessage::Response(response) => {
                let (RawJsonRpcResponse::Result { id, .. } | RawJsonRpcResponse::Error { id, .. }) =
                    response;
                if from_client {
                    self.agent_requests.remove(id).then_some("agent_request")
                } else {
                    self.session_requests.remove(id)
                }
            }
            RawJsonRpcMessage::Notification(notification) if !from_client => {
                agent_session_work(notification.method.as_ref())
            }
            RawJsonRpcMessage::Notification(_) => None,
        }
    }
}

/// Client requests that open, use, or change a Native Session. Closing one is not work.
fn client_session_work(method: &str) -> Option<&'static str> {
    [
        "session/new",
        "session/prompt",
        "session/fork",
        "session/resume",
        "session/load",
        "session/set_config_option",
        "session/set_mode",
        "session/set_model",
        "session/delete",
        "_session/steering",
        "_session/async_task/stop",
    ]
    .into_iter()
    .find(|work| *work == method)
}

/// Notifications through which an Agent reports activity of its own sessions.
fn agent_session_work(method: &str) -> Option<&'static str> {
    ["session/update", "_session/state_changed"]
        .into_iter()
        .find(|work| *work == method)
}

impl AcpProcessLifetime {
    /// A lifetime under a fixed retention policy.
    #[cfg(test)]
    pub(super) fn new(timeouts: ProcessIdleTimeouts) -> Self {
        Self::following(watch::Sender::new(timeouts).subscribe())
    }

    /// A lifetime that follows its pool's retention policy.
    pub(super) fn following(timeouts: watch::Receiver<ProcessIdleTimeouts>) -> Self {
        Self(Arc::new(Lifetime {
            state: Mutex::new(State {
                renewed_at: Instant::now(),
                last_session_work: None,
                session_requests: HashMap::new(),
                messages: MessageCounts::default(),
                stopping: false,
                initialized: false,
                admitted_operations: 0,
                agent_requests: HashSet::new(),
            }),
            changed: Notify::new(),
            active_session_ids: Arc::default(),
            timeouts,
            operation_id: uuid::Uuid::new_v4().to_string(),
            launched_at: Instant::now(),
        }))
    }

    pub(super) fn mark_initialized(&self) {
        self.0
            .state
            .lock()
            .expect("ACP lifetime poisoned")
            .initialized = true;
    }

    pub(super) fn is_initialized(&self) -> bool {
        self.0
            .state
            .lock()
            .expect("ACP lifetime poisoned")
            .initialized
    }

    pub(super) fn age(&self) -> Duration {
        self.0.launched_at.elapsed()
    }

    pub(super) fn same_process(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(super) fn is_stopping(&self) -> bool {
        self.0.state.lock().expect("ACP lifetime poisoned").stopping
    }

    pub(super) fn active_session_ids(&self) -> super::acp_session_connection::AcpActiveSessionIds {
        self.0.active_session_ids.clone()
    }

    /// The last detach starts a fresh short idle window. Take locks in admission order.
    pub(super) fn session_ended(&self, id: &str) {
        let mut state = self.0.state.lock().expect("ACP lifetime poisoned");
        let mut active = self
            .0
            .active_session_ids
            .lock()
            .expect("ACP active session id set poisoned");
        if active.remove(id) && active.is_empty() {
            state.last_session_work = None;
            state.renewed_at = Instant::now();
            self.0.changed.notify_one();
            crate::logging::info(
                "acp_agent_process_idle",
                serde_json::json!({
                    "operation":"agent/process_lifetime","operation_id":self.operation_id(),"reason":"last_session_ended"
                }),
            );
        }
    }

    /// Claim retirement under the admission lock. The timed-out caller still owns
    /// one operation. Other opens hold theirs until their session is registered.
    pub(super) fn claim_timeout_stop(&self, install_grace: Duration) -> Result<(), &'static str> {
        let mut state = self.0.state.lock().expect("ACP lifetime poisoned");
        if !state.initialized {
            if self.age() < install_grace {
                return Err("startup_install_grace");
            }
        } else {
            if !self
                .0
                .active_session_ids
                .lock()
                .expect("ACP active session id set poisoned")
                .is_empty()
            {
                return Err("live_session");
            }
            if state.admitted_operations > 1 {
                return Err("concurrent_operation");
            }
        }
        state.stopping = true;
        Ok(())
    }

    /// Admission and idle retirement share a lock. A caller either owns the
    /// process through dispatch/completion or must reacquire another generation.
    pub(super) fn acquire(&self) -> Option<ProcessOperation> {
        let mut state = self.0.state.lock().expect("ACP lifetime poisoned");
        if state.stopping {
            return None;
        }
        state.admitted_operations += 1;
        Some(ProcessOperation {
            lifetime: self.clone(),
        })
    }

    pub(super) fn operation_id(&self) -> &str {
        &self.0.operation_id
    }

    pub(super) fn transport(&self, agent: AcpAgent) -> impl ConnectTo<Client> {
        RetainedAgent {
            agent,
            lifetime: self.clone(),
        }
    }

    fn observe(&self, message: &RawJsonRpcMessage, from_client: bool) {
        let mut state = self.0.state.lock().expect("ACP lifetime poisoned");
        if let Some(work) = state.session_work(message, from_client) {
            state.messages.session_work += 1;
            state.renewed_at = Instant::now();
            if state.last_session_work.replace(work).is_none() {
                crate::logging::info(
                    "acp_agent_process_retention_promoted",
                    serde_json::json!({
                        "operation": "agent/process_lifetime",
                        "operation_id": self.operation_id(),
                        "session_work": work,
                        "idle_timeout_ms": self.0.timeouts.borrow().long.as_millis(),
                    }),
                );
            }
        } else {
            if from_client {
                state.messages.other_client += 1;
            } else {
                state.messages.other_agent += 1;
            }
        }
        drop(state);
        self.0.changed.notify_one();
    }

    /// Explains the retention in force, so an unexpectedly long or short process life
    /// is diagnosable from its terminal event alone.
    pub(super) fn retention_report(&self) -> serde_json::Value {
        let state = self.0.state.lock().expect("ACP lifetime poisoned");
        serde_json::json!({
            "last_session_work": state.last_session_work,
            "last_session_work_age_ms": state
                .last_session_work
                .map(|_| state.renewed_at.elapsed().as_millis()),
            "session_work_count": state.messages.session_work,
            "other_client_message_count": state.messages.other_client,
            "other_agent_message_count": state.messages.other_agent,
        })
    }

    /// Atomically claims expiration so a caller cannot reuse a retiring process.
    /// Client requests are retained by operation guards, including their local
    /// timeout/cancellation. Tracking their wire IDs would pin the process forever
    /// when an Agent never replies. Agent requests remain pending until we respond.
    ///
    /// `has_background_work` is asked only when retention ran out: work without a turn
    /// may stay silent for longer than that, and ending the process would end it too.
    pub(super) async fn expired(&self, has_background_work: impl Fn() -> bool) -> Duration {
        let mut timeouts = self.0.timeouts.clone();
        loop {
            let changed = self.0.changed.notified();
            let deadline = {
                let policy = *timeouts.borrow_and_update();
                let mut state = self.0.state.lock().expect("ACP lifetime poisoned");
                let timeout = if state.last_session_work.is_some() {
                    policy.long
                } else {
                    policy.short
                };
                if state.admitted_operations > 0 || !state.agent_requests.is_empty() {
                    None
                } else {
                    let deadline = state.renewed_at + timeout;
                    if Instant::now() < deadline {
                        Some(deadline)
                    } else if has_background_work() {
                        state.renewed_at = Instant::now();
                        state.last_session_work = Some("background_work");
                        crate::logging::info(
                            "acp_agent_process_retained",
                            serde_json::json!({
                                "operation": "agent/process_lifetime",
                                "operation_id": self.operation_id(),
                                "reason": "background_work",
                            }),
                        );
                        continue;
                    } else {
                        state.stopping = true;
                        return timeout;
                    }
                }
            };
            // A pool that is gone can no longer change the policy.
            let policy_changed = async {
                if timeouts.changed().await.is_err() {
                    std::future::pending::<()>().await;
                }
            };
            match deadline {
                Some(deadline) => tokio::select! {
                    _ = changed => {},
                    _ = policy_changed => {},
                    _ = tokio::time::sleep_until(deadline) => {},
                },
                None => tokio::select! {
                    _ = changed => {},
                    _ = policy_changed => {},
                },
            }
        }
    }
}

pub(super) struct ProcessOperation {
    lifetime: AcpProcessLifetime,
}

impl Drop for ProcessOperation {
    fn drop(&mut self) {
        let mut state = self.lifetime.0.state.lock().expect("ACP lifetime poisoned");
        state.admitted_operations -= 1;
        drop(state);
        self.lifetime.0.changed.notify_one();
    }
}

struct RetainedAgent {
    agent: AcpAgent,
    lifetime: AcpProcessLifetime,
}

impl ConnectTo<Client> for RetainedAgent {
    async fn connect_to(self, client: impl ConnectTo<Agent>) -> agent_client_protocol::Result<()> {
        let (agent_channel, agent_driver) =
            ConnectTo::<Client>::into_channel_and_future(self.agent);
        // An Agent process always owns its stdio work. Without a driver nothing
        // would ever report the process ending, so refuse to serve it.
        let agent_future = agent_driver.ok_or_else(|| {
            crate::agent::acp_errors::internal_error("ACP Agent process has no connection driver")
        })?;
        let (client_channel, client_driver) = client.into_channel_and_future();
        // Inspect complete frames without rewriting IDs, ordering, batches, or
        // unknown methods. The SDK still owns process-group termination on drop.
        let bridge = Channel::bridge_with_inspection(
            client_channel,
            agent_channel,
            |message| {
                self.lifetime.observe(message, true);
                Ok(())
            },
            |message| {
                self.lifetime.observe(message, false);
                Ok(())
            },
        );
        tokio::select! {
            // A process that exits cleanly completes its transport without an error,
            // which would leave the connection serving a dead process. The Agent is
            // never expected to end first, so report every such end as a failure.
            result = agent_future => result.and_then(|()| {
                Err(crate::agent::acp_errors::internal_error(
                    "Process exited with exit status: 0",
                ))
            }),
            // A passive client endpoint owns no work of its own; the bridge then
            // observes its closure. Absence of a driver is not completion.
            result = async {
                match client_driver {
                    Some(client_future) => tokio::try_join!(client_future, bridge).map(|_| ()),
                    None => bridge.await,
                }
            } => result,
        }
    }
}

#[cfg(test)]
#[path = "acp_process_lifetime_tests.rs"]
mod tests;
