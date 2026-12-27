use std::collections::{HashMap, HashSet};

use openaide_app_server_protocol::ids::{ClientInstanceId, ProjectId, TaskId};
use openaide_app_server_protocol::navigation::{
    NavigationDiscovery, NavigationFrame, NavigationHistoryLimit, NavigationRowRef,
    NavigationViewParams,
};
use openaide_app_server_protocol::snapshot::{
    TaskAttentionEvent, TaskAttentionReason, TaskLifecycle, TaskStatus, TaskSummary,
};
use openaide_app_server_protocol::task::TaskNavigationSection;

use super::*;
use crate::native_sessions::catalog::{
    NativeSessionCatalogEntry, NativeSessionObservation, NativeSessionRef,
};

struct Harness {
    navigation: Navigation,
    client: ClientInstanceId,
}

fn harness() -> Harness {
    Harness {
        navigation: Navigation::default(),
        client: ClientInstanceId::from("client-1"),
    }
}

impl Harness {
    fn tasks(&mut self, tasks: Vec<TaskSummary>) -> Vec<(ClientInstanceId, NavigationFrame)> {
        self.apply(NavigationChange::Tasks(
            tasks.into_iter().map(open).collect(),
        ))
    }

    fn discovery(
        &mut self,
        project: &str,
        discovery: ProjectDiscovery,
    ) -> Vec<(ClientInstanceId, NavigationFrame)> {
        self.apply(NavigationChange::Discovery(project.into(), discovery))
    }

    fn apply(&mut self, change: NavigationChange) -> Vec<(ClientInstanceId, NavigationFrame)> {
        self.navigation.apply(change).frames
    }

    /// Changes the harness client's view, and returns what it is sent for it.
    fn update(&mut self, params: NavigationViewParams) -> (NavigationFrame, Vec<ProjectId>) {
        let client = self.client.clone();
        let (frame, deepen) = self.navigation.upsert_view(&client, params, false);
        (frame.expect("the view changes"), deepen)
    }

    fn target(&self, project: &str) -> Option<usize> {
        self.navigation.target(&project.into())
    }
}

fn open(task: TaskSummary) -> TaskRow {
    TaskRow::for_test(task, None, Some(TaskNavigationSection::Tasks))
}

fn archived(task: TaskSummary) -> TaskRow {
    TaskRow::for_test(task, None, Some(TaskNavigationSection::Archive))
}

fn params(limit: u32) -> NavigationViewParams {
    NavigationViewParams {
        section: TaskNavigationSection::Tasks,
        project_ids: None,
        history_limit: limit,
        history_limits: Vec::new(),
        open_row: None,
    }
}

fn task(id: &str, activity: u32) -> TaskSummary {
    TaskSummary {
        task_id: id.into(),
        project_id: "p1".into(),
        agent_id: "agent".into(),
        lifecycle: TaskLifecycle::Open,
        title: None,
        status: TaskStatus::Idle,
        updated_at: activity.to_string(),
        last_activity: activity.to_string(),
        unread: false,
        pinned: false,
        attention: None,
        has_messages: true,
        worktree_id: None,
        workspace_available: true,
    }
}

fn session_ref(id: &str) -> NativeSessionRef {
    NativeSessionRef::new("agent", id)
}

fn session(id: &str, activity: u32, pinned: bool) -> SessionRow {
    SessionRow {
        entry: NativeSessionCatalogEntry {
            observation: NativeSessionObservation {
                reference: session_ref(id),
                title: None,
                last_activity: Some(activity.to_string()),
            },
            project_id: "p1".to_string(),
            workspace_root: "/work".to_string(),
            local_fallback_title: None,
            user_title: None,
            pinned,
        },
        archived: false,
    }
}

fn sessions(changed: Vec<SessionRow>) -> NavigationChange {
    NavigationChange::Sessions {
        changed,
        removed: Vec::new(),
    }
}

fn in_project(project: &str, tasks: Vec<TaskSummary>) -> Vec<TaskSummary> {
    tasks
        .into_iter()
        .map(|task| TaskSummary {
            task_id: format!("{project}-{}", task.task_id.as_str()).into(),
            project_id: project.into(),
            ..task
        })
        .collect()
}

