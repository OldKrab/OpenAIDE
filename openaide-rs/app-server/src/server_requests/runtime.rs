use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

use openaide_app_server_protocol::ids::{ClientInstanceId, RequestId, TaskId};
use openaide_app_server_protocol::snapshot::PendingRequestScope;
use serde_json::json;

mod lifecycle;
mod permissions;
mod questions;
mod waitable;

use crate::agent::events::{AgentPermissionOutcome, AgentPermissionRequest};
use crate::agent::TurnCancellation;
use crate::client_lifecycle::{AppServerTime, Delivery};
use crate::dispatcher::Dispatcher;
use crate::logging;
use crate::protocol::errors::RuntimeError;

use super::{
    OpenRequestOutcome, ResponseOutcome, ServerRequestAnswer, ServerRequestBroker,
    ServerRequestDraft,
};
use permissions::{
    option_id_from_result, permission_params, set_permission_outcome, PermissionResponse,
    PermissionWaiter,
};

#[derive(Clone, Default)]
pub struct ServerRequestRuntime {
    inner: Arc<Mutex<ServerRequestRuntimeInner>>,
    changed: Arc<Condvar>,
    dispatcher: Arc<OnceLock<Dispatcher>>,
}

#[derive(Default)]
struct ServerRequestRuntimeInner {
    broker: ServerRequestBroker,
    permission_waiters: HashMap<RequestId, PermissionWaiter>,
    waitable_requests: HashMap<RequestId, waitable::WaitableRequest>,
    question_waiters: HashMap<RequestId, questions::QuestionWaiter>,
}

