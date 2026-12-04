use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use crate::storage::task_journal::model::{CommittedTaskBatch, TaskStorageFailure};
use crate::storage::task_journal::scheduler::{NextWork, QueuedWrite, Scheduler};

use super::{commit_batch, current_commit, resolve_batch, CommitContext};

/// Far beyond the scheduler's batching window: a write this old waited behind other work.
const SLOW_WRITE_WAIT: Duration = Duration::from_secs(1);

pub(super) fn run(
    context: CommitContext,
    scheduler: Arc<Scheduler>,
    commit_subscribers: Arc<Mutex<Vec<mpsc::Sender<CommittedTaskBatch>>>>,
    failure_subscribers: Arc<Mutex<Vec<mpsc::Sender<TaskStorageFailure>>>>,
) {
    loop {
        match scheduler.next() {
            NextWork::Batch { task_id, writes } if writes[0].write.is_subagent() => {
                log_slow_wait(&task_id, &writes);
                super::subagent_batch::commit(
                    &context,
                    &task_id,
                    writes,
                    &commit_subscribers,
                    &failure_subscribers,
                );
            }
            NextWork::Batch { task_id, writes } => {
                log_slow_wait(&task_id, &writes);
                context.faults.panic_if_armed();
                let result = commit_batch(&context, &task_id, &writes);
                if let Ok(Some(committed)) = &result {
                    broadcast(&commit_subscribers, committed.clone());
                } else if result.is_err() {
                    broadcast(
                        &failure_subscribers,
                        TaskStorageFailure {
                            task_id: task_id.clone(),
                        },
                    );
                }
                let receipt_result = match result {
                    Ok(Some(committed)) => Ok(committed),
                    Ok(None) => current_commit(&context.projections, &task_id),
                    Err(error) => Err(error),
                };
                resolve_batch(writes, receipt_result);
            }
            NextWork::Reset(reply) => {
                let result = super::reset::clear(&context);
                scheduler.finish_reset();
                let _ = reply.send(result);
            }
            NextWork::Purge { task_id, reply } => {
                let result = super::purge::tombstoned_task(&context, &task_id);
                scheduler.finish_purge();
                let _ = reply.send(result);
            }
            NextWork::Shutdown(reply) => {
                let _ = reply.send(());
                return;
            }
            NextWork::Closed => return,
        }
    }
}

/// Every Task's writes share this one worker, so a write that waited long names the delay
/// the work before it caused, such as a compaction check reading a large Task.
fn log_slow_wait(task_id: &str, writes: &[QueuedWrite]) {
    let Some(waited) = writes.iter().map(QueuedWrite::queued_for).max() else {
        return;
    };
    if waited >= SLOW_WRITE_WAIT {
        crate::logging::info(
            "task_journal_write_wait_slow",
            serde_json::json!({
                "operation": "task_journal_write",
                "task_id": task_id,
                "write_count": writes.len(),
                "wait_ms": waited.as_millis() as u64,
            }),
        );
    }
}

pub(super) fn broadcast<T: Clone>(subscribers: &Mutex<Vec<mpsc::Sender<T>>>, event: T) {
    subscribers
        .lock()
        .expect("Task journal subscribers poisoned")
        .retain(|subscriber| subscriber.send(event.clone()).is_ok());
}
