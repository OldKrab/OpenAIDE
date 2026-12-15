//! Who is connected, what each client watches, and what is still to be sent to it (ADR-0086,
//! "Publish order is wire order").
//!
//! Whoever changes something calls the dispatcher at that moment: a Task commit calls it after
//! its disk write, while it still holds the Task lock. The dispatcher puts the change in the
//! outbox of every client that watches it before the call returns, so a change is always in
//! front of the reply to the request that made it, and changes are sent in the order they were
//! made.
//!
//! Its lock is the innermost one. Nobody holding it waits for anything or takes another lock,
//! except the outbox's own and the log's.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};

use openaide_app_server_protocol::events::{AppServerEvent, AppServerEventPayload};
use openaide_app_server_protocol::ids::{ClientInstanceId, TaskId};
use openaide_app_server_protocol::snapshot::PendingRequestSnapshot;
use openaide_app_server_protocol::state::SubscriptionScope;

use crate::client_lifecycle::{AppServerTime, ConnectionId};
use crate::navigation::Navigation;
use crate::protocol_edge::outbox::{OutboundMessage, Outbox};
use crate::protocol_edge::DeliverySignal;
use crate::state_sync::{EventAddress, StateStream};
use crate::tasks::product_api::AgentListSessionsWorkflow;

mod delivery;
mod navigation;
mod opening;
mod tasks;

pub(crate) use navigation::NavigationViewUpdate;
pub use opening::Opening;

use opening::Holds;

#[derive(Clone, Default)]
pub struct Dispatcher {
    state: Arc<Mutex<State>>,
    /// Every connection's queue, also reachable without the dispatcher's lock so that a transport
    /// writing to a slow wire holds nobody back.
    outbox: Outbox,
    deliveries: DeliverySignal,
    /// Asked to list deeper when a view wants more rows of a Project. Weak: it holds the
    /// dispatcher too.
    discovery: Arc<OnceLock<Weak<dyn AgentListSessionsWorkflow>>>,
}

#[derive(Default)]
struct State {
    /// The connection each client reads. A client in its reconnect grace keeps its route, so it
    /// finds on return what it missed.
    routes: HashMap<ClientInstanceId, ConnectionId>,
    active: Option<ActiveClient>,
    subscriptions: StateStream,
    holds: Holds,
    /// The pending Permission and Question requests each Task's subscribers were last sent. A
    /// Task with none has no entry.
    requests: HashMap<TaskId, PendingTaskRequests>,
    navigation: Navigation,
}

#[derive(Default)]
struct PendingTaskRequests {
    snapshots: Vec<PendingRequestSnapshot>,
    /// A superseded question or permission may become current again. Keep its
    /// original recipient (including no recipient) only while it is pending.
    destinations: HashMap<String, Option<String>>,
}

/// A short-lived destination on this Computer. The shell's notification id also
/// identifies its native watcher, which can have a different protocol session.
struct ActiveClient {
    client: ClientInstanceId,
    notification_client_id: String,
    expires_at: AppServerTime,
}

impl std::fmt::Debug for Dispatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dispatcher").finish_non_exhaustive()
    }
}

