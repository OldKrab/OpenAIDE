use std::fs;

use crate::protocol::errors::RuntimeError;
use crate::storage::id::validate_task_id;

use super::TaskJournalStore;

const LAST_USED_FILE: &str = "last-used.ms";
const RETENTION_GRACE_FILE: &str = "retention-grace.ms";

impl TaskJournalStore {
    /// Records client use separately from semantic Task history, avoiding a
    /// full metadata journal revision for every open.
    pub(crate) fn mark_task_used(
        &self,
        task_id: &str,
        used_at_millis: i128,
    ) -> Result<(), RuntimeError> {
        validate_task_id(task_id)?;
        if used_at_millis < 0 {
            return Err(RuntimeError::InvalidParams("used_at_millis".to_string()));
        }
        let task = self
            .inner
            .catalog
            .read()
            .expect("Task catalog poisoned")
            .get(task_id)
            .cloned()
            .ok_or_else(|| RuntimeError::TaskNotFound(task_id.to_string()))?;
        if task.tombstoned {
            return Err(RuntimeError::TaskNotFound(task_id.to_string()));
        }
        if self
            .task_last_used_millis(task_id)?
            .is_some_and(|current| current >= used_at_millis)
        {
            return Ok(());
        }
        let path = self.inner.tasks_root.join(task_id).join(LAST_USED_FILE);
        crate::storage::atomic::write_bytes(&path, format!("{used_at_millis}\n").as_bytes())
    }

    pub(crate) fn task_last_used_millis(
        &self,
        task_id: &str,
    ) -> Result<Option<i128>, RuntimeError> {
        self.read_usage_marker(task_id, LAST_USED_FILE)
    }

    /// A legacy Task gets one grace period without inventing an open for Agent discovery.
    /// The caller holds the Task mutation lock and has checked that the Task exists.
    pub(crate) fn retention_marker_or_start_grace(
        &self,
        task_id: &str,
        now_millis: i128,
    ) -> Result<Option<i128>, RuntimeError> {
        if let Some(used) = self.task_last_used_millis(task_id)? {
            return Ok(Some(used));
        }
        if let Some(start) = self.read_usage_marker(task_id, RETENTION_GRACE_FILE)? {
            return Ok(Some(start));
        }
        let path = self
            .inner
            .tasks_root
            .join(task_id)
            .join(RETENTION_GRACE_FILE);
        crate::storage::atomic::write_bytes(&path, format!("{now_millis}\n").as_bytes())?;
        Ok(None)
    }

    fn read_usage_marker(&self, task_id: &str, name: &str) -> Result<Option<i128>, RuntimeError> {
        validate_task_id(task_id)?;
        let path = self.inner.tasks_root.join(task_id).join(name);
        let contents = match fs::read_to_string(path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let used_at = contents.trim().parse::<i128>().map_err(|_| {
            // Invalid markers fail closed: maintenance retains the Task until
            // a later open repairs its tiny usage record.
            RuntimeError::Storage("Task last-used marker is invalid".to_string())
        })?;
        if used_at < 0 {
            return Err(RuntimeError::Storage(
                "Task last-used marker is invalid".to_string(),
            ));
        }
        Ok(Some(used_at))
    }
}
