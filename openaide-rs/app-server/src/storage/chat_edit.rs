//! The edits one Chat takes, shared by the Task's Chat and every Subagent's
//! Chat (ADR-0076): both are the same rows with the same merge rules, so one
//! implementation keeps their Tool rows, permission outcomes, timing and
//! metadata from drifting apart. Nothing here touches the disk or knows which
//! Chat it edits; the caller owns persistence and publication.

use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{
    ActivityStep, AgentMessagePart, ChatMessage, NormalizedMessage, ToolPermissionOutcome,
};
use crate::storage::chat_timing;
use crate::storage::cursor;
use crate::storage::records::{MessageMeta, StoredMessage};
use crate::storage::task_journal::TaskOperation;
use crate::task_events::CommittedChatChange;
use std::collections::HashSet;

/// What appending one streamed Agent part did to the Chat.
pub(crate) enum AgentMessageAppend {
    Appended(StoredMessage),
    TextAppended { message_id: String },
    PartAppended(StoredMessage),
}

fn next_sequence(messages: &[StoredMessage]) -> u64 {
    messages
        .last()
        .map(|message| message.sequence.saturating_add(1))
        .unwrap_or(1)
}

fn new_row(sequence: u64, message: NormalizedMessage) -> ChatMessage {
    let identity = message.identity();
    ChatMessage {
        cursor: cursor::from_sequence(sequence),
        message_id: identity.clone(),
        identity,
        message_type: message.message_type().to_string(),
        message,
        timing: Default::default(),
    }
}

/// Appends a new row, recording the timing this process observed for it.
pub(crate) fn append_message(
    messages: &mut Vec<StoredMessage>,
    message: NormalizedMessage,
) -> StoredMessage {
    let sequence = next_sequence(messages);
    let mut chat = new_row(sequence, message);
    chat.timing = chat_timing::first_observation(&chat.message);
    let stored = StoredMessage { sequence, chat };
    messages.push(stored.clone());
    stored
}

/// Appends a pre-identified row while the caller owns its message-id/identity
/// distinction.
pub(crate) fn append_chat_message(
    messages: &mut Vec<StoredMessage>,
    mut message: ChatMessage,
) -> StoredMessage {
    let sequence = next_sequence(messages);
    message.cursor = cursor::from_sequence(sequence);
    if message.timing.is_empty() {
        message.timing = chat_timing::first_observation(&message.message);
    }
    let stored = StoredMessage {
        sequence,
        chat: message,
    };
    messages.push(stored.clone());
    stored
}

/// Replaces the row with `message`'s identity, or appends it. A replacement
/// keeps what the Agent does not resend: permission outcomes, the creation time,
/// and observed timing.
pub(crate) fn upsert_message(
    messages: &mut Vec<StoredMessage>,
    message: NormalizedMessage,
    now: &str,
) -> StoredMessage {
    let identity = message.identity();
    let Some(stored) = messages
        .iter_mut()
        .find(|stored| stored.chat.identity == identity)
    else {
        return append_message(messages, message);
    };
    let mut chat = new_row(stored.sequence, message);
    chat.message
        .preserve_tool_permission_outcomes_from(&stored.chat.message);
    chat.cursor = stored.chat.cursor.clone();
    chat.message_id = stored.chat.message_id.clone();
    chat.message.preserve_created_at_from(&stored.chat.message);
    chat.timing = chat_timing::carried_over(
        &stored.chat.timing,
        &stored.chat.message,
        &chat.message,
        now,
    );
    stored.chat = chat;
    stored.clone()
}

/// Appends one streamed chunk to the row with its identity, or adds the row.
/// `mismatch` is the error when the chunk's kind or channel differs from the
/// stored row.
pub(crate) fn append_message_part(
    messages: &mut Vec<StoredMessage>,
    message: NormalizedMessage,
) -> Result<AgentMessageAppend, RuntimeError> {
    let identity = message.identity();
    let Some(stored) = messages
        .iter_mut()
        .find(|stored| stored.chat.identity == identity)
    else {
        let sequence = next_sequence(messages);
        let stored = StoredMessage {
            sequence,
            chat: new_row(sequence, message),
        };
        messages.push(stored.clone());
        return Ok(AgentMessageAppend::Appended(stored));
    };
    let text_appended = append_part(&mut stored.chat.message, message)?;
    Ok(if text_appended {
        AgentMessageAppend::TextAppended {
            message_id: stored.chat.message_id.clone(),
        }
    } else {
        AgentMessageAppend::PartAppended(stored.clone())
    })
}

