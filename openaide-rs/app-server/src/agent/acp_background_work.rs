//! Agent-reported work that outlives a `session/prompt` response.
//!
//! The Claude adapter lets a backgrounded command run on after the prompt
//! returns, and the model answers the command's completion in a cycle no prompt
//! started. The adapter reports both: async task updates name the live
//! commands, and `_session/state_changed` says when the Agent is working. The
//! prompt runner keeps the Task turn open while this state says work remains,
//! so one prompt owner still decides when the Task becomes idle.
//!
//! Output is no evidence of a cycle: the adapter also writes lines of its own
//! after the prompt response, such as the acknowledgement of a stopped command.
//!
//! A running Subagent is background work too: its completion wakes the Main
//! Agent like a finished command does. The Subagent router reports child run
//! state from the connection, outside the session's update order, so a change
//! wakes the prompt runner through `changed` instead.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::{
    Agent, JsonRpcNotification, JsonRpcRequest, JsonRpcResponse, UntypedMessage,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Notify;

use crate::agent::acp_host_capabilities::AcpSessionBackgroundWorkMap;
use crate::agent::acp_schema::SessionId;
use crate::agent::acp_trace::AcpTraceSession;
use crate::agent::events::{AgentBackgroundCommand, AgentBackgroundWork};
use crate::logging;
use crate::protocol::errors::RuntimeError;
use crate::protocol::model::BackgroundCommandOutcome;

#[cfg(test)]
#[path = "acp_background_work_tests.rs"]
mod tests;

/// Client capability `_meta` key that asks the adapter for async task updates.
pub(super) const ASYNC_TASKS_CAPABILITY: &str = "async-tasks";

/// The adapter's report that the Agent started or stopped working.
pub(super) const SESSION_STATE_METHOD: &str = "_session/state_changed";
const ASYNC_TASK_STATE_METHOD: &str = "_openaide/async_task_state";
const ASYNC_TASK_STOP_METHOD: &str = "_session/async_task/stop";

/// How long a finished background command or Subagent may take to wake the
/// model. The Agent reports the cycle's start well under a second after the
/// work ends; the rest covers a slow machine.
const DEFAULT_FOLLOWUP_GRACE: Duration = Duration::from_secs(10);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

/// What the connection does with one raw inbound notification.
pub(super) enum AsyncTaskRouting {
    NotAsyncTask,
    /// A normalized state change, addressed to the session worker.
    Forward(UntypedMessage),
    /// An async task update that changes nothing tracked, or cannot be read.
    Drop,
}

/// Async task updates are not ACP `sessionUpdate` variants, so typed decoding
/// rejects them. Rewrite the tracked changes into a notification the session
/// worker reads in arrival order with every other update of its session.
pub(super) fn route_async_task_update(notification: &UntypedMessage) -> AsyncTaskRouting {
    if notification.method() != "session/update" {
        return AsyncTaskRouting::NotAsyncTask;
    }
    let params = notification.params();
    let Some(update) = params.get("update") else {
        return AsyncTaskRouting::NotAsyncTask;
    };
    let kind = update
        .get("sessionUpdate")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let text = |field: &str| {
        update
            .get(field)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let tool_call_id = text("toolCallId");
    // `None` leaves liveness alone: a progress update only refines metadata.
    let state = match kind {
        "async_task_spawned" => Some(AsyncTaskState::Running),
        "async_task_state_update" => {
            let state = update
                .get("state")
                .and_then(|state| serde_json::from_value(state.clone()).ok());
            if state.is_none() {
                logging::warn(
                    "acp_async_task_update_ignored",
                    json!({ "update": kind, "reason": "malformed" }),
                );
                return AsyncTaskRouting::Drop;
            }
            state
        }
        "async_task_progress" if tool_call_id.is_some() || text("description").is_some() => None,
        "async_task_progress" => return AsyncTaskRouting::Drop,
        _ => return AsyncTaskRouting::NotAsyncTask,
    };
    let session_id = params.get("sessionId").and_then(serde_json::Value::as_str);
    let (Some(session_id), Some(async_task_id)) = (session_id, text("asyncTaskId")) else {
        logging::warn(
            "acp_async_task_update_ignored",
            json!({ "session_id": session_id, "update": kind, "reason": "malformed" }),
        );
        return AsyncTaskRouting::Drop;
    };
    let spawned = kind == "async_task_spawned";
    let forwarded = UntypedMessage::new(
        ASYNC_TASK_STATE_METHOD,
        AsyncTaskStateNotification {
            session_id: session_id.to_string().into(),
            async_task_id,
            state,
            description: text("description").or_else(|| spawned.then(|| text("name")).flatten()),
            // A shell command is the unlabeled default.
            kind_label: text("taskType").filter(|kind| kind != "shell"),
            tool_call_id,
            can_stop: update.get("canStop").and_then(serde_json::Value::as_bool),
        },
    );
    forwarded.map_or(AsyncTaskRouting::Drop, AsyncTaskRouting::Forward)
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonRpcNotification)]
#[notification(method = "_openaide/async_task_state")]
#[serde(rename_all = "camelCase")]
pub(super) struct AsyncTaskStateNotification {
    session_id: SessionId,
    pub(super) async_task_id: String,
    /// Absent on a metadata-only refinement of a known command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) state: Option<AsyncTaskState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) kind_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) can_stop: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum AsyncTaskState {
    Running,
    Paused,
    Completed,
    Failed,
    Stopped,
}