fn status(mut task: TaskSummary, status: TaskStatus) -> TaskSummary {
    task.status = status;
    task
}

/// The baseline for the harness client, taken the way `navigation/subscribe` takes it.
fn subscribe(h: &mut Harness, params: NavigationViewParams) -> NavigationFrame {
    let client = h.client.clone();
    h.navigation
        .upsert_view(&client, params, true)
        .0
        .unwrap_or_default()
}

fn order(frame: &NavigationFrame, project: &str) -> Vec<String> {
    frame
        .groups
        .iter()
        .find(|group| group.project_id.as_str() == project)
        .unwrap_or_else(|| panic!("no group {project} in {frame:?}"))
        .order
        .clone()
}

fn tasks_with(n: u32) -> Vec<TaskSummary> {
    (1..=n).map(|i| task(&format!("t{i}"), i)).collect()
}

#[test]
fn baseline_carries_group_order_bodies_totals_and_hidden() {
    let mut h = harness();
    h.tasks(tasks_with(5));

    let frame = subscribe(&mut h, params(2));

    assert_eq!(frame.group_order, Some(vec![ProjectId::from("p1")]));
    let group = &frame.groups[0];
    assert_eq!(group.order, vec!["task:t5", "task:t4"]);
    assert_eq!(group.rows.len(), 2);
    assert_eq!((group.total, group.hidden), (5, 3));
}

#[test]
fn a_change_that_moves_no_row_publishes_nothing() {
    let mut h = harness();
    h.tasks(tasks_with(3));
    h.apply(sessions(vec![session("s1", 2, false)]));
    subscribe(&mut h, params(7));

    // A commit that left the row as it was, and a catalog page that only re-observes a session.
    assert!(h.tasks(tasks_with(3)).is_empty());
    assert!(h.apply(sessions(vec![session("s1", 2, false)])).is_empty());
}

#[test]
fn changed_row_sends_only_its_body_and_the_full_order() {
    let mut h = harness();
    h.tasks(tasks_with(3));
    subscribe(&mut h, params(7));

    let frames = h.apply(NavigationChange::Task(Box::new(open(task("t1", 10)))));

    let group = &frames[0].1.groups[0];
    assert_eq!(group.order, vec!["task:t1", "task:t3", "task:t2"]);
    assert_eq!(group.rows.keys().collect::<Vec<_>>(), vec!["task:t1"]);
    assert!(frames[0].1.group_order.is_none());
}

#[test]
fn live_rows_outside_the_limit_stay_and_do_not_use_history_slots() {
    let mut h = harness();
    let mut rows = tasks_with(6);
    rows[0].status = TaskStatus::Waiting;
    rows[1].unread = true;
    rows[2].attention = Some(TaskAttentionEvent {
        notification_client_id: None,
        event_id: "e".to_string(),
        reason: TaskAttentionReason::Finished,
        occurred_at: "3".to_string(),
    });
    h.tasks(rows);

    let frame = subscribe(&mut h, params(2));

    // t6 and t5 are the two history rows; t1 to t3 are live and stay although older.
    assert_eq!(
        order(&frame, "p1"),
        vec!["task:t6", "task:t5", "task:t3", "task:t2", "task:t1"]
    );
    let group = &frame.groups[0];
    assert!(group.rows["task:t1"].live && !group.rows["task:t6"].live);
    assert_eq!(group.hidden, 1);
}

#[test]
fn idle_open_row_keeps_its_history_slot_and_is_added_when_the_window_hides_it() {
    let mut h = harness();
    h.tasks(tasks_with(5));
    let mut open_inside = params(3);
    open_inside.open_row = Some(NavigationRowRef::Task {
        task_id: "t4".into(),
    });
    let inside = subscribe(&mut h, open_inside);
    assert_eq!(order(&inside, "p1"), vec!["task:t5", "task:t4", "task:t3"]);

    let mut open_outside = params(3);
    open_outside.open_row = Some(NavigationRowRef::Task {
        task_id: "t1".into(),
    });
    let client = h.client.clone();
    h.navigation
        .remove_view(&client, TaskNavigationSection::Tasks);
    let outside = subscribe(&mut h, open_outside);
    assert_eq!(
        order(&outside, "p1"),
        vec!["task:t5", "task:t4", "task:t3", "task:t1"]
    );
    assert!(outside.groups[0].rows["task:t1"].live);
}

