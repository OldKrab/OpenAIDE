use openaide_app_server_protocol::events::AppServerEventPayload;
use openaide_app_server_protocol::ids::{ClientInstanceId, TaskId};
use openaide_app_server_protocol::state::SubscriptionScope;

/// One client's subscription to a scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionRecord {
    pub client_instance_id: ClientInstanceId,
    pub scope: SubscriptionScope,
}

/// Who a published event is for. Each payload names its audience explicitly; there is no
/// matching of payloads against subscriptions (ADR-0086).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventAddress {
    /// Every client subscribed to the scope.
    Subscribers(SubscriptionScope),
    /// One client's subscription, for a Navigation view's frame.
    Client {
        client: ClientInstanceId,
        scope: SubscriptionScope,
    },
    /// The Task is deleted: its own subscribers receive the event, and their subscriptions end.
    TaskRemoved(TaskId),
    /// The Task is deleted: its Subagent catalog, Subagent History and Tool detail subscriptions
    /// receive the event, and end.
    TaskContentRemoved(TaskId),
}

impl EventAddress {
    /// The audience of a payload a Task owns. `None` for a Navigation frame, whose audience is
    /// one client's view and which the Navigation publisher addresses itself.
    pub fn of_task_payload(payload: &AppServerEventPayload) -> Option<Self> {
        let scope = |scope| Some(Self::Subscribers(scope));
        match payload {
            AppServerEventPayload::TaskChanged {
                task_id, changes, ..
            } if changes.removed => Some(Self::TaskRemoved(task_id.clone())),
            AppServerEventPayload::TaskChanged { task_id, .. }
            | AppServerEventPayload::TaskHistorySyncUpdated { task_id, .. }
            | AppServerEventPayload::TaskRequestsUpdated { task_id, .. } => {
                scope(SubscriptionScope::Task {
                    task_id: task_id.clone(),
                })
            }
            AppServerEventPayload::SubagentCatalogUpdated { catalog } => {
                scope(SubscriptionScope::SubagentCatalog {
                    task_id: catalog.task_id.clone(),
                })
            }
            AppServerEventPayload::SubagentHistoryChanged {
                task_id,
                subagent_id,
                ..
            } => scope(SubscriptionScope::SubagentHistory {
                task_id: task_id.clone(),
                subagent_id: subagent_id.clone(),
            }),
            AppServerEventPayload::ToolDetailChanged {
                task_id,
                artifact_id,
                ..
            } => scope(SubscriptionScope::ToolDetail {
                task_id: task_id.clone(),
                artifact_id: artifact_id.clone(),
            }),
            AppServerEventPayload::TaskContentRemoved { task_id } => {
                Some(Self::TaskContentRemoved(task_id.clone()))
            }
            AppServerEventPayload::NavigationFrame { .. } => None,
        }
    }

    fn reaches(&self, record: &SubscriptionRecord) -> bool {
        match self {
            Self::Subscribers(scope) => &record.scope == scope,
            Self::Client { client, scope } => {
                &record.client_instance_id == client && &record.scope == scope
            }
            Self::TaskRemoved(task_id) => {
                matches!(&record.scope, SubscriptionScope::Task { task_id: t } if t == task_id)
            }
            Self::TaskContentRemoved(task_id) => is_task_content_of(&record.scope, task_id),
        }
    }

    /// Whether delivering to a subscription ends it.
    fn ends(&self) -> bool {
        matches!(self, Self::TaskRemoved(_) | Self::TaskContentRemoved(_))
    }
}

fn is_task_content_of(scope: &SubscriptionScope, task_id: &TaskId) -> bool {
    matches!(
        scope,
        SubscriptionScope::SubagentCatalog { task_id: t }
            | SubscriptionScope::SubagentHistory { task_id: t, .. }
            | SubscriptionScope::ToolDetail { task_id: t, .. } if t == task_id
    )
}

/// What every client watches. The [`Dispatcher`](crate::dispatcher::Dispatcher) owns the one
/// instance; nothing else reaches it.
#[derive(Debug, Clone, Default)]
pub struct StateStream {
    subscriptions: Vec<SubscriptionRecord>,
}

impl StateStream {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers the subscription. Returns whether it is new.
    pub fn subscribe(
        &mut self,
        client_instance_id: ClientInstanceId,
        scope: SubscriptionScope,
    ) -> bool {
        if self.is_subscribed(&client_instance_id, &scope) {
            return false;
        }
        self.subscriptions.push(SubscriptionRecord {
            client_instance_id,
            scope,
        });
        true
    }

    pub fn is_subscribed(
        &self,
        client_instance_id: &ClientInstanceId,
        scope: &SubscriptionScope,
    ) -> bool {
        self.subscriptions.iter().any(|subscription| {
            &subscription.client_instance_id == client_instance_id && &subscription.scope == scope
        })
    }

    pub fn unsubscribe(
        &mut self,
        client_instance_id: &ClientInstanceId,
        scope: &SubscriptionScope,
    ) {
        self.subscriptions.retain(|subscription| {
            &subscription.client_instance_id != client_instance_id || &subscription.scope != scope
        });
    }

    /// The subscriptions `address` names, in the order they were made. A removal's event is the
    /// last one its subscriptions receive: they end here.
    pub fn audience(&mut self, address: &EventAddress) -> Vec<SubscriptionRecord> {
        let audience = self
            .subscriptions
            .iter()
            .filter(|subscription| address.reaches(subscription))
            .cloned()
            .collect();
        if address.ends() {
            self.subscriptions
                .retain(|subscription| !address.reaches(subscription));
        }
        audience
    }

    pub fn subscribers_for_scope(&self, scope: &SubscriptionScope) -> Vec<ClientInstanceId> {
        self.subscriptions
            .iter()
            .filter(|subscription| &subscription.scope == scope)
            .map(|subscription| subscription.client_instance_id.clone())
            .collect()
    }

    pub fn subscriptions_for_client(
        &self,
        client_instance_id: &ClientInstanceId,
    ) -> Vec<SubscriptionScope> {
        self.subscriptions
            .iter()
            .filter(|subscription| &subscription.client_instance_id == client_instance_id)
            .map(|subscription| subscription.scope.clone())
            .collect()
    }

    pub fn drop_client_subscriptions(&mut self, client_instance_id: &ClientInstanceId) {
        self.subscriptions
            .retain(|subscription| &subscription.client_instance_id != client_instance_id);
    }
}

#[cfg(test)]
#[path = "state_sync_tests.rs"]
mod tests;
