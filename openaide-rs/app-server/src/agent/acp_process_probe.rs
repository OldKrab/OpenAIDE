//! `agent/probe` against a pooled process. Sending the probe is serialized with the Agent's
//! other process operations; waiting for its answer is not, because a process that is still
//! starting may take its whole startup grace to answer.
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use super::{
    AcpAgentProcessClient, AcpAgentProcessControl, AcpAgentProcessPool, ProcessStopReason,
};
use crate::agent::acp_process_lifetime::ProcessOperation;
use crate::logging;
use crate::protocol::errors::RuntimeError;
use crate::protocol::model::AgentProbeResult;

/// A probe already sent to the Agent process. Holding the operation keeps the process from
/// retiring while its answer is awaited outside the Agent's process-operation lock.
pub(in crate::agent) struct PendingProbe {
    agent_id: String,
    process: AcpAgentProcessClient,
    reply_rx: Receiver<Result<AgentProbeResult, RuntimeError>>,
    _operation: ProcessOperation,
}

impl AcpAgentProcessPool {
    /// Sends a probe. The process answers it with its `initialize` result once it has one.
    pub(in crate::agent) fn begin_probe(
        &self,
        agent_id: &str,
        wakes_agent: bool,
    ) -> Result<PendingProbe, RuntimeError> {
        let (process, operation) = if wakes_agent {
            self.get_or_launch_process(agent_id)?
        } else {
            self.running_process(agent_id)?
        };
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
        Ok(PendingProbe {
            agent_id: agent_id.to_string(),
            process,
            reply_rx,
            _operation: operation,
        })
    }

    /// Sends a probe and waits for its answer, for a caller that already holds the Agent's
    /// process-operation lock (authentication reconnecting its new process).
    pub(super) fn probe(
        &self,
        agent_id: &str,
        timeout: Duration,
        wakes_agent: bool,
    ) -> Result<AgentProbeResult, RuntimeError> {
        let pending = self.begin_probe(agent_id, wakes_agent)?;
        self.wait_probe(pending, timeout)
    }

    /// Waits for a probe's answer. An initialized process answers at once, so `timeout` only
    /// bounds a stuck control loop. A process that has not answered `initialize` gets the rest
    /// of its startup grace instead: a cold first launch of a freshly installed runtime can
    /// outlast `timeout`, and failing then would publish the Agent without its sign-in methods
    /// while the process goes on to start and its answer is dropped.
    pub(in crate::agent) fn wait_probe(
        &self,
        pending: PendingProbe,
        timeout: Duration,
    ) -> Result<AgentProbeResult, RuntimeError> {
        let PendingProbe {
            agent_id,
            process,
            reply_rx,
            _operation,
        } = pending;
        let reply = match reply_rx.recv_timeout(timeout) {
            Err(RecvTimeoutError::Timeout) if !process.lifetime.is_initialized() => {
                self.wait_for_initialize(&agent_id, &process, &reply_rx)
            }
            reply => reply,
        };
        match reply {
            Ok(result) => result,
            Err(_) => {
                // Past the startup grace this stop is not deferred and rejects a managed
                // release that never initialized.
                self.stop_process(&agent_id, &process, ProcessStopReason::ProbeTimeout);
                Err(RuntimeError::NotReady(
                    "ACP Agent probe timed out".to_string(),
                ))
            }
        }
    }

    fn wait_for_initialize(
        &self,
        agent_id: &str,
        process: &AcpAgentProcessClient,
        reply_rx: &Receiver<Result<AgentProbeResult, RuntimeError>>,
    ) -> Result<Result<AgentProbeResult, RuntimeError>, RecvTimeoutError> {
        let age = process.lifetime.age();
        let remaining = self.startup_install_grace.saturating_sub(age);
        let started_at = Instant::now();
        logging::info(
            "acp_probe_initialize_wait_started",
            serde_json::json!({
                "operation": "agent/probe",
                "operation_id": process.lifetime.operation_id(),
                "agent_id": agent_id,
                "process_age_ms": age.as_millis(),
                "remaining_grace_ms": remaining.as_millis(),
            }),
        );
        let reply = reply_rx.recv_timeout(remaining);
        logging::info(
            "acp_probe_initialize_wait_completed",
            serde_json::json!({
                "operation": "agent/probe",
                "operation_id": process.lifetime.operation_id(),
                "agent_id": agent_id,
                "outcome": match &reply {
                    Ok(Ok(_)) => "answered",
                    Ok(Err(_)) => "failed",
                    Err(RecvTimeoutError::Timeout) => "grace_expired",
                    Err(RecvTimeoutError::Disconnected) => "process_ended",
                },
                "duration_ms": started_at.elapsed().as_millis(),
            }),
        );
        reply
    }
}
