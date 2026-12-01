use std::ops::ControlFlow;

use openaide_app_server_protocol::methods::{
    AGENT_CANCEL_AUTHENTICATE, AGENT_CREATE_CUSTOM, AGENT_DELETE_CUSTOM, AGENT_REPLACE_CUSTOM,
    ATTACHMENT_CONFIRM_EMBEDDED, ATTACHMENT_CREATE_EMBEDDED_CANDIDATE,
    ATTACHMENT_CREATE_FILE_REFERENCE, ATTACHMENT_CREATE_LOCAL_FILE_REFERENCES,
    ATTACHMENT_CREATE_PASTED_IMAGE, ATTACHMENT_LIST_DIRECTORY, ATTACHMENT_LIST_ROOTS,
    ATTACHMENT_REFRESH_HANDLES, ATTACHMENT_RELEASE, ATTACHMENT_REVEAL, ATTACHMENT_REVEAL_SENT,
    ATTACHMENT_TRANSFER, CLIENT_CAPABILITIES_CHANGED, CLIENT_DETACH, CLIENT_HEARTBEAT,
    CLIENT_INITIALIZE, CLIENT_PROBE, CLIENT_REPLACEMENT_IMPACT, CLIENT_UPDATE_SHUTDOWN_ABORT,
    CLIENT_UPDATE_SHUTDOWN_COMMIT, CLIENT_UPDATE_SHUTDOWN_PREPARE,
    DIAGNOSTICS_CREATE_SUPPORT_EXPORT, DIAGNOSTICS_GET_RUNTIME, DIAGNOSTICS_LIST_SUPPORT_EXPORT,
    DIAGNOSTICS_RECORD_CLIENT_EVENTS, FILE_VIEWER_RELEASE, MCP_CREATE_SERVER, MCP_DELETE_SERVER,
    MCP_GET_SERVER_DETAILS, MCP_SET_SERVER_ENABLED, MCP_UPDATE_SERVER, NAVIGATION_SUBSCRIBE,
    NAVIGATION_UNSUBSCRIBE, NAVIGATION_UPDATE, PENDING_REQUEST_RESOLVE, PROJECT_ADD,
    PROJECT_REFRESH, PROJECT_REMOVE, PROJECT_RENAME, SETTINGS_GET_AGENT_DETAILS,
    SETTINGS_GET_MCP_SERVERS, SETTINGS_GET_PREFERENCES, SETTINGS_GET_RUNTIME, SETTINGS_GET_SKILLS,
    SETTINGS_GET_SKILL_DETAILS, SETTINGS_UPDATE_NEW_TASK_DEFAULTS, SETTINGS_UPDATE_PREFERENCES,
    SETTINGS_UPDATE_RUNTIME, SHELL_RESOLVE_FILE_REVEAL, STATE_UNSUBSCRIBE, TASK_ACQUIRE,
    TASK_ATTENTION_WAIT, TASK_CHAT_PAGE, TASK_CLOSE_PLAN, TASK_COMPOSER_HISTORY, TASK_LIST,
    TASK_MARK_READ, TASK_NAVIGATION_REFRESH, TASK_OPEN, TASK_RESTORE, TASK_SEARCH_FILES,
    TASK_SET_PERMISSION_POLICY, TASK_SET_PINNED, TASK_SET_TITLE, TASK_TOOL_IMAGE_PREVIEW,
    WORKSPACE_CREATE_DIRECTORY, WORKSPACE_LIST_DIRECTORY, WORKSPACE_LIST_ROOTS,
};
use serde_json::Value;

use crate::client_lifecycle::{AppServerTime, ConnectionId};
use crate::protocol_edge::off_lock::{Request, Step};
use crate::protocol_edge::{responses, GatewayOutcome, InboundProtocolMessage, RpcGateway};

