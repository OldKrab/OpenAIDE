//! Requests that wait for an Agent, Git or the network, or that read a whole Chat, do so without
//! the protocol lock and take it again only to answer.

use openaide_app_server_protocol::errors::ProtocolError;
use openaide_app_server_protocol::snapshot::TaskStatus;

use super::*;
use crate::protocol_edge::off_lock::{Outside, Request, Step};
use crate::protocol_edge::outbox::{OutboundMessage, ReplyRoute};

fn connection() -> ConnectionId {
    ConnectionId::new("conn-1")
}

fn inbound(id: &str, method: &str, params: serde_json::Value) -> InboundProtocolMessage {
    request(id, method, params)
}

fn admitted(gateway: &SharedRpcGateway, message: InboundProtocolMessage) -> Outside {
    let mut guard = gateway.try_lock_for_test().expect("nobody holds the lock");
    match guard.begin_inbound(connection(), message, AppServerTime(5)) {
        Step::Outside(outside) => outside,
        Step::Done(outcome) => panic!("answered under the lock: {outcome:?}"),
    }
}

fn wire(gateway: &SharedRpcGateway) -> Vec<&'static str> {
    gateway.transfer_outbound(&connection(), |messages| {
        messages
            .into_iter()
            .map(|message| match message {
                OutboundMessage::Reply { .. } => "reply",
                OutboundMessage::Event(_) => "event",
                OutboundMessage::ServerRequest(_) => "server-request",
                OutboundMessage::Sync(_) => "sync",
            })
            .collect()
    })
}

fn gateway_with_task(task_id: &str) -> SharedRpcGateway {
    let (mut gateway, store) = gateway_with_project_context_and_store();
    let mut task = client_new_task_record(task_id, "client-1");
    task.lifecycle = crate::storage::records::TaskLifecycle::Open;
    store.write_task(&task).unwrap();
    initialize_client(&mut gateway, connection());
    SharedRpcGateway::new(gateway)
}

fn subscribe_to(task_id: &str) -> InboundProtocolMessage {
    inbound(
        "subscribe",
        STATE_SUBSCRIBE,
        json!({ "scope": { "kind": "task", "taskId": task_id } }),
    )
}

fn change(gateway: &SharedRpcGateway, task_id: &str, revision: u64) {
    gateway
        .dispatcher()
        .task_updated(committed_task_status_update(
            task_id,
            revision,
            TaskStatus::Waiting,
        ));
}

#[test]
fn a_request_that_may_wait_leaves_the_protocol_lock() {
    let worktree = json!({ "projectId": "project", "repositoryId": "repository" });
    let record = json!({ "repositoryId": "repository", "worktreeId": "worktree" });
    let with = |base: &serde_json::Value, extra: serde_json::Value| {
        let mut params = base.as_object().unwrap().clone();
        params.extend(extra.as_object().unwrap().clone());
        serde_json::Value::Object(params)
    };
    let mutation = json!({ "taskId": "task-1", "clientMutationId": "mutation-1" });
    let session = json!({ "agentId": "codex", "nativeSessionId": "session-1" });
    let message = json!({ "text": "Hello", "attachments": [] });
    let target = json!({ "kind": "task", "taskId": "task-1" });
    let cases = [
        ("state/subscribe", json!({ "scope": target })),
        (
            "task/setConfigOption",
            with(
                &mutation,
                json!({ "configId": "model", "value": { "type": "id", "value": "fast" } }),
            ),
        ),
        ("task/open", json!({ "taskId": "task-1" })),
        ("task/markRead", mutation.clone()),
        (
            "task/chatPage",
            json!({ "taskId": "task-1", "beforeCursor": "message-1", "limit": 10 }),
        ),
        (
            "task/composerHistory",
            json!({ "scope": { "kind": "task", "taskId": "task-1" } }),
        ),
        (
            "task/acquire",
            json!({ "projectId": "project", "agentId": "codex" }),
        ),
        (
            "task/acquireInWorktree",
            json!({ "projectId": "project", "agentId": "codex", "worktreeId": "worktree" }),
        ),
        ("task/send", with(&mutation, json!({ "message": message }))),
        (
            "task/queueAppend",
            with(&mutation, json!({ "message": message })),
        ),
        (
            "task/queueTake",
            with(
                &mutation,
                json!({ "queuedMessageId": "q", "queueRevision": 1 }),
            ),
        ),
        (
            "task/queueMove",
            with(
                &mutation,
                json!({ "queuedMessageId": "q", "queueRevision": 1, "targetIndex": 0 }),
            ),
        ),
        (
            "task/archiveOlder",
            json!({ "cutoff": target, "preview": true }),
        ),
        ("support/recoverStuckSessions", json!({})),
        (
            "agent/authenticate",
            json!({ "agentId": "codex", "methodId": "browser" }),
        ),
        (
            "agent/updateCustomMetadata",
            json!({ "agentId": "custom", "label": "Agent", "icon": "bot", "enabled": true }),
        ),
        (
            "agent/listSessions",
            json!({ "agentId": "codex", "projectId": "project" }),
        ),
        ("task/cancel", mutation.clone()),
        ("task/archive", mutation.clone()),
        ("task/release", mutation.clone()),
        ("task/reloadNativeSession", mutation.clone()),
        ("task/adoptNativeSession", session.clone()),
        (
            "task/queueRemove",
            with(
                &mutation,
                json!({ "queuedMessageId": "q", "queueRevision": 1 }),
            ),
        ),
        (
            "task/queueResume",
            with(&mutation, json!({ "queueRevision": 1 })),
        ),
        ("nativeSession/archive", session.clone()),
        ("nativeSession/restore", session.clone()),
        (
            "nativeSession/setTitle",
            with(&session, json!({ "title": "Title" })),
        ),
        (
            "nativeSession/setPinned",
            with(&session, json!({ "pinned": true })),
        ),
        ("nativeSession/delete", json!({ "target": target })),
        ("nativeSession/fork", json!({ "source": target })),
        ("settings/resetTaskHistory", json!({})),
        ("agent/probe", json!({ "agentId": "codex" })),
        ("agent/checkForUpdates", json!({ "agentId": "codex" })),
        ("agent/refreshAccountLimits", json!({ "agentId": "codex" })),
        (
            "agent/setEnabled",
            json!({ "agentId": "codex", "enabled": false }),
        ),
        ("agent/logout", json!({ "agentId": "codex" })),
        ("worktree/refresh", worktree.clone()),
        ("worktree/remove", record.clone()),
        ("worktree/removalPreflight", record.clone()),
        ("worktree/linkedTasks", record.clone()),
        ("worktree/resolveFolder", record.clone()),
        ("worktree/rename", with(&record, json!({ "name": "Name" }))),
        ("taskNavigation/search", json!({ "text": "text" })),
        ("devices/relayPeople", json!({})),
    ];
    let mut answered_under_the_lock = Vec::new();
    for (method, params) in cases {
        let mut gateway = initialized_gateway("client-1", connection().as_str());
        let message = inbound("1", method, params);
        if let Step::Done(outcome) = gateway.begin_inbound(connection(), message, AppServerTime(2))
        {
            answered_under_the_lock.push((method, outcome));
        }
    }
    assert!(
        answered_under_the_lock.is_empty(),
        "{answered_under_the_lock:#?}"
    );
}

