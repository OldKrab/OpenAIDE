use openaide_app_server_protocol::envelopes::ServerRequestEnvelope;
use openaide_app_server_protocol::errors::{ProtocolError, ProtocolErrorCode};
use openaide_app_server_protocol::events::TaskChanges;
use openaide_app_server_protocol::navigation::NavigationViewParams;
use openaide_app_server_protocol::snapshot::{
    PendingRequestKind, PendingRequestScope, TaskLifecycle, TaskStatus, TaskSummary,
};
use openaide_app_server_protocol::task::TaskNavigationSection;
use serde_json::{json, Value};

use super::*;
use crate::client_lifecycle::Delivery;
use crate::navigation::{NavigationChange, TaskRow};
use crate::protocol_edge::outbox::ReplyRoute;
use crate::protocol_edge::{responses, GatewayOutcome};
use crate::server_requests::ServerRequestDelivery;
use crate::task_events::{CommittedTaskChange, TaskUpdate, TaskUpdateKind};

const TASK: &str = "task-1";

fn client(name: &str) -> ClientInstanceId {
    ClientInstanceId::from(name)
}

fn connection(name: &str) -> ConnectionId {
    ConnectionId::new(format!("connection-of-{name}"))
}

/// A dispatcher with these clients connected.
fn connected(clients: &[&str]) -> Dispatcher {
    let dispatcher = Dispatcher::new();
    for name in clients {
        let opening = dispatcher.attach(&client(name), &connection(name));
        reply(&dispatcher, name, "initialize", Some(opening));
        dispatcher.transfer(&connection(name), |_| ());
    }
    dispatcher
}

fn task_scope() -> SubscriptionScope {
    SubscriptionScope::Task {
        task_id: TASK.into(),
    }
}

/// Opens the Task for the client and takes the reply off its wire.
fn watch(dispatcher: &Dispatcher, name: &str) {
    let opening = dispatcher.open_watch(&client(name), &task_scope());
    reply(dispatcher, name, "subscribe", Some(opening));
    wire(dispatcher, name);
}

fn result(name: &str, id: &str) -> GatewayOutcome {
    responses::result(
        connection(name),
        id.to_string(),
        Default::default(),
        json!({}),
    )
}

fn error(name: &str, id: &str) -> GatewayOutcome {
    responses::error(
        connection(name),
        id.to_string(),
        Default::default(),
        ProtocolError {
            code: ProtocolErrorCode::InvalidRequest,
            message: "rejected".to_string(),
            recoverable: false,
            target: None,
        },
    )
}

fn complete(outcome: GatewayOutcome, opening: Option<Opening>) -> GatewayOutcome {
    match opening {
        Some(opening) => outcome.completing(opening),
        None => outcome,
    }
}

fn request_route(id: &str) -> ReplyRoute {
    ReplyRoute::Request(Value::String(id.to_string()))
}

fn reply(dispatcher: &Dispatcher, name: &str, id: &str, opening: Option<Opening>) {
    let outcome = complete(result(name, id), opening);
    assert!(dispatcher.reply(outcome, request_route(id)));
}

fn refuse(dispatcher: &Dispatcher, name: &str, id: &str, opening: Opening) {
    let outcome = error(name, id).completing(opening);
    assert!(dispatcher.reply(outcome, request_route(id)));
}

fn commit(revision: u64, row: Option<TaskRow>) -> TaskUpdate {
    TaskUpdate {
        task_id: TASK.to_string(),
        revision,
        kind: TaskUpdateKind::Changed(Box::new(CommittedTaskChange {
            changes: TaskChanges::default(),
            tool_details: Vec::new(),
            navigation: row.map(Box::new),
        })),
    }
}

fn removal(revision: u64) -> TaskUpdate {
    TaskUpdate {
        task_id: TASK.to_string(),
        revision,
        kind: TaskUpdateKind::Changed(Box::new(CommittedTaskChange {
            changes: TaskChanges {
                removed: true,
                ..TaskChanges::default()
            },
            tool_details: Vec::new(),
            navigation: None,
        })),
    }
}

fn row(task_id: &str, activity: u32) -> TaskRow {
    TaskRow::for_test(
        TaskSummary {
            task_id: task_id.into(),
            project_id: "project-1".into(),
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
        },
        None,
        Some(TaskNavigationSection::Tasks),
    )
}

fn view() -> NavigationViewParams {
    NavigationViewParams {
        section: TaskNavigationSection::Tasks,
        project_ids: None,
        history_limit: 7,
        history_limits: Vec::new(),
        open_row: None,
    }
}

