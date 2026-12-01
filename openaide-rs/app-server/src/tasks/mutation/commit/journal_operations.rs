use crate::protocol::errors::RuntimeError;
use crate::storage::chat_edit::chat_operations;
use crate::storage::task_journal::{TaskOperation, TaskProjection};
use crate::task_events::CommittedChatChange;

/// Converts publication facts into the smallest authoritative storage delta.
/// Publication remains shaped for clients, while persistence retains stable
/// message identities and never serializes unchanged Chat history.
pub(super) fn journal_operations(
    projection: &TaskProjection,
    chat: &[CommittedChatChange],
) -> Result<Vec<TaskOperation>, RuntimeError> {
    let mut operations = vec![TaskOperation::ReplaceTask {
        task: Box::new(projection.task.clone()),
    }];
    operations.extend(chat_operations(
        &projection.messages,
        &projection.message_meta,
        chat,
    )?);
    Ok(operations)
}