/// Returns whether the incoming chunk extended the last text part.
fn append_part(
    existing: &mut NormalizedMessage,
    incoming: NormalizedMessage,
) -> Result<bool, RuntimeError> {
    match (existing, incoming) {
        (
            NormalizedMessage::AgentMessage { role, parts, .. },
            NormalizedMessage::AgentMessage {
                role: incoming_role,
                parts: incoming_parts,
                ..
            },
        ) if *role == incoming_role && incoming_parts.len() == 1 => {
            let part = incoming_parts.into_iter().next().expect("one checked part");
            if let (Some(AgentMessagePart::Text { text }), AgentMessagePart::Text { text: chunk }) =
                (parts.last_mut(), &part)
            {
                text.push_str(chunk);
                Ok(true)
            } else {
                parts.push(part);
                Ok(false)
            }
        }
        (
            NormalizedMessage::User {
                text, attachments, ..
            },
            NormalizedMessage::User {
                text: chunk,
                attachments: incoming_attachments,
                ..
            },
        ) => {
            text.push_str(&chunk);
            attachments.extend(incoming_attachments);
            Ok(false)
        }
        _ => Err(RuntimeError::Conflict(
            "ACP message id changed content channel".to_string(),
        )),
    }
}

/// Stores a permission decision on the Tool step it answered. Returns the
/// changed row, or `None` when no such Tool step exists.
pub(crate) fn record_permission_outcome(
    messages: &mut [StoredMessage],
    activity_identity: &str,
    tool_call_id: &str,
    outcome: ToolPermissionOutcome,
) -> Option<StoredMessage> {
    let stored = messages
        .iter_mut()
        .find(|stored| stored.chat.identity == activity_identity)?;
    let NormalizedMessage::Activity { steps, .. } = &mut stored.chat.message else {
        return None;
    };
    let outcomes = steps.iter_mut().find_map(|step| match step {
        ActivityStep::Tool {
            tool_call_id: Some(id),
            permission_outcomes,
            ..
        } if id == tool_call_id => Some(permission_outcomes),
        _ => None,
    })?;
    if let Some(existing) = outcomes
        .iter_mut()
        .find(|existing| existing.request_id == outcome.request_id)
    {
        *existing = outcome;
    } else {
        outcomes.push(outcome);
    }
    Some(stored.clone())
}

/// Advances Chat metadata after a change, keeping its timestamp strictly
/// increasing and never below `minimum_updated_at`.
pub(crate) fn advance_meta(
    task_id: &str,
    messages: &[StoredMessage],
    meta: &mut MessageMeta,
    minimum_updated_at: u128,
) {
    let previous = meta
        .local_history_updated_at
        .parse::<u128>()
        .unwrap_or_default();
    let now = crate::time::now_string()
        .parse::<u128>()
        .unwrap_or_default();
    *meta = MessageMeta {
        task_id: task_id.to_string(),
        version: meta.version.saturating_add(1).max(messages.len() as u64),
        message_count: messages.len() as u64,
        local_history_updated_at: now
            .max(previous.saturating_add(1))
            .max(minimum_updated_at)
            .to_string(),
        first_cursor: messages.first().map(|message| message.chat.cursor.clone()),
        last_cursor: messages.last().map(|message| message.chat.cursor.clone()),
    };
}

/// The plan facts of one Chat: its live plan, and the row that recorded the
/// last fully completed plan so a later completion updates it in place.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlanState {
    pub(crate) current_plan: Option<crate::protocol::model::AgentPlan>,
    pub(crate) completed_plan_message_id: Option<String>,
}

// A reduction is produced once per plan event and consumed at once, so boxing the
// row would only add an allocation.
#[allow(clippy::large_enum_variant)]
pub(crate) enum PlanReduction {
    Unchanged,
    /// The plan state after the event, and the Completed Plan row to upsert
    /// when every entry completed.
    Changed {
        state: PlanState,
        completed_row: Option<NormalizedMessage>,
    },
}