impl AsyncTaskState {
    fn label(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }
}

/// The adapter's report that the Agent started or stopped working. After the
/// prompt response, `running` is a cycle the Agent started itself.
#[derive(Debug, Clone, Deserialize, Serialize, JsonRpcNotification)]
#[notification(method = "_session/state_changed")]
#[serde(rename_all = "camelCase")]
pub(super) struct SessionStateNotification {
    session_id: SessionId,
    /// `idle`, or a working state: `running`, `requires_action`.
    state: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonRpcRequest)]
#[request(method = "_session/async_task/stop", response = AsyncTaskStopResponse)]
#[serde(rename_all = "camelCase")]
struct AsyncTaskStopRequest {
    session_id: SessionId,
    async_task_id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonRpcResponse)]
struct AsyncTaskStopResponse {
    #[serde(default)]
    stopped: bool,
}

/// One Native Session's background work. The session worker owns it; clones
/// share the state with the update dispatch closures.
#[derive(Clone)]
pub(crate) struct BackgroundWork {
    state: Arc<Mutex<State>>,
    followup_grace: Duration,
    /// Signals a change the session's update stream did not carry.
    changed: Arc<Notify>,
}

pub(super) struct OpenQuestion(BackgroundWork);

impl Drop for OpenQuestion {
    fn drop(&mut self) {
        self.0.state().open_questions -= 1;
    }
}

/// A background command ended; reported once to the Task's Tool row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FinishedCommand {
    pub(super) tool_call_id: String,
    pub(super) outcome: BackgroundCommandOutcome,
}

#[derive(Default)]
struct State {
    /// Running or paused commands in spawn order.
    live_tasks: Vec<AgentBackgroundCommand>,
    /// Child session ids of this session's running Subagents, at any depth.
    running_subagents: BTreeSet<String>,
    /// Ended commands whose Tool row has not been told yet.
    finished: Vec<FinishedCommand>,
    /// Set while a settled prompt response waits for this work to end.
    hold_started: Option<Instant>,
    /// A command finished during the hold; its cycle has not started yet.
    followup_deadline: Option<Instant>,
    /// The Agent's last reported state was a working one. The prompt response
    /// clears it, so during a hold it means a cycle the Agent started itself.
    agent_running: bool,
    /// Agent questions the user has not answered yet, with or without a turn.
    open_questions: usize,
    /// When the Agent started a cycle that no turn owns. Diagnostics only.
    unowned_cycle_started: Option<Instant>,
}

impl Default for BackgroundWork {
    fn default() -> Self {
        Self::with_followup_grace(DEFAULT_FOLLOWUP_GRACE)
    }
}