impl Dispatcher {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("dispatcher poisoned")
    }

    /// Wakes transport links when something was put in an outbox.
    pub fn delivery_signal(&self) -> DeliverySignal {
        self.deliveries.clone()
    }

    /// Names who lists Native Sessions deeper when a view grows. The first call decides.
    pub(crate) fn deepen_discovery_with(&self, discovery: Weak<dyn AgentListSessionsWorkflow>) {
        let _ = self.discovery.set(discovery);
    }

    /// Routes the client to the connection that just initialized. Everything sent to the client
    /// waits behind its `client/initialize` reply, which is the baseline those changes apply to.
    pub(crate) fn attach(
        &self,
        client: &ClientInstanceId,
        connection_id: &ConnectionId,
    ) -> Opening {
        let mut state = self.state();
        let previous = state.routes.insert(client.clone(), connection_id.clone());
        if let Some(previous) = previous.filter(|previous| previous != connection_id) {
            // The client now reads only this connection; the old queue predates its new baseline.
            self.outbox.discard(&previous, "client_reattached");
        }
        // Whatever the old connection was opening has nobody to open it for.
        for watch in state.holds.cancel_client(client) {
            state.subscriptions.unsubscribe(client, &watch);
        }
        state.holds.open_client(client)
    }

    /// Serialize human activity with other clients' reports. A heartbeat never claims alerts.
    pub(crate) fn user_activity(
        &self,
        client: &ClientInstanceId,
        id: String,
        now: AppServerTime,
    ) -> bool {
        const IDLE_MS: u64 = 120_000;
        let mut state = self.state();
        let changed = !state
            .active
            .as_ref()
            .is_some_and(|active| active.notification_client_id == id && now < active.expires_at);
        state.active = Some(ActiveClient {
            client: client.clone(),
            notification_client_id: id,
            expires_at: AppServerTime(now.0.saturating_add(IDLE_MS)),
        });
        changed
    }

    /// The destination travels with the event, even if a delayed watcher reconnects
    /// after the user has moved to another client.
    pub(crate) fn notification_client(
        &self,
        task_id: &TaskId,
        event_id: &str,
        now: AppServerTime,
    ) -> Option<String> {
        let state = self.state();
        if let Some(pending) = state.requests.get(task_id) {
            if let Some(original) = pending.destinations.get(event_id) {
                return original.clone();
            }
        }
        state.active_client(now)
    }

    /// Forgets a client that left for good, with what was still to be sent to it.
    pub(crate) fn detach(&self, client: &ClientInstanceId, reason: &'static str) {
        let mut state = self.state();
        if state
            .active
            .as_ref()
            .is_some_and(|active| &active.client == client)
        {
            state.active = None;
        }
        if let Some(connection_id) = state.routes.remove(client) {
            self.outbox.discard(&connection_id, reason);
        }
        state.holds.cancel_client(client);
        state.subscriptions.drop_client_subscriptions(client);
        state.navigation.drop_client(client);
    }

    /// Says that this client is opening this, before its current state is read. From here on
    /// every change to it is put aside, and [`Self::reply`] sends them right after the state.
    pub(crate) fn open_watch(
        &self,
        client: &ClientInstanceId,
        scope: &SubscriptionScope,
    ) -> Opening {
        let mut state = self.state();
        let added = state.subscriptions.subscribe(client.clone(), scope.clone());
        state.holds.open_watch(client, scope, added)
    }

    pub(crate) fn unsubscribe(&self, client: &ClientInstanceId, scope: &SubscriptionScope) {
        let mut state = self.state();
        state.subscriptions.unsubscribe(client, scope);
        state.holds.cancel_watch(client, scope);
        if let SubscriptionScope::TaskNavigation { section } = scope {
            state.navigation.remove_view(client, *section);
        }
    }

    #[cfg(test)]
    pub(crate) fn is_subscribed(
        &self,
        client: &ClientInstanceId,
        scope: &SubscriptionScope,
    ) -> bool {
        self.state().subscriptions.is_subscribed(client, scope)
    }

    #[cfg(test)]
    pub(crate) fn subscriptions_for_client(
        &self,
        client: &ClientInstanceId,
    ) -> Vec<SubscriptionScope> {
        self.state().subscriptions.subscriptions_for_client(client)
    }

    #[cfg(test)]
    pub(crate) fn subscribers_for_scope(&self, scope: &SubscriptionScope) -> Vec<ClientInstanceId> {
        self.state().subscriptions.subscribers_for_scope(scope)
    }
}

impl State {
    fn active_client(&self, now: AppServerTime) -> Option<String> {
        self.active
            .as_ref()
            .filter(|active| now < active.expires_at)
            .map(|active| active.notification_client_id.clone())
    }

    /// Puts an event in the outbox of every client the address names, or aside for the ones that
    /// are still opening what it is about. Returns whether anything became deliverable.
    fn publish(
        &mut self,
        outbox: &Outbox,
        address: &EventAddress,
        payload: &AppServerEventPayload,
    ) -> bool {
        let mut queued = false;
        for subscription in self.subscriptions.audience(address) {
            let Some(connection_id) = self.routes.get(&subscription.client_instance_id) else {
                continue;
            };
            let client = subscription.client_instance_id;
            let event = AppServerEvent {
                subscription: subscription.scope,
                payload: payload.clone(),
            };
            if let Some(event) = self.holds.put_aside(&client, event) {
                outbox.push(connection_id, OutboundMessage::Event(Box::new(event)));
                queued = true;
            }
        }
        queued
    }
}

#[cfg(test)]
#[path = "dispatcher_tests.rs"]
mod tests;
