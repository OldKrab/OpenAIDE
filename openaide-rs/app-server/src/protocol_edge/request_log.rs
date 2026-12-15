//! One log line when an inbound message starts being handled, and one when it is answered.

use std::time::{Duration, Instant};

use openaide_app_server_protocol::methods::{
    CLIENT_HEARTBEAT, CLIENT_USER_ACTIVITY, DIAGNOSTICS_RECORD_CLIENT_EVENTS, STATE_SUBSCRIBE,
    STATE_UNSUBSCRIBE, TASK_ATTENTION_WAIT,
};
use openaide_app_server_protocol::state::SubscriptionScope;
use serde_json::json;

use crate::client_lifecycle::ConnectionId;
use crate::logging;
use crate::protocol_edge::{GatewayOutcome, InboundProtocolMessage};

/// What a message's two log lines share. `None` when neither is wanted.
pub(super) struct RequestLog {
    started_at: Instant,
    connection_id: ConnectionId,
    message_kind: &'static str,
    method: Option<String>,
    request_id: Option<String>,
    task_id: Option<String>,
    scope_kind: Option<String>,
    scope_task_id: Option<String>,
    quiet_unless_failed: bool,
}

/// How the part that ran without the protocol lock went.
pub(super) struct OffLock {
    pub(super) ran_for: Duration,
    pub(super) lock_wait: Duration,
    pub(super) client_still_connected: bool,
}

impl RequestLog {
    pub(super) fn start(
        connection_id: &ConnectionId,
        message: &InboundProtocolMessage,
    ) -> Option<Self> {
        let (message_kind, method, request_id, client_request_id) =
            inbound_diagnostic_fields(message);
        // Activity reports log only the start of an interval or a rejected report.
        if matches!(
            method.as_deref(),
            Some(CLIENT_HEARTBEAT | CLIENT_USER_ACTIVITY)
        ) {
            return None;
        }
        let (scope_kind, scope_task_id) = subscription_diagnostic_fields(message);
        // A watching App Shell repeats this read all day; only failures are worth a line.
        // Forwarded client events are their own log lines; the request around them adds nothing.
        let quiet_unless_failed = matches!(
            method.as_deref(),
            Some(TASK_ATTENTION_WAIT | DIAGNOSTICS_RECORD_CLIENT_EVENTS)
        );
        let log = Self {
            started_at: Instant::now(),
            connection_id: connection_id.clone(),
            message_kind,
            method,
            request_id,
            task_id: request_task_id(message),
            scope_kind,
            scope_task_id,
            quiet_unless_failed,
        };
        if !quiet_unless_failed {
            logging::info(
                "rpc_request_started",
                json!({
                    "connection_id": log.connection_id.as_str(),
                    "message_kind": log.message_kind,
                    "method": log.method,
                    "request_id": log.request_id,
                    "client_request_id": client_request_id,
                    "task_id": log.task_id,
                    "scope_kind": log.scope_kind,
                    "scope_task_id": log.scope_task_id,
                }),
            );
        }
        Some(log)
    }

    /// `off_lock` is absent for a message handled under the protocol lock from start to end.
    pub(super) fn complete(self, outcome: &GatewayOutcome, off_lock: Option<OffLock>) {
        let (outcome_kind, response_kind, error_code, error_recoverable, server_request_count) =
            gateway_outcome_diagnostic_fields(outcome);
        if self.quiet_unless_failed && error_code.is_none() {
            return;
        }
        let mut fields = json!({
            "connection_id": self.connection_id.as_str(),
            "message_kind": self.message_kind,
            "method": self.method,
            "request_id": self.request_id,
            "task_id": self.task_id,
            "scope_kind": self.scope_kind,
            "scope_task_id": self.scope_task_id,
            "outcome_kind": outcome_kind,
            "response_kind": response_kind,
            "error_code": error_code,
            "error_recoverable": error_recoverable,
            "server_request_count": server_request_count,
            "duration_ms": self.started_at.elapsed().as_millis(),
        });
        if let Some(off_lock) = off_lock {
            fields["off_lock_ms"] = json!(off_lock.ran_for.as_millis());
            fields["lock_wait_ms"] = json!(off_lock.lock_wait.as_millis());
            fields["client_still_connected"] = json!(off_lock.client_still_connected);
        }
        logging::info("rpc_request_completed", fields);
    }
}

fn inbound_diagnostic_fields(
    message: &InboundProtocolMessage,
) -> (&'static str, Option<String>, Option<String>, Option<String>) {
    match message {
        InboundProtocolMessage::ClientRequest {
            id, method, meta, ..
        } => (
            "client_request",
            Some(method.clone()),
            Some(id.clone()),
            meta.client_request_id
                .as_ref()
                .map(|client_request_id| client_request_id.as_str().to_owned()),
        ),
        InboundProtocolMessage::ClientNotification { method, .. } => {
            ("client_notification", Some(method.clone()), None, None)
        }
        InboundProtocolMessage::ClientResponse { request_id, .. } => {
            ("client_response", None, Some(request_id.clone()), None)
        }
    }
}

/// The scope of a `state/subscribe` or `state/unsubscribe`, so a client's several
/// subscriptions can be told apart in the log: its kind and, for Task-scoped
/// subscriptions, the Task id. Other requests and unparsable params give neither.
fn subscription_diagnostic_fields(
    message: &InboundProtocolMessage,
) -> (Option<String>, Option<String>) {
    let InboundProtocolMessage::ClientRequest { method, params, .. } = message else {
        return (None, None);
    };
    if method != STATE_SUBSCRIBE && method != STATE_UNSUBSCRIBE {
        return (None, None);
    }
    let Some(scope) = params.get("scope") else {
        return (None, None);
    };
    let Ok(scope) = serde_json::from_value::<SubscriptionScope>(scope.clone()) else {
        return (None, None);
    };
    let kind = serde_json::to_value(&scope)
        .ok()
        .and_then(|value| value.get("kind")?.as_str().map(str::to_owned));
    let task_id = match &scope {
        SubscriptionScope::Task { task_id }
        | SubscriptionScope::SubagentCatalog { task_id }
        | SubscriptionScope::SubagentHistory { task_id, .. }
        | SubscriptionScope::ToolDetail { task_id, .. } => Some(task_id.as_str().to_owned()),
        _ => None,
    };
    (kind, task_id)
}

/// The Task a request acts on, so its lifecycle can be followed by Task id.
fn request_task_id(message: &InboundProtocolMessage) -> Option<String> {
    let InboundProtocolMessage::ClientRequest { params, .. } = message else {
        return None;
    };
    params.get("taskId")?.as_str().map(str::to_owned)
}

fn gateway_outcome_diagnostic_fields(
    outcome: &GatewayOutcome,
) -> (
    &'static str,
    Option<&'static str>,
    Option<String>,
    Option<bool>,
    usize,
) {
    match outcome {
        GatewayOutcome::Noop => ("noop", None, None, None, 0),
        GatewayOutcome::Respond {
            response,
            server_requests,
            ..
        } => match response {
            crate::protocol_edge::GatewayResponse::Result(_) => {
                ("respond", Some("result"), None, None, server_requests.len())
            }
            crate::protocol_edge::GatewayResponse::Error(error) => (
                "respond",
                Some("error"),
                Some(format!("{:?}", error.error.code)),
                Some(error.error.recoverable),
                server_requests.len(),
            ),
        },
    }
}

#[cfg(test)]
#[path = "request_log_tests.rs"]
mod tests;