#[test]
fn one_comparator_ranks_pinned_native_sessions_with_tasks() {
    let mut h = harness();
    h.tasks(vec![
        task("t1", 50),
        status(task("t2", 5), TaskStatus::Running),
    ]);
    h.apply(sessions(vec![
        session("s-old-pinned", 1, true),
        session("s-new", 60, false),
    ]));

    let frame = subscribe(&mut h, params(10));

    assert_eq!(
        order(&frame, "p1"),
        vec![
            "session:agent:s-old-pinned",
            "task:t2",
            "session:agent:s-new",
            "task:t1"
        ]
    );
    // A pinned Native Session is live like a pinned Task.
    assert!(frame.groups[0].rows["session:agent:s-old-pinned"].live);
}

#[test]
fn groups_with_running_work_rank_first_then_by_activity_then_label() {
    let mut h = harness();
    h.tasks(in_project("p1", vec![task("a", 9)]));
    h.tasks(in_project("p2", vec![task("b", 20)]));
    h.tasks(in_project(
        "p3",
        vec![status(task("run", 1), TaskStatus::Running)],
    ));

    let frame = subscribe(&mut h, params(5));

    assert_eq!(
        frame.group_order,
        Some(vec!["p3".into(), "p2".into(), "p1".into()])
    );
}

#[test]
fn a_change_sends_only_the_project_it_moved_rows_in() {
    let mut h = harness();
    h.tasks(in_project("p1", tasks_with(2)));
    h.tasks(in_project("p2", tasks_with(2)));
    subscribe(&mut h, params(5));

    let frames = h.tasks(in_project("p2", vec![task("t1", 1_000)]));

    assert_eq!(frames.len(), 1);
    let groups: Vec<_> = frames[0].1.groups.iter().map(|g| &g.project_id).collect();
    assert_eq!(groups, [&ProjectId::from("p2")]);
}

#[test]
fn rows_of_a_disabled_agent_or_a_removed_project_leave_and_come_back() {
    let mut h = harness();
    h.tasks(tasks_with(1));
    h.apply(sessions(vec![session("s1", 9, false)]));
    h.apply(NavigationChange::EnabledAgents(HashSet::from([
        "agent".to_string()
    ])));
    let baseline = subscribe(&mut h, params(5));
    assert_eq!(baseline.groups[0].total, 2);

    let hidden = h.apply(NavigationChange::EnabledAgents(HashSet::new()));
    assert_eq!(hidden[0].1.removed_groups, vec![ProjectId::from("p1")]);
    let shown = h.apply(NavigationChange::EnabledAgents(HashSet::from([
        "agent".to_string()
    ])));
    assert_eq!(shown[0].1.groups[0].total, 2);

    let projects = |removed: &[&str]| NavigationChange::Projects {
        configured: vec![("p1".into(), "Configured".to_string())],
        removed: removed.iter().map(|id| ProjectId::from(*id)).collect(),
    };
    let named = h.apply(projects(&[]));
    assert_eq!(named[0].1.groups[0].project_label, "Configured");
    let hidden = h.apply(projects(&["p1"]));
    assert_eq!(hidden[0].1.removed_groups, vec![ProjectId::from("p1")]);
    let shown = h.apply(projects(&[]));
    assert_eq!(shown[0].1.groups[0].total, 2);
}

#[test]
fn a_configured_project_is_listed_without_rows_and_another_one_only_with_them() {
    let mut h = harness();
    h.apply(NavigationChange::Projects {
        configured: vec![("p-empty".into(), "Empty".to_string())],
        removed: HashSet::new(),
    });
    h.tasks(tasks_with(1));
    let frame = subscribe(&mut h, params(5));
    assert_eq!(frame.group_order, Some(vec!["p1".into(), "p-empty".into()]));

    let frames = h.apply(NavigationChange::TaskPurged(TaskId::from("t1")));

    assert_eq!(frames[0].1.removed_groups, vec![ProjectId::from("p1")]);
    assert_eq!(frames[0].1.group_order, Some(vec!["p-empty".into()]));
}