impl ServerRequestRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    /// From here on, every change to a Task's pending requests is told to `dispatcher`, which
    /// sends it to the clients that watch the Task.
    pub(crate) fn announce_to(&self, dispatcher: Dispatcher) {
        let _ = self.dispatcher.set(dispatcher);
    }

    fn lock(&self) -> RequestsGuard<'_> {
        RequestsGuard {
            inner: Some(self.inner.lock().expect("server request runtime poisoned")),
            runtime: self,
        }
    }

    pub fn open(
        &self,
        draft: ServerRequestDraft,
        deliveries: Vec<Delivery>,
        now: AppServerTime,
    ) -> OpenRequestOutcome {
        self.lock().broker.open(draft, deliveries, now)
    }

    pub fn open_permission_request(
        &self,
        task_id: &str,
        request: &AgentPermissionRequest,
        deliveries: Vec<Delivery>,
        now: AppServerTime,
    ) -> Result<Option<RequestId>, RuntimeError> {
        Ok(open_permission(
            &mut self.lock(),
            task_id,
            request,
            deliveries,
            now,
        ))
    }

    pub fn wait_permission_response(
        &self,
        request_id: &RequestId,
        cancellation: &TurnCancellation,
    ) -> Result<PermissionResponse, RuntimeError> {
        let mut inner = self.lock();
        loop {
            if cancellation.is_cancelled() {
                inner.broker.interrupt_request(request_id, AppServerTime(0));
                remove_permission_waiter(&mut inner, request_id);
                logging::warn(
                    "server_permission_wait_cancelled",
                    json!({
                        "server_request_id": request_id.as_str(),
                    }),
                );
                return Ok(PermissionResponse {
                    outcome: AgentPermissionOutcome::Cancelled,
                    decision: None,
                });
            }
            if let Some(waiter) = inner.permission_waiters.get_mut(request_id) {
                if let Some(outcome) = waiter.outcome.take() {
                    remove_permission_waiter(&mut inner, request_id);
                    logging::info(
                        "server_permission_wait_released",
                        json!({
                            "server_request_id": request_id.as_str(),
                            "outcome": agent_permission_outcome_name(&outcome.outcome),
                            "has_decision": outcome.decision.is_some(),
                        }),
                    );
                    return Ok(outcome);
                }
            } else {
                logging::warn(
                    "server_permission_waiter_missing",
                    json!({
                        "server_request_id": request_id.as_str(),
                    }),
                );
                return Ok(PermissionResponse {
                    outcome: AgentPermissionOutcome::Cancelled,
                    decision: None,
                });
            }
            inner = inner.wait_timeout(std::time::Duration::from_millis(50));
        }
    }

    /// Opens a permission request that an explicit Task policy already answers. Clients never
    /// see it pending, because opening and answering are one change.
    ///
    /// The caller has already established that the selected option is ACP `allow_once`.
    /// Keeping this resolution inside the runtime prevents an auto policy from looking like a
    /// client response or acquiring Agent-owned persistent permission state.
    pub fn open_auto_approved_permission(
        &self,
        task_id: &str,
        request: &AgentPermissionRequest,
        option_id: &str,
        now: AppServerTime,
    ) -> Option<RequestId> {
        let mut inner = self.lock();
        let request_id = open_permission(&mut inner, task_id, request, Vec::new(), now)?;
        let resolved = inner
            .broker
            .resolve_request_without_responder(&request_id, now);
        let accepted = resolved.is_some()
            && set_permission_outcome(
                &mut inner.permission_waiters,
                &request_id,
                option_id.to_string(),
            );
        if !accepted {
            inner.broker.interrupt_request(&request_id, now);
            remove_permission_waiter(&mut inner, &request_id);
            return None;
        }
        logging::info(
            "server_permission_auto_approved",
            json!({
                "server_request_id": request_id.as_str(),
                "option_kind": "allow_once",
            }),
        );
        self.changed.notify_all();
        Some(request_id)
    }

    pub fn handle_response(
        &self,
        responder: ClientInstanceId,
        request_id: RequestId,
        answer: ServerRequestAnswer,
        now: AppServerTime,
    ) -> ResponseOutcome {
        let mut inner = self.lock();
        let answer = normalized_answer_for_waiter(&inner, &request_id, answer);
        let answer = questions::normalize_question_answer(&inner, &request_id, answer);
        let outcome = inner
            .broker
            .handle_response(responder, request_id.clone(), answer, now);
        let terminal_exchange = inner.broker.is_auth_terminal_exchange(&request_id);
        if !terminal_exchange {
            logging::info(
                "server_request_response_handled",
                json!({
                    "server_request_id": request_id.as_str(),
                    "outcome": response_outcome_name(&outcome),
                }),
            );
        }
        if let ResponseOutcome::Accepted { result, .. } = &outcome {
            if let Some(option_id) = option_id_from_result(result) {
                let accepted =
                    set_permission_outcome(&mut inner.permission_waiters, &request_id, option_id);
                logging::info(
                    "server_permission_outcome_set",
                    json!({
                        "server_request_id": request_id.as_str(),
                        "accepted_by_waiter": accepted,
                    }),
                );
                if !accepted {
                    inner.broker.interrupt_request(&request_id, now);
                }
                self.changed.notify_all();
            }
            if let Some(waiter) = inner.waitable_requests.get_mut(&request_id) {
                waiter.result = Some(result.clone());
                self.changed.notify_all();
            }
            if questions::set_question_result(&mut inner, &request_id, result) {
                self.changed.notify_all();
            }
        }
        outcome
    }

    /// Task waiting state is derived from the active request set, not from Chat history.
    pub fn has_pending_for_task(&self, task_id: &TaskId) -> bool {
        !self.lock().broker.pending_for_task(task_id).is_empty()
    }
}

/// The runtime's lock. Releasing it tells the dispatcher about every Task whose pending requests
/// changed, so no change can be made without its Task's watchers hearing of it.
struct RequestsGuard<'a> {
    inner: Option<MutexGuard<'a, ServerRequestRuntimeInner>>,
    runtime: &'a ServerRequestRuntime,
}

impl RequestsGuard<'_> {
    /// Releases the lock until something changes or the timeout passes.
    fn wait_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.announce();
        let inner = self.inner.take().expect("requests guard is held");
        let (inner, _) = self
            .runtime
            .changed
            .wait_timeout(inner, timeout)
            .expect("server request runtime poisoned");
        self.inner = Some(inner);
        self
    }

    fn announce(&mut self) {
        let Some(inner) = self.inner.as_mut() else {
            return;
        };
        for task_id in inner.broker.take_changed_tasks() {
            if let Some(dispatcher) = self.runtime.dispatcher.get() {
                dispatcher.task_requests(&task_id, inner.broker.pending_for_task(&task_id));
            }
        }
    }
}