/// Takes what is queued for the client, each message named by what a test asks about.
fn wire(dispatcher: &Dispatcher, name: &str) -> Vec<String> {
    dispatcher.transfer(&connection(name), |messages| {
        messages.iter().map(describe).collect()
    })
}

fn describe(message: &OutboundMessage) -> String {
    match message {
        OutboundMessage::Reply { id, .. } => format!("reply {}", id.as_str().unwrap()),
        OutboundMessage::Sync(_) => "sync".to_string(),
        OutboundMessage::ServerRequest(envelope) => format!("request {}", envelope.method),
        OutboundMessage::Event(event) => match &event.payload {
            AppServerEventPayload::TaskChanged {
                revision, changes, ..
            } if changes.removed => format!("removed {revision}"),
            AppServerEventPayload::TaskChanged { revision, .. } => format!("task {revision}"),
            AppServerEventPayload::NavigationFrame { frame } => {
                format!("rows {}", frame.groups[0].order.join(" "))
            }
            AppServerEventPayload::TaskRequestsUpdated { requests, .. } => {
                format!("requests {}", requests.len())
            }
            other => format!("{other:?}"),
        },
    }
}

#[test]
fn a_commit_is_in_every_watchers_outbox_before_the_call_returns() {
    let dispatcher = connected(&["one", "two", "elsewhere"]);
    watch(&dispatcher, "one");
    watch(&dispatcher, "two");

    dispatcher.task_updated(commit(2, None));

    assert_eq!(wire(&dispatcher, "one"), ["task 2"]);
    assert_eq!(wire(&dispatcher, "two"), ["task 2"]);
    assert!(wire(&dispatcher, "elsewhere").is_empty());
}

#[test]
fn a_commit_sends_the_task_and_then_its_sidebar_row_before_the_reply() {
    let dispatcher = connected(&["one"]);
    watch(&dispatcher, "one");
    let (opening, _) = dispatcher.open_view(&client("one"), view());
    reply(&dispatcher, "one", "navigation", Some(opening));
    wire(&dispatcher, "one");

    dispatcher.task_updated(commit(2, Some(row(TASK, 5))));
    reply(&dispatcher, "one", "set-title", None);

    assert_eq!(
        wire(&dispatcher, "one"),
        ["task 2", "rows task:task-1", "reply set-title"]
    );
}

#[test]
fn what_changes_while_a_task_is_being_opened_follows_the_reply() {
    let dispatcher = connected(&["opening", "watching"]);
    watch(&dispatcher, "watching");

    let opening = dispatcher.open_watch(&client("opening"), &task_scope());
    dispatcher.task_updated(commit(2, None));
    dispatcher.task_updated(commit(3, None));

    assert!(wire(&dispatcher, "opening").is_empty());
    assert_eq!(wire(&dispatcher, "watching"), ["task 2", "task 3"]);
    reply(&dispatcher, "opening", "subscribe", Some(opening));
    dispatcher.task_updated(commit(4, None));
    assert_eq!(
        wire(&dispatcher, "opening"),
        ["reply subscribe", "task 2", "task 3", "task 4"]
    );
}

#[test]
fn opening_one_task_does_not_hold_back_what_else_the_client_watches() {
    let dispatcher = connected(&["one"]);
    watch(&dispatcher, "one");

    let opening = dispatcher.open_watch(
        &client("one"),
        &SubscriptionScope::Task {
            task_id: "another-task".into(),
        },
    );
    dispatcher.task_updated(commit(2, None));

    assert_eq!(wire(&dispatcher, "one"), ["task 2"]);
    reply(&dispatcher, "one", "subscribe", Some(opening));
    assert_eq!(wire(&dispatcher, "one"), ["reply subscribe"]);
}

#[test]
fn what_changes_while_a_task_is_opened_twice_follows_the_last_reply() {
    let dispatcher = connected(&["one"]);

    let first = dispatcher.open_watch(&client("one"), &task_scope());
    dispatcher.task_updated(commit(2, None));
    let second = dispatcher.open_watch(&client("one"), &task_scope());
    dispatcher.task_updated(commit(3, None));
    reply(&dispatcher, "one", "first", Some(first));
    let after_first = wire(&dispatcher, "one");
    reply(&dispatcher, "one", "second", Some(second));

    assert_eq!(after_first, ["reply first"]);
    assert_eq!(
        wire(&dispatcher, "one"),
        ["reply second", "task 2", "task 3"]
    );
}

