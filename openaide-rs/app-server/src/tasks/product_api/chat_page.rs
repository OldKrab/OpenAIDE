use openaide_app_server_protocol::errors::ProtocolError;
use openaide_app_server_protocol::ids::{ClientInstanceId, ProjectId};
use openaide_app_server_protocol::task::{
    ComposerHistoryParams, ComposerHistoryResult, TaskChatPageParams, TaskChatPageResult,
};

use crate::projects::ConfiguredProjectRoots;

use super::{protocol_error_from_runtime, TaskProductApi};

/// Authorized Task-history queries and destructive recovery exposed through the protocol edge.
pub(crate) trait TaskHistoryWorkflow: Send + Sync {
    fn chat_page_for_client(
        &self,
        client_instance_id: &ClientInstanceId,
        params: TaskChatPageParams,
    ) -> Result<TaskChatPageResult, ProtocolError>;

    fn composer_history_for_client(
        &self,
        client_instance_id: &ClientInstanceId,
        params: ComposerHistoryParams,
    ) -> Result<ComposerHistoryResult, ProtocolError>;

    /// Forgets the Project and its Tasks, and returns how many Tasks that were.
    fn remove_project(
        &self,
        projects: &ConfiguredProjectRoots,
        project_id: &ProjectId,
    ) -> Result<u64, ProtocolError>;

    fn reset_task_history(&self) -> Result<(), ProtocolError> {
        Err(ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::CapabilityUnavailable,
            message: "Task history reset is unavailable".to_string(),
            recoverable: false,
            target: None,
        })
    }
}

impl TaskHistoryWorkflow for TaskProductApi {
    fn reset_task_history(&self) -> Result<(), ProtocolError> {
        self.reset_local_task_history()
    }

    fn remove_project(
        &self,
        projects: &ConfiguredProjectRoots,
        project_id: &ProjectId,
    ) -> Result<u64, ProtocolError> {
        // The Tasks are read, written and announced with no commit in between, so none of them
        // comes back with what a commit still held.
        let _store = self.mutations.lock();
        projects.remove_project(project_id)
    }

    fn composer_history_for_client(
        &self,
        client_instance_id: &ClientInstanceId,
        params: ComposerHistoryParams,
    ) -> Result<ComposerHistoryResult, ProtocolError> {
        super::composer_history::query(self, client_instance_id, params)
    }

    fn chat_page_for_client(
        &self,
        client_instance_id: &ClientInstanceId,
        params: TaskChatPageParams,
    ) -> Result<TaskChatPageResult, ProtocolError> {
        self.read_task_for_client(params.task_id.as_str(), client_instance_id)?;
        let page = if let Some(subagent_id) = &params.subagent_id {
            self.store.subagent_page_before(
                params.task_id.as_str(),
                subagent_id.as_str(),
                params.before_cursor.as_str(),
                params.limit as usize,
            )
        } else {
            self.store.page_before(
                params.task_id.as_str(),
                params.before_cursor.as_str(),
                params.limit as usize,
            )
        }
        .map_err(protocol_error_from_runtime)?;
        let revision = self
            .store
            .max_task_revision()
            .map_err(protocol_error_from_runtime)?;
        Ok(TaskChatPageResult {
            task_id: params.task_id,
            subagent_id: params.subagent_id,
            items: page
                .items
                .iter()
                .map(crate::snapshots::task_snapshot::project_chat_item)
                .collect(),
            has_before: page.has_before,
            total_count: page.total_count,
            revision,
            start_cursor: page.start_cursor.map(Into::into),
            end_cursor: page.end_cursor.map(Into::into),
        })
    }
}