impl BackgroundWork {
    pub(crate) fn with_followup_grace(followup_grace: Duration) -> Self {
        Self {
            state: Arc::default(),
            followup_grace,
            changed: Arc::default(),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .expect("ACP background work lock poisoned")
    }

    pub(super) fn task_state_changed(&self, update: &AsyncTaskStateNotification) {
        let mut state = self.state();
        let position = state
            .live_tasks
            .iter()
            .position(|task| task.command_id == update.async_task_id);
        let outcome = match update.state {
            Some(AsyncTaskState::Completed) => Some(BackgroundCommandOutcome::Completed),
            Some(AsyncTaskState::Failed) => Some(BackgroundCommandOutcome::Failed),
            Some(AsyncTaskState::Stopped) => Some(BackgroundCommandOutcome::Stopped),
            Some(AsyncTaskState::Running | AsyncTaskState::Paused) | None => None,
        };
        let Some(outcome) = outcome else {
            let paused = update.state.map(|state| state == AsyncTaskState::Paused);
            match position {
                Some(position) => {
                    let task = &mut state.live_tasks[position];
                    if let Some(description) = &update.description {
                        task.description.clone_from(description);
                    }
                    if update.tool_call_id.is_some() {
                        task.tool_call_id.clone_from(&update.tool_call_id);
                    }
                    if let Some(paused) = paused {
                        task.paused = paused;
                    }
                }
                // A refinement of a command that already ended tracks nothing.
                None if update.state.is_none() => return,
                None => state.live_tasks.push(AgentBackgroundCommand {
                    command_id: update.async_task_id.clone(),
                    description: update.description.clone().unwrap_or_default(),
                    kind_label: update.kind_label.clone(),
                    paused: paused.unwrap_or(false),
                    can_stop: update.can_stop.unwrap_or(false),
                    tool_call_id: update.tool_call_id.clone(),
                }),
            }
            if let Some(reported) = update.state {
                logging::info(
                    "acp_async_task_state_changed",
                    json!({
                        "session_id": update.session_id.to_string(),
                        "state": reported.label(),
                        "live_tasks": state.live_tasks.len(),
                    }),
                );
            }
            return;
        };
        let Some(position) = position else {
            return;
        };
        let ended = state.live_tasks.remove(position);
        // The id can arrive with the terminal update alone.
        if let Some(tool_call_id) = update.tool_call_id.clone().or(ended.tool_call_id) {
            state.finished.push(FinishedCommand {
                tool_call_id,
                outcome,
            });
        }
        // The SDK tells the model about a finished command, not about one the
        // user stopped, so only the former promises a cycle.
        if state.hold_started.is_some() && outcome != BackgroundCommandOutcome::Stopped {
            state.followup_deadline = Some(Instant::now() + self.followup_grace);
        }
        logging::info(
            "acp_async_task_state_changed",
            json!({
                "session_id": update.session_id.to_string(),
                "state": update.state.map(AsyncTaskState::label),
                "live_tasks": state.live_tasks.len(),
            }),
        );
    }

    /// A Subagent of this session started or ended a run. Its end wakes the
    /// Main Agent with the result, so during a hold the follow-up wait starts
    /// as it does for a finished command. Load replay never reaches this: only
    /// live reports change what holds the turn.
    pub(super) fn subagent_state_changed(
        &self,
        root_session_id: &str,
        subagent_session_id: &str,
        running: bool,
    ) {
        let mut state = self.state();
        let changed = if running {
            state
                .running_subagents
                .insert(subagent_session_id.to_string())
        } else {
            state.running_subagents.remove(subagent_session_id)
        };
        if !changed {
            return;
        }
        if !running && state.hold_started.is_some() {
            state.followup_deadline = Some(Instant::now() + self.followup_grace);
        }
        logging::info(
            "acp_background_subagent_changed",
            json!({
                "session_id": root_session_id,
                "subagent_session_id": subagent_session_id,
                "phase": if running { "started" } else { "ended" },
                "running_subagents": state.running_subagents.len(),
                "holding": state.hold_started.is_some(),
            }),
        );
        drop(state);
        // A stored permit wakes the next wait if no prompt runner waits now.
        self.changed.notify_one();
    }

    /// Resolves after a change the session's update stream did not carry.
    pub(super) async fn changed(&self) {
        self.changed.notified().await;
    }

    /// The Agent started or stopped working. During a hold `running` starts the
    /// cycle a finished command was waiting for. `idle` ends a cycle; a command
    /// that finished while it ran may still wake the model, so its wait starts
    /// over from here.
    pub(super) fn session_state_changed(&self, change: &SessionStateNotification) {
        let running = change.state != "idle";
        let mut state = self.state();
        if std::mem::replace(&mut state.agent_running, running) == running
            || state.hold_started.is_none()
        {
            return;
        }
        if running {
            state.followup_deadline = None;
        } else if state.followup_deadline.is_some() {
            state.followup_deadline = Some(Instant::now() + self.followup_grace);
        }
        logging::info(
            "acp_background_cycle",
            json!({
                "session_id": change.session_id.to_string(),
                "phase": if running { "started" } else { "ended" },
                "live_tasks": state.live_tasks.len(),
                "followup_expected": state.followup_deadline.is_some(),
            }),
        );
    }

    /// The Agent started or stopped working while no turn reads the session, so
    /// the Task stays idle through the cycle. The cycle changes no status; it is
    /// logged because its output still reaches Chat and nothing else explains
    /// activity on an idle Task.
    pub(super) fn unowned_session_state_changed(&self, change: &SessionStateNotification) {
        let running = change.state != "idle";
        let mut state = self.state();
        if std::mem::replace(&mut state.agent_running, running) == running {
            return;
        }
        let duration_ms = if running {
            state.unowned_cycle_started = Some(Instant::now());
            None
        } else {
            state
                .unowned_cycle_started
                .take()
                .map(|started| started.elapsed().as_millis())
        };
        logging::info(
            "acp_unowned_cycle",
            json!({
                "session_id": change.session_id.to_string(),
                "phase": if running { "started" } else { "ended" },
                "live_tasks": state.live_tasks.len(),
                "duration_ms": duration_ms,
            }),
        );
    }

    /// The prompt response ends the prompt's own work, whatever state the Agent
    /// reported last. The `idle` that follows the response must not be awaited:
    /// a turn that settles early loses nothing, one that waits for a report
    /// that never comes hangs.
    pub(super) fn prompt_answered(&self) {
        let mut state = self.state();
        state.agent_running = false;
        // A prompt that began during an unowned cycle took the cycle over.
        state.unowned_cycle_started = None;
    }

    /// A new prompt took over completion ownership, which ends the hold: its
    /// response decides anew whether background work holds the turn.
    pub(super) fn prompt_continued(&self, session_id: &str, task_id: &str) {
        // The log sanitizer redacts any value that says "prompt".
        self.finish_hold(session_id, task_id, "continued");
    }

    /// Whether a settled `end_turn` must keep its turn open. The first `true`
    /// starts the hold; `finish_hold` ends it.
    pub(super) fn holds_turn(&self, session_id: &str, task_id: &str) -> bool {
        let mut state = self.state();
        let now = Instant::now();
        if state
            .followup_deadline
            .is_some_and(|deadline| deadline <= now)
        {
            state.followup_deadline = None;
            logging::warn(
                "acp_background_followup_timeout",
                json!({
                    "session_id": session_id,
                    "task_id": task_id,
                    "grace_ms": self.followup_grace.as_millis(),
                }),
            );
        }
        let holds = !state.live_tasks.is_empty()
            || !state.running_subagents.is_empty()
            || state.agent_running
            || state.followup_deadline.is_some();
        if holds && state.hold_started.is_none() {
            state.hold_started = Some(now);
            logging::info(
                "acp_background_hold_started",
                json!({
                    "session_id": session_id,
                    "task_id": task_id,
                    "live_tasks": state.live_tasks.len(),
                    "running_subagents": state.running_subagents.len(),
                }),
            );
        }
        holds
    }

    /// Whether releasing the session would end work the Agent does without a turn, or
    /// drop a question the user still sees.
    pub(super) fn keeps_session(&self) -> bool {
        let state = self.state();
        !state.live_tasks.is_empty()
            || !state.running_subagents.is_empty()
            || state.agent_running
            || state.open_questions > 0
    }

    /// Whether any session of one process does such work.
    pub(super) fn any_keeps_session(works: &AcpSessionBackgroundWorkMap) -> bool {
        works
            .lock()
            .expect("ACP background work map lock poisoned")
            .values()
            .any(Self::keeps_session)
    }

    /// Counts a question as open until the guard drops.
    pub(super) fn question_opened(&self) -> OpenQuestion {
        self.state().open_questions += 1;
        OpenQuestion(self.clone())
    }

    pub(super) fn is_holding(&self) -> bool {
        self.state().hold_started.is_some()
    }

    /// What the Task shows of this work: the live commands, and whether they
    /// or running Subagents alone keep the answered turn open. `held` is false
    /// while the prompt or a cycle the Agent started is running.
    pub(super) fn report(&self, turn_held: bool) -> AgentBackgroundWork {
        let state = self.state();
        AgentBackgroundWork {
            held: turn_held && state.hold_started.is_some() && !state.agent_running,
            commands: state.live_tasks.clone(),
        }
    }

    /// Ended commands not yet reported to their Tool rows.
    pub(super) fn take_finished(&self) -> Vec<FinishedCommand> {
        std::mem::take(&mut self.state().finished)
    }

    /// Resolves when the grace for an expected cycle ends; pending otherwise.
    pub(super) async fn followup_timeout(&self) {
        let deadline = self.state().followup_deadline;
        match deadline {
            Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
            None => std::future::pending().await,
        }
    }

    /// The prompt runner is leaving, or a continuation prompt took over. Live
    /// commands and the Agent's state stay tracked; the follow-up wait
    /// describes this hold only.
    pub(super) fn finish_hold(&self, session_id: &str, task_id: &str, outcome: &'static str) {
        let mut state = self.state();
        state.followup_deadline = None;
        let Some(started) = state.hold_started.take() else {
            return;
        };
        logging::info(
            "acp_background_hold_finished",
            json!({
                "session_id": session_id,
                "task_id": task_id,
                "outcome": outcome,
                "live_tasks": state.live_tasks.len(),
                "running_subagents": state.running_subagents.len(),
                "duration_ms": started.elapsed().as_millis(),
            }),
        );
    }

    /// User Stop ends the background commands with the turn. A command the
    /// Agent fails to stop keeps running; the next prompt still tracks it.
    pub(super) async fn stop_live_tasks(
        &self,
        connection: &ConnectionTo<Agent>,
        session_id: &SessionId,
        trace: Option<&AcpTraceSession>,
    ) {
        let tasks: Vec<String> = self
            .state()
            .live_tasks
            .iter()
            .map(|task| task.command_id.clone())
            .collect();
        for async_task_id in tasks {
            // Best effort: the turn ends whether or not a command stops.
            let _ = Self::stop_task(connection, session_id, trace, async_task_id).await;
        }
    }

    /// Asks the Agent to stop one command without touching the turn. `Ok` means
    /// the Agent answered; the command leaves the live set through its own
    /// state update, which may already have arrived.
    pub(super) async fn stop_task(
        connection: &ConnectionTo<Agent>,
        session_id: &SessionId,
        trace: Option<&AcpTraceSession>,
        async_task_id: String,
    ) -> Result<(), RuntimeError> {
        let started = Instant::now();
        logging::info(
            "acp_async_task_stop_started",
            json!({
                "operation": ASYNC_TASK_STOP_METHOD,
                "session_id": session_id.to_string(),
                "attempt": 1,
            }),
        );
        let request = AsyncTaskStopRequest {
            session_id: session_id.clone(),
            async_task_id,
        };
        if let Some(trace) = trace {
            trace.record(
                "client_to_agent",
                "_session/async_task/stop.request",
                &request,
            );
        }
        let result = tokio::time::timeout(
            STOP_TIMEOUT,
            connection.send_request_to(Agent, request).block_task(),
        )
        .await;
        let (outcome, error_code) = match &result {
            Ok(Ok(response)) if response.stopped => ("stopped", None),
            Ok(Ok(_)) => ("not_running", None),
            Ok(Err(error)) => ("error", Some(i32::from(error.code))),
            Err(_) => ("timeout", None),
        };
        logging::info(
            "acp_async_task_stop",
            json!({
                "operation": ASYNC_TASK_STOP_METHOD,
                "session_id": session_id.to_string(),
                "attempt": 1,
                "outcome": outcome,
                "error_code": error_code,
                "duration_ms": started.elapsed().as_millis(),
            }),
        );
        match result {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(error)) => Err(RuntimeError::NotReady(format!(
                "Agent refused to stop the background command (code {})",
                i32::from(error.code)
            ))),
            Err(_) => Err(RuntimeError::OutcomeUnknown(
                "Stopping the background command timed out".to_string(),
            )),
        }
    }
}