#[test]
fn discovery_progress_is_a_per_group_frame_without_row_bodies() {
    let mut h = harness();
    h.tasks(in_project("p1", tasks_with(2)));
    h.tasks(in_project("p2", tasks_with(2)));
    subscribe(&mut h, params(5));

    let frames = h.discovery(
        "p2",
        ProjectDiscovery {
            loading: true,
            undiscovered: true,
            failed: false,
        },
    );

    let frame = &frames[0].1;
    assert_eq!(frame.groups.len(), 1);
    let group = &frame.groups[0];
    assert_eq!(group.project_id.as_str(), "p2");
    assert_eq!(group.discovery, NavigationDiscovery::Loading);
    assert!(group.undiscovered && group.rows.is_empty());
}

#[test]
fn a_failed_discovery_is_reported_for_its_group_only() {
    let mut h = harness();
    h.tasks(in_project("p1", tasks_with(1)));
    h.tasks(in_project("p2", tasks_with(1)));
    subscribe(&mut h, params(5));

    let frames = h.discovery(
        "p1",
        ProjectDiscovery {
            failed: true,
            ..Default::default()
        },
    );

    assert_eq!(frames[0].1.groups.len(), 1);
    assert_eq!(frames[0].1.groups[0].discovery, NavigationDiscovery::Failed);
}

#[test]
fn project_ids_limit_the_groups_of_a_view() {
    let mut h = harness();
    h.tasks(in_project("p1", tasks_with(1)));
    h.tasks(in_project("p2", tasks_with(1)));
    let mut vscode = params(5);
    vscode.project_ids = Some(vec!["p2".into()]);

    let frame = subscribe(&mut h, vscode);

    assert_eq!(frame.group_order, Some(vec![ProjectId::from("p2")]));
    assert_eq!(frame.groups.len(), 1);
    // Only the shown Project drives discovery.
    assert_eq!(h.target("p2"), Some(5));
    assert_eq!(h.target("p1"), None);
}

#[test]
fn archive_view_never_drives_discovery_and_reports_settled() {
    let mut h = harness();
    h.apply(NavigationChange::Tasks(
        tasks_with(2).into_iter().map(archived).collect(),
    ));
    h.discovery(
        "p1",
        ProjectDiscovery {
            loading: true,
            undiscovered: true,
            failed: false,
        },
    );
    let mut archive = params(20);
    archive.section = TaskNavigationSection::Archive;

    let frame = subscribe(&mut h, archive);

    assert_eq!(h.target("p1"), None);
    assert_eq!(frame.groups[0].discovery, NavigationDiscovery::Settled);
    assert!(!frame.groups[0].undiscovered);
}

#[test]
fn raising_a_history_limit_asks_discovery_to_deepen_and_lowering_does_not() {
    let mut h = harness();
    h.tasks(tasks_with(30));
    let client = h.client.clone();
    let (_, deepen) = h.navigation.upsert_view(&client, params(7), true);
    assert_eq!((deepen, h.target("p1")), (vec!["p1".into()], Some(7)));

    let mut larger = params(7);
    larger.history_limits = vec![NavigationHistoryLimit {
        project_id: "p1".into(),
        history_limit: 17,
    }];
    let (frame, deepen) = h.update(larger);
    assert_eq!((deepen, h.target("p1")), (vec!["p1".into()], Some(17)));
    // The new window is an ordinary diff frame, not a baseline.
    assert_eq!(frame.groups[0].order.len(), 17);
    assert!(frame.group_order.is_none());

    let (frame, deepen) = h.update(params(3));
    assert!(deepen.is_empty());
    assert_eq!(frame.groups[0].order.len(), 3);
}

#[test]
fn a_project_that_appears_in_an_open_view_is_discovered() {
    let mut h = harness();
    subscribe(&mut h, params(7));

    let changes = h
        .navigation
        .apply(NavigationChange::Task(Box::new(open(task("t1", 1)))));

    assert_eq!(changes.deepen, vec![ProjectId::from("p1")]);
}

