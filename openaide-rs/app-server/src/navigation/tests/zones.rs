//! Two zones (ADR-0089): with two or more Projects, a Project with a Task that runs or needs the
//! user goes first and shows only that work; a client's hold keeps the Project of the Task it is
//! reading there until it opens another Task.

use super::*;
use crate::navigation::owner::Changes;

/// `n` idle Tasks `t1..tn` in one Project, `tn` the newest at activity `newest`.
fn project(project: &str, newest: u32, n: u32) -> Vec<TaskSummary> {
    in_project(
        project,
        (1..=n)
            .map(|i| task(&format!("t{i}"), newest - n + i))
            .collect(),
    )
}

fn unread(mut task: TaskSummary) -> TaskSummary {
    task.unread = true;
    task
}

fn change(h: &mut Harness, task: TaskSummary) -> Vec<(ClientInstanceId, NavigationFrame)> {
    h.apply(NavigationChange::Task(Box::new(open(task))))
}

fn opened(h: &mut Harness, client: &str, task_id: &str) -> (HoldOutcome, Changes) {
    h.navigation
        .task_opened(&ClientInstanceId::from(client), &TaskId::from(task_id))
}

fn group_order(ids: &[&str]) -> Option<Vec<ProjectId>> {
    Some(ids.iter().map(|id| ProjectId::from(*id)).collect())
}

/// p1 has newer, idle Tasks; p2 has older Tasks, one of them, `p2-t2`, unread.
fn p2_needs_the_user(h: &mut Harness) -> NavigationFrame {
    h.tasks(project("p1", 15, 5));
    let mut p2 = project("p2", 5, 5);
    p2[1] = unread(p2[1].clone());
    h.tasks(p2);
    subscribe(h, params(3))
}

#[test]
fn a_project_with_work_goes_first_and_shows_only_that_work() {
    let mut h = harness();

    let frame = p2_needs_the_user(&mut h);

    // By activity alone p1 would go first.
    assert_eq!(frame.group_order, group_order(&["p2", "p1"]));
    assert_eq!(order(&frame, "p2"), vec!["task:p2-t2"]);
    let p2 = frame
        .groups
        .iter()
        .find(|group| group.project_id.as_str() == "p2")
        .unwrap();
    assert_eq!((p2.total, p2.hidden), (5, 4));
    assert_eq!(
        order(&frame, "p1"),
        vec!["task:p1-t5", "task:p1-t4", "task:p1-t3"]
    );
}

#[test]
fn with_one_project_work_keeps_the_history_rows() {
    let mut h = harness();
    let mut rows = tasks_with(5);
    rows[0].status = TaskStatus::Running;
    h.tasks(rows);

    let frame = subscribe(&mut h, params(3));

    assert_eq!(
        order(&frame, "p1"),
        vec!["task:t1", "task:t5", "task:t4", "task:t3"]
    );
}

#[test]
fn a_second_project_splits_the_first_into_zones_and_its_leaving_joins_them() {
    let mut h = harness();
    let mut rows = project("p1", 5, 5);
    rows[0].status = TaskStatus::Running;
    h.tasks(rows);
    subscribe(&mut h, params(3));

    // p2 arrives; p1's rows did not move, but its window does.
    let frames = h.tasks(project("p2", 20, 2));
    let frame = &frames[0].1;
    assert_eq!(frame.group_order, group_order(&["p1", "p2"]));
    assert_eq!(order(frame, "p1"), vec!["task:p1-t1"]);

    let gone: Vec<TaskRow> = project("p2", 20, 2)
        .into_iter()
        .map(|task| TaskRow::for_test(task, None, None))
        .collect();
    let frames = h.apply(NavigationChange::Tasks(gone));
    assert_eq!(
        order(&frames[0].1, "p1"),
        vec!["task:p1-t1", "task:p1-t5", "task:p1-t4", "task:p1-t3"]
    );
}

#[test]
fn a_project_whose_work_ends_moves_down_with_its_history_rows() {
    let mut h = harness();
    p2_needs_the_user(&mut h);

    // Read on another device: this client holds nothing.
    let frames = change(&mut h, project("p2", 5, 5).remove(1));

    let frame = &frames[0].1;
    assert_eq!(frame.group_order, group_order(&["p1", "p2"]));
    assert_eq!(
        order(frame, "p2"),
        vec!["task:p2-t5", "task:p2-t4", "task:p2-t3"]
    );
}

#[test]
fn a_held_project_stays_while_read_and_moves_down_when_another_task_opens() {
    let mut h = harness();
    p2_needs_the_user(&mut h);

    let (outcome, changes) = opened(&mut h, "client-1", "p2-t2");
    assert_eq!(outcome, HoldOutcome::Held);
    assert!(
        changes.frames.is_empty(),
        "holding a shown row moves nothing"
    );

    // task/open marks it read; the Project stays first with the same row.
    let frames = change(&mut h, project("p2", 5, 5).remove(1));
    let frame = &frames[0].1;
    assert!(frame.group_order.is_none());
    assert_eq!(order(frame, "p2"), vec!["task:p2-t2"]);
    assert!(frame.groups[0].rows["task:p2-t2"].live);

    // Reopening the held Task, as a reconnect does, keeps it.
    let (outcome, changes) = opened(&mut h, "client-1", "p2-t2");
    assert_eq!(outcome, HoldOutcome::Kept);
    assert!(changes.frames.is_empty());

    let (outcome, changes) = opened(&mut h, "client-1", "p1-t5");
    assert_eq!(outcome, HoldOutcome::Released);
    let frame = &changes.frames[0].1;
    assert_eq!(frame.group_order, group_order(&["p1", "p2"]));
    assert_eq!(
        order(frame, "p2"),
        vec!["task:p2-t5", "task:p2-t4", "task:p2-t3"]
    );
}

