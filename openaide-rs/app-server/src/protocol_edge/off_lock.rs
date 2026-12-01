//! How a request that waits for an agent, git, the network or a big read leaves the protocol
//! lock. It is admitted under the lock, does its work without it, and takes the lock again to
//! answer; its handler only says which part is which.
//!
//! What was true at admission may have changed by the time the work runs, so the work checks
//! what it depends on itself, under the lock that owns it. Only the client is checked here: a
//! connection that now belongs to somebody else, or to nobody, is not answered.

use std::time::{Duration, Instant};

use openaide_app_server_protocol::envelopes::RequestMeta;
use openaide_app_server_protocol::errors::ProtocolError;
use openaide_app_server_protocol::ids::ClientInstanceId;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use crate::client_lifecycle::ConnectionId;
use crate::dispatcher::{Dispatcher, Opening};

use super::{responses, GatewayOutcome, RpcGateway};

/// Which request is being answered, and on which connection.
#[derive(Clone)]
pub(super) struct Request {
    pub(super) connection_id: ConnectionId,
    pub(super) id: String,
    pub(super) method: String,
    pub(super) meta: RequestMeta,
}

impl Request {
    pub(super) fn reply<T: Serialize>(self, result: Result<T, ProtocolError>) -> GatewayOutcome {
        match result {
            Ok(result) => responses::result(self.connection_id, self.id, self.meta, result),
            Err(error) => responses::error(self.connection_id, self.id, self.meta, error),
        }
    }
}

/// What handling a request under the protocol lock came to.
pub(crate) enum Step {
    Done(GatewayOutcome),
    Outside(Outside),
}

/// Runs under the protocol lock again, and always runs: a change the work made is published even
/// when its client has left.
type Finish = Box<dyn FnOnce(&mut RpcGateway) -> GatewayOutcome>;

/// The part of a request that runs without the protocol lock.
pub(crate) struct Outside {
    request: Request,
    owner: ClientInstanceId,
    opening: Option<OpeningInProgress>,
    work: Box<dyn FnOnce() -> Finish>,
}

/// A finished [`Outside`], to be answered under the protocol lock.
pub(crate) struct Returned {
    request: Request,
    owner: ClientInstanceId,
    opening: Option<OpeningInProgress>,
    finish: Finish,
    pub(super) outside_for: Duration,
}

/// Ends the opening if the work panics; otherwise its changes would be put aside for ever.
struct OpeningInProgress {
    dispatcher: Dispatcher,
    opening: Option<Opening>,
}

impl OpeningInProgress {
    fn completed_by_reply(mut self) -> Opening {
        self.opening.take().expect("an opening is completed once")
    }
}

impl Drop for OpeningInProgress {
    fn drop(&mut self) {
        if let Some(opening) = self.opening.take() {
            self.dispatcher.abandon_opening(&opening);
        }
    }
}

impl Outside {
    pub(super) fn run(self) -> Returned {
        let started_at = Instant::now();
        let finish = (self.work)();
        Returned {
            request: self.request,
            owner: self.owner,
            opening: self.opening,
            finish,
            outside_for: started_at.elapsed(),
        }
    }

    /// The reply completes `opening`, whichever way the work ends.
    pub(super) fn completing(mut self, dispatcher: &Dispatcher, opening: Opening) -> Self {
        self.opening = Some(OpeningInProgress {
            dispatcher: dispatcher.clone(),
            opening: Some(opening),
        });
        self
    }
}

impl RpcGateway {
    /// Answers a request with what `work` returns.
    pub(super) fn outside<P, R>(
        &self,
        request: Request,
        params: Value,
        work: impl FnOnce(&ClientInstanceId, P) -> Result<R, ProtocolError> + 'static,
    ) -> Step
    where
        P: DeserializeOwned + 'static,
        R: Serialize + 'static,
    {
        self.outside_then(request, params, work, |_, _, _| ())
    }

    /// Like [`Self::outside`], with a part that needs the gateway once the work succeeded. It
    /// runs before the reply is queued.
    pub(super) fn outside_then<P, R>(
        &self,
        request: Request,
        params: Value,
        work: impl FnOnce(&ClientInstanceId, P) -> Result<R, ProtocolError> + 'static,
        then: impl FnOnce(&mut RpcGateway, &ClientInstanceId, &R) + 'static,
    ) -> Step
    where
        P: DeserializeOwned + 'static,
        R: Serialize + 'static,
    {
        match serde_json::from_value::<P>(params) {
            Ok(params) => {
                let outside =
                    self.outside_prepared(request, move |owner| work(owner, params), then);
                Step::Outside(outside)
            }
            Err(error) => Step::Done(request.reply::<()>(Err(responses::invalid_params(error)))),
        }
    }

    /// Like [`Self::outside_then`], for work whose params the caller already read.
    pub(super) fn outside_prepared<R: Serialize + 'static>(
        &self,
        request: Request,
        work: impl FnOnce(&ClientInstanceId) -> Result<R, ProtocolError> + 'static,
        then: impl FnOnce(&mut RpcGateway, &ClientInstanceId, &R) + 'static,
    ) -> Outside {
        let owner = self
            .client_hub
            .context_for_connection(&request.connection_id)
            .expect("routing admits only initialized clients")
            .client_instance_id;
        let (answered, client) = (request.clone(), owner.clone());
        Outside {
            request,
            owner,
            opening: None,
            work: Box::new(move || {
                let result = work(&client);
                // Built here, so that a large reply is serialized without the lock.
                let outcome = answered.reply(result.as_ref().map_err(Clone::clone));
                Box::new(move |gateway| {
                    if let Ok(result) = &result {
                        then(gateway, &client, result);
                    }
                    outcome
                })
            }),
        }
    }

    /// Finishes work that ran without the lock. Returns the outcome, and whether the connection
    /// still belongs to the client that asked.
    pub(super) fn finish(&mut self, returned: Returned) -> (GatewayOutcome, bool) {
        let mut outcome = (returned.finish)(self);
        let Request {
            connection_id,
            id,
            method,
            meta,
        } = returned.request;
        let owned = self.connection_belongs_to(&connection_id, &returned.owner);
        if !owned {
            let error = responses::not_initialized(method);
            outcome = responses::error(connection_id, id, meta, error);
        }
        if let Some(opening) = returned.opening {
            outcome = outcome.completing(opening.completed_by_reply());
        }
        (outcome, owned)
    }

    /// Whether this client is still the one behind the connection, for work that took a while.
    pub(super) fn connection_belongs_to(
        &self,
        connection_id: &ConnectionId,
        client: &ClientInstanceId,
    ) -> bool {
        self.client_hub
            .context_for_connection(connection_id)
            .is_some_and(|context| &context.client_instance_id == client)
    }
}
