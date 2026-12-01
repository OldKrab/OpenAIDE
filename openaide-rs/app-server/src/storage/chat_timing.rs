//! App Server-clock timing for Chat rows, shared by every Chat (the Task's and a
//! Subagent's) because one edit path writes both.
//!
//! Timing is recorded only for moments this process witnessed: a row first seen
//! already settled, or rebuilt from a native session, never gains a start, so
//! Chat shows no duration instead of a misleading one. A Tool the Agent only
//! announced has not started, so its run starts when it does.

use crate::protocol::model::{
    ActivityStatus, ActivityStep, ChatMessage, ChatTiming, NormalizedMessage, ObservedSpan,
};

/// Timing for a row entering Chat: a user message records when it was accepted,
/// and work that is still in progress records its start.
pub(crate) fn first_observation(message: &NormalizedMessage) -> ChatTiming {
    let observed_at = || message.created_at().to_string();
    ChatTiming {
        sent_at: matches!(message, NormalizedMessage::User { .. }).then(observed_at),
        run: (message.is_in_progress() && !message.is_awaiting_start()).then(|| ObservedSpan {
            started_at: observed_at(),
            ended_at: None,
        }),
        closed_turn: None,
    }
}

/// Timing for a row whose message an Agent update is replacing. The start is
/// never invented here: a row without one stays untimed even if it reports
/// running again, unless this process saw it announced and now sees it start.
pub(crate) fn carried_over(
    existing: &ChatTiming,
    existing_message: &NormalizedMessage,
    replacement: &NormalizedMessage,
    now: &str,
) -> ChatTiming {
    let mut timing = existing.clone();
    if timing.run.is_none()
        && existing_message.is_awaiting_start()
        && replacement.is_in_progress()
        && !replacement.is_awaiting_start()
    {
        timing.run = Some(ObservedSpan {
            started_at: now.to_string(),
            ended_at: None,
        });
        return timing;
    }
    if let Some(run) = &mut timing.run {
        if replacement.is_in_progress() {
            run.ended_at = None;
        } else if run.ended_at.is_none() {
            run.ended_at = Some(now.to_string());
        }
    }
    timing
}

/// Settles a running Activity and its running steps, closing its observed run.
pub(crate) fn finish_running_activity(
    chat: &mut ChatMessage,
    status: ActivityStatus,
    now: &str,
) -> bool {
    let NormalizedMessage::Activity {
        status: activity_status,
        steps,
        ..
    } = &mut chat.message
    else {
        return false;
    };
    if *activity_status != ActivityStatus::Running {
        return false;
    }
    *activity_status = status;
    for step in steps {
        match step {
            ActivityStep::Tool {
                status: step_status,
                ..
            }
            | ActivityStep::Command {
                status: step_status,
                ..
            }
            | ActivityStep::Subagent {
                status: step_status,
                ..
            } if *step_status == ActivityStatus::Running => *step_status = status,
            _ => {}
        }
    }
    if let Some(run) = &mut chat.timing.run {
        run.ended_at.get_or_insert_with(|| now.to_string());
    }
    true
}
