use openaide_app_server_protocol::envelopes::RequestMeta;
use openaide_app_server_protocol::task::{
    ComposerHistoryParams, ComposerHistoryResult, TaskAcquireParams, TaskAcquireResult,
    TaskChatPageParams, TaskChatPageResult, TaskClosePlanParams, TaskClosePlanResult,
    TaskListParams, TaskListResult, TaskMarkReadParams, TaskMarkReadResult, TaskOpenParams,
    TaskOpenResult, TaskRestoreParams, TaskRestoreResult, TaskSearchFilesParams,
    TaskSearchFilesResult, TaskSetPermissionPolicyParams, TaskSetPermissionPolicyResult,
    TaskSetPinnedParams, TaskSetPinnedResult, TaskSetTitleParams, TaskSetTitleResult,
    TaskToolImagePreviewParams, TaskToolImagePreviewResult,
};
use serde_json::Value;

use crate::client_lifecycle::{AppServerTime, ConnectionId};

use super::{responses, GatewayOutcome, RpcGateway};

mod chat_image;

impl RpcGateway {
    pub(super) fn handle_task_list(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<TaskListParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let result = match self.task_snapshots.list(
            params.lifecycle,
            params.project_id.as_ref(),
            params.cursor.as_ref(),
        ) {
            Ok(snapshot) => TaskListResult {
                tasks: snapshot.tasks,
                revision: snapshot.revision,
                next_cursor: snapshot.next_cursor,
            },
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        self.result::<TaskListResult>(connection_id, id, meta, result)
    }

    pub(super) fn handle_task_acquire(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
        _now: AppServerTime,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<TaskAcquireParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let client = self
            .client_hub
            .context_for_connection(&connection_id)
            .expect("routing requires an initialized client for task acquire");
        let task = match self
            .task_acquire
            .acquire_for_client(&client.client_instance_id, params)
        {
            Ok(task) => task,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        self.result::<TaskAcquireResult>(connection_id, id, meta, TaskAcquireResult { task })
    }

    pub(super) fn handle_task_search_files(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<TaskSearchFilesParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let client = self
            .client_hub
            .context_for_connection(&connection_id)
            .expect("routing requires an initialized client for file search");
        let result = match self
            .task_file_search
            .search_files_for_client(&client.client_instance_id, params)
        {
            Ok(result) => result,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        self.result::<TaskSearchFilesResult>(connection_id, id, meta, result)
    }

    pub(super) fn handle_task_set_permission_policy(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<TaskSetPermissionPolicyParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let client = self
            .client_hub
            .context_for_connection(&connection_id)
            .expect("routing requires an initialized client for permission policy changes");
        let task = match self
            .task_metadata
            .set_permission_policy_for_client(&client.client_instance_id, params)
        {
            Ok(task) => task,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        self.result::<TaskSetPermissionPolicyResult>(
            connection_id,
            id,
            meta,
            TaskSetPermissionPolicyResult { task },
        )
    }

    pub(super) fn handle_task_set_title(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
        _now: AppServerTime,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<TaskSetTitleParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let client = self
            .client_hub
            .context_for_connection(&connection_id)
            .expect("routing requires an initialized client for Task title changes");
        let task = match self
            .task_metadata
            .set_title_for_client(&client.client_instance_id, params)
        {
            Ok(task) => task,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        self.result::<TaskSetTitleResult>(connection_id, id, meta, TaskSetTitleResult { task })
    }

    pub(super) fn handle_task_set_pinned(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
        _now: AppServerTime,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<TaskSetPinnedParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let client = self
            .client_hub
            .context_for_connection(&connection_id)
            .expect("routing requires an initialized client for Task pin changes");
        let task = match self
            .task_metadata
            .set_pinned_for_client(&client.client_instance_id, params)
        {
            Ok(task) => task,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        self.result::<TaskSetPinnedResult>(connection_id, id, meta, TaskSetPinnedResult { task })
    }

    pub(super) fn handle_task_close_plan(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<TaskClosePlanParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let client = self
            .client_hub
            .context_for_connection(&connection_id)
            .expect("routing requires an initialized client for Plan close");
        let task = match self
            .task_plan
            .close_plan_for_client(&client.client_instance_id, params)
        {
            Ok(task) => task,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        self.result::<TaskClosePlanResult>(connection_id, id, meta, TaskClosePlanResult { task })
    }

    pub(super) fn handle_task_tool_image_preview(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<TaskToolImagePreviewParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let client = self
            .client_hub
            .context_for_connection(&connection_id)
            .expect("routing requires an initialized client for Tool image previews");
        let preview = match self.task_snapshots.tool_image_preview_for_client(
            &client.client_instance_id,
            &params.task_id,
            &params.artifact_id,
        ) {
            Ok(preview) => preview,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        crate::logging::info(
            "tool_image_preview_resolved",
            serde_json::json!({
                "task_id": params.task_id,
                "artifact_id": params.artifact_id,
                "preview_status": if preview.is_some() { "available" } else { "unavailable" },
            }),
        );
        self.result::<TaskToolImagePreviewResult>(
            connection_id,
            id,
            meta,
            TaskToolImagePreviewResult { preview },
        )
    }

    pub(super) fn handle_task_open(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<TaskOpenParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let client = self
            .client_hub
            .context_for_connection(&connection_id)
            .expect("routing requires an initialized client for task open");
        if let Err(error) = self
            .task_open
            .open_for_client(&client.client_instance_id, params)
        {
            return self.error(connection_id, id, meta, error);
        }
        self.result::<TaskOpenResult>(connection_id, id, meta, TaskOpenResult {})
    }

    pub(super) fn handle_task_mark_read(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
        _now: AppServerTime,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<TaskMarkReadParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let client = self
            .client_hub
            .context_for_connection(&connection_id)
            .expect("routing requires an initialized client for task mark-read");
        if let Err(error) = self
            .task_open
            .mark_read_for_client(&client.client_instance_id, params)
        {
            return self.error(connection_id, id, meta, error);
        }
        self.result::<TaskMarkReadResult>(connection_id, id, meta, TaskMarkReadResult {})
    }

    pub(super) fn handle_task_chat_page(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<TaskChatPageParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let client = self
            .client_hub
            .context_for_connection(&connection_id)
            .expect("routing requires an initialized client for Chat paging");
        let page = match self
            .task_history
            .chat_page_for_client(&client.client_instance_id, params)
        {
            Ok(page) => page,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        self.result::<TaskChatPageResult>(connection_id, id, meta, page)
    }

    pub(super) fn handle_task_composer_history(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<ComposerHistoryParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let client = self
            .client_hub
            .context_for_connection(&connection_id)
            .expect("routing requires an initialized client for Composer History");
        let result = match self
            .task_history
            .composer_history_for_client(&client.client_instance_id, params)
        {
            Ok(result) => result,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        self.result::<ComposerHistoryResult>(connection_id, id, meta, result)
    }

    pub(super) fn handle_task_restore(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<TaskRestoreParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let client = self
            .client_hub
            .context_for_connection(&connection_id)
            .expect("routing requires an initialized client for task restore");
        let change = match self
            .task_archive
            .restore_for_client(&client.client_instance_id, params)
        {
            Ok(change) => change,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        self.result::<TaskRestoreResult>(connection_id, id, meta, TaskRestoreResult { change })
    }
}