#[test]
fn a_failed_opening_leaves_nothing_watched() {
    let dispatcher = connected(&["one"]);

    let opening = dispatcher.open_watch(&client("one"), &task_scope());
    dispatcher.task_updated(commit(2, None));
    refuse(&dispatcher, "one", "subscribe", opening);
    dispatcher.task_updated(commit(3, None));

    assert_eq!(wire(&dispatcher, "one"), ["reply subscribe"]);
    assert!(!dispatcher.is_subscribed(&client("one"), &task_scope()));
}

#[test]
fn a_watch_one_of_two_openings_confirmed_stays() {
    let dispatcher = connected(&["one"]);

    let first = dispatcher.open_watch(&client("one"), &task_scope());
    let second = dispatcher.open_watch(&client("one"), &task_scope());
    reply(&dispatcher, "one", "first", Some(first));
    dispatcher.task_updated(commit(2, None));
    refuse(&dispatcher, "one", "second", second);

    assert_eq!(
        wire(&dispatcher, "one"),
        ["reply first", "reply second", "task 2"]
    );
}

#[test]
fn a_failed_reopening_keeps_the_watch_the_client_already_had() {
    let dispatcher = connected(&["one"]);
    watch(&dispatcher, "one");

    let opening = dispatcher.open_watch(&client("one"), &task_scope());
    dispatcher.task_updated(commit(2, None));
    refuse(&dispatcher, "one", "again", opening);

    assert_eq!(wire(&dispatcher, "one"), ["reply again", "task 2"]);
}

#[test]
fn closing_a_task_before_its_chat_is_sent_ends_the_watch() {
    let dispatcher = connected(&["one"]);

    let opening = dispatcher.open_watch(&client("one"), &task_scope());
    dispatcher.task_updated(commit(2, None));
    dispatcher.unsubscribe(&client("one"), &task_scope());
    reply(&dispatcher, "one", "subscribe", Some(opening));

    assert_eq!(wire(&dispatcher, "one"), ["reply subscribe"]);
}

#[test]
fn a_task_deleted_while_it_is_being_opened_is_reported_after_the_reply() {
    let dispatcher = connected(&["one"]);

    let opening = dispatcher.open_watch(&client("one"), &task_scope());
    dispatcher.task_updated(removal(2));
    reply(&dispatcher, "one", "subscribe", Some(opening));

    assert_eq!(wire(&dispatcher, "one"), ["reply subscribe", "removed 2"]);
}

#[test]
fn nothing_reaches_a_client_before_its_initialize_reply() {
    let dispatcher = connected(&["one"]);
    watch(&dispatcher, "one");
    let reconnected = ConnectionId::new("second-connection");

    let opening = dispatcher.attach(&client("one"), &reconnected);
    dispatcher.task_updated(commit(2, None));
    dispatcher.reply(
        responses::result(
            reconnected.clone(),
            "initialize".to_string(),
            Default::default(),
            json!({}),
        )
        .completing(opening),
        request_route("initialize"),
    );

    let messages: Vec<_> = dispatcher.transfer(&reconnected, |messages| {
        messages.iter().map(describe).collect()
    });
    assert_eq!(messages, ["reply initialize", "task 2"]);
}

#[test]
fn reconnecting_ends_what_the_old_connection_was_still_opening() {
    let dispatcher = connected(&["one"]);
    let opening = dispatcher.open_watch(&client("one"), &task_scope());
    let reconnected = ConnectionId::new("second-connection");

    dispatcher.attach(&client("one"), &reconnected);
    assert!(!dispatcher.is_subscribed(&client("one"), &task_scope()));
    // The old connection's reply has nobody to go to, and opens nothing on the new one.
    reply(&dispatcher, "one", "subscribe", Some(opening));
    dispatcher.task_updated(commit(2, None));

    assert!(dispatcher.queued(&reconnected).is_empty());
}

#[test]
fn a_client_that_left_is_sent_nothing() {
    let dispatcher = connected(&["one"]);
    watch(&dispatcher, "one");
    dispatcher.open_view(&client("one"), view());
    dispatcher.task_updated(commit(2, None));

    dispatcher.detach(&client("one"), "client_detached");
    dispatcher.task_updated(commit(3, Some(row(TASK, 5))));

    assert!(wire(&dispatcher, "one").is_empty());
    assert!(!dispatcher.has_tasks_view());
}