impl RpcGateway {
    /// Handles one inbound message under the protocol lock, or the part of it that needs the
    /// lock; the caller runs the rest without it (see `off_lock`).
    pub(super) fn begin_inbound(
        &mut self,
        connection_id: ConnectionId,
        message: InboundProtocolMessage,
        now: AppServerTime,
    ) -> Step {
        let (id, method, params, meta) = match message {
            InboundProtocolMessage::ClientRequest {
                id,
                method,
                params,
                meta,
                ..
            } => (id, method, params, meta),
            InboundProtocolMessage::ClientResponse { request_id, answer } => {
                let outcome = self.handle_client_response(connection_id, request_id, answer, now);
                return Step::Done(outcome);
            }
            InboundProtocolMessage::ClientNotification { method, params } => {
                let outcome = self.handle_client_notification(connection_id, method, params, now);
                return Step::Done(outcome);
            }
        };

        if method != CLIENT_INITIALIZE
            && method != CLIENT_PROBE
            && self
                .client_hub
                .context_for_connection(&connection_id)
                .is_none()
        {
            let error = responses::not_initialized(method);
            return Step::Done(self.error(connection_id, id, meta, error));
        }
        if method != CLIENT_INITIALIZE && method != CLIENT_PROBE {
            if let Some(client_instance_id) = self
                .client_hub
                .observe_connection_activity(&connection_id, now)
            {
                self.attachments.keep_alive_for_client(&client_instance_id);
            }
        }

        let update_shutdown_control = matches!(
            method.as_str(),
            CLIENT_INITIALIZE
                | CLIENT_HEARTBEAT
                | CLIENT_DETACH
                | CLIENT_UPDATE_SHUTDOWN_PREPARE
                | CLIENT_UPDATE_SHUTDOWN_COMMIT
                | CLIENT_UPDATE_SHUTDOWN_ABORT
        );
        if self.update_shutdown.is_some() && !update_shutdown_control {
            let error = responses::update_shutdown_in_progress(method);
            return Step::Done(self.error(connection_id, id, meta, error));
        }

        let request = Request {
            connection_id,
            id,
            method,
            meta,
        };
        match self.waiting_request(request, params) {
            ControlFlow::Break(step) => step,
            ControlFlow::Continue((request, params)) => {
                Step::Done(self.handle_request(request, params, now))
            }
        }
    }