#[test]
fn a_task_is_opened_without_the_protocol_lock_and_what_changes_meanwhile_follows_its_reply() {
    let gateway = gateway_with_task("task-1");
    let message = subscribe_to("task-1");
    let route = ReplyRoute::for_message(&message);

    let opening = admitted(&gateway, message);
    // The Chat is still to be read. Everybody else is served, and a change of the Task is kept.
    response_value(gateway.handle_inbound(
        ConnectionId::new("conn-2"),
        request("init", CLIENT_INITIALIZE, init_params("client-2")),
        AppServerTime(6),
    ));
    change(&gateway, "task-1", 2);
    assert!(!wire(&gateway).contains(&"event"));

    let returned = opening.run();
    let (outcome, connected) = gateway.try_lock_for_test().unwrap().finish(returned);
    gateway.dispatcher().reply(outcome, route);

    assert!(connected);
    assert_eq!(wire(&gateway), ["reply", "event"]);
}

#[test]
fn an_opening_whose_read_panics_does_not_keep_the_tasks_changes() {
    let gateway = gateway_with_task("task-1");
    response_value(gateway.handle_inbound(connection(), subscribe_to("task-1"), AppServerTime(2)));
    wire(&gateway);

    let scope = SubscriptionScope::Task {
        task_id: TaskId::from("task-1"),
    };
    let opening = {
        let guard = gateway.try_lock_for_test().unwrap();
        let opening = guard
            .dispatcher
            .open_watch(&ClientInstanceId::from("client-1"), &scope);
        guard
            .outside_prepared(
                asked("opening"),
                |_| -> Result<(), ProtocolError> { panic!("unreadable Chat") },
                |_, _, _| (),
            )
            .completing(gateway.dispatcher(), opening)
    };
    change(&gateway, "task-1", 2);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| opening.run()));

    assert!(panicked.is_err());
    // The change made meanwhile and the ones after it reach the client that still watches.
    change(&gateway, "task-1", 3);
    assert_eq!(wire(&gateway), ["event", "event"]);
}

fn asked(id: &str) -> Request {
    Request {
        connection_id: connection(),
        id: id.to_string(),
        method: "test/wait".to_string(),
        meta: RequestMeta::default(),
    }
}

#[test]
fn a_client_that_left_meanwhile_is_not_answered_but_its_change_is_published() {
    let mut gateway = initialized_gateway("client-1", connection().as_str());
    let published = Arc::new(AtomicUsize::new(0));
    let counted = published.clone();
    let outside = gateway.outside_prepared(
        asked("change"),
        |_| Ok(json!({ "changed": true })),
        move |_, client, _| {
            assert_eq!(client.as_str(), "client-1");
            counted.fetch_add(1, Ordering::SeqCst);
        },
    );
    response_value(gateway.handle_inbound(
        connection(),
        request("detach", CLIENT_DETACH, json!({})),
        AppServerTime(3),
    ));

    let (outcome, connected) = gateway.finish(outside.run());

    assert!(!connected);
    assert_eq!(
        response_error(outcome).error.code,
        ProtocolErrorCode::NotInitialized
    );
    assert_eq!(published.load(Ordering::SeqCst), 1);
}
