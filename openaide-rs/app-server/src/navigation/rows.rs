//! Row model, the one comparator, the live rule, and group ordering.

use std::hash::{Hash, Hasher};

use openaide_app_server_protocol::ids::ProjectId;
use openaide_app_server_protocol::navigation::NavigationRowRef;
use openaide_app_server_protocol::snapshot::{
    TaskNavigationEntry, TaskStatus as ProtocolTaskStatus,
};

/// The longest pause between two Tasks of one stretch of work, in milliseconds.
const STRETCH_PAUSE_MILLIS: i128 = 60 * 60 * 1000;

/// One sorted row. `hash` fingerprints the body so a view can tell what it last sent.
pub(crate) struct Row {
    pub(crate) id: String,
    pub(crate) entry: TaskNavigationEntry,
    pub(crate) live_by_state: bool,
    /// Whether this row alone puts its Project in the top zone (see [`focus_by_state`]).
    pub(crate) focus_by_state: bool,
    pub(crate) hash: u64,
    /// The label its Project gets when no configured Project names it.
    label: String,
    sort: SortKey,
}

struct SortKey {
    pinned: bool,
    active: bool,
    activity: Option<i128>,
    identity: (&'static str, String, String),
}

pub(crate) struct ProjectRows {
    pub(crate) label: String,
    configured: bool,
    pub(crate) rows: Vec<Row>,
    /// Whether any Task is running or has Background Work, which ranks the whole group first.
    pub(crate) has_in_progress: bool,
    /// Whether any row is [`focus_by_state`], which puts the group in the top zone.
    pub(crate) has_focus: bool,
    /// The group's activity: its running Tasks' newest clock when it has any (listing
    /// timestamps are heartbeats and must not leapfrog a live Project), else its newest row.
    pub(crate) activity: Option<i128>,
    /// Where the Project's latest stretch of work begins (see [`Self::in_latest_stretch`]).
    stretch_since: Option<i128>,
}

pub(crate) fn row_id(entry: &TaskNavigationEntry) -> String {
    match entry {
        TaskNavigationEntry::Task { task } => format!("task:{}", task.task_id.as_str()),
        TaskNavigationEntry::NativeSession { session } => format!(
            "session:{}:{}",
            session.reference.agent_id.as_str(),
            session.reference.session_id
        ),
    }
}

pub(crate) fn row_ref_id(row: &NavigationRowRef) -> String {
    match row {
        NavigationRowRef::Task { task_id } => format!("task:{}", task_id.as_str()),
        NavigationRowRef::NativeSession {
            agent_id,
            session_id,
        } => format!("session:{}:{session_id}", agent_id.as_str()),
    }
}

impl ProjectRows {
    pub(crate) fn empty(configured_label: Option<&str>) -> Self {
        Self {
            label: configured_label.unwrap_or_default().to_string(),
            configured: configured_label.is_some(),
            rows: Vec::new(),
            has_in_progress: false,
            has_focus: false,
            activity: None,
            stretch_since: None,
        }
    }

    /// Whether a row belongs to the Project's latest stretch of work: the Tasks from the newest
    /// one back to the first pause longer than an hour between one Task's activity and the next
    /// older one's. A top-zone group shows its idle rows from this stretch (ADR-0089). It
    /// depends only on the Tasks' own activity, never on the current time, so it changes only
    /// when a Task does. Native Sessions neither belong to it nor extend it: their listing
    /// timestamps can move while nobody works.
    pub(crate) fn in_latest_stretch(&self, row: &Row) -> bool {
        matches!(row.entry, TaskNavigationEntry::Task { .. })
            && row
                .sort
                .activity
                .zip(self.stretch_since)
                .is_some_and(|(activity, since)| activity >= since)
    }

    /// Puts one row in, instead of the one with the same id when it `replaces` one. Returns
    /// whether anything changed; if so, [`Self::settle`] must run before the rows are read.
    pub(crate) fn put(&mut self, row: Row, replaces: bool) -> bool {
        let held = replaces
            .then(|| self.rows.iter().position(|held| held.id == row.id))
            .flatten();
        match held {
            Some(index) if self.rows[index].hash == row.hash => return false,
            Some(index) => self.rows[index] = row,
            None => self.rows.push(row),
        }
        true
    }

    /// Like [`Self::put`], takes the row with this id out.
    pub(crate) fn take_out(&mut self, row_id: &str) {
        self.rows.retain(|row| row.id != row_id);
    }

    /// Sorts and summarizes the rows after one change, however many of them it moved.
    pub(crate) fn settle(&mut self) {
        self.rows
            .sort_by(|left, right| left.sort.compare(&right.sort));
        self.summarize();
    }

    /// Whether the group stays listed: a configured Project does even when it has no rows.
    pub(crate) fn is_listed(&self) -> bool {
        self.configured || !self.rows.is_empty()
    }

