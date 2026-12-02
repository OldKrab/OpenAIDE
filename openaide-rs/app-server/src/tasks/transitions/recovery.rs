use crate::protocol::errors::RuntimeError;
use crate::protocol::model::TaskStatus;
use crate::storage::records::{TaskAttentionReason, TaskRecord};
use crate::task_recovery::volatile_recovery_plan;
use crate::tasks::mutation::TaskMutationResult;
use crate::time::now_string;

use super::active_work_end::apply_active_work_end;
use super::helpers::chat_commit_options;
use super::{ActiveWorkEnd, TaskTransitions};

impl TaskTransitions {
    pub(crate) fn recover_volatile_runtime_state(&self) -> Result<(), RuntimeError> {
        for task in self.recoverable_records()? {
            // Catalog metadata is sufficient to reject stable Tasks. Hydrate Chat only for
            // Tasks whose process-local state may actually need restart recovery.
            if volatile_recovery_plan(&task).is_none() && task.message_queue.items.is_empty() {
                continue;
            }
            let task_id = task.task_id;
            let mut active_work_ended = false;
            self.mutations
                .commit_existing_task(&task_id, chat_commit_options(), |ctx| {
                    let now = now_string();
                    let plan = volatile_recovery_plan(ctx.task());
                    if plan.as_ref().is_some_and(|plan| plan.interrupt_active_turn) {
                        apply_active_work_end(ctx, &ActiveWorkEnd::Restarted, now.clone())?;
                        active_work_ended = true;
                    }
                    if !ctx.task().message_queue.items.is_empty() {
                        let queue = &mut ctx.task_mut().message_queue;
                        if queue.pause
                            != Some(crate::storage::records::TaskMessageQueuePauseRecord::Restarted)
                        {
                            queue.pause = Some(
                                crate::storage::records::TaskMessageQueuePauseRecord::Restarted,
                            );
                            queue.revision = queue.revision.saturating_add(1);
                        }
                    }
                    if plan
                        .as_ref()
                        .is_some_and(|plan| plan.mark_live_session_data_stale)
                    {
                        let task = ctx.task_mut();
                        task.mark_native_session_data_stale();
                        task.context_usage = None;
                        task.last_turn_usage = None;
                    }
                    if plan
                        .as_ref()
                        .is_some_and(|plan| plan.clear_pending_config_change)
                    {
                        // Agent I/O cannot be resumed after process restart. Preserve the
                        // monotonic sequence, but retire the volatile client mutation so
                        // App Shells can issue a fresh, explicitly ordered request.
                        ctx.task_mut().config_mutation.pending = None;
                    }
                    if plan.as_ref().is_some_and(|plan| plan.settle_orphaned_wait) {
                        // Requests live only in memory, so after a restart none of them can
                        // still hold this Task. A turn would have been interrupted above.
                        let task = ctx.task_mut();
                        task.status = TaskStatus::Inactive;
                        if task.attention.as_ref().is_some_and(|event| {
                            matches!(
                                event.reason,
                                TaskAttentionReason::NeedsAnswer
                                    | TaskAttentionReason::NeedsPermission
                            )
                        }) {
                            task.attention = None;
                        }
                        crate::logging::warn(
                            "task_orphaned_wait_recovered",
                            serde_json::json!({ "task_id": task.task_id.as_str() }),
                        );
                    }

                    Ok(TaskMutationResult::Changed)
                })?;
            if active_work_ended {
                self.close_task_requests(&task_id);
            }
        }

        Ok(())
    }

    fn recoverable_records(&self) -> Result<Vec<TaskRecord>, RuntimeError> {
        let _guard = self.mutations.lock();
        self.mutations.store().list_all_task_records()
    }
}
