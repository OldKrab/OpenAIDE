//! Replies, `sync` notifications and server requests, and handing queues to transports.

use openaide_app_server_protocol::global_state::SyncNotification;
use openaide_app_server_protocol::ids::ClientInstanceId;
use openaide_app_server_protocol::state::SubscriptionScope;
use serde_json::json;

use crate::client_lifecycle::ConnectionId;
use crate::protocol_edge::outbox::{OutboundMessage, ReplyRoute};
use crate::protocol_edge::stdio::wire::InboundRejection;
use crate::protocol_edge::{GatewayOutcome, GatewayResponse};
use crate::server_requests::ServerRequestDelivery;

use super::{Dispatcher, Opening, State};

impl Dispatcher {
    /// Queues what one inbound message produced: its server requests, then the reply, and behind
    /// the reply whatever was put aside for what it opened. Returns whether a reply was queued.
    pub(crate) fn reply(&self, outcome: GatewayOutcome, route: ReplyRoute) -> bool {
        let GatewayOutcome::Respond {
            connection_id,
            response,
            opening,
            server_requests,
            ..
        } = outcome
        else {
            return false;
        };
        let opened = matches!(response, GatewayResponse::Result(_));
        let mut state = self.state();
        self.outbox.push_server_requests(server_requests);
        let reply_id = route.reply_id(&response);
        let replied = reply_id.is_some();
        if let Some(id) = reply_id {
            self.outbox
                .push(&connection_id, OutboundMessage::Reply { id, response });
        }
        if let Some(opening) = opening {
            self.end_opening(&mut state, &opening, opened);
        }
        drop(state);
        self.deliveries.notify();
        replied
    }

    /// Ends an opening whose reply is queued. A failed one leaves no watch behind that the client
    /// does not know about; on a watch the client already had, the changes go out as usual.
    fn end_opening(&self, state: &mut State, opening: &Opening, opened: bool) {
        let Some(ended) = state.holds.end(opening, opened) else {
            return;
        };
        let (held_count, duration) = (ended.aside.len(), ended.started_at.elapsed());
        if ended.unconfirmed {
            if let Some(scope) = &ended.scope {
                state.subscriptions.unsubscribe(&ended.client, scope);
            }
        } else if let Some(connection_id) = state.routes.get(&ended.client).cloned() {
            for event in ended.aside {
                if let Some(event) = state.holds.put_aside(&ended.client, event) {
                    self.outbox
                        .push(&connection_id, OutboundMessage::Event(Box::new(event)));
                }
            }
        }
        // `client/initialize` has its own lifecycle log.
        if let Some(scope) = &ended.scope {
            crate::logging::info(
                "watch_opened",
                json!({
                    "operation": "open_watch",
                    "outcome": if opened { "opened" } else { "failed" },
                    "client_instance_id": ended.client.as_str(),
                    "scope_kind": scope_kind(scope),
                    "held_count": held_count,
                    "duration_ms": duration.as_millis(),
                }),
            );
        }
    }

    /// Ends an opening that will get no reply, because the work that reads its state panicked.
    pub(crate) fn abandon_opening(&self, opening: &Opening) {
        self.end_opening(&mut self.state(), opening, false);
        self.deliveries.notify();
    }

    /// Sends one client what changed for it in the global state.
    pub(crate) fn sync(&self, client: &ClientInstanceId, sync: SyncNotification) {
        let state = self.state();
        if let Some(connection_id) = state.routes.get(client) {
            self.outbox.push_sync(connection_id, sync);
        }
        drop(state);
        self.deliveries.notify();
    }

    /// Queues server requests a link asked for, so nobody else needs waking.
    pub(crate) fn queue_server_requests(&self, requests: Vec<ServerRequestDelivery>) {
        let _state = self.state();
        self.outbox.push_server_requests(requests);
    }

    /// Answers a message the transport refused before dispatch, in sequence with everything
    /// already queued for the connection.
    pub(crate) fn queue_rejection(
        &self,
        connection_id: &ConnectionId,
        rejection: InboundRejection,
    ) {
        let _state = self.state();
        self.outbox.push(connection_id, rejection.into_outbound());
    }

    /// Moves the connection's queued messages to `write`. See
    /// [`Outbox::transfer`](crate::protocol_edge::outbox::Outbox::transfer).
    pub(crate) fn transfer<R>(
        &self,
        connection_id: &ConnectionId,
        write: impl FnOnce(Vec<OutboundMessage>) -> R,
    ) -> R {
        self.outbox.transfer(connection_id, write)
    }

    /// Ends what the outcome opened, the way [`Self::reply`] does, for a test that handles a
    /// message without queueing its reply. Returns the outcome with nothing left to end.
    #[cfg(test)]
    pub(crate) fn end_opening_without_reply(&self, outcome: GatewayOutcome) -> GatewayOutcome {
        match outcome {
            GatewayOutcome::Respond {
                connection_id,
                id,
                response,
                opening,
                server_requests,
            } => {
                if let Some(opening) = opening {
                    let opened = matches!(response, GatewayResponse::Result(_));
                    self.end_opening(&mut self.state(), &opening, opened);
                }
                GatewayOutcome::Respond {
                    connection_id,
                    id,
                    response,
                    opening: None,
                    server_requests,
                }
            }
            GatewayOutcome::Noop => GatewayOutcome::Noop,
        }
    }

    /// Takes the events queued for every client, leaving other messages queued.
    #[cfg(test)]
    pub(crate) fn take_published(&self) -> Vec<crate::protocol_edge::Published> {
        let state = self.state();
        let mut published = Vec::new();
        for (client, connection_id) in &state.routes {
            for event in self.outbox.take_events(connection_id) {
                published.push(crate::protocol_edge::Published {
                    client: client.clone(),
                    connection_id: connection_id.clone(),
                    event,
                });
            }
        }
        published
    }

    #[cfg(test)]
    pub(crate) fn push(&self, connection_id: &ConnectionId, message: OutboundMessage) {
        self.outbox.push(connection_id, message);
    }

    #[cfg(test)]
    pub(crate) fn queued(&self, connection_id: &ConnectionId) -> Vec<OutboundMessage> {
        self.outbox.queued(connection_id)
    }
}

fn scope_kind(scope: &SubscriptionScope) -> &'static str {
    match scope {
        SubscriptionScope::TaskNavigation { .. } => "task_navigation",
        SubscriptionScope::Task { .. } => "task",
        SubscriptionScope::SubagentCatalog { .. } => "subagent_catalog",
        SubscriptionScope::SubagentHistory { .. } => "subagent_history",
        SubscriptionScope::ToolDetail { .. } => "tool_detail",
    }
}
