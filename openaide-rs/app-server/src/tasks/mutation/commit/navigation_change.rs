use openaide_app_server_protocol::snapshot::TaskSummary;

use super::ChangedFields;
use crate::navigation::TaskRow;
use crate::storage::records::TaskRecord;

/// The Task's Navigation row after a commit that changed anything Navigation reads of it. Also
/// for a Task Navigation does not show: it still owns its Native Session.
pub(super) fn navigation_change(
    original: &TaskRecord,
    task: &TaskRecord,
    fields: ChangedFields,
    summary: &TaskSummary,
) -> Option<Box<TaskRow>> {
    let changed = fields.summary
        || fields.lifecycle
        || original.last_user_send_at != task.last_user_send_at
        || original.pinned != task.pinned
        || original.worktree_id != task.worktree_id
        || original.project_root != task.project_root
        || original.tombstoned != task.tombstoned
        || original.agent_session_id != task.agent_session_id;
    changed.then(|| navigation_row(task, summary))
}

pub(super) fn navigation_row(task: &TaskRecord, summary: &TaskSummary) -> Box<TaskRow> {
    Box::new(TaskRow::new(task, summary.clone()))
}
