//! What a Task commit and the request runtime tell the dispatcher.

use openaide_app_server_protocol::events::{AppServerEventPayload, ToolDetailDelta};
use openaide_app_server_protocol::ids::TaskId;
use openaide_app_server_protocol::snapshot::PendingRequestSnapshot;
use serde_json::json;

use super::{Dispatcher, State};
use crate::navigation::NavigationChange;
use crate::protocol_edge::outbox::Outbox;
use crate::state_sync::EventAddress;
use crate::task_events::{CommittedTaskChange, TaskUpdate, TaskUpdateKind};

impl Dispatcher {
    /// Sends one committed Task update, and the sidebar row it changed right behind it.
    pub(crate) fn task_updated(&self, update: TaskUpdate) {
        let TaskUpdate {
            task_id,
            revision,
            kind,
        } = update;
        let task_id = TaskId::from(task_id);
        let mut row = None;
        let mut state = self.state();
        match kind {
            TaskUpdateKind::Changed(change) => {
                let mut change = *change;
                row = change.navigation.take();
                if change.changes.removed {
                    state.requests.remove(&task_id);
                }
                for payload in committed_payloads(&task_id, revision, change) {
                    state.publish_task_payload(&self.outbox, payload);
                }
            }
            TaskUpdateKind::HistorySync(history_sync) => state.publish_task_payload(
                &self.outbox,
                AppServerEventPayload::TaskHistorySyncUpdated {
                    task_id,
                    history_sync,
                },
            ),
            TaskUpdateKind::ToolDetailChanged {
                artifact_id,
                deltas,
            } => state.publish_task_payload(
                &self.outbox,
                AppServerEventPayload::ToolDetailChanged {
                    task_id,
                    artifact_id,
                    revision,
                    deltas,
                },
            ),
            TaskUpdateKind::SubagentCatalogChanged { catalog } => state.publish_task_payload(
                &self.outbox,
                AppServerEventPayload::SubagentCatalogUpdated { catalog },
            ),
            TaskUpdateKind::SubagentHistoryChanged {
                subagent_id,
                chat,
                current_plan,
            } => state.publish_task_payload(
                &self.outbox,
                AppServerEventPayload::SubagentHistoryChanged {
                    task_id,
                    subagent_id,
                    chat_version: revision,
                    chat,
                    current_plan,
                },
            ),
        }
        let deepen = row
            .map(|row| self.apply_navigation(&mut state, NavigationChange::Task(row)))
            .unwrap_or_default();
        drop(state);
        // Also when nobody watches this Task: `taskAttention/wait` follows every Task.
        self.deliveries.notify();
        self.deepen(deepen);
    }

    /// Sends a Task's pending Permission and Question requests when they differ from what its
    /// subscribers have. The request runtime calls this under its lock, so sets arrive in the
    /// order they were true.
    pub(crate) fn task_requests(&self, task_id: &TaskId, requests: Vec<PendingRequestSnapshot>) {
        let mut state = self.state();
        let published = state
            .requests
            .get(task_id)
            .map(|pending| pending.snapshots.as_slice());
        if published.unwrap_or_default() == requests {
            return;
        }
        let was_visible = published.is_some();
        let visible = !requests.is_empty();
        if visible {
            let destination = state.active_client(crate::client_lifecycle::AppServerTime::now());
            let pending = state.requests.entry(task_id.clone()).or_default();
            pending.snapshots = requests.clone();
            pending.destinations = requests
                .iter()
                .map(|request| {
                    let id = crate::tasks::attention::request_attention_event_id(
                        request.request_id.as_str(),
                    );
                    let recipient = pending
                        .destinations
                        .remove(&id)
                        .unwrap_or_else(|| destination.clone());
                    (id, recipient)
                })
                .collect();
        } else {
            state.requests.remove(task_id);
        }
        let request_count = requests.len();
        state.publish_task_payload(
            &self.outbox,
            AppServerEventPayload::TaskRequestsUpdated {
                task_id: task_id.clone(),
                requests,
            },
        );
        drop(state);
        self.deliveries.notify();
        if was_visible != visible {
            crate::logging::info(
                "task_requests_visibility_changed",
                json!({
                    "task_id": task_id.as_str(),
                    "visible": visible,
                    "request_count": request_count,
                }),
            );
        }
    }
}

impl State {
    /// Sends a payload a Task owns to the subscriptions its payload kind addresses.
    fn publish_task_payload(&mut self, outbox: &Outbox, payload: AppServerEventPayload) {
        match EventAddress::of_task_payload(&payload) {
            Some(address) => {
                self.publish(outbox, &address, &payload);
            }
            None => crate::logging::warn(
                "task_payload_without_task_address",
                json!({ "operation": "publish_task_payload", "outcome": "dropped" }),
            ),
        }
    }
}

/// The notifications one committed change becomes, in order.
fn committed_payloads(
    task_id: &TaskId,
    revision: u64,
    change: CommittedTaskChange,
) -> Vec<AppServerEventPayload> {
    let removed = change.changes.removed;
    let mut payloads = vec![AppServerEventPayload::TaskChanged {
        task_id: task_id.clone(),
        revision,
        changes: change.changes,
    }];
    if removed {
        // Subscriptions to the Task's Subagent catalog, Subagent Histories and Tool details end
        // with the Task.
        payloads.push(AppServerEventPayload::TaskContentRemoved {
            task_id: task_id.clone(),
        });
    }
    for detail in change.tool_details {
        let revision = detail.details.revision;
        let mut deltas = vec![ToolDetailDelta::ReplaceDetails {
            details: Box::new(detail.details),
        }];
        deltas.extend(detail.terminal_appends.into_iter().map(|append| {
            ToolDetailDelta::AppendTerminal {
                terminal_id: append.terminal_id,
                data: append.data,
            }
        }));
        payloads.push(AppServerEventPayload::ToolDetailChanged {
            task_id: task_id.clone(),
            artifact_id: detail.artifact_id,
            revision,
            deltas,
        });
    }
    payloads
}