    /// The requests that only touch memory and disk, handled under the protocol lock.
    fn handle_request(
        &mut self,
        request: Request,
        params: Value,
        now: AppServerTime,
    ) -> GatewayOutcome {
        let Request {
            connection_id,
            id,
            method,
            meta,
        } = request;
        match method.as_str() {
            CLIENT_PROBE => self.handle_client_probe(connection_id, id, params, meta),
            CLIENT_INITIALIZE => self.handle_initialize(connection_id, id, params, meta, now),
            CLIENT_CAPABILITIES_CHANGED => {
                self.handle_client_capabilities_changed(connection_id, id, params, meta)
            }
            CLIENT_HEARTBEAT => self.handle_client_heartbeat(connection_id, id, params, meta, now),
            CLIENT_DETACH => self.handle_client_detach(connection_id, id, params, meta, now),
            CLIENT_REPLACEMENT_IMPACT => {
                self.handle_client_replacement_impact(connection_id, id, params, meta)
            }
            CLIENT_UPDATE_SHUTDOWN_PREPARE => {
                self.handle_update_shutdown_prepare(connection_id, id, params, meta)
            }
            CLIENT_UPDATE_SHUTDOWN_COMMIT => {
                self.handle_update_shutdown_commit(connection_id, id, params, meta)
            }
            CLIENT_UPDATE_SHUTDOWN_ABORT => {
                self.handle_update_shutdown_abort(connection_id, id, params, meta)
            }
            PENDING_REQUEST_RESOLVE => {
                self.handle_pending_request_resolve(connection_id, id, params, meta, now)
            }
            STATE_UNSUBSCRIBE => self.handle_unsubscribe(connection_id, id, params, meta),
            DIAGNOSTICS_GET_RUNTIME => {
                self.handle_diagnostics_get_runtime(connection_id, id, params, meta)
            }
            DIAGNOSTICS_RECORD_CLIENT_EVENTS => {
                self.handle_diagnostics_record_client_events(connection_id, id, params, meta)
            }
            DIAGNOSTICS_LIST_SUPPORT_EXPORT => {
                self.handle_diagnostics_list_support_export(connection_id, id, params, meta)
            }
            DIAGNOSTICS_CREATE_SUPPORT_EXPORT => {
                self.handle_diagnostics_create_support_export(connection_id, id, params, meta)
            }
            AGENT_CANCEL_AUTHENTICATE => {
                self.handle_agent_cancel_authenticate(connection_id, id, params, meta)
            }
            TASK_NAVIGATION_REFRESH => {
                self.handle_task_navigation_refresh(connection_id, id, params, meta)
            }
            NAVIGATION_SUBSCRIBE => {
                self.handle_navigation_subscribe(connection_id, id, params, meta)
            }
            NAVIGATION_UPDATE => self.handle_navigation_update(connection_id, id, params, meta),
            NAVIGATION_UNSUBSCRIBE => {
                self.handle_navigation_unsubscribe(connection_id, id, params, meta)
            }
            AGENT_CREATE_CUSTOM => self.handle_agent_create_custom(connection_id, id, params, meta),
            AGENT_REPLACE_CUSTOM => {
                self.handle_agent_replace_custom(connection_id, id, params, meta)
            }
            AGENT_DELETE_CUSTOM => self.handle_agent_delete_custom(connection_id, id, params, meta),
            SETTINGS_GET_AGENT_DETAILS => {
                self.handle_settings_get_agent_details(connection_id, id, params, meta)
            }
            SETTINGS_GET_MCP_SERVERS => {
                self.handle_settings_get_mcp_servers(connection_id, id, params, meta)
            }
            MCP_GET_SERVER_DETAILS => {
                self.handle_mcp_get_server_details(connection_id, id, params, meta)
            }
            MCP_CREATE_SERVER => self.handle_mcp_create_server(connection_id, id, params, meta),
            MCP_UPDATE_SERVER => self.handle_mcp_update_server(connection_id, id, params, meta),
            MCP_DELETE_SERVER => self.handle_mcp_delete_server(connection_id, id, params, meta),
            MCP_SET_SERVER_ENABLED => {
                self.handle_mcp_set_server_enabled(connection_id, id, params, meta)
            }
            SETTINGS_GET_SKILLS => self.handle_settings_get_skills(connection_id, id, params, meta),
            SETTINGS_GET_SKILL_DETAILS => {
                self.handle_settings_get_skill_details(connection_id, id, params, meta)
            }
            SETTINGS_GET_PREFERENCES => {
                self.handle_settings_get_preferences(connection_id, id, params, meta)
            }
            SETTINGS_UPDATE_PREFERENCES => {
                self.handle_settings_update_preferences(connection_id, id, params, meta)
            }
            SETTINGS_UPDATE_NEW_TASK_DEFAULTS => {
                self.handle_settings_update_new_task_defaults(connection_id, id, params, meta)
            }
            SETTINGS_GET_RUNTIME => {
                self.handle_settings_get_runtime(connection_id, id, params, meta)
            }
            SETTINGS_UPDATE_RUNTIME => {
                self.handle_settings_update_runtime(connection_id, id, params, meta)
            }
            openaide_app_server_protocol::methods::DEVICES_CREATE_INVITE => {
                self.handle_devices_create_invite(connection_id, id, params, meta, now)
            }
            openaide_app_server_protocol::methods::DEVICES_CANCEL_INVITE => {
                self.handle_devices_cancel_invite(connection_id, id, params, meta)
            }
            openaide_app_server_protocol::methods::DEVICES_REMOVE => {
                self.handle_devices_remove(connection_id, id, params, meta)
            }
            openaide_app_server_protocol::methods::TERMINALS_OPEN => {
                self.handle_terminals_open(connection_id, id, params, meta)
            }
            openaide_app_server_protocol::methods::TERMINALS_ATTACH => {
                self.handle_terminals_attach(connection_id, id, params, meta)
            }
            openaide_app_server_protocol::methods::TERMINALS_CLOSE => {
                self.handle_terminals_close(connection_id, id, params, meta)
            }
            ATTACHMENT_LIST_ROOTS => {
                self.handle_attachment_list_roots(connection_id, id, params, meta)
            }
            ATTACHMENT_LIST_DIRECTORY => {
                self.handle_attachment_list_directory(connection_id, id, params, meta)
            }
            ATTACHMENT_CREATE_FILE_REFERENCE => {
                self.handle_attachment_create_file_reference(connection_id, id, params, meta)
            }
            ATTACHMENT_CREATE_LOCAL_FILE_REFERENCES => {
                self.handle_attachment_create_local_file_references(connection_id, id, params, meta)
            }
            ATTACHMENT_CREATE_PASTED_IMAGE => {
                self.handle_attachment_create_pasted_image(connection_id, id, params, meta)
            }
            ATTACHMENT_CREATE_EMBEDDED_CANDIDATE => {
                self.handle_attachment_create_embedded_candidate(connection_id, id, params, meta)
            }
            ATTACHMENT_CONFIRM_EMBEDDED => {
                self.handle_attachment_confirm_embedded(connection_id, id, params, meta)
            }
            ATTACHMENT_REFRESH_HANDLES => {
                self.handle_attachment_refresh_handles(connection_id, id, params, meta)
            }
            ATTACHMENT_RELEASE => self.handle_attachment_release(connection_id, id, params, meta),
            ATTACHMENT_TRANSFER => self.handle_attachment_transfer(connection_id, id, params, meta),
            ATTACHMENT_REVEAL => {
                self.handle_attachment_reveal(connection_id, id, params, meta, now)
            }
            ATTACHMENT_REVEAL_SENT => {
                self.handle_attachment_reveal_sent(connection_id, id, params, meta, now)
            }
            SHELL_RESOLVE_FILE_REVEAL => {
                self.handle_shell_resolve_file_reveal(connection_id, id, params, meta)
            }
            WORKSPACE_LIST_ROOTS => {
                self.handle_workspace_list_roots(connection_id, id, params, meta)
            }
            WORKSPACE_LIST_DIRECTORY => {
                self.handle_workspace_list_directory(connection_id, id, params, meta)
            }
            WORKSPACE_CREATE_DIRECTORY => {
                self.handle_workspace_create_directory(connection_id, id, params, meta)
            }
            PROJECT_ADD => self.handle_project_add(connection_id, id, params, meta),
            PROJECT_RENAME => self.handle_project_rename(connection_id, id, params, meta),
            PROJECT_REMOVE => self.handle_project_remove(connection_id, id, params, meta),
            PROJECT_REFRESH => self.handle_project_refresh(connection_id, id, params, meta),
            TASK_ACQUIRE => self.handle_task_acquire(connection_id, id, params, meta, now),
            TASK_SEARCH_FILES => self.handle_task_search_files(connection_id, id, params, meta),
            openaide_app_server_protocol::methods::TASK_STOP_BACKGROUND_COMMAND => {
                self.handle_task_stop_background_command(connection_id, id, params, meta)
            }
            openaide_app_server_protocol::methods::TASK_STOP_SUBAGENT => {
                self.handle_task_stop_subagent(connection_id, id, params, meta)
            }
            TASK_CHAT_PAGE => self.handle_task_chat_page(connection_id, id, params, meta),
            TASK_COMPOSER_HISTORY => {
                self.handle_task_composer_history(connection_id, id, params, meta)
            }
            TASK_SET_PERMISSION_POLICY => {
                self.handle_task_set_permission_policy(connection_id, id, params, meta)
            }
            TASK_SET_TITLE => self.handle_task_set_title(connection_id, id, params, meta, now),
            TASK_SET_PINNED => self.handle_task_set_pinned(connection_id, id, params, meta, now),
            TASK_CLOSE_PLAN => self.handle_task_close_plan(connection_id, id, params, meta),
            TASK_TOOL_IMAGE_PREVIEW => {
                self.handle_task_tool_image_preview(connection_id, id, params, meta)
            }
            FILE_VIEWER_RELEASE => self.handle_file_viewer_release(connection_id, id, params, meta),
            TASK_RESTORE => self.handle_task_restore(connection_id, id, params, meta),
            TASK_LIST => self.handle_task_list(connection_id, id, params, meta),
            TASK_ATTENTION_WAIT => self.handle_task_attention_wait(connection_id, id, params, meta),
            TASK_OPEN => self.handle_task_open(connection_id, id, params, meta),
            TASK_MARK_READ => self.handle_task_mark_read(connection_id, id, params, meta, now),
            _ => self.error(
                connection_id,
                id,
                meta,
                responses::unsupported_method(&method),
            ),
        }
    }
}