impl Deref for RequestsGuard<'_> {
    type Target = ServerRequestRuntimeInner;

    fn deref(&self) -> &ServerRequestRuntimeInner {
        self.inner.as_ref().expect("requests guard is held")
    }
}

impl DerefMut for RequestsGuard<'_> {
    fn deref_mut(&mut self) -> &mut ServerRequestRuntimeInner {
        self.inner.as_mut().expect("requests guard is held")
    }
}

impl Drop for RequestsGuard<'_> {
    fn drop(&mut self) {
        self.announce();
    }
}

fn open_permission(
    inner: &mut ServerRequestRuntimeInner,
    task_id: &str,
    request: &AgentPermissionRequest,
    deliveries: Vec<Delivery>,
    now: AppServerTime,
) -> Option<RequestId> {
    let draft = ServerRequestDraft {
        scope: PendingRequestScope::Task {
            task_id: TaskId::from(task_id.to_string()),
        },
        method: super::PERMISSION_REQUEST_TAG.to_string(),
        title: request.title.clone(),
        params: permission_params(request),
    };
    let opened = inner.broker.open(draft, deliveries, now);
    let OpenRequestOutcome::Opened {
        snapshot,
        deliveries,
    } = opened
    else {
        return None;
    };
    inner.broker.defer_deliveries(&deliveries);
    let request_id = snapshot.request_id;
    logging::info(
        "server_permission_request_opened",
        json!({
            "task_id": task_id,
            "agent_request_id": request.request_id.as_str(),
            "server_request_id": request_id.as_str(),
            "tool_call_id": request.tool_call.tool_call_id.as_str(),
            "tool_kind": request.tool_call.kind.as_deref(),
            "option_count": request.options.len(),
        }),
    );
    inner
        .permission_waiters
        .insert(request_id.clone(), PermissionWaiter::new(request));
    Some(request_id)
}

fn response_outcome_name(outcome: &ResponseOutcome) -> &'static str {
    match outcome {
        ResponseOutcome::Accepted { .. } => "accepted",
        ResponseOutcome::InvalidResponse { .. } => "invalid_response",
        ResponseOutcome::AlreadyResolved { .. } => "already_resolved",
        ResponseOutcome::UnknownRequest { .. } => "unknown_request",
        ResponseOutcome::UnauthorizedResponder { .. } => "unauthorized_responder",
        ResponseOutcome::StaleRequest { .. } => "stale_request",
        ResponseOutcome::Interrupted { .. } => "interrupted",
    }
}

fn agent_permission_outcome_name(outcome: &AgentPermissionOutcome) -> &'static str {
    match outcome {
        AgentPermissionOutcome::Selected { .. } => "selected",
        AgentPermissionOutcome::Cancelled => "cancelled",
    }
}

fn normalized_answer_for_waiter(
    inner: &ServerRequestRuntimeInner,
    request_id: &RequestId,
    answer: ServerRequestAnswer,
) -> ServerRequestAnswer {
    if !inner.permission_waiters.contains_key(request_id) {
        return answer;
    }
    match answer {
        ServerRequestAnswer::Result(result) => match option_id_from_result(&result) {
            Some(option_id) if waiter_allows_option(inner, request_id, &option_id) => {
                ServerRequestAnswer::Result(result)
            }
            Some(_) => ServerRequestAnswer::Invalid("unknown permission option".to_string()),
            None => ServerRequestAnswer::Invalid("missing permission optionId".to_string()),
        },
        invalid => invalid,
    }
}

fn waiter_allows_option(
    inner: &ServerRequestRuntimeInner,
    request_id: &RequestId,
    option_id: &str,
) -> bool {
    inner
        .permission_waiters
        .get(request_id)
        .is_some_and(|waiter| waiter.allows_option(option_id))
}

fn remove_permission_waiter(inner: &mut ServerRequestRuntimeInner, request_id: &RequestId) {
    inner.permission_waiters.remove(request_id);
}

#[cfg(test)]
mod tests;
