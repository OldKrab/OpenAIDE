//! Every Navigation row in memory, and where each one is shown.

use std::collections::{BTreeSet, HashMap, HashSet};

use openaide_app_server_protocol::ids::{ProjectId, TaskId};
use openaide_app_server_protocol::snapshot::{TaskNavigationEntry, TaskSummary};
use openaide_app_server_protocol::task::TaskNavigationSection;

use super::rows::{row_id, ProjectRows, Row};
use super::ProjectDiscovery;
use crate::native_sessions::catalog::{NativeSessionCatalogEntry, NativeSessionRef};
use crate::projects::ProjectIdentity;
use crate::snapshots::{native_session_summary, project_task_summary};
use crate::storage::records::TaskRecord;

/// What Navigation needs to know about one Task, shown or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRow {
    summary: TaskSummary,
    project_label: String,
    pub(super) last_send: Option<i128>,
    /// The Native Session this Task owns. Every Task owns its session, also an archived, a
    /// prepared or a deleted one, so archiving cannot bring the session back as a second row.
    session: Option<NativeSessionRef>,
    section: Option<TaskNavigationSection>,
}

impl TaskRow {
    fn send(&self) -> Option<(&ProjectId, i128)> {
        self.section?;
        Some((&self.summary.project_id, self.last_send?))
    }

    pub(crate) fn from_record(record: &TaskRecord) -> Self {
        Self::new(record, project_task_summary(record.clone()))
    }

    /// Like [`Self::from_record`], for a commit that already projected the summary.
    pub(crate) fn new(record: &TaskRecord, mut summary: TaskSummary) -> Self {
        // A Task nobody has written to is not history yet.
        summary.has_messages = record.message_history_version > 0;
        let section = if record.tombstoned {
            None
        } else if record.lifecycle.is_open() {
            Some(TaskNavigationSection::Tasks)
        } else if record.lifecycle.is_archived() {
            Some(TaskNavigationSection::Archive)
        } else {
            None
        };
        Self {
            // Older Tasks only retained text history. Never infer a Send from Agent activity.
            last_send: record
                .last_user_send_at
                .as_deref()
                .or_else(|| {
                    record
                        .composer_history
                        .entries()
                        .iter()
                        .find(|entry| !entry.entry_id.starts_with("queued_message_"))
                        .map(|entry| entry.accepted_at.as_str())
                })
                .and_then(crate::time::activity_millis),
            project_label: ProjectIdentity::from_workspace_root(
                record
                    .project_root
                    .as_deref()
                    .unwrap_or(&record.workspace_root),
            )
            .label,
            session: record
                .agent_session_id
                .as_ref()
                .map(|session_id| NativeSessionRef::new(&record.agent_id, session_id)),
            section,
            summary,
        }
    }
}

#[cfg(test)]
impl TaskRow {
    pub(crate) fn for_test(
        summary: TaskSummary,
        session: Option<NativeSessionRef>,
        section: Option<TaskNavigationSection>,
    ) -> Self {
        Self {
            last_send: None,
            project_label: format!("{} label", summary.project_id.as_str()),
            summary,
            session,
            section,
        }
    }
}

/// One catalogued Native Session.
#[derive(Debug, Clone)]
pub(crate) struct SessionRow {
    pub(crate) entry: NativeSessionCatalogEntry,
    pub(crate) archived: bool,
}

/// What changed, said by whoever changed it.
pub(crate) enum NavigationChange {
    Task(Box<TaskRow>),
    Tasks(Vec<TaskRow>),
    /// The Task is gone for good: it no longer owns its Native Session either.
    TaskPurged(TaskId),
    /// Task history was reset: no Task is left.
    TasksCleared,
    Sessions {
        changed: Vec<SessionRow>,
        removed: Vec<NativeSessionRef>,
    },
    EnabledAgents(HashSet<String>),
    Projects {
        configured: Vec<(ProjectId, String)>,
        removed: HashSet<ProjectId>,
    },
    Discovery(ProjectId, ProjectDiscovery),
}

