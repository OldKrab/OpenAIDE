//! Navigation inside the dispatcher: whoever changed a row says so, and the frames it causes
//! join the outbox in the same step.

use std::collections::HashSet;
use std::sync::MutexGuard;
use std::time::Instant;

use openaide_app_server_protocol::events::AppServerEventPayload;
use openaide_app_server_protocol::ids::{ClientInstanceId, ProjectId, TaskId};
use openaide_app_server_protocol::navigation::{NavigationFrame, NavigationViewParams};
use openaide_app_server_protocol::snapshot::TaskNavigationEntry;
use openaide_app_server_protocol::state::SubscriptionScope;
use openaide_app_server_protocol::task::TaskNavigationSection;

use serde_json::json;

use super::{Dispatcher, Opening, State};
use crate::navigation::{HoldOutcome, NavigationChange, ProjectDiscovery, TaskRow};
use crate::protocol::errors::RuntimeError;
use crate::state_sync::EventAddress;
use crate::storage::Store;

/// A `navigation/subscribe` baseline, and whether the client did not have this view before.
pub(crate) struct NavigationViewUpdate {
    pub(crate) frame: NavigationFrame,
    pub(crate) newly_subscribed: bool,
}

impl Dispatcher {
    /// Reads every Task's row, once at startup: from then on each commit hands over the row it
    /// changed.
    pub(crate) fn load_task_rows(&self, store: &Store) -> Result<(), RuntimeError> {
        let started_at = Instant::now();
        let tasks = store.list_all_task_records()?;
        let task_count = tasks.len();
        self.navigation_changed(NavigationChange::Tasks(
            tasks.iter().map(TaskRow::from_record).collect(),
        ));
        crate::logging::info(
            "navigation_rows_loaded",
            json!({
                "operation": "load_task_rows",
                "task_count": task_count,
                "duration_ms": started_at.elapsed().as_millis(),
            }),
        );
        Ok(())
    }

    /// Records one change and sends every view what it shows of it.
    pub(crate) fn navigation_changed(&self, change: NavigationChange) {
        self.change_navigation(self.state(), change);
    }

    fn change_navigation(&self, mut state: MutexGuard<'_, State>, change: NavigationChange) {
        let revision = state.navigation.revision();
        let deepen = self.apply_navigation(&mut state, change);
        let published = state.navigation.revision() != revision;
        drop(state);
        if published {
            self.deliveries.notify();
        }
        self.deepen(deepen);
    }

    /// Returns the Projects to deepen, for [`Self::deepen`] after the lock is released.
    pub(super) fn apply_navigation(
        &self,
        state: &mut State,
        change: NavigationChange,
    ) -> Vec<ProjectId> {
        let changes = state.navigation.apply(change);
        for (client, frame) in changes.frames {
            self.publish_frame(state, client, frame);
        }
        changes.deepen
    }

    /// Asks discovery to list these Projects deeper. Never under the dispatcher's lock: discovery
    /// reports its progress back to the dispatcher.
    pub(super) fn deepen(&self, projects: Vec<ProjectId>) {
        let discovery = self.discovery.get().and_then(std::sync::Weak::upgrade);
        let Some(discovery) = discovery else {
            return;
        };
        for project_id in projects {
            discovery.request_native_session_discovery_deepening(project_id.as_str());
        }
    }

    fn publish_frame(&self, state: &mut State, client: ClientInstanceId, frame: NavigationFrame) {
        log_frame_published(&client, &frame);
        let address = EventAddress::Client {
            client,
            scope: SubscriptionScope::TaskNavigation {
                section: frame.section,
            },
        };
        state.publish(
            &self.outbox,
            &address,
            &AppServerEventPayload::NavigationFrame { frame },
        );
    }

    /// Opens a view and returns its baseline. Later frames for it wait behind the reply.
    pub(crate) fn open_view(
        &self,
        client: &ClientInstanceId,
        params: NavigationViewParams,
    ) -> (Opening, NavigationViewUpdate) {
        let section = params.section;
        let scope = SubscriptionScope::TaskNavigation { section };
        let mut state = self.state();
        let added = state.subscriptions.subscribe(client.clone(), scope.clone());
        let opening = state.holds.open_watch_afresh(client, &scope, added);
        let (frame, deepen) = state.navigation.upsert_view(client, params, true);
        let frame = frame.unwrap_or_else(|| NavigationFrame {
            section,
            revision: state.navigation.revision(),
            ..Default::default()
        });
        drop(state);
        self.deepen(deepen);
        let update = NavigationViewUpdate {
            frame,
            newly_subscribed: added,
        };
        (opening, update)
    }

