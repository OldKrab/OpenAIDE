//! The Chat part of a subscription reply, shared by the Task and a Subagent History
//! (ADR-0086): the frames after a client's known version projected into the changes a live
//! subscriber receives for the same transactions, or the reason the client takes the whole Chat.

use openaide_app_server_protocol::events::TaskChatChange;
use openaide_app_server_protocol::state::ChatSync;

use super::project_chat_item;
use crate::protocol::errors::RuntimeError;
use crate::storage::records::StoredMessage;
use crate::storage::task_journal::{ChatChangesSince, ChatFrameChanges, TaskOperation};

/// Why a subscription answered with the whole Chat.
#[derive(Debug, Clone, Copy)]
pub(super) enum FullReason {
    NoKnownVersion,
    TooOld,
    Ahead,
    /// The frames could not be projected or read; the whole Chat is always a correct answer.
    Unresolvable,
}

impl FullReason {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::NoKnownVersion => "noKnownVersion",
            Self::TooOld => "tooOld",
            Self::Ahead => "ahead",
            Self::Unresolvable => "unresolvable",
        }
    }
}

/// What the log says about the frames after a known version.
pub(super) enum Resolved {
    /// The client's Chat is the latest.
    Current,
    /// The committed frames to project, oldest first.
    Frames(Vec<ChatFrameChanges>),
}

/// Reads the log's answer: the frames to project, or the reason to send the whole Chat.
pub(super) fn resolve(
    changes: Result<ChatChangesSince, RuntimeError>,
) -> Result<Resolved, FullReason> {
    match changes {
        Ok(ChatChangesSince::Deltas { frames, .. }) => Ok(Resolved::Frames(frames)),
        Ok(ChatChangesSince::Current { .. }) => Ok(Resolved::Current),
        Ok(ChatChangesSince::TooOld { .. }) => Err(FullReason::TooOld),
        Ok(ChatChangesSince::Ahead { .. }) => Err(FullReason::Ahead),
        // The store logged the failure.
        Err(_) => Err(FullReason::Unresolvable),
    }
}

/// The deltas of `frames` against `messages`, the Chat the frames lead to.
pub(super) fn deltas(
    frames: &[ChatFrameChanges],
    messages: &[StoredMessage],
) -> Result<ChatSync, FullReason> {
    project_frames(frames, messages)
        .map(|changes| ChatSync::Deltas { changes })
        .ok_or(FullReason::Unresolvable)
}

/// Projects frame operations into the changes a live subscriber receives for the same
/// transactions. `None` when an operation is not a delta or a touched message is missing.
fn project_frames(
    frames: &[ChatFrameChanges],
    messages: &[StoredMessage],
) -> Option<Vec<TaskChatChange>> {
    let mut changes = Vec::new();
    for frame in frames {
        for operation in &frame.operations {
            match operation {
                TaskOperation::AppendMessage { message } => changes.push(TaskChatChange::Append {
                    item: project_chat_item(&message.chat),
                }),
                TaskOperation::UpsertMessage { message } => changes.push(TaskChatChange::Upsert {
                    item: project_chat_item(&message.chat),
                }),
                TaskOperation::AppendText { identity, text, .. } => {
                    let message_id = messages
                        .iter()
                        .find(|stored| stored.chat.identity == *identity)?
                        .chat
                        .message_id
                        .clone();
                    changes.push(TaskChatChange::AppendText {
                        message_id: message_id.into(),
                        text: text.clone(),
                    });
                }
                // Neither changes a Chat item.
                TaskOperation::ReplaceMessageMeta { .. } | TaskOperation::CommitArtifact { .. } => {
                }
                // A replacement is read as `TooOld`; the rest never reach a Chat frame.
                TaskOperation::ReplaceMessages { .. }
                | TaskOperation::ReplaceProjection { .. }
                | TaskOperation::ReplaceTask { .. }
                | TaskOperation::Create { .. } => return None,
            }
        }
    }
    Some(changes)
}
