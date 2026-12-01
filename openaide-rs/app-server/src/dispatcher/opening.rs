//! A client opening something: between registering the watch and sending the state it read,
//! changes are put aside so the client never receives one before the state it applies to.

use std::time::Instant;

use openaide_app_server_protocol::events::AppServerEvent;
use openaide_app_server_protocol::ids::ClientInstanceId;
use openaide_app_server_protocol::state::SubscriptionScope;

/// Names an opening in progress. The reply that carries it completes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening(u64);

/// What is being opened right now. There is as much of it as there are opening requests being
/// handled, so a plain list is enough.
#[derive(Default)]
pub(super) struct Holds {
    next: u64,
    holds: Vec<Hold>,
}

/// One thing a client is opening. Requests that open the same thing at once share it, and what
/// was put aside goes out behind the last of their replies.
pub(super) struct Hold {
    pub(super) client: ClientInstanceId,
    /// `None` while the client itself is opening (`client/initialize`): nothing may precede its
    /// baseline.
    pub(super) scope: Option<SubscriptionScope>,
    /// The subscription began with this opening and no reply has confirmed it yet, so it ends
    /// if every request that opens it fails.
    pub(super) unconfirmed: bool,
    pub(super) started_at: Instant,
    pub(super) aside: Vec<AppServerEvent>,
    openings: Vec<u64>,
}

impl Holds {
    pub(super) fn open_client(&mut self, client: &ClientInstanceId) -> Opening {
        self.open(client, None, false).0
    }

    pub(super) fn open_watch(
        &mut self,
        client: &ClientInstanceId,
        scope: &SubscriptionScope,
        added: bool,
    ) -> Opening {
        self.open(client, Some(scope), added).0
    }

    /// Opens a watch again with a state that already contains everything put aside for it.
    pub(super) fn open_watch_afresh(
        &mut self,
        client: &ClientInstanceId,
        scope: &SubscriptionScope,
        added: bool,
    ) -> Opening {
        let (opening, hold) = self.open(client, Some(scope), added);
        hold.aside.clear();
        opening
    }

    fn open(
        &mut self,
        client: &ClientInstanceId,
        scope: Option<&SubscriptionScope>,
        added: bool,
    ) -> (Opening, &mut Hold) {
        self.next += 1;
        let shared = self
            .holds
            .iter()
            .position(|hold| &hold.client == client && hold.scope.as_ref() == scope);
        let index = shared.unwrap_or_else(|| {
            self.holds.push(Hold {
                client: client.clone(),
                scope: scope.cloned(),
                unconfirmed: added,
                started_at: Instant::now(),
                aside: Vec::new(),
                openings: Vec::new(),
            });
            self.holds.len() - 1
        });
        let hold = &mut self.holds[index];
        hold.openings.push(self.next);
        (Opening(self.next), hold)
    }

    /// Puts the event aside while what it belongs to is being opened. Returns it when nothing
    /// is, so it can be sent now.
    pub(super) fn put_aside(
        &mut self,
        client: &ClientInstanceId,
        event: AppServerEvent,
    ) -> Option<AppServerEvent> {
        let hold = self.holds.iter_mut().find(|hold| {
            let of_scope = |scope| scope == &event.subscription;
            &hold.client == client && hold.scope.as_ref().is_none_or(of_scope)
        });
        match hold {
            Some(hold) => {
                hold.aside.push(event);
                None
            }
            None => Some(event),
        }
    }

    /// Ends one opening, and returns what it was opening unless another request still is.
    pub(super) fn end(&mut self, opening: &Opening, opened: bool) -> Option<Hold> {
        let index = self
            .holds
            .iter()
            .position(|hold| hold.openings.contains(&opening.0))?;
        let hold = &mut self.holds[index];
        hold.openings.retain(|id| id != &opening.0);
        hold.unconfirmed &= !opened;
        hold.openings.is_empty().then(|| self.holds.remove(index))
    }

    pub(super) fn cancel_watch(&mut self, client: &ClientInstanceId, scope: &SubscriptionScope) {
        self.holds
            .retain(|hold| &hold.client != client || hold.scope.as_ref() != Some(scope));
    }

    /// Drops what the client was opening. Returns the watches no reply has confirmed.
    pub(super) fn cancel_client(&mut self, client: &ClientInstanceId) -> Vec<SubscriptionScope> {
        let mut unconfirmed = Vec::new();
        self.holds.retain(|hold| {
            if &hold.client != client {
                return true;
            }
            unconfirmed.extend(hold.scope.clone().filter(|_| hold.unconfirmed));
            false
        });
        unconfirmed
    }
}