    /// Changes what an open view shows and sends it the difference. `false` when the client has
    /// no such view.
    pub(crate) fn update_view(
        &self,
        client: &ClientInstanceId,
        params: NavigationViewParams,
    ) -> bool {
        let scope = SubscriptionScope::TaskNavigation {
            section: params.section,
        };
        let mut state = self.state();
        if !state.subscriptions.is_subscribed(client, &scope) {
            return false;
        }
        let (frame, deepen) = state.navigation.upsert_view(client, params, false);
        if let Some(frame) = frame {
            self.publish_frame(&mut state, client.clone(), frame);
        }
        drop(state);
        self.deliveries.notify();
        self.deepen(deepen);
        true
    }

    /// A client opened a Task: moves that client's hold on a top-zone Project and sends its
    /// Tasks view what that changed. `task/open` calls this before it marks the Task read, so
    /// the Project of a Task read on opening stays where the reader found it.
    pub(crate) fn task_opened(&self, client: &ClientInstanceId, task_id: &TaskId) {
        let mut state = self.state();
        let (outcome, changes) = state.navigation.task_opened(client, task_id);
        let frame_count = changes.frames.len();
        for (client, frame) in changes.frames {
            self.publish_frame(&mut state, client, frame);
        }
        drop(state);
        if frame_count > 0 {
            self.deliveries.notify();
        }
        let fields = json!({
            "operation": "task_opened",
            "client_instance_id": client.as_str(),
            "task_id": task_id.as_str(),
            "outcome": outcome.as_str(),
            "frame_count": frame_count,
        });
        // A hold that moves explains why a Project stays in or leaves the top zone.
        match outcome {
            HoldOutcome::Held | HoldOutcome::Released => {
                crate::logging::info("navigation_hold_changed", fields);
            }
            HoldOutcome::Kept | HoldOutcome::Unchanged => {
                crate::logging::debug("navigation_hold_changed", fields);
            }
        }
    }

    pub(crate) fn has_tasks_view(&self) -> bool {
        self.state().navigation.has_tasks_view()
    }

    #[cfg(test)]
    pub(crate) fn discovery(&self, project_id: &ProjectId) -> ProjectDiscovery {
        self.state().navigation.discovery(project_id)
    }

    /// Changes one Project's discovery progress and sends the views that show it.
    pub(crate) fn update_discovery(
        &self,
        project_id: &ProjectId,
        update: impl FnOnce(&mut ProjectDiscovery),
    ) {
        let state = self.state();
        let mut discovery = state.navigation.discovery(project_id);
        update(&mut discovery);
        let change = NavigationChange::Discovery(project_id.clone(), discovery);
        self.change_navigation(state, change);
    }

    /// Every Project a Tasks view currently shows.
    pub(crate) fn demanded_projects(&self) -> Vec<ProjectId> {
        self.state().navigation.demanded_projects()
    }

    /// How many history rows of a Project the open Tasks views want, or `None` when no view
    /// shows it.
    pub(crate) fn discovery_target(&self, project_id: &ProjectId) -> Option<usize> {
        self.state().navigation.target(project_id)
    }

    /// A copy of the rows a section shows, of every Project when `projects` is `None`.
    pub(crate) fn navigation_rows(
        &self,
        section: TaskNavigationSection,
        projects: Option<&HashSet<ProjectId>>,
    ) -> Vec<TaskNavigationEntry> {
        self.state().navigation.rows(section, projects)
    }

    #[cfg(test)]
    pub(crate) fn set_discovery_demand(&self, demand: std::collections::HashMap<ProjectId, usize>) {
        self.state().navigation.set_demand(demand);
    }
}

/// Records the ordering facts of one published frame (metadata only: revision, counts, section,
/// the opaque client instance id). With the debug level on, a reordering like a delta overtaking
/// the frame that carried its rows is visible from the server log without a browser capture.
fn log_frame_published(client: &ClientInstanceId, frame: &NavigationFrame) {
    let row_body_count: usize = frame.groups.iter().map(|group| group.rows.len()).sum();
    let order_len: usize = frame.groups.iter().map(|group| group.order.len()).sum();
    crate::logging::debug(
        "navigation_frame_published",
        json!({
            "client_instance_id": client.as_str(),
            "section": format!("{:?}", frame.section),
            "revision": frame.revision,
            "group_count": frame.groups.len(),
            "recent_project_count": frame.recent_project_ids.as_ref().map(Vec::len),
            "row_body_count": row_body_count,
            "order_len": order_len,
        }),
    );
}