#[test]
fn removing_a_group_is_reported() {
    let mut h = harness();
    h.tasks(tasks_with(1));
    h.tasks(in_project("p2", tasks_with(1)));
    subscribe(&mut h, params(5));

    let deleted = TaskRow::for_test(in_project("p2", tasks_with(1)).remove(0), None, None);
    let frames = h.apply(NavigationChange::Task(Box::new(deleted)));

    assert_eq!(frames[0].1.removed_groups, vec![ProjectId::from("p2")]);
    assert_eq!(frames[0].1.group_order, Some(vec![ProjectId::from("p1")]));
}

#[test]
fn every_view_of_every_client_gets_its_own_diff_of_one_change() {
    let mut h = harness();
    h.tasks(tasks_with(3));
    subscribe(&mut h, params(1));
    h.navigation
        .upsert_view(&ClientInstanceId::from("client-2"), params(3), true);

    let frames = h.tasks(vec![task("t9", 99)]);

    assert_eq!(frames.len(), 2);
    let by_client: HashMap<_, _> = frames.into_iter().collect();
    assert_eq!(by_client[&h.client].groups[0].order, vec!["task:t9"]);
    assert_eq!(
        by_client[&ClientInstanceId::from("client-2")].groups[0].order,
        vec!["task:t9", "task:t3", "task:t2"]
    );
}

#[test]
fn adopting_a_native_session_swaps_its_identity_in_one_frame() {
    let mut h = harness();
    h.tasks(tasks_with(1));
    h.apply(sessions(vec![session("s1", 5, false)]));
    subscribe(&mut h, params(5));

    // The session becomes the Task that owns it.
    let adopted = TaskRow::for_test(
        task("adopted", 5),
        Some(session_ref("s1")),
        Some(TaskNavigationSection::Tasks),
    );
    let frames = h.apply(NavigationChange::Task(Box::new(adopted)));

    assert_eq!(frames.len(), 1);
    assert_eq!(
        order(&frames[0].1, "p1"),
        vec!["task:adopted", "task:t1"],
        "the session id leaves and the Task id enters in the same frame"
    );
    assert!(frames[0].1.groups[0].rows.contains_key("task:adopted"));

    // The session has nobody left to own it once the Task is gone for good.
    let frames = h.apply(NavigationChange::TaskPurged(TaskId::from("adopted")));
    assert_eq!(
        order(&frames[0].1, "p1"),
        vec!["session:agent:s1", "task:t1"]
    );
}

#[test]
fn archiving_moves_a_row_between_sections_in_one_change() {
    let mut h = harness();
    h.tasks(tasks_with(2));
    subscribe(&mut h, params(5));
    let mut archive = params(5);
    archive.section = TaskNavigationSection::Archive;
    subscribe(&mut h, archive);

    let frames = h.apply(NavigationChange::Task(Box::new(archived(task("t2", 2)))));

    let by_section: HashMap<_, _> = frames
        .iter()
        .map(|(_, frame)| (frame.section, frame))
        .collect();
    assert_eq!(
        order(by_section[&TaskNavigationSection::Tasks], "p1"),
        ["task:t1"]
    );
    assert_eq!(
        order(by_section[&TaskNavigationSection::Archive], "p1"),
        ["task:t2"],
        "the row leaves one section and enters the other in the same change"
    );
}

#[test]
fn a_task_attention_event_keeps_a_row_in_the_window_whatever_the_limit() {
    let mut h = harness();
    let mut waiting = task("old", 1);
    waiting.attention = Some(TaskAttentionEvent {
        notification_client_id: None,
        event_id: "attention-1".to_string(),
        reason: TaskAttentionReason::NeedsPermission,
        occurred_at: "1".to_string(),
    });
    let mut rows = tasks_with(4);
    rows.push(waiting);
    h.tasks(rows);

    let frame = subscribe(&mut h, params(1));

    let ids = order(&frame, "p1");
    assert!(ids.contains(&"task:old".to_string()), "{ids:?}");
    assert!(frame.groups[0].rows["task:old"].live);
    assert_eq!(frame.groups[0].hidden, 3);
}

#[test]
fn a_pin_changes_body_and_position_in_one_frame() {
    let mut h = harness();
    h.tasks(tasks_with(3));
    subscribe(&mut h, params(5));

    let frames = h.tasks(vec![TaskSummary {
        pinned: true,
        ..task("t1", 1)
    }]);

    let group = &frames[0].1.groups[0];
    assert_eq!(group.order, vec!["task:t1", "task:t3", "task:t2"]);
    assert_eq!(group.rows.len(), 1, "only the changed row travels");
    assert!(group.rows["task:t1"].live);
}

