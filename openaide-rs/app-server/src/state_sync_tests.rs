use openaide_app_server_protocol::events::{AppServerEventPayload, TaskChanges};
use openaide_app_server_protocol::ids::{ClientInstanceId, TaskId};
use openaide_app_server_protocol::snapshot::TaskHistorySyncSnapshot;
use openaide_app_server_protocol::state::SubscriptionScope;

use super::*;

#[test]
fn subscribing_twice_keeps_one_subscription() {
    let mut stream = StateStream::new();

    assert!(stream.subscribe(client("client-1"), task_scope("task-1")));
    assert!(!stream.subscribe(client("client-1"), task_scope("task-1")));

    assert_eq!(audience_of(&mut stream, task_changed("task-1")).len(), 1);
}

#[test]
fn a_task_event_reaches_only_that_tasks_subscribers() {
    let mut stream = stream_with(&[
        ("client-1", nav_scope()),
        ("client-1", task_scope("task-1")),
        ("client-1", task_scope("task-2")),
    ]);

    let audience = audience_of(&mut stream, task_changed("task-1"));

    assert_eq!(audience, [record("client-1", task_scope("task-1"))]);
}

#[test]
fn clients_sharing_one_scope_all_receive_the_event() {
    let mut stream = stream_with(&[
        ("client-1", task_scope("task-1")),
        ("client-2", task_scope("task-1")),
    ]);

    let audience = audience_of(&mut stream, task_changed("task-1"));

    assert_eq!(
        audience,
        [
            record("client-1", task_scope("task-1")),
            record("client-2", task_scope("task-1")),
        ]
    );
}

#[test]
fn history_sync_reaches_the_task_subscription() {
    let mut stream = stream_with(&[("client-1", task_scope("task-1"))]);

    let audience = audience_of(
        &mut stream,
        AppServerEventPayload::TaskHistorySyncUpdated {
            task_id: TaskId::from("task-1"),
            history_sync: TaskHistorySyncSnapshot::Syncing { generation: 1 },
        },
    );

    assert_eq!(audience, [record("client-1", task_scope("task-1"))]);
}

#[test]
fn a_navigation_frame_reaches_only_the_client_whose_view_it_is() {
    let mut stream = stream_with(&[("client-1", nav_scope()), ("client-2", nav_scope())]);

    let audience = stream.audience(&EventAddress::Client {
        client: client("client-1"),
        scope: nav_scope(),
    });

    assert_eq!(audience, [record("client-1", nav_scope())]);
}

#[test]
fn a_removed_task_ends_its_task_subscriptions_after_the_last_event() {
    let mut stream = stream_with(&[
        ("client-1", nav_scope()),
        ("client-1", task_scope("task-1")),
        ("client-1", task_scope("task-2")),
    ]);

    let removed = audience_of(
        &mut stream,
        AppServerEventPayload::TaskChanged {
            task_id: TaskId::from("task-1"),
            revision: 3,
            changes: TaskChanges {
                removed: true,
                ..Default::default()
            },
        },
    );
    let after = audience_of(&mut stream, task_changed("task-1"));

    assert_eq!(removed.len(), 1);
    assert!(after.is_empty());
    // The Navigation view and the other Task are untouched.
    assert_eq!(
        stream.subscriptions_for_client(&client("client-1")),
        [nav_scope(), task_scope("task-2")]
    );
}

#[test]
fn a_removed_tasks_content_removal_ends_only_its_entity_subscriptions() {
    let history = |task: &str| SubscriptionScope::SubagentHistory {
        task_id: TaskId::from(task),
        subagent_id: "subagent-1".into(),
    };
    let tool = SubscriptionScope::ToolDetail {
        task_id: TaskId::from("task-1"),
        artifact_id: "artifact-1".to_string(),
    };
    let mut stream = stream_with(&[
        ("client-1", task_scope("task-1")),
        ("client-1", history("task-1")),
        ("client-1", tool.clone()),
        ("client-1", history("task-2")),
    ]);

    let audience = audience_of(
        &mut stream,
        AppServerEventPayload::TaskContentRemoved {
            task_id: TaskId::from("task-1"),
        },
    );

    assert_eq!(
        audience,
        [
            record("client-1", history("task-1")),
            record("client-1", tool)
        ]
    );
    // The Task's own subscription ends with its TaskChanged, not with this event.
    assert_eq!(
        stream.subscriptions_for_client(&client("client-1")),
        [task_scope("task-1"), history("task-2")]
    );
}

#[test]
fn unsubscribe_removes_only_the_requested_scope() {
    let mut stream = stream_with(&[
        ("client-1", task_scope("task-1")),
        ("client-1", task_scope("task-2")),
        ("client-2", task_scope("task-1")),
    ]);

    stream.unsubscribe(&client("client-1"), &task_scope("task-1"));

    assert_eq!(
        stream.subscriptions_for_client(&client("client-1")),
        [task_scope("task-2")]
    );
    assert_eq!(
        audience_of(&mut stream, task_changed("task-1")),
        [record("client-2", task_scope("task-1"))]
    );
}

#[test]
fn a_client_that_left_watches_nothing() {
    let mut stream = stream_with(&[
        ("client-1", nav_scope()),
        ("client-1", task_scope("task-1")),
    ]);

    stream.drop_client_subscriptions(&client("client-1"));

    assert!(stream
        .subscriptions_for_client(&client("client-1"))
        .is_empty());
    assert!(audience_of(&mut stream, task_changed("task-1")).is_empty());
}

fn stream_with(subscriptions: &[(&str, SubscriptionScope)]) -> StateStream {
    let mut stream = StateStream::new();
    for (client_id, scope) in subscriptions {
        stream.subscribe(client(client_id), scope.clone());
    }
    stream
}

fn audience_of(
    stream: &mut StateStream,
    payload: AppServerEventPayload,
) -> Vec<SubscriptionRecord> {
    stream.audience(&EventAddress::of_task_payload(&payload).expect("a Task-owned payload"))
}

fn record(client_id: &str, scope: SubscriptionScope) -> SubscriptionRecord {
    SubscriptionRecord {
        client_instance_id: client(client_id),
        scope,
    }
}

fn client(id: &str) -> ClientInstanceId {
    ClientInstanceId::from(id)
}

fn task_changed(task_id: &str) -> AppServerEventPayload {
    AppServerEventPayload::TaskChanged {
        task_id: TaskId::from(task_id),
        revision: 2,
        changes: TaskChanges::default(),
    }
}

fn task_scope(task_id: &str) -> SubscriptionScope {
    SubscriptionScope::Task {
        task_id: TaskId::from(task_id),
    }
}

fn nav_scope() -> SubscriptionScope {
    SubscriptionScope::TaskNavigation {
        section: openaide_app_server_protocol::task::TaskNavigationSection::Tasks,
    }
}
