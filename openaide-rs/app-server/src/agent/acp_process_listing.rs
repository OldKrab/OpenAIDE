//! Listing dispatch shares the lifecycle gate with explicit launches. The operation guard
//! spans the reply, so expiration can wait for a read without renewing the deadline.
use super::{AcpAgentProcessList, AcpAgentProcessPool};
use crate::agent::AgentListSessionsRequest;
use crate::logging;
use crate::protocol::errors::RuntimeError;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

const LIST_REPLY_TIMEOUT_GRACE: Duration = Duration::from_secs(1);

impl AcpAgentProcessPool {
    pub(in crate::agent) fn list_sessions(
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
                let (process, _operation) = match self.running_process(&agent_id) {
                    Err(RuntimeError::AgentStopped(_)) if request.wakes_agent => {
                        // The built-in fallback invokes npx -y. Only deliberate session
                        // work or setup may download OpenCode, never history discovery.
                        if self
                            .registry
                            .require_acp_config(&agent_id)?
                            .would_download_opencode()
                        {
                            return Err(RuntimeError::AgentStopped(agent_id.clone()));
                        }
                        self.launch_process(&agent_id, None)?
                    }
                    running => running?,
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
