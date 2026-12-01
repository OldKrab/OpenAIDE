//! Per-Project Native Session discovery: how far the workers got, which Navigation shows, and how
//! many rows the open views want, which decides how deep the workers list.

use openaide_app_server_protocol::ids::ProjectId;

use crate::dispatcher::Dispatcher;

/// The discovery workers' view of the dispatcher, which holds all of this next to the rows.
#[derive(Clone, Default)]
pub(crate) struct DiscoveryState {
    dispatcher: Dispatcher,
}

impl DiscoveryState {
    pub(crate) fn new(dispatcher: Dispatcher) -> Self {
        Self { dispatcher }
    }

    pub(crate) fn set_undiscovered(&self, project_id: &str, undiscovered: bool) {
        self.dispatcher
            .update_discovery(&project(project_id), |state| {
                state.undiscovered = undiscovered;
            });
    }

    pub(crate) fn set_loading(&self, project_id: &str, loading: bool) {
        self.dispatcher
            .update_discovery(&project(project_id), |state| state.loading = loading);
    }

    pub(crate) fn set_failed(&self, project_id: &str, failed: bool) {
        self.dispatcher
            .update_discovery(&project(project_id), |state| state.failed = failed);
    }

    #[cfg(test)]
    pub(crate) fn project(&self, project_id: &str) -> crate::navigation::ProjectDiscovery {
        self.dispatcher.discovery(&project(project_id))
    }

    #[cfg(test)]
    pub(crate) fn replace_demand(&self, demand: std::collections::HashMap<String, usize>) {
        self.dispatcher.set_discovery_demand(
            demand
                .into_iter()
                .map(|(project_id, target)| (ProjectId::from(project_id), target))
                .collect(),
        );
    }

    /// Every Project a Tasks view currently shows.
    pub(crate) fn demanded_projects(&self) -> Vec<String> {
        self.dispatcher
            .demanded_projects()
            .into_iter()
            .map(|project_id| project_id.as_str().to_string())
            .collect()
    }

    /// The row target for a Project, or `None` when no Tasks view shows it.
    pub(crate) fn target(&self, project_id: &str) -> Option<usize> {
        self.dispatcher.discovery_target(&project(project_id))
    }
}

fn project(project_id: &str) -> ProjectId {
    ProjectId::from(project_id.to_string())
}
