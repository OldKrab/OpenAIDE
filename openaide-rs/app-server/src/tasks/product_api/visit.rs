//! Passive navigation, explicit interaction, and the lifetime of a leased draft.
use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use openaide_app_server_protocol::errors::ProtocolError;
use openaide_app_server_protocol::ids::ClientInstanceId;
use openaide_app_server_protocol::task::{TaskMarkReadParams, TaskVisitIntent, TaskVisitParams};

use super::{conflict_error, protocol_error_from_runtime, TaskProductApi};
use crate::agent::AgentSessionKey;
use crate::logging;
use crate::protocol::model::TaskStatus;
use crate::storage::records::{TaskLifecycle, TaskPreparationRecord};
use crate::tasks::mutation::{TaskCommitOptions, TaskMutationResult};

const AWAY: Duration = Duration::from_secs(60);
const VISIBLE: Duration = Duration::from_secs(300);

#[derive(Default, Clone)]
pub(super) struct DraftTimers(Arc<Mutex<HashMap<String, DraftTimer>>>);

struct DraftTimer {
    wake: mpsc::Sender<Instant>,
    visible_deadline: Instant,
    away_deadline: Option<Instant>,
}

impl DraftTimer {
    // Passive visibility changes cannot extend the five minutes since the last edit.
    fn update(&mut self, intent: TaskVisitIntent, now: Instant) -> Instant {
        match intent {
            TaskVisitIntent::Away => *self.away_deadline.get_or_insert(now + AWAY),
            _ => {
                self.away_deadline = None;
                if intent == TaskVisitIntent::Active {
                    self.visible_deadline = now + VISIBLE;
                }
                self.visible_deadline
            }
        }
    }
}

impl TaskProductApi {
    pub(super) fn visit_task(
        &self,
        client: &ClientInstanceId,
        params: TaskVisitParams,
    ) -> Result<(), ProtocolError> {
        use TaskVisitIntent::*;
        let id = params.task_id.as_str();
        match params.intent {
            Restore | Read => {
                let task = self.read_task_for_client(id, client)?;
                if matches!(task.lifecycle, TaskLifecycle::Prepared { .. }) {
                    return Err(conflict_error("Cannot open a draft as Chat"));
                }
                if params.intent == Read {
                    self.task_notifier.task_opened(client, &params.task_id);
                    self.mark_task_used_now(id)
                        .map_err(protocol_error_from_runtime)?;
                    if !matches!(task.lifecycle, TaskLifecycle::Archived) {
                        self.mark_task_read(
                            client,
                            TaskMarkReadParams {
                                task_id: params.task_id.clone(),
                            },
                        )?;
                    }
                }
                // A missing local transcript requires load. Stored history stays readable
                // until an explicit reload replaces it.
                if task.native_session_reload_requirement.is_some()
                    && self
                        .store
                        .read_messages(id)
                        .map_err(protocol_error_from_runtime)?
                        .is_empty()
                {
                    self.spawn_adopted_task_refresh(task);
                }
                Ok(())
            }
            Compose => self
                .session_operations
                .serialize(id, || self.compose(client, id)),
            Active | Visible | Away | Busy => self.session_operations.serialize(id, || {
                let task = self.read_task_for_client(id, client)?;
                if !matches!(task.lifecycle, TaskLifecycle::Prepared { lease: Some(_) }) {
                    return Ok(());
                }
                if params.intent == Busy {
                    self.cancel_draft_timer(id);
                    return Ok(());
                }
                self.watch_draft(id, client, params.intent)
            }),
        }
    }

    fn compose(&self, client: &ClientInstanceId, id: &str) -> Result<(), ProtocolError> {
        let task = self.read_interactive_task_for_client(id, client)?;
        if matches!(task.lifecycle, TaskLifecycle::Prepared { .. }) {
            return Err(conflict_error("Acquire the draft before composing"));
        }
        if task.active_turn_id.is_some()
            || task.native_session_reload_requirement.is_some()
            || self.native_sessions.is_live(id)
            || task.agent_session_id.is_none()
        {
            return Ok(());
        }
        let started = Instant::now();
        logging::info(
            "task_compose_started",
            serde_json::json!({
                "operation": "task/compose", "task_id": id, "attempt": 1,
            }),
        );
        let result = self
            .native_sessions
            .ensure_active_for_interaction(&task)
            .map_err(protocol_error_from_runtime);
        logging::info(
            "task_compose_completed",
            serde_json::json!({
                "operation": "task/compose", "task_id": id, "attempt": 1,
                "duration_ms": started.elapsed().as_millis(),
                "outcome": if result.is_ok() { "ready" } else { "failed" },
                "error_kind": result.as_ref().err().map(|e| &e.code),
            }),
        );
        result.map(|_| ())
    }

    pub(super) fn cancel_draft_timer(&self, id: &str) {
        self.draft_timers
            .0
            .lock()
            .expect("draft timers poisoned")
            .remove(id);
    }

    pub(super) fn stop_draft_timers(&self) {
        self.draft_timers
            .0
            .lock()
            .expect("draft timers poisoned")
            .clear();
    }

