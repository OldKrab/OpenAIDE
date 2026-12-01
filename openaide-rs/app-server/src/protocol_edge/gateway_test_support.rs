//! Drives one gateway in tests without a transport.

use openaide_app_server_protocol::events::AppServerEvent;
use openaide_app_server_protocol::ids::ClientInstanceId;

use crate::client_lifecycle::{AppServerTime, ConnectionId};
use crate::task_events::TaskUpdate;

use super::off_lock::Step;
use super::{GatewayOutcome, InboundProtocolMessage, RpcGateway};

/// One event in a client's outbox.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Published {
    pub(crate) client: ClientInstanceId,
    pub(crate) connection_id: ConnectionId,
    pub(crate) event: AppServerEvent,
}

impl RpcGateway {
    /// Handles one message without queueing its reply. What it opened is open when this returns.
    pub(crate) fn handle_inbound(
        &mut self,
        connection_id: ConnectionId,
        message: InboundProtocolMessage,
        now: AppServerTime,
    ) -> GatewayOutcome {
        let outcome = match self.begin_inbound(connection_id, message, now) {
            Step::Done(outcome) => outcome,
            Step::Outside(outside) => self.finish(outside.run()).0,
        };
        self.dispatcher.end_opening_without_reply(outcome)
    }

    /// Takes the events queued for every client.
    pub(crate) fn published(&self) -> Vec<Published> {
        self.dispatcher.take_published()
    }

    /// Announces a Task update the way its commit does, and takes the events it caused.
    pub(crate) fn publish_task_update(&self, update: TaskUpdate) -> Vec<Published> {
        self.published();
        self.dispatcher.task_updated(update);
        self.published()
    }
}
