//! One client's Navigation view: its parameters, the window they select, and the diff against
//! what that client was last sent.
//!
//! A Tasks view of two or more Projects splits them into two zones (ADR-0089). Projects with a
//! Task that runs or needs the user ([`focus_by_state`](super::rows::focus_by_state)), and the
//! Project of the Task the client is reading ([`Hold`]), form the top zone and show those rows
//! with the idle Tasks of their latest stretch of work
//! ([`in_latest_stretch`](ProjectRows::in_latest_stretch)); every other Project follows below
//! with its history window.

use std::collections::{BTreeMap, HashMap, HashSet};

use openaide_app_server_protocol::ids::ProjectId;
use openaide_app_server_protocol::navigation::{
    NavigationDiscovery, NavigationFrame, NavigationGroupFrame, NavigationRow, NavigationViewParams,
};
use openaide_app_server_protocol::task::TaskNavigationSection;

use super::board::Touched;
use super::rows::{compare_groups, row_ref_id, ProjectRows, Row};
use super::ProjectDiscovery;

pub(super) struct View {
    pub(super) params: NavigationViewParams,
    sent: HashMap<ProjectId, GroupSent>,
    group_order: Vec<ProjectId>,
    recent_projects: Vec<ProjectId>,
    /// Whether the last diff split the groups into zones.
    zones: bool,
}

/// The Task a client opened while it ran or needed the user. It keeps its Project in the top
/// zone of that client's views after it stops doing so, until the client opens another Task, so
/// reading a Task never moves the group under the reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Hold {
    pub(super) project_id: ProjectId,
    pub(super) row_id: String,
}

#[derive(PartialEq, Eq)]
struct GroupSent {
    label: String,
    order: Vec<String>,
    revisions: HashMap<String, u64>,
    total: u64,
    hidden: u64,
    undiscovered: bool,
    discovery: NavigationDiscovery,
}

/// A group as the view wants it, before comparing with what was sent.
struct Desired<'a> {
    project_id: &'a ProjectId,
    rows: &'a ProjectRows,
    window: Vec<(&'a Row, bool)>,
    state: GroupSent,
}

impl View {
    pub(super) fn new(params: NavigationViewParams) -> Self {
        Self {
            params,
            sent: HashMap::new(),
            group_order: Vec::new(),
            recent_projects: Vec::new(),
            zones: false,
        }
    }

    pub(super) fn section(&self) -> TaskNavigationSection {
        self.params.section
    }

    /// Forgets what was sent, so the next frame is a full baseline.
    pub(super) fn reset(&mut self) {
        self.sent.clear();
        self.group_order.clear();
        self.recent_projects.clear();
    }

    /// The history limit this view applies to a Project. Discovery lists every shown Project
    /// this deep, so a Project that moves down has its rows ready.
    pub(super) fn history_limit(&self, project_id: &ProjectId) -> usize {
        self.history_limit_override(project_id)
            .unwrap_or(self.params.history_limit as usize)
    }

    /// The limit the user set for one Project with "Show more", which applies in either zone.
    fn history_limit_override(&self, project_id: &ProjectId) -> Option<usize> {
        self.params
            .history_limits
            .iter()
            .find(|limit| &limit.project_id == project_id)
            .map(|limit| limit.history_limit as usize)
    }

    pub(super) fn selects(&self, project_id: &ProjectId) -> bool {
        self.params
            .project_ids
            .as_ref()
            .is_none_or(|ids| ids.contains(project_id))
    }

