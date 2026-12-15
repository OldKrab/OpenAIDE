//! App Server-clock timing for Chat rows.
//!
//! Timing is recorded only for moments this process witnessed: a row first seen
//! already settled, or rebuilt from a native session, never gains a start, so
//! Chat shows no duration instead of a misleading one. A Tool the Agent only
//! announced has not started, so its run starts when it does.

use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{
    AgentMessagePhase, AgentMessageRole, NormalizedMessage, ObservedSpan,
};
use crate::storage::records::StoredMessage;
use crate::task_events::CommittedChatChange;

use super::TaskMutationContext;

pub(super) use crate::storage::chat_timing::{finish_running_activity, first_observation};

impl TaskMutationContext<'_> {
    /// Records the active turn's duration on the Agent answer that closed it.
    /// Call before the turn fields are cleared. A turn that produced no answer
    /// records nothing: there is no row a reader would attribute the time to.
    pub(crate) fn close_turn_on_final_answer(
        &mut self,
        ended_at: &str,
        outcome: &crate::agent::AgentPromptOutcome,
    ) -> Result<(), RuntimeError> {
        let span = self.active_turn_span(ended_at);
        let final_answer = self
            .projection
            .messages
            .iter_mut()
            .rev()
            .take_while(|stored| !matches!(stored.chat.message, NormalizedMessage::User { .. }))
            .find(|stored| {
                matches!(
                    stored.chat.message,
                    NormalizedMessage::AgentMessage {
                        role: AgentMessageRole::Agent,
                        ..
                    }
                )
            });
        // Persist the outcome in the same row update as the duration. A Stop,
        // refusal or limit can arrive even after final-answer text has begun.
        let changed = final_answer.and_then(|stored| {
            if stored.chat.message.agent_phase() == Some(AgentMessagePhase::Commentary) {
                return None;
            }
            if *outcome == crate::agent::AgentPromptOutcome::EndTurn {
                stored.chat.message.confirm_final_answer();
            }
            if let Some(span) = span {
                stored.chat.timing.closed_turn = Some(span);
            }
            Some(stored.clone())
        });
        self.publish_closed_turn("final_answer", changed);
        Ok(())
    }

    /// Records the active turn's duration on the row just appended to end it,
    /// such as an interruption. Call before the turn fields are cleared.
    pub(crate) fn close_turn_on_last_row(&mut self, ended_at: &str) -> Result<(), RuntimeError> {
        let Some(span) = self.active_turn_span(ended_at) else {
            return Ok(());
        };
        let last = self.projection.messages.last_mut();
        let changed = last.map(|stored| close_turn(stored, span));
        self.publish_closed_turn("last_row", changed);
        Ok(())
    }

    fn active_turn_span(&self, ended_at: &str) -> Option<ObservedSpan> {
        Some(ObservedSpan {
            started_at: self.task().active_turn_started_at.clone()?,
            ended_at: Some(ended_at.to_string()),
        })
    }

    /// Logs every close, including one that found no row: that explains a turn
    /// whose duration Chat does not show.
    fn publish_closed_turn(&mut self, target: &'static str, changed: Option<StoredMessage>) {
        let duration_ms = changed.as_ref().and_then(|stored| {
            let span = stored.chat.timing.closed_turn.as_ref()?;
            let started = crate::time::activity_millis(&span.started_at)?;
            let ended = crate::time::activity_millis(span.ended_at.as_deref()?)?;
            Some(ended.saturating_sub(started))
        });
        crate::logging::info(
            "task_turn_duration_recorded",
            serde_json::json!({
                "task_id": self.task().task_id,
                "target": target,
                "recorded": duration_ms.is_some(),
                "answer_phase": changed.as_ref().and_then(|row| row.chat.message.agent_phase()),
                "duration_ms": duration_ms.map(|duration| duration.to_string()),
            }),
        );
        let Some(stored) = changed else {
            return;
        };
        crate::storage::message_store::advance_message_meta(self.projection, 0);
        self.chat_changes.push(CommittedChatChange::Upsert {
            item: crate::snapshots::task_snapshot::project_chat_item(&stored.chat),
        });
    }
}

fn close_turn(stored: &mut StoredMessage, span: ObservedSpan) -> StoredMessage {
    stored.chat.timing.closed_turn = Some(span);
    stored.clone()
}

#[cfg(test)]
#[path = "observed_timing_tests.rs"]
mod tests;