#[test]
fn collapse_and_show_more_move_the_window_and_the_hidden_count() {
    let mut h = harness();
    h.tasks(tasks_with(9));
    subscribe(&mut h, params(7));

    let (collapsed, _) = h.update(params(3));
    let group = &collapsed.groups[0];
    assert_eq!((group.order.len(), group.total, group.hidden), (3, 9, 6));
    assert!(group.rows.is_empty(), "known rows are not resent");

    let (more, _) = h.update(params(9));
    let group = &more.groups[0];
    assert_eq!((group.order.len(), group.hidden), (9, 0));
    assert_eq!(
        group.rows.len(),
        6,
        "only the rows new to the client travel"
    );
}

#[test]
fn changing_the_project_ids_swaps_the_groups_of_a_view() {
    let mut h = harness();
    h.tasks(in_project("p1", tasks_with(1)));
    h.tasks(in_project("p2", tasks_with(1)));
    let mut folder = params(5);
    folder.project_ids = Some(vec!["p1".into()]);
    subscribe(&mut h, folder);

    let mut other = params(5);
    other.project_ids = Some(vec!["p2".into()]);
    let (frame, _) = h.update(other);

    assert_eq!(frame.group_order, Some(vec![ProjectId::from("p2")]));
    assert_eq!(frame.removed_groups, vec![ProjectId::from("p1")]);
    assert_eq!(frame.groups[0].project_id.as_str(), "p2");
}

#[test]
fn a_task_nobody_wrote_to_is_not_listed() {
    let mut h = harness();
    let unwritten = TaskSummary {
        has_messages: false,
        ..task("t1", 1)
    };
    h.tasks(vec![unwritten, task("t2", 2)]);

    let frame = subscribe(&mut h, params(5));

    assert_eq!(order(&frame, "p1"), ["task:t2"]);
}

/// Measurement, not a gate: what one change costs with a large history in one Project.
#[test]
fn one_change_stays_cheap_in_a_large_history() {
    let mut h = harness();
    let started = std::time::Instant::now();
    h.tasks(tasks_with(5_000));
    eprintln!("5000 rows placed in {:?}", started.elapsed());
    subscribe(&mut h, params(7));
    let started = std::time::Instant::now();

    let frames = h.tasks(vec![task("t1", 9_000)]);

    eprintln!("one of 5000 rows moved in {:?}", started.elapsed());
    assert_eq!(frames[0].1.groups[0].rows.len(), 1);
}

mod zones;

#[test]
fn picker_recency_uses_accepted_sends_across_hidden_and_archived_tasks() {
    let mut h = harness();
    let mut first = open(task("first", 1));
    first.last_send = Some(20);
    let mut other = task("second", 2);
    other.project_id = "p2".into();
    let mut second = archived(other);
    second.last_send = Some(30);
    h.apply(NavigationChange::Projects {
        configured: vec![("p1".into(), "One".into()), ("p2".into(), "Two".into())],
        removed: HashSet::new(),
    });
    h.apply(NavigationChange::Tasks(vec![
        first.clone(),
        second,
        open(task("agent", 999)),
    ]));
    let baseline = subscribe(&mut h, params(1));
    assert_eq!(
        baseline.recent_project_ids,
        Some(vec!["p2".into(), "p1".into()])
    );
    let activity = h.tasks(vec![task("agent", 1000)]);
    assert!(activity[0].1.recent_project_ids.is_none());
    first.last_send = Some(40);
    let sent = h.apply(NavigationChange::Task(Box::new(first)));
    assert_eq!(
        sent[0].1.recent_project_ids,
        Some(vec!["p1".into(), "p2".into()])
    );
    let purged = h.apply(NavigationChange::TaskPurged("first".into()));
    assert_eq!(purged[0].1.recent_project_ids, Some(vec!["p2".into()]));
    let mut filtered = params(1);
    filtered.project_ids = Some(vec!["p1".into()]);
    let (changed, _) = h.update(filtered);
    assert_eq!(changed.recent_project_ids, Some(vec![]));
}
