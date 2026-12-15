use openaide_app_server_protocol::errors::{ProtocolError, ProtocolErrorCode};
use openaide_app_server_protocol::ids::{AgentId, ProjectId, TaskId, WorktreeId};
use openaide_app_server_protocol::snapshot::{
    NativeSessionReference, NativeSessionSummary, TaskAttentionEvent, TaskAttentionReason,
    TaskStatus as ProtocolTaskStatus, TaskSummary, TaskTitle, TaskTitleSource,
};

use crate::projects::ProjectIdentity;
use crate::protocol::model::{TaskStatus, TaskSummary as LegacyTaskSummary};
use crate::storage::records::{
    TaskAttentionEvent as StoredTaskAttentionEvent,
    TaskAttentionReason as StoredTaskAttentionReason, TaskRecord, TaskTitle as StoredTaskTitle,
    TaskTitleSource as StoredTaskTitleSource,
};

pub(crate) fn native_session_summary(
    entry: crate::native_sessions::catalog::NativeSessionCatalogEntry,
    project_id: ProjectId,
) -> NativeSessionSummary {
    NativeSessionSummary {
        reference: NativeSessionReference {
            agent_id: AgentId::from(entry.observation.reference.agent_id),
            session_id: entry.observation.reference.session_id,
        },
        project_id,
        workspace_root: entry.workspace_root,
        worktree_id: None,
        title: entry
            .user_title
            .or(entry.observation.title)
            .or(entry.local_fallback_title),
        pinned: entry.pinned,
        last_activity: entry.observation.last_activity,
    }
}

pub(crate) fn project_task_summary(record: TaskRecord) -> TaskSummary {
    let has_messages = record.message_history_version > 0;
    project_task_summary_with_has_messages(record, has_messages)
}

pub(crate) fn project_task_summary_with_has_messages(
    record: TaskRecord,
    has_messages: bool,
) -> TaskSummary {
    let title = record.title.effective().cloned().map(project_title);
    let status = project_status_with_preparation(
        record.status,
        &record.preparation,
        record.background_only(),
    );
    let lifecycle = project_task_lifecycle(&record.lifecycle);
    let workspace_available = std::path::Path::new(&record.workspace_root).is_dir();
    TaskSummary {
        task_id: TaskId::from(record.task_id),
        project_id: ProjectIdentity::from_workspace_root(
            record
                .project_root
                .as_deref()
                .unwrap_or(&record.workspace_root),
        )
        .project_id,
        agent_id: AgentId::from(record.agent_id),
        lifecycle,
        title,
        status,
        updated_at: record.updated_at,
        last_activity: record.last_activity,
        unread: record.unread,
        pinned: record.pinned,
        attention: record.attention.map(project_attention),
        has_messages,
        worktree_id: record.worktree_id.map(WorktreeId::from),
        workspace_available,
    }
}

fn project_title(title: StoredTaskTitle) -> TaskTitle {
    TaskTitle {
        value: title.value().to_string(),
        source: match title.source() {
            StoredTaskTitleSource::Prompt => TaskTitleSource::Prompt,
            StoredTaskTitleSource::Agent => TaskTitleSource::Agent,
            StoredTaskTitleSource::User => TaskTitleSource::User,
        },
    }
}

pub(crate) fn project_status_with_preparation(
    status: TaskStatus,
    preparation: &crate::storage::records::TaskPreparationRecord,
    background_only: bool,
) -> ProtocolTaskStatus {
    if matches!(
        preparation,
        crate::storage::records::TaskPreparationRecord::Needed
            | crate::storage::records::TaskPreparationRecord::Preparing
    ) {
        return ProtocolTaskStatus::Preparing;
    }
    project_status(status, background_only)
}

pub(crate) fn project_legacy_task_summary(
    summary: LegacyTaskSummary,
    has_messages: bool,
    lifecycle: openaide_app_server_protocol::snapshot::TaskLifecycle,
) -> TaskSummary {
    let workspace_available = std::path::Path::new(&summary.workspace_root).is_dir();
    TaskSummary {
        task_id: TaskId::from(summary.task_id),
        project_id: ProjectIdentity::from_workspace_root(
            summary
                .project_root
                .as_deref()
                .unwrap_or(&summary.workspace_root),
        )
        .project_id,
        agent_id: AgentId::from(summary.agent_id),
        lifecycle,
        title: summary.title.map(project_title),
        status: project_status(
            summary.status,
            summary
                .background_work
                .as_ref()
                .is_some_and(|work| work.held),
        ),
        updated_at: summary.updated_at,
        last_activity: summary.last_activity,
        unread: summary.unread,
        pinned: summary.pinned,
        attention: summary.attention.map(project_attention),
        has_messages,
        worktree_id: summary.worktree_id.map(WorktreeId::from),
        workspace_available,
    }
}

pub(crate) fn project_task_lifecycle(
    lifecycle: &crate::storage::records::TaskLifecycle,
) -> openaide_app_server_protocol::snapshot::TaskLifecycle {
    match lifecycle {
        crate::storage::records::TaskLifecycle::Prepared { .. } => {
            openaide_app_server_protocol::snapshot::TaskLifecycle::Prepared
        }
        crate::storage::records::TaskLifecycle::Open => {
            openaide_app_server_protocol::snapshot::TaskLifecycle::Open
        }
        crate::storage::records::TaskLifecycle::Archived => {
            openaide_app_server_protocol::snapshot::TaskLifecycle::Archived
        }
    }
}

fn project_attention(attention: StoredTaskAttentionEvent) -> TaskAttentionEvent {
    TaskAttentionEvent {
        notification_client_id: attention.notification_client_id,
        event_id: attention.event_id,
        reason: match attention.reason {
            StoredTaskAttentionReason::Finished => TaskAttentionReason::Finished,
            StoredTaskAttentionReason::NeedsPermission => TaskAttentionReason::NeedsPermission,
            StoredTaskAttentionReason::NeedsAnswer => TaskAttentionReason::NeedsAnswer,
            StoredTaskAttentionReason::Stopped => TaskAttentionReason::Stopped,
            StoredTaskAttentionReason::Failed => TaskAttentionReason::Failed,
        },
        occurred_at: attention.occurred_at,
    }
}

/// `background_only` is the single place the display-only `Background` status
/// is derived; the stored status of such a Task stays `Active`.
pub(crate) fn project_status(status: TaskStatus, background_only: bool) -> ProtocolTaskStatus {
    match status {
        TaskStatus::Starting => ProtocolTaskStatus::Starting,
        TaskStatus::Active if background_only => ProtocolTaskStatus::Background,
        TaskStatus::Active => ProtocolTaskStatus::Running,
        TaskStatus::Stopping => ProtocolTaskStatus::Stopping,
        TaskStatus::Inactive => ProtocolTaskStatus::Idle,
        TaskStatus::Failed => ProtocolTaskStatus::Failed,
        TaskStatus::Completed => ProtocolTaskStatus::Completed,
        TaskStatus::Waiting => ProtocolTaskStatus::Waiting,
    }
}

pub(crate) fn snapshot_read_error(error: impl std::fmt::Display) -> ProtocolError {
    ProtocolError {
        code: ProtocolErrorCode::Internal,
        message: format!("Failed to read task navigation snapshot: {error}"),
        recoverable: true,
        target: None,
    }
}

#[cfg(test)]
#[path = "task_navigation_tests.rs"]
mod tests;