    /// Busy, disposal and promotion drop the sender and terminate the waiter.
    fn watch_draft(
        &self,
        id: &str,
        client: &ClientInstanceId,
        intent: TaskVisitIntent,
    ) -> Result<(), ProtocolError> {
        let mut timers = self.draft_timers.0.lock().expect("draft timers poisoned");
        let now = Instant::now();
        if let Some(timer) = timers.get_mut(id) {
            let deadline = timer.update(intent, now);
            if timer.wake.send(deadline).is_ok() {
                return Ok(());
            }
        }
        let (wake, receiver) = mpsc::channel();
        let mut timer = DraftTimer {
            wake,
            visible_deadline: now + VISIBLE,
            away_deadline: None,
        };
        let deadline = timer.update(intent, now);
        let api = self.clone();
        let task_id = id.to_owned();
        let owner = client.clone();
        std::thread::Builder::new()
            .name("openaide-draft-idle".into())
            .spawn(move || api.wait_for_idle(&task_id, &owner, receiver, deadline))
            .map_err(|_| super::internal_error("Cannot start draft idle timer"))?;
        timers.insert(id.to_owned(), timer);
        Ok(())
    }

    fn wait_for_idle(
        &self,
        id: &str,
        owner: &ClientInstanceId,
        receiver: mpsc::Receiver<Instant>,
        mut deadline: Instant,
    ) {
        loop {
            match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(next) => {
                    deadline = next;
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            // Activity, option changes, promotion and expiry share the Task gate.
            let done = self.session_operations.serialize(id, || {
                match receiver.try_recv() {
                    Ok(next) => {
                        deadline = next;
                        return false;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => return true,
                    Err(mpsc::TryRecvError::Empty) => {}
                }
                let started = Instant::now();
                logging::info(
                    "draft_idle_started",
                    serde_json::json!({
                        "operation": "task/idle", "task_id": id, "attempt": 1,
                    }),
                );
                let result = self.suspend_draft(id, owner);
                logging::info(
                    "draft_idle_completed",
                    serde_json::json!({
                        "operation": "task/idle", "task_id": id, "attempt": 1,
                        "duration_ms": started.elapsed().as_millis(),
                        "outcome": result.as_ref().copied().unwrap_or("failed"),
                        "error_kind": result.as_ref().err().map(|e| &e.code),
                    }),
                );
                if matches!(result, Ok("busy")) {
                    deadline = Instant::now() + AWAY;
                    return false;
                }
                self.cancel_draft_timer(id);
                true
            });
            if done {
                return;
            }
        }
    }

    /// Retain the lease, binding and confirmed choices while freeing the attachment.
    pub(super) fn suspend_draft(
        &self,
        id: &str,
        client: &ClientInstanceId,
    ) -> Result<&'static str, ProtocolError> {
        let mut session = None;
        let mut outcome = "inactive";
        self.mutations.commit_existing_task(id, TaskCommitOptions::metadata(), |ctx| {
            let task = ctx.task();
            let owns_lease = matches!(&task.lifecycle,
                TaskLifecycle::Prepared { lease: Some(owner) } if owner == client);
            if task.tombstoned || !owns_lease {
                return Ok(TaskMutationResult::Unchanged);
            }
            let applying = task.config_mutation.preferences.as_ref().is_some_and(|p| {
                p.state == openaide_app_server_protocol::snapshot::AgentConfigPreferencesState::Applying
            });
            if task.status != TaskStatus::Inactive || task.active_turn_id.is_some()
                || task.background_work.is_some() || task.config_mutation.pending.is_some()
                || applying || matches!(task.preparation, TaskPreparationRecord::Preparing)
            {
                outcome = "busy";
                return Ok(TaskMutationResult::Unchanged);
            }
            if !matches!(task.preparation, TaskPreparationRecord::Ready) {
                return Ok(TaskMutationResult::Unchanged);
            }
            let task = ctx.task_mut();
            session = task.agent_session_id.as_ref().map(|sid| AgentSessionKey::new(&task.agent_id, sid));
            task.preparation = TaskPreparationRecord::Needed;
            task.agent_commands_catalog = None;
            task.mark_native_session_data_stale();
            task.supports_image_input = false;
            task.supports_audio_input = false;
            outcome = "suspended";
            Ok(TaskMutationResult::Changed)
        }).map_err(protocol_error_from_runtime)?;
        if let Some(key) = session {
            self.native_sessions.detach_draft(id);
            self.agent_gateway
                .close_session(&key)
                .map_err(protocol_error_from_runtime)?;
        }
        Ok(outcome)
    }
}

#[test]
fn only_deliberate_activity_extends_the_visible_idle_window() {
    use TaskVisitIntent::*;
    let now = Instant::now();
    let (wake, _) = mpsc::channel();
    let mut timer = DraftTimer {
        wake,
        visible_deadline: now + VISIBLE,
        away_deadline: None,
    };
    let later = now + Duration::from_secs(10);
    assert_eq!(timer.update(Away, now), now + Duration::from_secs(60));
    assert_eq!(timer.update(Away, later), now + AWAY);
    assert_eq!(timer.update(Visible, later), now + Duration::from_secs(300));
    assert_eq!(timer.update(Active, later), later + VISIBLE);
}
