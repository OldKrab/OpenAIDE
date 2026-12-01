use crate::agent::events::{
    AgentPermissionOptionKind, AgentPermissionOutcome, AgentPermissionRequest,
};
use crate::logging;
use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{
    PermissionDecision, TaskStatus, ToolPermissionDecision, ToolPermissionOutcome,
};
use crate::storage::records::TaskAttentionReason;
use crate::tasks::attention::{current_request_attention, request_attention};
use crate::tasks::mutation::{TaskCommitOptions, TaskCommitOutcome, TaskMutationResult};
use crate::time::now_string;
use openaide_app_server_protocol::ids::{RequestId, TaskId};
use openaide_app_server_protocol::snapshot::TaskPermissionPolicy;
use serde_json::json;

use super::TaskEventSink;

/// What one Task commit decided about a request the Agent made.
enum PermissionAdmission {
    /// A client has to answer, and the Task waits for it.
    Waiting(RequestId),
    AutoApproved(RequestId),
    /// The turn is over, so nobody is asked.
    Cancelled,
}

impl TaskEventSink {
    pub(super) fn handle_permission_request(
        &self,
        request: AgentPermissionRequest,
    ) -> Result<AgentPermissionOutcome, RuntimeError> {
        // Opening the transient request and changing Task status form one ordered
        // emission. The human wait below must not hold this lock: Agents can continue
        // sending output and tool progress while a decision is pending.
        let emission_guard = self
            .session_sink
            .emission_lock
            .lock()
            .expect("event sink lock poisoned");
        self.session_sink.finish_anonymous_text_routes();
        let request_id = request.request_id.clone();
        let server_request_id = match self.admit_permission_request(&request)? {
            PermissionAdmission::Cancelled => return Ok(AgentPermissionOutcome::Cancelled),
            PermissionAdmission::AutoApproved(server_request_id) => {
                return self.complete_auto_approval(request, &server_request_id);
            }
            PermissionAdmission::Waiting(server_request_id) => server_request_id,
        };
        drop(emission_guard);

        logging::info(
            "task_permission_wait_start",
            json!({
                "task_id": self.task_id.as_str(),
                "turn_id": self.turn_id.as_str(),
                "agent_request_id": request_id.as_str(),
                "server_request_id": server_request_id.as_str(),
            }),
        );
        let response = self
            .server_requests
            .wait_permission_response(&server_request_id, &self.cancellation)?;
        logging::info(
            "task_permission_wait_end",
            json!({
                "task_id": self.task_id.as_str(),
                "turn_id": self.turn_id.as_str(),
                "agent_request_id": request_id.as_str(),
                "server_request_id": server_request_id.as_str(),
                "outcome": agent_permission_outcome_name(&response.outcome),
                "has_decision": response.decision.is_some(),
            }),
        );
        let _guard = self
            .session_sink
            .emission_lock
            .lock()
            .expect("event sink lock poisoned");
        self.persist_permission_resolution(
            request,
            server_request_id.as_str(),
            request_id.as_str(),
            &response.outcome,
            response.decision,
        )?;
        Ok(response.outcome)
    }

    /// Opens the request and either answers it or marks the Task waiting, in one Task commit.
    ///
    /// The Task mutation lock is the ordering point between a user policy change and an Agent
    /// request. Requests that reach this point after Auto-approve is saved resolve immediately,
    /// without ever being pending; earlier or unsupported requests continue through the normal
    /// human decision path.
    fn admit_permission_request(
        &self,
        request: &AgentPermissionRequest,
    ) -> Result<PermissionAdmission, RuntimeError> {
        let now = now_string();
        let at = crate::client_lifecycle::AppServerTime(0);
        let mut admission = PermissionAdmission::Cancelled;
        let committed = self.mutations.commit_existing_task(
            &self.task_id,
            TaskCommitOptions::metadata(),
            |ctx| {
                if ctx.task().active_turn_id.as_deref() != Some(self.turn_id.as_str())
                    || self.cancellation.is_cancelled()
                {
                    return Ok(TaskMutationResult::Unchanged);
                }
                if ctx.task().permission_policy == TaskPermissionPolicy::AutoApprove {
                    let approved = allow_once_option_id(request).and_then(|option_id| {
                        self.server_requests.open_auto_approved_permission(
                            &self.task_id,
                            request,
                            option_id,
                            at,
                        )
                    });
                    if let Some(server_request_id) = approved {
                        admission = PermissionAdmission::AutoApproved(server_request_id);
                        return Ok(TaskMutationResult::Unchanged);
                    }
                }
                let opened = self.server_requests.open_permission_request(
                    &self.task_id,
                    request,
                    Vec::new(),
                    at,
                )?;
                let Some(server_request_id) = opened else {
                    return Ok(TaskMutationResult::Unchanged);
                };
                let task = ctx.task_mut();
                task.status = TaskStatus::Waiting;
                task.unread = true;
                task.attention = Some(request_attention(
                    server_request_id.as_str(),
                    TaskAttentionReason::NeedsPermission,
                    now.clone(),
                ));
                task.updated_at = now.clone();
                admission = PermissionAdmission::Waiting(server_request_id);
                Ok(TaskMutationResult::Changed)
            },
        );
        if let PermissionAdmission::Waiting(server_request_id) = &admission {
            let waiting = matches!(
                &committed,
                Ok(result) if matches!(result.outcome, TaskCommitOutcome::Committed(_))
            );
            if !waiting {
                self.server_requests
                    .interrupt_request(server_request_id, at);
                admission = PermissionAdmission::Cancelled;
            }
        }
        committed?;
        if let PermissionAdmission::Waiting(server_request_id)
        | PermissionAdmission::AutoApproved(server_request_id) = &admission
        {
            logging::info(
                "task_permission_request_opened",
                json!({
                    "task_id": self.task_id.as_str(),
                    "turn_id": self.turn_id.as_str(),
                    "agent_request_id": request.request_id.as_str(),
                    "server_request_id": server_request_id.as_str(),
                    "tool_call_id": request.tool_call.tool_call_id.as_str(),
                    "tool_kind": request.tool_call.kind.as_deref(),
                    "option_count": request.options.len(),
                }),
            );
        }
        Ok(admission)
    }

