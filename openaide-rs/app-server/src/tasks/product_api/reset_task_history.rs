use std::collections::HashSet;

use openaide_app_server_protocol::errors::ProtocolError;

use crate::agent::AgentSessionKey;
use crate::storage::records::TaskRecord;

use super::{protocol_error_from_runtime, TaskProductApi};

impl TaskProductApi {
    /// Settles runtime ownership before removing only OpenAIDE's local Task data. Settling waits
    /// for Agents and holds nothing shared meanwhile, so what the removed Tasks began since is
    /// settled after the removal. A Task created after it is left alone.
    pub(super) fn reset_local_task_history(&self) -> Result<(), ProtocolError> {
        let started_at = std::time::Instant::now();
        crate::logging::info("task_history_reset_started", serde_json::json!({}));
        self.turn_runner
            .settle_for_task_history_reset(|_| true)
            .map_err(protocol_error_from_runtime)?;
        let settled = self.store.task_journal().list_task_records();
        let mut closed = HashSet::new();
        for session in settled.iter().filter_map(session_key) {
            self.turn_runner
                .close_session_for_task_history_reset(&session)
                .map_err(protocol_error_from_runtime)?;
            closed.insert(session);
        }

        let removed = self.remove_local_task_history()?;
        for task in &removed {
            self.turn_acceptance.retire_for_idle_task(&task.task_id);
            self.history_sync.clear_task_state(&task.task_id);
        }
        let removed_ids = removed
            .iter()
            .map(|task| task.task_id.as_str())
            .collect::<HashSet<_>>();
        let late_sessions = removed
            .iter()
            .filter_map(session_key)
            .filter(|session| !closed.contains(session));
        self.settle_after_removal(&removed_ids, late_sessions);
        crate::logging::info(
            "task_history_reset_completed",
            serde_json::json!({
                "task_count": removed.len(),
                "duration_ms": started_at.elapsed().as_millis(),
            }),
        );
        Ok(())
    }

    fn remove_local_task_history(&self) -> Result<Vec<TaskRecord>, ProtocolError> {
        let _adoption = self.lock_native_adoption()?;
        // No Task is saved between listing what is removed and announcing it.
        let _store = self.mutations.lock();
        let tasks = self.store.task_journal().list_task_records();
        let announced = tasks
            .iter()
            .map(|task| (task.task_id.clone().into(), task.revision.saturating_add(1)))
            .collect::<Vec<_>>();
        self.store
            .reset_task_history()
            .map_err(protocol_error_from_runtime)?;
        self.task_notifier.task_history_reset(announced);
        Ok(tasks)
    }

    /// The history is already gone, so a Turn or session that is hard to stop fails nothing.
    fn settle_after_removal(
        &self,
        removed: &HashSet<&str>,
        sessions: impl Iterator<Item = AgentSessionKey>,
    ) {
        let settled = self
            .turn_runner
            .settle_for_task_history_reset(|task_id| removed.contains(task_id))
            .is_ok();
        let (mut session_count, mut failed_count) = (0, 0);
        for session in sessions {
            session_count += 1;
            let closed = self
                .turn_runner
                .close_session_for_task_history_reset(&session);
            failed_count += usize::from(closed.is_err());
        }
        if session_count > 0 || !settled {
            crate::logging::warn(
                "task_history_reset_late_work",
                serde_json::json!({
                    "turns_settled": settled,
                    "session_count": session_count,
                    "failed_count": failed_count,
                }),
            );
        }
    }
}

fn session_key(task: &TaskRecord) -> Option<AgentSessionKey> {
    let session_id = task.agent_session_id.clone()?;
    Some(AgentSessionKey::new(task.agent_id.clone(), session_id))
}