/// The Projects whose rows, label or discovery state moved.
#[derive(Default)]
pub(super) struct Touched {
    all: bool,
    projects: HashSet<ProjectId>,
}

impl Touched {
    pub(super) fn all() -> Self {
        Self {
            all: true,
            projects: HashSet::new(),
        }
    }

    pub(super) fn none(&self) -> bool {
        !self.all && self.projects.is_empty()
    }

    /// These Projects, for a change that moved no row but changes how they are shown.
    pub(super) fn of<'a>(projects: impl IntoIterator<Item = &'a ProjectId>) -> Self {
        let mut touched = Self::default();
        for project_id in projects {
            touched.add(project_id);
        }
        touched
    }

    pub(super) fn contains(&self, project_id: &ProjectId) -> bool {
        self.all || self.projects.contains(project_id)
    }

    fn add(&mut self, project_id: &ProjectId) {
        if !self.contains(project_id) {
            self.projects.insert(project_id.clone());
        }
    }
}

pub(super) type SectionRows = HashMap<ProjectId, ProjectRows>;

/// The rows and the facts that decide where each is shown.
#[derive(Default)]
pub(super) struct Board {
    tasks: HashMap<TaskId, TaskRow>,
    // One entry per Open or Archived Task, independent of the visible history window.
    sends: HashMap<ProjectId, BTreeSet<(i128, TaskId)>>,
    sessions: HashMap<NativeSessionRef, SessionRow>,
    owners: HashMap<NativeSessionRef, HashSet<TaskId>>,
    /// `None` shows every Agent's rows, for gateways built without an Agent registry.
    enabled_agents: Option<HashSet<String>>,
    configured: HashMap<ProjectId, String>,
    removed: HashSet<ProjectId>,
    discovery: HashMap<ProjectId, ProjectDiscovery>,
    /// Where each shown row is, by row id.
    shown: HashMap<String, (TaskNavigationSection, ProjectId)>,
    tasks_section: SectionRows,
    archive_section: SectionRows,
}

impl Board {
    pub(super) fn section(&self, section: TaskNavigationSection) -> &SectionRows {
        match section {
            TaskNavigationSection::Tasks => &self.tasks_section,
            TaskNavigationSection::Archive => &self.archive_section,
        }
    }

    /// The Project a row is listed in among the Tasks, and whether it runs or needs the user
    /// now. `None` when the row is not listed there.
    pub(super) fn listed_focus(&self, row_id: &str) -> Option<(&ProjectId, bool)> {
        let (section, project_id) = self.shown.get(row_id)?;
        if *section != TaskNavigationSection::Tasks {
            return None;
        }
        let row = self
            .section(TaskNavigationSection::Tasks)
            .get(project_id)?
            .rows
            .iter()
            .find(|row| row.id == row_id)?;
        Some((project_id, row.focus_by_state))
    }

    pub(super) fn discovery(&self, project_id: &ProjectId) -> ProjectDiscovery {
        self.discovery.get(project_id).copied().unwrap_or_default()
    }