    fn complete_auto_approval(
        &self,
        request: AgentPermissionRequest,
        server_request_id: &RequestId,
    ) -> Result<AgentPermissionOutcome, RuntimeError> {
        let request_id = request.request_id.clone();
        logging::info(
            "task_permission_auto_approval_started",
            json!({
                "task_id": self.task_id.as_str(),
                "turn_id": self.turn_id.as_str(),
                "agent_request_id": request_id.as_str(),
                "server_request_id": server_request_id.as_str(),
                "option_kind": "allow_once",
            }),
        );
        let response = self
            .server_requests
            .wait_permission_response(server_request_id, &self.cancellation)?;
        self.persist_permission_resolution(
            request,
            server_request_id.as_str(),
            request_id.as_str(),
            &response.outcome,
            response.decision,
        )?;
        logging::info(
            "task_permission_auto_approval_completed",
            json!({
                "task_id": self.task_id.as_str(),
                "turn_id": self.turn_id.as_str(),
                "agent_request_id": request_id.as_str(),
                "server_request_id": server_request_id.as_str(),
                "outcome": agent_permission_outcome_name(&response.outcome),
            }),
        );
        Ok(response.outcome)
    }

    fn persist_permission_resolution(
        &self,
        request: AgentPermissionRequest,
        server_request_id: &str,
        agent_request_id: &str,
        outcome: &AgentPermissionOutcome,
        resolved_decision: Option<PermissionDecision>,
    ) -> Result<(), RuntimeError> {
        let now = now_string();
        let stopped = self.cancellation.is_cancelled();
        let (option_id, option_label) = match outcome {
            AgentPermissionOutcome::Selected { option_id } => (
                Some(option_id.clone()),
                request
                    .options
                    .iter()
                    .find(|option| option.option_id == *option_id)
                    .map(|option| option.name.clone()),
            ),
            AgentPermissionOutcome::Cancelled => (None, None),
        };
        let decision = match outcome {
            AgentPermissionOutcome::Selected { .. } => match resolved_decision {
                Some(PermissionDecision::Approved) => ToolPermissionDecision::Approved,
                Some(PermissionDecision::Denied) => ToolPermissionDecision::Rejected,
                None => ToolPermissionDecision::Cancelled,
            },
            AgentPermissionOutcome::Cancelled => ToolPermissionDecision::Cancelled,
        };
        let activity_identity = format!(
            "acp_tool:{}:{}",
            self.session_sink.session_id, request.tool_call.tool_call_id
        );
        let tool_call_id = request.tool_call.tool_call_id;
        let permission_outcome = ToolPermissionOutcome {
            request_id: server_request_id.to_string(),
            decision,
            option_id,
            option_label,
            resolved_at: now.clone(),
        };
        if let Some(native_session_id) = request.subagent_native_session_id.as_deref() {
            self.mutations.store().record_subagent_permission_outcome(
                &self.task_id,
                native_session_id,
                &tool_call_id,
                permission_outcome.clone(),
            )?;
        }
        let is_subagent_request = request.subagent_native_session_id.is_some();
        self.mutations.commit_existing_task(
            &self.task_id,
            TaskCommitOptions {
                refresh_message_history: true,
                response_snapshot_tail_limit: None,
            },
            |ctx| {
                if !is_subagent_request
                    && !ctx.record_tool_permission_outcome(
                        &activity_identity,
                        &tool_call_id,
                        permission_outcome,
                    )?
                {
                    return Err(RuntimeError::Internal(format!(
                        "permission request {server_request_id} has no linked tool {tool_call_id}"
                    )));
                }
                // Read broker state inside the ordered Task mutation. A request that
                // opens concurrently will mark the Task waiting after this commit.
                let has_pending_request = self
                    .server_requests
                    .has_pending_for_task(&TaskId::from(self.task_id.clone()));
                if !has_pending_request && !stopped && ctx.task().status == TaskStatus::Waiting {
                    ctx.task_mut().status = TaskStatus::Active;
                }
                let task = ctx.task_mut();
                task.attention = current_request_attention(
                    &self.server_requests,
                    &self.task_id,
                    task.attention.as_ref(),
                    now.clone(),
                );
                task.unread = task.attention.is_some();
                task.updated_at = now.clone();
                task.last_activity = now.clone();
                Ok(TaskMutationResult::Changed)
            },
        )?;
        logging::info(
            "task_permission_resolved",
            json!({
                "task_id": self.task_id.as_str(),
                "turn_id": self.turn_id.as_str(),
                "agent_request_id": agent_request_id,
                "outcome": agent_permission_outcome_name(outcome),
            }),
        );
        Ok(())
    }
}

fn allow_once_option_id(request: &AgentPermissionRequest) -> Option<&str> {
    request
        .options
        .iter()
        .find(|option| matches!(option.kind, AgentPermissionOptionKind::AllowOnce))
        .map(|option| option.option_id.as_str())
}

fn agent_permission_outcome_name(outcome: &AgentPermissionOutcome) -> &'static str {
    match outcome {
        AgentPermissionOutcome::Selected { .. } => "selected",
        AgentPermissionOutcome::Cancelled => "cancelled",
    }
}
