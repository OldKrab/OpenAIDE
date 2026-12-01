use openaide_app_server_protocol::envelopes::{ErrorEnvelope, RequestMeta};
use serde_json::Value;

use crate::client_lifecycle::ConnectionId;
use crate::dispatcher::Opening;
use crate::server_requests::{ServerRequestAnswer, ServerRequestDelivery};

#[derive(Debug, Clone, PartialEq)]
pub enum InboundProtocolMessage {
    ClientRequest {
        /// The id handlers see and echo in diagnostics.
        id: String,
        /// The id exactly as it arrived, so a reply keeps a number a number.
        wire_id: Value,
        method: String,
        params: Value,
        meta: RequestMeta,
    },
    ClientNotification {
        method: String,
        params: Value,
    },
    ClientResponse {
        request_id: String,
        answer: ServerRequestAnswer,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum GatewayOutcome {
    Respond {
        connection_id: ConnectionId,
        id: String,
        response: GatewayResponse,
        /// What this request opened. Its reply carries the state, and the dispatcher sends the
        /// changes it put aside right behind it.
        opening: Option<Opening>,
        server_requests: Vec<ServerRequestDelivery>,
    },
    Noop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatewayResponse {
    Result(Value),
    Error(Box<ErrorEnvelope>),
}

impl GatewayOutcome {
    /// The same outcome, whose reply completes `opened`, whether it succeeded or not.
    pub(crate) fn completing(mut self, opened: Opening) -> Self {
        if let Self::Respond { opening, .. } = &mut self {
            *opening = Some(opened);
        }
        self
    }
}