    pub(super) fn apply(&mut self, change: NavigationChange) -> Touched {
        let mut touched = Touched::default();
        match change {
            NavigationChange::Task(row) => self.set_task(*row, &mut touched),
            NavigationChange::Tasks(rows) => {
                for row in rows {
                    self.set_task(row, &mut touched);
                }
            }
            NavigationChange::TaskPurged(task_id) => self.purge_task(&task_id, &mut touched),
            NavigationChange::TasksCleared => {
                for task_id in self.tasks.keys().cloned().collect::<Vec<_>>() {
                    self.purge_task(&task_id, &mut touched);
                }
            }
            NavigationChange::Sessions { changed, removed } => {
                for row in changed {
                    let reference = row.entry.observation.reference.clone();
                    self.sessions.insert(reference.clone(), row);
                    self.place_session(&reference, &mut touched);
                }
                for reference in removed {
                    self.sessions.remove(&reference);
                    self.place_session(&reference, &mut touched);
                }
            }
            NavigationChange::EnabledAgents(agents) => {
                if self.enabled_agents.as_ref() != Some(&agents) {
                    self.enabled_agents = Some(agents);
                    self.place_everything();
                    touched = Touched::all();
                }
            }
            NavigationChange::Projects {
                configured,
                removed,
            } => {
                let configured = configured.into_iter().collect();
                if self.configured != configured || self.removed != removed {
                    self.configured = configured;
                    self.removed = removed;
                    self.place_everything();
                    touched = Touched::all();
                }
            }
            NavigationChange::Discovery(project_id, discovery) => {
                if self.discovery(&project_id) != discovery {
                    touched.add(&project_id);
                    self.discovery.insert(project_id, discovery);
                }
            }
        }
        self.settle(&touched);
        touched
    }

    /// Sorts the Projects whose rows moved, once per change.
    fn settle(&mut self, touched: &Touched) {
        for section in [&mut self.tasks_section, &mut self.archive_section] {
            for (project_id, rows) in section {
                if touched.contains(project_id) {
                    rows.settle();
                }
            }
        }
    }

    pub(super) fn last_send(&self, project: &ProjectId) -> Option<i128> {
        self.sends.get(project)?.last().map(|(at, _)| *at)
    }

    fn forget_send(&mut self, row: &TaskRow, touched: &mut Touched) {
        if let Some((project, at)) = row.send() {
            if let Some(sends) = self.sends.get_mut(project) {
                sends.remove(&(at, row.summary.task_id.clone()));
                if sends.is_empty() {
                    self.sends.remove(project);
                }
            }
            touched.add(project);
        }
    }

    fn set_task(&mut self, row: TaskRow, touched: &mut Touched) {
        let task_id = row.summary.task_id.clone();
        let session = row.session.clone();
        let previous = self.tasks.remove(&task_id);
        if previous.as_ref().and_then(TaskRow::send) != row.send() {
            if let Some(old) = &previous {
                self.forget_send(old, touched);
            }
            if let Some((project, at)) = row.send() {
                self.sends
                    .entry(project.clone())
                    .or_default()
                    .insert((at, task_id.clone()));
                touched.add(project);
            }
        }
        let previous_session = previous.and_then(|previous| previous.session);
        self.tasks.insert(task_id.clone(), row);
        self.place_task(&task_id, touched);
        if previous_session != session {
            self.move_ownership(&task_id, previous_session, session, touched);
        }
    }

    fn purge_task(&mut self, task_id: &TaskId, touched: &mut Touched) {
        let Some(row) = self.tasks.remove(task_id) else {
            return;
        };
        self.forget_send(&row, touched);
        self.place_task(task_id, touched);
        self.move_ownership(task_id, row.session, None, touched);
    }

    /// Shows the session nobody owns any more and hides the one that got an owner.
    fn move_ownership(
        &mut self,
        task_id: &TaskId,
        from: Option<NativeSessionRef>,
        to: Option<NativeSessionRef>,
        touched: &mut Touched,
    ) {
        if let Some(from) = from {
            if let Some(owners) = self.owners.get_mut(&from) {
                owners.remove(task_id);
                if owners.is_empty() {
                    self.owners.remove(&from);
                }
            }
            self.place_session(&from, touched);
        }
        if let Some(to) = to {
            self.owners
                .entry(to.clone())
                .or_default()
                .insert(task_id.clone());
            self.place_session(&to, touched);
        }
    }