    fn summarize(&mut self) {
        self.has_in_progress = self.rows.iter().any(|row| row.sort.active);
        self.has_focus = self.rows.iter().any(|row| row.focus_by_state);
        self.activity = self
            .rows
            .iter()
            .filter(|row| !self.has_in_progress || row.sort.active)
            .filter_map(|row| row.sort.activity)
            .max();
        self.stretch_since = self.latest_stretch_start();
        if !self.configured {
            // A Task names its Project by the Project root; a Native Session only by the folder
            // it ran in, which may be a worktree.
            let named_by = self
                .rows
                .iter()
                .find(|row| matches!(row.entry, TaskNavigationEntry::Task { .. }))
                .or_else(|| self.rows.first());
            if let Some(row) = named_by {
                self.label.clone_from(&row.label);
            }
        }
    }

    fn latest_stretch_start(&self) -> Option<i128> {
        let mut activities: Vec<i128> = self
            .rows
            .iter()
            .filter(|row| matches!(row.entry, TaskNavigationEntry::Task { .. }))
            .filter_map(|row| row.sort.activity)
            .collect();
        activities.sort_unstable_by(|left, right| right.cmp(left));
        let mut since = *activities.first()?;
        for activity in activities.into_iter().skip(1) {
            if since - activity > STRETCH_PAUSE_MILLIS {
                break;
            }
            since = activity;
        }
        Some(since)
    }
}

impl Row {
    pub(crate) fn new(entry: TaskNavigationEntry, label: String) -> Self {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        // Serialization of a plain data value cannot fail; an empty body would only force a resend.
        serde_json::to_vec(&entry)
            .unwrap_or_default()
            .hash(&mut hasher);
        Self {
            id: row_id(&entry),
            live_by_state: live_by_state(&entry),
            focus_by_state: focus_by_state(&entry),
            hash: hasher.finish(),
            label,
            sort: SortKey::of(&entry),
            entry,
        }
    }
}

impl SortKey {
    fn of(entry: &TaskNavigationEntry) -> Self {
        match entry {
            TaskNavigationEntry::Task { task } => Self {
                pinned: task.pinned,
                active: matches!(
                    task.status,
                    ProtocolTaskStatus::Running | ProtocolTaskStatus::Background
                ),
                activity: crate::time::activity_millis(&task.last_activity),
                identity: (
                    "task",
                    task.agent_id.as_str().to_string(),
                    task.task_id.as_str().to_string(),
                ),
            },
            TaskNavigationEntry::NativeSession { session } => Self {
                pinned: session.pinned,
                active: false,
                activity: session
                    .last_activity
                    .as_deref()
                    .and_then(crate::time::activity_millis),
                identity: (
                    "nativeSession",
                    session.reference.agent_id.as_str().to_string(),
                    session.reference.session_id.clone(),
                ),
            },
        }
    }

    /// Pinned, then running, then newest activity, then identity. The single comparator for
    /// every client, Tasks and Native Sessions alike.
    fn compare(&self, other: &Self) -> std::cmp::Ordering {
        other
            .pinned
            .cmp(&self.pinned)
            .then_with(|| other.active.cmp(&self.active))
            .then_with(|| other.activity.cmp(&self.activity))
            .then_with(|| self.identity.cmp(&other.identity))
    }
}

/// Rows the user may need to act on now, which the history limit never hides: pinned rows and
/// the rows that are [`focus_by_state`].
pub(crate) fn live_by_state(entry: &TaskNavigationEntry) -> bool {
    match entry {
        TaskNavigationEntry::Task { task } => task.pinned || focus_by_state(entry),
        TaskNavigationEntry::NativeSession { session } => session.pinned,
    }
}

/// Tasks that run or need the user: unread, running, background, stopping or waiting Tasks, and
/// Tasks with an attention event. A pin is the user's own bookmark and does not count.
pub(crate) fn focus_by_state(entry: &TaskNavigationEntry) -> bool {
    match entry {
        TaskNavigationEntry::Task { task } => {
            task.unread
                || task.attention.is_some()
                || matches!(
                    task.status,
                    ProtocolTaskStatus::Running
                        | ProtocolTaskStatus::Background
                        | ProtocolTaskStatus::Stopping
                        | ProtocolTaskStatus::Waiting
                )
        }
        TaskNavigationEntry::NativeSession { .. } => false,
    }
}

/// Groups with running work first, then by activity (newest first), then label, then id.
pub(crate) fn compare_groups(
    left: (&ProjectId, &ProjectRows),
    right: (&ProjectId, &ProjectRows),
) -> std::cmp::Ordering {
    right
        .1
        .has_in_progress
        .cmp(&left.1.has_in_progress)
        .then_with(|| right.1.activity.cmp(&left.1.activity))
        .then_with(|| left.1.label.cmp(&right.1.label))
        .then_with(|| left.0.cmp(right.0))
}