/// Applies an Agent plan update to a Chat's plan state. An empty plan clears
/// it; a fully completed plan becomes a Completed Plan row and leaves no live
/// plan; any other plan replaces the live one. `scope_id` (the Agent session or
/// Subagent) keeps generated row ids apart between Chats.
pub(crate) fn reduce_plan(
    state: &PlanState,
    plan: crate::protocol::model::AgentPlan,
    now: &str,
    scope_id: &str,
) -> PlanReduction {
    use crate::protocol::model::AgentPlanStatus;
    if plan.entries.is_empty() {
        if state.current_plan.is_none() && state.completed_plan_message_id.is_none() {
            return PlanReduction::Unchanged;
        }
        return PlanReduction::Changed {
            state: PlanState::default(),
            completed_row: None,
        };
    }
    if plan
        .entries
        .iter()
        .all(|entry| entry.status == AgentPlanStatus::Completed)
    {
        let id = state
            .completed_plan_message_id
            .clone()
            .unwrap_or_else(|| format!("acp_plan:{scope_id}:{}", uuid::Uuid::new_v4()));
        return PlanReduction::Changed {
            state: PlanState {
                current_plan: None,
                completed_plan_message_id: Some(id.clone()),
            },
            completed_row: Some(NormalizedMessage::CompletedPlan {
                id,
                entries: plan.entries,
                created_at: now.to_string(),
            }),
        };
    }
    let next = Some(plan);
    if state.current_plan == next && state.completed_plan_message_id.is_none() {
        return PlanReduction::Unchanged;
    }
    PlanReduction::Changed {
        state: PlanState {
            current_plan: next,
            completed_plan_message_id: None,
        },
        completed_row: None,
    }
}

/// Converts one transaction's committed Chat changes into the storage delta
/// that records them, for the Task's Chat and a Subagent's alike: one
/// operation per changed message (a message appended or replaced in the
/// transaction journals its final state once), streamed text as text appends,
/// and the final metadata last. A replacement journals the whole Chat.
pub(crate) fn chat_operations(
    messages: &[StoredMessage],
    meta: &MessageMeta,
    chat: &[CommittedChatChange],
) -> Result<Vec<TaskOperation>, RuntimeError> {
    let mut operations = Vec::new();
    if chat.is_empty() {
        return Ok(operations);
    }
    if chat
        .iter()
        .any(|change| matches!(change, CommittedChatChange::Replace))
    {
        operations.push(TaskOperation::ReplaceMessages {
            messages: messages.to_vec(),
            message_meta: Box::new(meta.clone()),
        });
        return Ok(operations);
    }

    let appended = chat
        .iter()
        .filter_map(|change| match change {
            CommittedChatChange::Append { item } => Some(item.message_id.as_str()),
            _ => None,
        })
        .collect::<HashSet<_>>();
    let upserted = chat
        .iter()
        .filter_map(|change| match change {
            CommittedChatChange::Upsert { item } => Some(item.message_id.as_str()),
            _ => None,
        })
        .collect::<HashSet<_>>();
    let mut emitted = HashSet::new();
    for change in chat {
        let message_id = match change {
            CommittedChatChange::Append { item } | CommittedChatChange::Upsert { item } => {
                item.message_id.as_str()
            }
            CommittedChatChange::AppendText { message_id, .. } => message_id.as_str(),
            CommittedChatChange::Replace => unreachable!("replacement handled above"),
        };
        let stored = messages
            .iter()
            .find(|stored| stored.chat.message_id == message_id)
            .ok_or_else(|| {
                RuntimeError::Internal(
                    "Committed Chat change is missing from its durable projection".to_string(),
                )
            })?;
        if appended.contains(message_id) {
            if emitted.insert(message_id) {
                operations.push(TaskOperation::AppendMessage {
                    message: Box::new(stored.clone()),
                });
            }
        } else if upserted.contains(message_id) {
            if emitted.insert(message_id) {
                operations.push(TaskOperation::UpsertMessage {
                    message: Box::new(stored.clone()),
                });
            }
        } else if let CommittedChatChange::AppendText { text, .. } = change {
            operations.push(TaskOperation::AppendText {
                identity: stored.chat.identity.clone(),
                text: text.clone(),
                local_history_updated_at: meta.local_history_updated_at.clone(),
                task_updated_at: None,
            });
        }
    }
    operations.push(TaskOperation::ReplaceMessageMeta {
        message_meta: Box::new(meta.clone()),
    });
    Ok(operations)
}