    fn place_task(&mut self, task_id: &TaskId, touched: &mut Touched) {
        let id = format!("task:{}", task_id.as_str());
        let wanted = self.tasks.get(task_id).and_then(|row| {
            let summary = &row.summary;
            let section = row.section?;
            let member = summary.has_messages
                && self.agent_enabled(summary.agent_id.as_str())
                && !self.removed.contains(&summary.project_id);
            member.then(|| {
                let entry = TaskNavigationEntry::Task {
                    task: Box::new(summary.clone()),
                };
                (
                    section,
                    summary.project_id.clone(),
                    Row::new(entry, row.project_label.clone()),
                )
            })
        });
        self.place(id, wanted, touched);
    }

    fn place_session(&mut self, reference: &NativeSessionRef, touched: &mut Touched) {
        let id = format!("session:{}:{}", reference.agent_id, reference.session_id);
        let wanted = self.sessions.get(reference).and_then(|row| {
            let project_id = ProjectId::from(row.entry.project_id.clone());
            let member = self.agent_enabled(&reference.agent_id)
                && !self.removed.contains(&project_id)
                && !self.owners.contains_key(reference);
            member.then(|| {
                let section = if row.archived {
                    TaskNavigationSection::Archive
                } else {
                    TaskNavigationSection::Tasks
                };
                let label = ProjectIdentity::from_workspace_root(&row.entry.workspace_root).label;
                let entry = TaskNavigationEntry::NativeSession {
                    session: native_session_summary(row.entry.clone(), project_id.clone()),
                };
                (section, project_id, Row::new(entry, label))
            })
        });
        self.place(id, wanted, touched);
    }

    fn place(
        &mut self,
        id: String,
        wanted: Option<(TaskNavigationSection, ProjectId, Row)>,
        touched: &mut Touched,
    ) {
        let place = wanted
            .as_ref()
            .map(|(section, project_id, _)| (*section, project_id.clone()));
        let mut replaces = false;
        if let Some(held) = self.shown.get(&id).cloned() {
            replaces = Some(&held) == place.as_ref();
            if !replaces {
                self.shown.remove(&id);
                let rows = self.section_mut(held.0);
                if let Some(project) = rows.get_mut(&held.1) {
                    project.take_out(&id);
                    if !project.is_listed() {
                        rows.remove(&held.1);
                    }
                }
                touched.add(&held.1);
            }
        }
        let Some((section, project_id, row)) = wanted else {
            return;
        };
        debug_assert_eq!(id, row_id(&row.entry));
        self.shown.insert(id, (section, project_id.clone()));
        let configured = self.configured.get(&project_id).cloned();
        let changed = self
            .section_mut(section)
            .entry(project_id.clone())
            .or_insert_with(|| ProjectRows::empty(configured.as_deref()))
            .put(row, replaces);
        if changed {
            touched.add(&project_id);
        }
    }

    /// Agents or Projects changed, which can move any row: every row is placed again.
    fn place_everything(&mut self) {
        self.shown.clear();
        let groups = || {
            self.configured
                .iter()
                .filter(|(project_id, _)| !self.removed.contains(project_id))
                .map(|(project_id, label)| (project_id.clone(), ProjectRows::empty(Some(label))))
                .collect::<SectionRows>()
        };
        let (tasks, archive) = (groups(), groups());
        self.tasks_section = tasks;
        self.archive_section = archive;
        let mut touched = Touched::all();
        for task_id in self.tasks.keys().cloned().collect::<Vec<_>>() {
            self.place_task(&task_id, &mut touched);
        }
        for reference in self.sessions.keys().cloned().collect::<Vec<_>>() {
            self.place_session(&reference, &mut touched);
        }
    }

    fn section_mut(&mut self, section: TaskNavigationSection) -> &mut SectionRows {
        match section {
            TaskNavigationSection::Tasks => &mut self.tasks_section,
            TaskNavigationSection::Archive => &mut self.archive_section,
        }
    }

    fn agent_enabled(&self, agent_id: &str) -> bool {
        self.enabled_agents
            .as_ref()
            .is_none_or(|agents| agents.contains(agent_id))
    }
}