#[test]
fn a_sidebar_opened_twice_gets_only_the_changes_its_last_baseline_lacks() {
    let dispatcher = connected(&["one"]);

    let (first, _) = dispatcher.open_view(&client("one"), view());
    dispatcher.navigation_changed(NavigationChange::Task(Box::new(row("before", 1))));
    let (second, baseline) = dispatcher.open_view(&client("one"), view());
    dispatcher.navigation_changed(NavigationChange::Task(Box::new(row("after", 2))));
    reply(&dispatcher, "one", "first", Some(first));
    reply(&dispatcher, "one", "second", Some(second));

    assert_eq!(baseline.frame.groups[0].order, ["task:before"]);
    assert_eq!(
        wire(&dispatcher, "one"),
        ["reply first", "reply second", "rows task:after task:before"]
    );
}

#[test]
fn overlapping_requests_keep_their_own_notification_destination() {
    let dispatcher = connected(&["one", "two"]);
    let task = TASK.into();
    let request = |id: &str, kind| PendingRequestSnapshot {
        request_id: id.into(),
        scope: PendingRequestScope::Task {
            task_id: TASK.into(),
        },
        kind,
        title: String::new(),
        created_at: None,
        permission: None,
        question: None,
    };
    let question = request("request-1", PendingRequestKind::Question);
    let permission = request("request-2", PendingRequestKind::Permission);
    let target = |id: &str| {
        dispatcher.notification_client(
            &task,
            &crate::tasks::attention::request_attention_event_id(id),
            AppServerTime::now(),
        )
    };
    dispatcher.user_activity(&client("one"), "a".into(), AppServerTime::now());
    dispatcher.task_requests(&task, vec![question.clone()]);
    dispatcher.user_activity(&client("two"), "b".into(), AppServerTime::now());
    dispatcher.task_requests(&task, vec![question.clone(), permission]);
    assert_eq!(target("request-2").as_deref(), Some("b"));
    dispatcher.task_requests(&task, vec![question]);
    assert_eq!(target("request-1").as_deref(), Some("a"));
    dispatcher.task_requests(&task, vec![]);
    assert_eq!(target("request-1").as_deref(), Some("b"));
}

#[test]
fn an_unchanged_request_set_is_not_sent_again() {
    let dispatcher = connected(&["one"]);
    watch(&dispatcher, "one");
    let requests = vec![PendingRequestSnapshot {
        request_id: "request-1".into(),
        scope: PendingRequestScope::Task {
            task_id: TASK.into(),
        },
        kind: PendingRequestKind::Permission,
        title: "Allow?".to_string(),
        created_at: None,
        permission: None,
        question: None,
    }];

    dispatcher.task_requests(&TASK.into(), Vec::new());
    dispatcher.task_requests(&TASK.into(), requests.clone());
    dispatcher.task_requests(&TASK.into(), requests);
    dispatcher.task_requests(&TASK.into(), Vec::new());
    dispatcher.task_requests(&TASK.into(), Vec::new());

    assert_eq!(wire(&dispatcher, "one"), ["requests 1", "requests 0"]);
}

#[test]
fn a_reply_follows_the_server_requests_of_its_outcome() {
    let dispatcher = connected(&["one"]);
    let server_request = ServerRequestDelivery {
        delivery: Delivery {
            client_instance_id: client("one"),
            connection_id: connection("one"),
        },
        envelope: ServerRequestEnvelope::new(
            "server-request-1".into(),
            PendingRequestScope::Client {
                client_instance_id: client("one"),
            },
            "client/example",
            json!({}),
        ),
    };

    dispatcher.reply(
        responses::result_with_server_requests(
            connection("one"),
            "1".to_string(),
            Default::default(),
            json!({}),
            vec![server_request],
        ),
        request_route("1"),
    );

    assert_eq!(
        wire(&dispatcher, "one"),
        ["request client/example", "reply 1"]
    );
}

#[test]
fn an_answer_to_a_server_request_is_replied_to_only_when_rejected() {
    let dispatcher = connected(&["one"]);
    let route = || ReplyRoute::Rejection(Value::String("server-request-1".to_string()));

    assert!(!dispatcher.reply(result("one", "1"), route()));
    assert!(dispatcher.reply(error("one", "1"), route()));

    assert_eq!(wire(&dispatcher, "one"), ["reply server-request-1"]);
}

#[test]
fn a_notification_is_never_replied_to() {
    let dispatcher = connected(&["one"]);

    assert!(!dispatcher.reply(error("one", "1"), ReplyRoute::None));
    assert!(!dispatcher.reply(GatewayOutcome::Noop, ReplyRoute::None));

    assert!(wire(&dispatcher, "one").is_empty());
}
