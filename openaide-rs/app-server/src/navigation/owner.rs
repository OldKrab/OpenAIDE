use std::collections::{HashMap, HashSet};

use openaide_app_server_protocol::ids::{ClientInstanceId, ProjectId};
use openaide_app_server_protocol::navigation::{NavigationFrame, NavigationViewParams};
use openaide_app_server_protocol::snapshot::TaskNavigationEntry;
use openaide_app_server_protocol::task::TaskNavigationSection;

use super::board::{Board, NavigationChange, Touched};
use super::view::View;
use super::ProjectDiscovery;

/// What one change produced: frames in the order they must be published, and the Projects
/// whose Tasks-view row target grew, which discovery must deepen.
#[derive(Default)]
pub(crate) struct Changes {
    pub(crate) frames: Vec<(ClientInstanceId, NavigationFrame)>,
    pub(crate) deepen: Vec<ProjectId>,
}

/// Every Navigation row and every client's views. Only the dispatcher reaches it, under its
/// lock, and nothing here reads a disk or takes another lock.
#[derive(Default)]
pub(crate) struct Navigation {
    board: Board,
    views: HashMap<(ClientInstanceId, TaskNavigationSection), View>,
    /// How many history rows the open Tasks views want per Project. Discovery lists a Project
    /// only as deep as this, and not at all when no view shows it.
    demand: HashMap<ProjectId, usize>,
    /// A demand discovery tests ask for without opening a view.
    #[cfg(test)]
    pinned_demand: Option<HashMap<ProjectId, usize>>,
    /// Stamped on each frame produced (see `NavigationFrame::revision`).
    revision: u64,
}

impl Navigation {
    /// The revision of the latest frame produced; a baseline with no changes carries it.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn has_tasks_view(&self) -> bool {
        self.views
            .keys()
            .any(|(_, section)| *section == TaskNavigationSection::Tasks)
    }

    /// Moves the rows one change names and compares the views that show them.
    pub(crate) fn apply(&mut self, change: NavigationChange) -> Changes {
        let touched = self.board.apply(change);
        if touched.none() {
            return Changes::default();
        }
        let keys: Vec<_> = self.views.keys().cloned().collect();
        let mut frames = Vec::new();
        for key in keys {
            if let Some(frame) = self.diff_view(&key, &touched) {
                frames.push((key.0, frame));
            }
        }
        Changes {
            frames,
            deepen: self.update_demand(),
        }
    }

    /// Registers or re-parameterizes a view. Returns its own frame: what changed for it, or the
    /// full baseline when `baseline`.
    pub(crate) fn upsert_view(
        &mut self,
        client: &ClientInstanceId,
        params: NavigationViewParams,
        baseline: bool,
    ) -> (Option<NavigationFrame>, Vec<ProjectId>) {
        let key = (client.clone(), params.section);
        let view = self
            .views
            .entry(key.clone())
            .or_insert_with(|| View::new(params.clone()));
        view.params = params;
        if baseline {
            view.reset();
        }
        let frame = self.diff_view(&key, &Touched::all());
        (frame, self.update_demand())
    }

    pub(crate) fn remove_view(
        &mut self,
        client: &ClientInstanceId,
        section: TaskNavigationSection,
    ) {
        self.views.remove(&(client.clone(), section));
        self.update_demand();
    }

    pub(crate) fn drop_client(&mut self, client: &ClientInstanceId) {
        self.views.retain(|(owner, _), _| owner != client);
        self.update_demand();
    }

    pub(crate) fn discovery(&self, project_id: &ProjectId) -> ProjectDiscovery {
        self.board.discovery(project_id)
    }

    /// Every Project a Tasks view currently shows.
    pub(crate) fn demanded_projects(&self) -> Vec<ProjectId> {
        self.demand.keys().cloned().collect()
    }

    /// The row target for a Project, or `None` when no Tasks view shows it.
    pub(crate) fn target(&self, project_id: &ProjectId) -> Option<usize> {
        self.demand.get(project_id).copied()
    }

    #[cfg(test)]
    pub(crate) fn set_demand(&mut self, demand: HashMap<ProjectId, usize>) {
        self.demand = demand.clone();
        self.pinned_demand = Some(demand);
    }

    /// A copy of the rows a section shows, for search.
    pub(crate) fn rows(
        &self,
        section: TaskNavigationSection,
        projects: Option<&HashSet<ProjectId>>,
    ) -> Vec<TaskNavigationEntry> {
        self.board
            .section(section)
            .iter()
            .filter(|(project_id, _)| projects.is_none_or(|set| set.contains(project_id)))
            .flat_map(|(_, rows)| rows.rows.iter().map(|row| row.entry.clone()))
            .collect()
    }

    fn diff_view(
        &mut self,
        key: &(ClientInstanceId, TaskNavigationSection),
        touched: &Touched,
    ) -> Option<NavigationFrame> {
        let board = &self.board;
        let mut frame = self.views.get_mut(key)?.diff(
            board.section(key.1),
            |project_id| board.discovery(project_id),
            touched,
        )?;
        self.revision += 1;
        frame.revision = self.revision;
        Some(frame)
    }

    /// Recomputes the demand from the Tasks views: the largest history limit any of them applies
    /// to each Project they show. The Archive never drives discovery. Returns the Projects whose
    /// target grew.
    fn update_demand(&mut self) -> Vec<ProjectId> {
        let mut demand = HashMap::<ProjectId, usize>::new();
        for view in self
            .views
            .values()
            .filter(|view| view.section() == TaskNavigationSection::Tasks)
        {
            for project_id in self.board.section(TaskNavigationSection::Tasks).keys() {
                if !view.selects(project_id) {
                    continue;
                }
                let target = view.history_limit(project_id);
                let entry = demand.entry(project_id.clone()).or_default();
                *entry = (*entry).max(target);
            }
        }
        #[cfg(test)]
        if let Some(pinned) = &self.pinned_demand {
            demand = pinned.clone();
        }
        let grown = demand
            .iter()
            .filter(|(project, target)| {
                self.demand
                    .get(*project)
                    .is_none_or(|previous| previous < *target)
            })
            .map(|(project, _)| project.clone())
            .collect();
        self.demand = demand;
        grown
    }
}
