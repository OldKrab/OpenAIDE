use std::collections::HashMap;

use openaide_app_server_protocol::client::{
    AttachedClientSummary, ClientCapabilities, ClientRole, RequestedSurface, ShellCapability,
    ShellDescriptor,
};
use openaide_app_server_protocol::ids::ClientInstanceId;
use openaide_app_server_protocol::snapshot::ProtocolVersion;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConnectionId(String);

impl ConnectionId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether the connection arrived through the Remote Device bridge. Everything else
    /// authenticated with the endpoint record and so runs on this computer.
    pub fn is_remote_device(&self) -> bool {
        self.0.starts_with(&format!(
            "{LOCAL_HTTP_CONNECTION_PREFIX}{REMOTE_DEVICE_CONNECTION_PREFIX}"
        ))
    }
}

pub(crate) const LOCAL_HTTP_CONNECTION_PREFIX: &str = "local-http:";
/// The listener puts this before the id of every connection the bridge marked, so a Remote
/// Device can neither pass for a same-computer client nor reach one's connection.
pub(crate) const REMOTE_DEVICE_CONNECTION_PREFIX: &str = "remote-device:";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct AppServerTime(pub u64);

impl AppServerTime {
    pub fn now() -> Self {
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        Self(millis.try_into().unwrap_or(u64::MAX))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientContext {
    pub client_instance_id: ClientInstanceId,
    pub connection_id: ConnectionId,
    pub shell: ShellDescriptor,
    pub requested_surface: RequestedSurface,
    pub capabilities: ClientCapabilities,
    pub role: ClientRole,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InitializeClientOutcome {
    NewClient { context: ClientContext },
    ReattachedClient { context: ClientContext },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportClosedOutcome {
    EnteredReconnectGrace {
        client_instance_id: ClientInstanceId,
        expires_at: AppServerTime,
    },
    UnknownConnection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientExpiryOutcome {
    Expired {
        client_instance_id: ClientInstanceId,
        /// No remaining client keeps the App Server running; Remote Devices may remain.
        last_client: bool,
    },
    StillInGrace {
        expires_at: AppServerTime,
    },
    ClientConnected,
    UnknownClient,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientExpiryBatch {
    /// Clients whose heartbeats stopped, with the end of their new reconnect grace.
    pub entered_reconnect_grace: Vec<(ClientInstanceId, AppServerTime)>,
    pub expired: Vec<ClientInstanceId>,
    pub last_client_expired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapabilityChangeOutcome {
    Updated { context: ClientContext },
    UnknownClient,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetachOutcome {
    Detached {
        client_instance_id: ClientInstanceId,
        /// No remaining client keeps the App Server running; Remote Devices may remain.
        last_client: bool,
    },
    UnknownClient,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub client_instance_id: ClientInstanceId,
    pub connection_id: ConnectionId,
    pub request_capabilities: Vec<RequestCapability>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestCapability {
    Permission,
    Question,
}

impl Delivery {
    pub fn new(client_instance_id: ClientInstanceId, connection_id: ConnectionId) -> Self {
        Self {
            client_instance_id,
            connection_id,
            request_capabilities: Vec::new(),
        }
    }

    pub fn with_request_capabilities(mut self, capabilities: Vec<RequestCapability>) -> Self {
        self.request_capabilities = capabilities;
        self
    }

    pub fn supports_method(&self, method: &str) -> bool {
        let required = match method {
            openaide_app_server_protocol::server_requests::PERMISSION_REQUEST => {
                RequestCapability::Permission
            }
            openaide_app_server_protocol::server_requests::QUESTION_REQUEST => {
                RequestCapability::Question
            }
            _ => return true,
        };
        self.request_capabilities.contains(&required)
    }
}

#[derive(Debug, Clone)]
struct ClientRecord {
    context: ClientContext,
    /// The protocol version the client declared; reported, never used for routing.
    protocol_version: Option<ProtocolVersion>,
    reconnect_expires_at: Option<AppServerTime>,
    liveness_expires_at: AppServerTime,
}

/// Defines when a silent client becomes reconnecting and when reconnect grace ends.
#[derive(Debug, Clone, Copy)]
pub struct ClientLivenessPolicy {
    reconnect_grace_ms: u64,
    heartbeat_timeout_ms: u64,
}

impl ClientLivenessPolicy {
    pub fn new(reconnect_grace_ms: u64, heartbeat_timeout_ms: u64) -> Self {
        Self {
            reconnect_grace_ms,
            heartbeat_timeout_ms,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ClientHub {
    liveness_policy: ClientLivenessPolicy,
    clients: HashMap<ClientInstanceId, ClientRecord>,
    connections: HashMap<ConnectionId, ClientInstanceId>,
    has_ever_initialized: bool,
    /// Whether a same-computer client ever joined. Ownership of the App Server starts with it
    /// and passes among same-computer clients; a Remote Device never holds it (ADR-0062).
    owned: bool,
}

/// How many clients of each origin an App Server has; for diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientCounts {
    pub same_computer: usize,
    pub remote_device: usize,
}

impl ClientHub {
    pub fn new(liveness_policy: ClientLivenessPolicy) -> Self {
        Self {
            liveness_policy,
            clients: HashMap::new(),
            connections: HashMap::new(),
            has_ever_initialized: false,
            owned: false,
        }
    }

    pub fn initialize(
        &mut self,
        connection_id: ConnectionId,
        params: openaide_app_server_protocol::client::InitializeParams,
        now: AppServerTime,
    ) -> InitializeClientOutcome {
        self.has_ever_initialized = true;
        self.owned |= !connection_id.is_remote_device();
        let protocol_version = params.protocol_version;
        let context = ClientContext {
            client_instance_id: params.client_instance_id,
            connection_id: connection_id.clone(),
            shell: params.shell,
            requested_surface: params.requested_surface,
            capabilities: params.capabilities,
            role: params.role,
        };
        let was_present = self.clients.contains_key(&context.client_instance_id);
        self.connections
            .retain(|_, client_instance_id| client_instance_id != &context.client_instance_id);
        self.connections
            .insert(connection_id, context.client_instance_id.clone());
        self.clients.insert(
            context.client_instance_id.clone(),
            ClientRecord {
                context: context.clone(),
                protocol_version,
                reconnect_expires_at: None,
                liveness_expires_at: AppServerTime(
                    now.0 + self.liveness_policy.heartbeat_timeout_ms,
                ),
            },
        );

        if was_present {
            InitializeClientOutcome::ReattachedClient { context }
        } else {
            InitializeClientOutcome::NewClient { context }
        }
    }

    pub fn update_capabilities(
        &mut self,
        client_instance_id: &ClientInstanceId,
        capabilities: ClientCapabilities,
    ) -> CapabilityChangeOutcome {
        let Some(record) = self.clients.get_mut(client_instance_id) else {
            return CapabilityChangeOutcome::UnknownClient;
        };
        record.context.capabilities = capabilities;
        CapabilityChangeOutcome::Updated {
            context: record.context.clone(),
        }
    }

    pub fn observe_transport_closed(
        &mut self,
        connection_id: &ConnectionId,
        now: AppServerTime,
    ) -> TransportClosedOutcome {
        let Some(client_instance_id) = self.connections.remove(connection_id) else {
            return TransportClosedOutcome::UnknownConnection;
        };
        let expires_at = AppServerTime(now.0 + self.liveness_policy.reconnect_grace_ms);
        if let Some(record) = self.clients.get_mut(&client_instance_id) {
            record.reconnect_expires_at = Some(expires_at);
        }
        TransportClosedOutcome::EnteredReconnectGrace {
            client_instance_id,
            expires_at,
        }
    }

    pub fn observe_connection_activity(
        &mut self,
        connection_id: &ConnectionId,
        now: AppServerTime,
    ) -> Option<ClientInstanceId> {
        let client_instance_id = self.connections.get(connection_id)?.clone();
        let record = self.clients.get_mut(&client_instance_id)?;
        record.liveness_expires_at =
            AppServerTime(now.0 + self.liveness_policy.heartbeat_timeout_ms);
        Some(client_instance_id)
    }

    pub fn expire_after_grace(
        &mut self,
        client_instance_id: &ClientInstanceId,
        now: AppServerTime,
    ) -> ClientExpiryOutcome {
        let Some(record) = self.clients.get(client_instance_id) else {
            return ClientExpiryOutcome::UnknownClient;
        };
        let Some(expires_at) = record.reconnect_expires_at else {
            return ClientExpiryOutcome::ClientConnected;
        };
        if now < expires_at {
            return ClientExpiryOutcome::StillInGrace { expires_at };
        }

        let client_instance_id = client_instance_id.clone();
        self.clients.remove(&client_instance_id);
        self.connections
            .retain(|_, value| value != &client_instance_id);
        ClientExpiryOutcome::Expired {
            client_instance_id,
            last_client: !self.keeps_server_running(),
        }
    }

    pub fn expire_inactive_clients(&mut self, now: AppServerTime) -> ClientExpiryBatch {
        // Silence first removes transport authority and opens a fresh reconnect window.
        // Actual client cleanup happens only after that grace period expires.
        let entered_reconnect_grace = self
            .clients
            .iter()
            .filter(|(_, record)| {
                record.reconnect_expires_at.is_none() && now >= record.liveness_expires_at
            })
            .map(|(client_instance_id, _)| client_instance_id.clone())
            .collect::<Vec<_>>();

        let grace_expires_at = AppServerTime(now.0 + self.liveness_policy.reconnect_grace_ms);
        for client_instance_id in &entered_reconnect_grace {
            if let Some(record) = self.clients.get_mut(client_instance_id) {
                record.reconnect_expires_at = Some(grace_expires_at);
            }
            self.connections
                .retain(|_, value| value != client_instance_id);
        }

        let expired = self
            .clients
            .iter()
            .filter_map(|(client_instance_id, record)| {
                record
                    .reconnect_expires_at
                    .filter(|expires_at| now >= *expires_at)
                    .map(|_| client_instance_id.clone())
            })
            .collect::<Vec<_>>();

        for client_instance_id in &expired {
            self.clients.remove(client_instance_id);
            self.connections
                .retain(|_, value| value != client_instance_id);
        }

        ClientExpiryBatch {
            entered_reconnect_grace: entered_reconnect_grace
                .into_iter()
                .map(|client_instance_id| (client_instance_id, grace_expires_at))
                .collect(),
            last_client_expired: !expired.is_empty() && !self.keeps_server_running(),
            expired,
        }
    }

    pub fn detach(&mut self, client_instance_id: &ClientInstanceId) -> DetachOutcome {
        if self.clients.remove(client_instance_id).is_none() {
            return DetachOutcome::UnknownClient;
        }
        self.connections
            .retain(|_, value| value != client_instance_id);
        DetachOutcome::Detached {
            client_instance_id: client_instance_id.clone(),
            last_client: !self.keeps_server_running(),
        }
    }

    /// An owned App Server runs while any same-computer client is present, reconnecting ones
    /// included. One nobody on this computer joined runs until its last client leaves.
    pub fn keeps_server_running(&self) -> bool {
        let counts = self.client_counts();
        counts.same_computer > 0 || (!self.owned && counts.remote_device > 0)
    }

    /// Whether a client from `connection_id` may keep a draining App Server from stopping.
    pub fn may_hold_server(&self, connection_id: &ConnectionId) -> bool {
        !self.owned || !connection_id.is_remote_device()
    }

    pub fn client_counts(&self) -> ClientCounts {
        let remote_device = self
            .clients
            .values()
            .filter(|record| record.context.connection_id.is_remote_device())
            .count();
        ClientCounts {
            same_computer: self.clients.len() - remote_device,
            remote_device,
        }
    }

    pub fn context_for_connection(&self, connection_id: &ConnectionId) -> Option<ClientContext> {
        let client_instance_id = self.connections.get(connection_id)?;
        self.clients
            .get(client_instance_id)
            .map(|record| record.context.clone())
    }

    pub fn has_initialized_clients(&self) -> bool {
        !self.clients.is_empty()
    }

    /// Reconnecting clients still count: their grace period preserves ownership and must
    /// not be bypassed by an update preparing to terminate the shared App Server.
    pub fn has_other_initialized_client(&self, client_instance_id: &ClientInstanceId) -> bool {
        self.other_owners(client_instance_id).next().is_some()
    }

    /// The clients besides `client_instance_id` that share ownership of this App Server.
    /// A shell-hold client is left out: it belongs to an App Shell whose window owns the
    /// update, and that shell ends it itself once the window has detached.
    pub fn other_owners<'a>(
        &'a self,
        client_instance_id: &'a ClientInstanceId,
    ) -> impl Iterator<Item = &'a ClientContext> + 'a {
        self.clients
            .iter()
            .filter(move |(candidate, record)| {
                *candidate != client_instance_id && record.context.role != ClientRole::ShellHold
            })
            .map(|(_, record)| &record.context)
    }

    /// Describes every initialized client except `client_instance_id`, reconnecting ones
    /// included, in a stable order. Replacing the App Server disconnects all of them.
    pub fn other_client_summaries(
        &self,
        client_instance_id: &ClientInstanceId,
    ) -> Vec<AttachedClientSummary> {
        let mut others = self
            .clients
            .iter()
            .filter(|(candidate, _)| *candidate != client_instance_id)
            .collect::<Vec<_>>();
        others.sort_by(|(left, _), (right, _)| left.as_str().cmp(right.as_str()));
        others
            .into_iter()
            .map(|(_, record)| AttachedClientSummary {
                kind: record.context.shell.kind,
                name: record.context.shell.name.clone(),
                app_version: record.context.shell.version.clone(),
                protocol_version: record.protocol_version,
                reconnecting: record.reconnect_expires_at.is_some(),
            })
            .collect()
    }

    pub fn has_ever_initialized_clients(&self) -> bool {
        self.has_ever_initialized
    }

    pub fn client_by_instance(
        &self,
        client_instance_id: &ClientInstanceId,
    ) -> Option<ClientContext> {
        self.clients
            .get(client_instance_id)
            .map(|record| record.context.clone())
    }

    pub fn delivery_for(&self, client_instance_id: &ClientInstanceId) -> Option<Delivery> {
        let context = &self.clients.get(client_instance_id)?.context;
        Some(
            Delivery::new(client_instance_id.clone(), context.connection_id.clone())
                .with_request_capabilities(request_capabilities(&context.capabilities)),
        )
    }

    /// Returns connected clients that declared support for an App Server request method.
    pub fn deliveries_supporting(&self, method: &str) -> Vec<Delivery> {
        self.clients
            .keys()
            .filter_map(|client_instance_id| self.delivery_for(client_instance_id))
            .filter(|delivery| delivery.supports_method(method))
            .collect()
    }

    /// Browser Frontends advertise `openExternal`. The Web Node shell client does not.
    ///
    /// Only clients with a live transport qualify. A reloaded or closed tab stays in the hub for
    /// the reconnect grace window, but nothing polls its old connection, so a request routed
    /// there would sit unseen until it expired.
    pub fn deliveries_with_shell_capability(&self, capability: ShellCapability) -> Vec<Delivery> {
        self.clients
            .values()
            .filter(|record| record.context.capabilities.shell.contains(&capability))
            .filter(|record| {
                record.reconnect_expires_at.is_none()
                    && self.connections.contains_key(&record.context.connection_id)
            })
            .filter_map(|record| self.delivery_for(&record.context.client_instance_id))
            .collect()
    }
}

fn request_capabilities(capabilities: &ClientCapabilities) -> Vec<RequestCapability> {
    use openaide_app_server_protocol::client::ClientProtocolCapability;

    let mut result = Vec::new();
    if capabilities
        .protocol
        .contains(&ClientProtocolCapability::PermissionResponses)
    {
        result.push(RequestCapability::Permission);
    }
    if capabilities
        .protocol
        .contains(&ClientProtocolCapability::QuestionResponses)
    {
        result.push(RequestCapability::Question);
    }
    result
}

#[cfg(test)]
#[path = "client_lifecycle_tests.rs"]
mod tests;
