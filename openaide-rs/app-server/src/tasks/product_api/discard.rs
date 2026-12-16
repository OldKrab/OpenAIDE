use openaide_app_server_protocol::errors::ProtocolError;
use openaide_app_server_protocol::ids::{ClientInstanceId, TaskId};
use openaide_app_server_protocol::task::TaskReleaseParams;

use crate::agent::AgentSessionKey;
use crate::storage::records::TaskRecord;
use crate::time::now_string;

use super::{protocol_error_from_runtime, TaskProductApi};

impl TaskProductApi {
    pub(super) fn release_task(
        &self,
        client_instance_id: &ClientInstanceId,
        params: TaskReleaseParams,
    ) -> Result<(), ProtocolError> {
        let disposed = self.end_task_lease(client_instance_id, &params.task_id)?;
        self.close_disposed_prepared_tasks(disposed);
        Ok(())
    }

    /// Releases what an expired client leased. Its callers hold the protocol lock, so the Agent
    /// session is closed behind their back.
    pub(super) fn release_expired_lease(
        &self,
        client_instance_id: &ClientInstanceId,
        task_id: &TaskId,
    ) -> Result<(), ProtocolError> {
        let disposed = self.end_task_lease(client_instance_id, task_id)?;
        if disposed.is_empty() {
            return Ok(());
        }
        let api = self.clone();
        let spawned = std::thread::Builder::new()
            .name("openaide-lease-cleanup".to_string())
            .spawn(move || {
                let started_at = std::time::Instant::now();
                let task_count = disposed.len();
                api.close_disposed_prepared_tasks(disposed);
                crate::logging::info(
                    "expired_lease_cleanup_completed",
                    serde_json::json!({
                        "task_count": task_count,
                        "duration_ms": started_at.elapsed().as_millis(),
                    }),
                );
            });
        if spawned.is_err() {
            crate::logging::warn("expired_lease_cleanup_spawn_failed", serde_json::json!({}));
        }
        Ok(())
    }

    /// Returns the Prepared Tasks this disposed of, whose Agent sessions are still open.
    fn end_task_lease(
        &self,
        client_instance_id: &ClientInstanceId,
        task_id: &TaskId,
    ) -> Result<Vec<TaskRecord>, ProtocolError> {
        let now = now_string();
        let disposed = self
            .mutations
            .release_prepared_task(client_instance_id, task_id.as_str(), &now)
            .map_err(protocol_error_from_runtime)?;
        if disposed.iter().any(|task| task.task_id == task_id.as_str()) {
            self.cancel_draft_timer(task_id.as_str());
            self.native_sessions.detach_draft(task_id.as_str());
            self.native_sessions
                .cancel_task_preparation(task_id.as_str(), "prepared_task_released");
        }
        // Legacy pre-Send resources must never cross a lease boundary. The client-owned
        // Image design does not create any new resource here.
        self.attachments.discard_resources_for_task(task_id);
        Ok(disposed)
    }

    pub(super) fn close_disposed_prepared_tasks(&self, disposed: Vec<TaskRecord>) {
        for task in disposed {
            self.cancel_draft_timer(&task.task_id);
            self.native_sessions.detach_draft(&task.task_id);
            let Some(session_id) = task.agent_session_id else {
                continue;
            };
            let session = AgentSessionKey::new(task.agent_id, session_id.clone());
            if let Err(error) = self.agent_gateway.close_session(&session) {
                crate::logging::warn(
                    "prepared_task_native_session_close_failed",
                    serde_json::json!({
                        "task_id": task.task_id,
                        "error_kind": error.code(),
                    }),
                );
            }
        }
    }
}