    /// The rows of one Project this view shows: every live row, the first `history_limit`
    /// history rows, and the open row. Rows keep their sorted position. An idle open row keeps
    /// its own history slot and is added only when the window would hide it. In the top zone
    /// only rows of the Project's latest stretch of work take history slots unless the user
    /// asked for more, and the held row stays like the open one.
    fn window<'a>(
        &self,
        project_id: &ProjectId,
        rows: &'a ProjectRows,
        top: bool,
        hold: Option<&Hold>,
    ) -> Vec<(&'a Row, bool)> {
        let limit = self.history_limit(project_id);
        let latest_stretch_only = top && self.history_limit_override(project_id).is_none();
        let open = self.params.open_row.as_ref().map(row_ref_id);
        let held = hold.filter(|_| top).map(|hold| hold.row_id.as_str());
        let mut history = 0usize;
        rows.rows
            .iter()
            .filter_map(|row| {
                let is_open =
                    open.as_deref() == Some(row.id.as_str()) || held == Some(row.id.as_str());
                let in_history_window = !row.live_by_state
                    && (!latest_stretch_only || rows.in_latest_stretch(row))
                    && {
                        history += 1;
                        history <= limit
                    };
                (row.live_by_state || in_history_window || is_open)
                    .then_some((row, row.live_by_state || is_open))
            })
            .collect()
    }

    /// Compares the Projects `touched` with what this client was sent and records the result as
    /// sent. `None` when the client already holds exactly this state. `hold` is this client's
    /// [`Hold`]; the owner touches its Project whenever it changes.
    pub(super) fn diff(
        &mut self,
        rows: &HashMap<ProjectId, ProjectRows>,
        discovery: impl Fn(&ProjectId) -> ProjectDiscovery,
        last_send: impl Fn(&ProjectId) -> Option<i128>,
        touched: &Touched,
        hold: Option<&Hold>,
    ) -> Option<NavigationFrame> {
        let tasks = self.section() == TaskNavigationSection::Tasks;
        let selected: Vec<(&ProjectId, &ProjectRows)> =
            rows.iter().filter(|(id, _)| self.selects(id)).collect();
        // With one Project there is no other work to keep in focus, so it keeps its history.
        let zones = tasks && selected.len() >= 2;
        let mut selected: Vec<(&ProjectId, &ProjectRows, bool)> = selected
            .into_iter()
            .map(|(id, project_rows)| {
                (
                    id,
                    project_rows,
                    zones && in_top_zone(id, project_rows, hold),
                )
            })
            .collect();
        selected.sort_by(|left, right| {
            right
                .2
                .cmp(&left.2)
                .then_with(|| compare_groups((left.0, left.1), (right.0, right.1)))
        });
        // Splitting into zones or joining them changes every window, not only the touched ones.
        let all = zones != self.zones;
        self.zones = zones;
        let desired: Vec<Desired<'_>> = selected
            .iter()
            .filter(|(project_id, _, _)| all || touched.contains(project_id))
            .map(|(project_id, project_rows, top)| {
                let window = self.window(project_id, project_rows, *top, hold);
                let state = project_discovery(tasks, discovery(project_id));
                Desired {
                    project_id,
                    rows: project_rows,
                    state: GroupSent {
                        label: project_rows.label.clone(),
                        order: window.iter().map(|(row, _)| row.id.clone()).collect(),
                        revisions: window
                            .iter()
                            .map(|(row, live)| (row.id.clone(), revision(row, *live)))
                            .collect(),
                        total: project_rows.rows.len() as u64,
                        hidden: (project_rows.rows.len() - window.len()) as u64,
                        undiscovered: state.0,
                        discovery: state.1,
                    },
                    window,
                }
            })
            .collect();

        let group_order: Vec<ProjectId> = selected.iter().map(|(id, _, _)| (*id).clone()).collect();
        let present: HashSet<&ProjectId> = group_order.iter().collect();
        let mut removed_groups: Vec<ProjectId> = self
            .sent
            .keys()
            .filter(|id| !present.contains(id))
            .cloned()
            .collect();
        removed_groups.sort();
        let mut groups = Vec::new();
        for group in desired {
            let previous = self.sent.get(group.project_id);
            if previous == Some(&group.state) {
                continue;
            }
            let bodies: BTreeMap<String, NavigationRow> = group
                .window
                .iter()
                .filter(|(row, live)| {
                    previous
                        .and_then(|sent| sent.revisions.get(&row.id))
                        .is_none_or(|sent| *sent != revision(row, *live))
                })
                .map(|(row, live)| {
                    (
                        row.id.clone(),
                        NavigationRow {
                            live: *live,
                            entry: row.entry.clone(),
                        },
                    )
                })
                .collect();
            groups.push(NavigationGroupFrame {
                project_id: group.project_id.clone(),
                project_label: group.rows.label.clone(),
                order: group.state.order.clone(),
                rows: bodies,
                total: group.state.total,
                hidden: group.state.hidden,
                undiscovered: group.state.undiscovered,
                discovery: group.state.discovery,
            });
            self.sent.insert(group.project_id.clone(), group.state);
        }
        for removed in &removed_groups {
            self.sent.remove(removed);
        }
        let order_changed = self.group_order != group_order;
        // The picker follows user Sends, independently of sidebar activity and holds.
        let mut recent_project_ids = None;
        if tasks {
            let mut recent: Vec<_> = group_order
                .iter()
                .filter_map(|id| Some((std::cmp::Reverse(last_send(id)?), id)))
                .collect();
            recent.sort_unstable();
            if recent.iter().map(|(_, id)| *id).ne(&self.recent_projects) {
                self.recent_projects = recent.into_iter().map(|(_, id)| id.clone()).collect();
                recent_project_ids = Some(self.recent_projects.clone());
            }
        }
        if groups.is_empty()
            && removed_groups.is_empty()
            && !order_changed
            && recent_project_ids.is_none()
        {
            return None;
        }
        let frame = NavigationFrame {
            section: self.section(),
            // The owner stamps the revision.
            revision: 0,
            group_order: order_changed.then(|| group_order.clone()),
            recent_project_ids,
            removed_groups,
            groups,
        };
        self.group_order = group_order;
        Some(frame)
    }
}

/// Whether a Project belongs in the top zone: a row runs or needs the user, or the client holds
/// one of its rows.
fn in_top_zone(project_id: &ProjectId, rows: &ProjectRows, hold: Option<&Hold>) -> bool {
    rows.has_focus
        || hold.is_some_and(|hold| {
            &hold.project_id == project_id && rows.rows.iter().any(|row| row.id == hold.row_id)
        })
}

/// The Archive never discovers, so its groups are always settled.
fn project_discovery(tasks: bool, discovery: ProjectDiscovery) -> (bool, NavigationDiscovery) {
    if !tasks {
        return (false, NavigationDiscovery::Settled);
    }
    let state = if discovery.loading {
        NavigationDiscovery::Loading
    } else if discovery.failed {
        NavigationDiscovery::Failed
    } else {
        NavigationDiscovery::Settled
    };
    (discovery.undiscovered, state)
}

fn revision(row: &Row, live: bool) -> u64 {
    row.hash ^ u64::from(live)
}