#[test]
fn the_hold_does_not_wait_for_the_open_row() {
    let mut h = harness();
    p2_needs_the_user(&mut h);

    // task/open arrives first and marks the Task read; navigation/update follows.
    opened(&mut h, "client-1", "p2-t2");
    change(&mut h, project("p2", 5, 5).remove(1));
    let mut with_open_row = params(3);
    with_open_row.open_row = Some(NavigationRowRef::Task {
        task_id: "p2-t2".into(),
    });
    let client = h.client.clone();
    let (frame, _) = h.navigation.upsert_view(&client, with_open_row, true);

    let frame = frame.unwrap();
    assert_eq!(frame.group_order, group_order(&["p2", "p1"]));
    assert_eq!(order(&frame, "p2"), vec!["task:p2-t2"]);
}

#[test]
fn an_open_row_alone_does_not_hold() {
    let mut h = harness();
    p2_needs_the_user(&mut h);
    let mut with_open_row = params(3);
    with_open_row.open_row = Some(NavigationRowRef::Task {
        task_id: "p2-t2".into(),
    });
    let client = h.client.clone();
    // The row is shown already, so this sends nothing.
    h.navigation.upsert_view(&client, with_open_row, false);

    let frames = change(&mut h, project("p2", 5, 5).remove(1));

    let frame = &frames[0].1;
    assert_eq!(frame.group_order, group_order(&["p1", "p2"]));
    assert_eq!(
        order(frame, "p2"),
        vec!["task:p2-t5", "task:p2-t4", "task:p2-t3", "task:p2-t2"]
    );
}

#[test]
fn opening_a_task_with_no_work_holds_nothing() {
    let mut h = harness();
    p2_needs_the_user(&mut h);

    let (outcome, changes) = opened(&mut h, "client-1", "p1-t1");

    assert_eq!(outcome, HoldOutcome::Unchanged);
    assert!(changes.frames.is_empty());
}

#[test]
fn another_clients_hold_does_not_keep_the_project_in_this_view() {
    let mut h = harness();
    p2_needs_the_user(&mut h);
    let phone = ClientInstanceId::from("client-2");
    h.navigation.upsert_view(&phone, params(3), true);

    opened(&mut h, "client-2", "p2-t2");
    let frames = change(&mut h, project("p2", 5, 5).remove(1));

    let order_for = |client: &str| {
        frames
            .iter()
            .find(|(owner, _)| owner.as_str() == client)
            .and_then(|(_, frame)| frame.group_order.clone())
    };
    assert_eq!(order_for("client-1"), group_order(&["p1", "p2"]));
    assert_eq!(order_for("client-2"), None);
}

#[test]
fn a_client_that_leaves_drops_its_hold() {
    let mut h = harness();
    p2_needs_the_user(&mut h);
    opened(&mut h, "client-1", "p2-t2");

    h.navigation
        .drop_client(&ClientInstanceId::from("client-1"));
    let frame = subscribe(&mut h, params(3));
    change(&mut h, project("p2", 5, 5).remove(1));

    assert_eq!(frame.group_order, group_order(&["p2", "p1"]));
    let (outcome, _) = opened(&mut h, "client-1", "p1-t1");
    assert_eq!(outcome, HoldOutcome::Unchanged);
}

#[test]
fn show_more_applies_in_the_top_zone() {
    let mut h = harness();
    h.tasks(project("p1", 15, 5));
    let mut p2 = project("p2", 5, 5);
    p2[1] = unread(p2[1].clone());
    h.tasks(p2);
    let mut more = params(3);
    more.history_limits = vec![NavigationHistoryLimit {
        project_id: "p2".into(),
        history_limit: 2,
    }];

    let frame = subscribe(&mut h, more);

    assert_eq!(
        order(&frame, "p2"),
        vec!["task:p2-t5", "task:p2-t4", "task:p2-t2"]
    );
}

#[test]
fn a_pin_keeps_its_row_but_does_not_lift_its_project() {
    let mut h = harness();
    h.tasks(project("p1", 15, 5));
    let mut p2 = project("p2", 5, 5);
    p2[0].pinned = true;
    h.tasks(p2);

    let frame = subscribe(&mut h, params(3));

    assert_eq!(frame.group_order, group_order(&["p1", "p2"]));
    assert_eq!(
        order(&frame, "p2"),
        vec!["task:p2-t1", "task:p2-t5", "task:p2-t4", "task:p2-t3"]
    );
}

#[test]
fn a_top_zone_project_is_still_discovered_to_its_history_limit() {
    let mut h = harness();

    p2_needs_the_user(&mut h);

    assert_eq!(h.target("p2"), Some(3));
}

#[test]
fn the_archive_has_no_zones() {
    let mut h = harness();
    let mut rows = project("p1", 15, 5);
    let mut p2 = project("p2", 5, 5);
    p2[1] = unread(p2[1].clone());
    rows.extend(p2);
    h.apply(NavigationChange::Tasks(
        rows.into_iter().map(archived).collect(),
    ));
    let mut archive = params(3);
    archive.section = TaskNavigationSection::Archive;

    let frame = subscribe(&mut h, archive);

    assert_eq!(frame.group_order, group_order(&["p1", "p2"]));
    assert_eq!(
        order(&frame, "p2"),
        vec!["task:p2-t5", "task:p2-t4", "task:p2-t3", "task:p2-t2"]
    );
}
