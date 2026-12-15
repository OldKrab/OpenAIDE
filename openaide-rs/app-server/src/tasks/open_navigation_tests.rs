//! `task/open` and the sidebar's zones (ADR-0089): the open holds the Project of a Task that
//! needed the user before it marks the Task read, so reading it does not move the Project.

use std::sync::Arc;

use openaide_app_server_protocol::ids::{ClientInstanceId, ProjectId, TaskId};
use openaide_app_server_protocol::navigation::{NavigationFrame, NavigationViewParams};
use openaide_app_server_protocol::task::{TaskNavigationSection, TaskOpenParams};

use super::retention_tests::task_record;
use crate::agent::registry::AgentRegistry;
use crate::attachment_runtime::AttachmentOwner;
use crate::dispatcher::Dispatcher;
use crate::projects::StorageProjectResolver;
use crate::storage::Store;
use crate::task_events::TaskUpdateNotifier;
use crate::tasks::product_api::TaskProductApi;

fn user_message(at: &str) -> crate::protocol::model::ChatMessage {
    crate::protocol::model::ChatMessage {
        cursor: "cursor-1".to_string(),
        identity: "user-1".to_string(),
        message_type: "user".to_string(),
        message_id: "user-1".to_string(),
        message: crate::protocol::model::NormalizedMessage::User {
            id: "user-1".to_string(),
            text: "hello".to_string(),
            created_at: at.to_string(),
            attachments: Vec::new(),
        },
        timing: Default::default(),
    }
}

fn view() -> NavigationViewParams {
    NavigationViewParams {
        section: TaskNavigationSection::Tasks,
        project_ids: None,
        history_limit: 3,
        history_limits: Vec::new(),
        open_row: None,
    }
}

fn baseline(dispatcher: &Dispatcher, client: &ClientInstanceId) -> NavigationFrame {
    dispatcher.open_view(client, view()).1.frame
}

fn rows_of(frame: &NavigationFrame, project_id: &ProjectId) -> Vec<String> {
    frame
        .groups
        .iter()
        .find(|group| &group.project_id == project_id)
        .map(|group| group.order.clone())
        .unwrap_or_default()
}

#[test]
fn opening_an_unread_task_keeps_its_project_in_the_top_zone_after_it_is_read() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path().join("state")).unwrap();
    for (task_id, folder, activity, unread) in [
        ("idle", "app", "2026-01-02T00:00:00Z", false),
        // A day older, so it is not part of the latest stretch of work of `read-me`.
        ("idle-too", "other", "2025-12-31T00:00:00Z", false),
        ("read-me", "other", "2026-01-01T00:00:00Z", true),
    ] {
        let workspace = root.path().join(folder);
        std::fs::create_dir_all(&workspace).unwrap();
        let mut task = task_record(task_id, &workspace.to_string_lossy(), activity.to_string());
        task.agent_session_id = None;
        store.write_task(&task).unwrap();
        // Navigation lists only a Task somebody wrote to.
        store
            .append_message(task_id, user_message(activity))
            .unwrap();
        let mut task = store.read_task(task_id).unwrap();
        task.message_history_version = store.message_history_version(task_id).unwrap();
        task.unread = unread;
        store.write_task(&task).unwrap();
    }
    let dispatcher = Dispatcher::new();
    dispatcher.load_task_rows(&store).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::to_dispatcher(dispatcher.clone()),
    )
    .unwrap();
    let reader = AttachmentOwner::test_client_instance_id();
    let before = baseline(&dispatcher, &reader);
    let other = before.group_order.clone().unwrap()[0].clone();
    assert_eq!(rows_of(&before, &other), vec!["task:read-me"]);

    api.open_for_test(TaskOpenParams {
        task_id: TaskId::from("read-me"),
    })
    .unwrap();

    assert!(!store.read_task("read-me").unwrap().unread);
    let reading = baseline(&dispatcher, &reader);
    assert_eq!(reading.group_order.as_ref().unwrap()[0], other);
    assert_eq!(rows_of(&reading, &other), vec!["task:read-me"]);
    // A client that did not open it sees the Project move down with its history rows.
    let elsewhere = baseline(&dispatcher, &ClientInstanceId::from("client-2"));
    assert_eq!(elsewhere.group_order.as_ref().unwrap()[1], other);
    assert_eq!(
        rows_of(&elsewhere, &other),
        vec!["task:read-me", "task:idle-too"]
    );
}
