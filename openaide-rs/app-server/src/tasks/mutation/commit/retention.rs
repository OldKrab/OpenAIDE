use crate::protocol::errors::RuntimeError;
use crate::tasks::mutation::{TaskCommitOptions, TaskMutations};

pub(in crate::tasks::mutation) fn purge_task_if_retention_expired(
    target: &TaskMutations,
    task_id: &str,
    now_millis: i128,
    cutoff_millis: i128,
    process_protected: bool,
    before_purge: impl FnOnce(&crate::storage::records::TaskRecord) -> Result<(), RuntimeError>,
) -> Result<bool, RuntimeError> {
    let guard = target.lock();
    // Startup maintenance visits every Task, so the decision runs on catalog
    // metadata: loading a Chat here would hydrate (and convert) all of them
    // (ADR-0078). Only a Task about to be tombstoned is hydrated.
    let metadata = target.store.read_task_metadata(task_id)?;
    if metadata.tombstoned {
        drop(guard);
        purge_files(target, task_id)?;
        return Ok(true);
    }
    let marker = target.store.task_journal().task_last_used_millis(task_id)?;
    if marker.is_none() {
        // Older stores could not record client opens. Start a measured grace
        // period instead of destructively guessing at legacy read recency.
        target
            .store
            .task_journal()
            .mark_task_used(task_id, now_millis)?;
        return Ok(false);
    }
    let is_expired = |task: &crate::storage::records::TaskRecord| {
        crate::tasks::retention::is_expired_idle_unpinned(
            task,
            marker,
            cutoff_millis,
            process_protected,
        )
    };
    if !is_expired(&metadata) {
        return Ok(false);
    }
    // The Chat loads only now, and the loaded record decides again so a change
    // between the two reads cannot purge a Task that is no longer expired.
    let mut task = target.store.read_task(task_id)?;
    if task.tombstoned {
        drop(guard);
        purge_files(target, task_id)?;
        return Ok(true);
    }
    if !is_expired(&task) {
        return Ok(false);
    }

    // Persist any cross-store visibility intent before the Task tombstone. A crash
    // must not delete the Task first and let its Agent session reappear in Navigation.
    before_purge(&task)?;

    let original = task.clone();
    task.tombstoned = true;
    let facts = super::persist_changed_task(
        target,
        &original,
        &mut task,
        TaskCommitOptions::metadata(),
        Vec::new(),
        Vec::new(),
    )?;
    super::notify_task_changed(target, &facts);
    drop(guard);
    purge_files(target, task_id)?;
    Ok(true)
}

/// Deletes a tombstoned Task's files and says so.
pub(in crate::tasks::mutation) fn purge_files(
    target: &TaskMutations,
    task_id: &str,
) -> Result<(), RuntimeError> {
    target.store.task_journal().purge_tombstoned_task(task_id)?;
    target.notifier.task_purged(task_id);
    Ok(())
}
