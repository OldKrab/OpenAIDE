use std::sync::Arc;
use std::{
    collections::HashMap,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

use tempfile::TempDir;

use super::{journal_path, TaskJournalStore};
use crate::protocol::model::{IsolationKind, TaskStatus};
use crate::storage::records::{
    MessageMeta, TaskConfigMutationState, TaskLifecycle, TaskPreparationRecord, TaskRecord,
};
use crate::storage::task_journal::artifact;
use crate::storage::task_journal::frame::{FaultInjector, FaultPoint, FramedRecord, JournalKind};
use crate::storage::task_journal::model::{JournalFrame, TaskOperation};
use crate::storage::task_journal::{TaskProjection, TaskWrite};

#[path = "artifact_pack_tests.rs"]
mod artifact_pack;
#[path = "chat_numbering_tests.rs"]
mod chat_numbering;
#[path = "crash_recovery_tests.rs"]
mod crash_recovery;

#[derive(serde::Deserialize, serde::Serialize)]
struct LegacyJournalFrame {
    format_version: u16,
    sequence: u64,
    operations: serde_json::Value,
}

impl FramedRecord for LegacyJournalFrame {
    fn format_version(&self) -> u16 {
        self.format_version
    }

    fn sequence(&self) -> u64 {
        self.sequence
    }
}

#[test]
fn worker_panic_resolves_receipt_and_emits_the_sole_root_fatal_signal() {
    let root = TempDir::new().expect("create state root");
    let faults = Arc::new(FaultInjector::armed(
        JournalKind::Task,
        FaultPoint::WorkerDispatch,
    ));
    let (store, _commits) =
        TaskJournalStore::open_with_faults(root.path().to_path_buf(), faults.clone())
            .expect("open store");
    let fatal_events = store.take_fatal_events();

    let receipt = store
        .submit(TaskWrite::barrier("task_1"))
        .expect("admit work before injected worker failure");
    let error = receipt
        .wait()
        .expect_err("worker death must fail its receipt");
    assert!(error.to_string().contains("worker stopped before commit"));
    assert!(!faults.pending(), "worker fault was not reached");

    let fatal = fatal_events
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("process supervisor receives root-wide failure");
    assert_eq!(fatal.reason, "worker_panicked");
    assert!(
        store.submit(TaskWrite::barrier("task_2")).is_err(),
        "dead worker must reject new admission"
    );
    assert!(
        fatal_events
            .recv_timeout(crate::test_sync::ABSENCE_WINDOW)
            .is_err(),
        "one worker death emits exactly one fatal signal"
    );
}

#[test]
fn quarantine_write_failure_stops_the_root_instead_of_being_ignored() {
    let root = TempDir::new().expect("create state root");
    create_setup_task(root.path());
    let faults = Arc::new(FaultInjector::armed(
        JournalKind::Task,
        FaultPoint::FileSync,
    ));
    let (store, _commits) = TaskJournalStore::open_with_faults(root.path().to_path_buf(), faults)
        .expect("open faulted store");
    let fatal_events = store.take_fatal_events();
    // Cross the lazy Task-detail seam before sabotaging the already-open
    // quarantine marker; this test targets failure after an uncertain write.
    store.load("task_1").expect("hydrate setup Task");
    let status = root
        .path()
        .join("task-store-v1/tasks/task_1/storage.quarantined");
    std::fs::remove_file(&status).unwrap();
    std::fs::create_dir(&status).unwrap();
    let mut replacement = task_projection("task_1").task;
    replacement.updated_at = "2026-07-21T00:00:00Z".to_string();

    store
        .submit(TaskWrite::barrier_replace_task(replacement))
        .unwrap()
        .wait()
        .expect_err("uncertain commit must fail");
    assert_eq!(
        fatal_events
            .recv_timeout(crate::test_sync::WATCHDOG)
            .unwrap()
            .reason,
        "worker_panicked"
    );
}

#[test]
fn legacy_quarantine_marker_remains_fail_closed() {
    let root = TempDir::new().expect("create state root");
    create_setup_task(root.path());
    std::fs::write(
        root.path()
            .join("task-store-v1/tasks/task_1/storage.quarantined"),
        b"durability_failure\n",
    )
    .unwrap();

    let (store, _commits) =
        TaskJournalStore::open(root.path().to_path_buf()).expect("open quarantined store");
    assert!(store.load("task_1").is_err());
    store.shutdown().unwrap();
}

#[test]
fn task_catalog_lists_metadata_without_replaying_corrupt_chat_history() {
    let root = TempDir::new().expect("create state root");
    create_setup_task(root.path());
    let (store, _commits) =
        TaskJournalStore::open(root.path().to_path_buf()).expect("reopen setup store");
    let mut projection = store.load("task_1").expect("load setup Task");
    projection
        .messages
        .push(crate::storage::records::StoredMessage {
            sequence: 1,
            chat: crate::protocol::model::ChatMessage {
                cursor: "1".to_string(),
                identity: "message_1".to_string(),
                message_type: "agent_message".to_string(),
                message_id: "message_1".to_string(),
                message: crate::protocol::model::NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "message_1".to_string(),
                    role: crate::protocol::model::AgentMessageRole::Agent,
                    parts: vec![crate::protocol::model::AgentMessagePart::Text {
                        text: "durable chat".to_string(),
                    }],
                    created_at: "2026-07-20T00:00:00Z".to_string(),
                },
                timing: Default::default(),
            },
        });
    projection.message_meta.message_count = 1;
    projection.message_meta.version = 1;
    store
        .submit(TaskWrite::barrier_replace_projection(
            projection,
            Vec::new(),
        ))
        .unwrap()
        .wait()
        .unwrap();
    store.shutdown().unwrap();
    corrupt_first_frame_payload(&root.path().join("task-store-v1/tasks/task_1/chat.log"));

    let (store, _commits) =
        TaskJournalStore::open(root.path().to_path_buf()).expect("open catalog-backed store");

    let listed = store.list_task_records();
    assert_eq!(
        listed.len(),
        1,
        "Task metadata remains available to Navigation"
    );
    assert_eq!(listed[0].task_id, "task_1");
    assert!(
        store.load("task_1").is_err(),
        "opening the Task must surface its corrupt Chat history"
    );
    store.shutdown().expect("close catalog-backed store");
}

#[test]
fn legacy_task_is_migrated_only_when_its_chat_is_opened() {
    let root = TempDir::new().expect("create state root");
    let task_dir = root.path().join("task-store-v1/tasks/task_legacy");
    std::fs::create_dir_all(&task_dir).unwrap();
    let projection = task_projection("task_legacy");
    let frame = JournalFrame {
        format_version: 1,
        schema_version: super::super::split::CHAT_SCHEMA_VERSION,
        sequence: 1,
        operations: vec![TaskOperation::Create {
            projection: Box::new(projection.clone()),
        }],
    };
    crate::storage::task_journal::frame::create(&task_dir.join("task.journal"), &frame).unwrap();
    crate::storage::task_journal::catalog::publish(&task_dir, &projection.task).unwrap();

    let (store, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    assert!(task_dir.join("task.journal").is_file());
    assert!(!task_dir.join("task.json").exists());
    assert_eq!(store.list_task_records()[0].task_id, "task_legacy");

    assert_eq!(
        store.load("task_legacy").unwrap().task.task_id,
        "task_legacy"
    );
    assert!(task_dir.join("task.json").is_file());
    assert!(task_dir.join("chat.log").is_file());
    assert!(!task_dir.join("task.journal").exists());
    assert!(!task_dir.join("task.catalog.json").exists());
    store.shutdown().unwrap();
}

#[test]
fn pre_upgrade_subagent_activity_without_events_still_opens() {
    let root = TempDir::new().expect("create state root");
    let task_dir = root.path().join("task-store-v1/tasks/task_legacy_subagent");
    std::fs::create_dir_all(&task_dir).unwrap();
    let mut projection = task_projection("task_legacy_subagent");
    projection
        .messages
        .push(crate::storage::records::StoredMessage {
            sequence: 1,
            chat: crate::protocol::model::ChatMessage {
                cursor: "1".to_string(),
                identity: "subagent:thread_1".to_string(),
                message_type: "activity".to_string(),
                message_id: "subagent:thread_1".to_string(),
                message: crate::protocol::model::NormalizedMessage::Activity {
                    id: "subagent:thread_1".to_string(),
                    title: "status check".to_string(),
                    status: crate::protocol::model::ActivityStatus::Running,
                    created_at: "2026-07-28T00:00:00Z".to_string(),
                    collapsed: true,
                    steps: vec![crate::protocol::model::ActivityStep::Subagent {
                        subagent_id: None,
                        tool_call_id: None,
                        title: None,
                        thread_id: None,
                        raw_path: None,
                        activity: None,
                        name: "status_check".to_string(),
                        path: vec!["status_check".to_string()],
                        status: crate::protocol::model::ActivityStatus::Running,
                        events: vec![crate::protocol::model::SubagentActivity::Delegated],
                    }],
                },
                timing: Default::default(),
            },
        });
    projection.message_meta.message_count = 1;
    projection.message_meta.version = 1;
    let current = JournalFrame {
        format_version: 1,
        schema_version: super::super::split::CHAT_SCHEMA_VERSION,
        sequence: 1,
        operations: vec![TaskOperation::Create {
            projection: Box::new(projection),
        }],
    };
    let mut persisted = serde_json::to_value(current).unwrap();
    persisted
        .pointer_mut("/operations/0/projection/messages/0/chat/message/steps/0")
        .and_then(serde_json::Value::as_object_mut)
        .expect("subagent step")
        .remove("events");
    let legacy: LegacyJournalFrame = serde_json::from_value(persisted).unwrap();
    crate::storage::task_journal::frame::create(&task_dir.join("task.journal"), &legacy).unwrap();

    let (store, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    let loaded = store
        .load("task_legacy_subagent")
        .expect("pre-upgrade Task remains openable");
    let crate::protocol::model::NormalizedMessage::Activity { steps, .. } =
        &loaded.messages[0].chat.message
    else {
        panic!("expected activity");
    };
    assert!(matches!(
        &steps[0],
        crate::protocol::model::ActivityStep::Subagent {
            subagent_id: None,
            events,
            ..
        } if events == &[crate::protocol::model::SubagentActivity::Delegated]
    ));
    store.shutdown().unwrap();
}

#[test]
fn released_tool_presentation_snapshot_migrates_when_task_opens() {
    let root = TempDir::new().expect("create state root");
    let (store, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    let mut projection = task_projection("task_legacy_presentation");
    projection
        .messages
        .push(crate::storage::records::StoredMessage {
            sequence: 1,
            chat: crate::protocol::model::ChatMessage {
                cursor: "1".to_string(),
                identity: "tool:read".to_string(),
                message_type: "activity".to_string(),
                message_id: "tool:read".to_string(),
                message: crate::protocol::model::NormalizedMessage::Activity {
                    id: "tool:read".to_string(),
                    title: "Read preview.png".to_string(),
                    status: crate::protocol::model::ActivityStatus::Completed,
                    created_at: "2026-07-29T00:00:00Z".to_string(),
                    collapsed: true,
                    steps: vec![crate::protocol::model::ActivityStep::Tool {
                        background_outcome: None,
                        tool_call_id: Some("read".to_string()),
                        name: "read".to_string(),
                        status: crate::protocol::model::ActivityStatus::Completed,
                        presentation: Some(crate::protocol::model::ToolPresentation::single(
                            crate::protocol::model::ToolPresentationKind::Read,
                            vec!["preview.png".to_string()],
                        )),
                        description: None,
                        input_summary: Some("preview.png".to_string()),
                        output_preview: None,
                        detail_artifact_id: None,
                        details: None,
                        permission_outcomes: Vec::new(),
                        pending: false,
                    }],
                },
                timing: Default::default(),
            },
        });
    projection.message_meta.message_count = 1;
    projection.message_meta.version = 1;
    store
        .submit(TaskWrite::barrier_create(projection))
        .unwrap()
        .wait()
        .unwrap();
    store.shutdown().unwrap();

    let snapshot_path = super::super::generation_layout::test_support::downgrade(
        &root
            .path()
            .join("task-store-v1/tasks/task_legacy_presentation"),
    )
    .snapshot;
    let mut released: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&snapshot_path).unwrap()).unwrap();
    released["schemaVersion"] = serde_json::json!(1);
    *released
        .pointer_mut("/messages/0/chat/message/steps/0/presentation")
        .expect("stored Tool presentation") = released_tool_presentation_v1();
    std::fs::write(&snapshot_path, serde_json::to_vec(&released).unwrap()).unwrap();

    let (store, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    let loaded = store
        .load("task_legacy_presentation")
        .expect("released Task presentation migrates");
    let crate::protocol::model::NormalizedMessage::Activity { steps, .. } =
        &loaded.messages[0].chat.message
    else {
        panic!("expected activity");
    };
    let crate::protocol::model::ActivityStep::Tool {
        presentation: Some(presentation),
        ..
    } = &steps[0]
    else {
        panic!("expected Tool presentation");
    };
    assert_eq!(
        presentation.actions,
        vec![crate::protocol::model::ToolPresentationAction::Read {
            subjects: vec!["preview.png".to_string()],
        }]
    );
    let migrated = super::super::generation_layout::test_support::log_snapshot_json(
        snapshot_path.parent().unwrap(),
    );
    assert_eq!(
        migrated["schemaVersion"],
        serde_json::json!(super::super::split::CHAT_SCHEMA_VERSION)
    );
    assert_eq!(
        migrated.pointer("/messages/0/chat/message/steps/0/presentation"),
        Some(&serde_json::json!({
            "actions": [{
                "kind": "read",
                "subjects": ["preview.png"]
            }]
        }))
    );
    store.shutdown().unwrap();
}

#[test]
fn released_search_presentation_snapshot_migrates_when_task_opens() {
    let root = TempDir::new().expect("create state root");
    let (store, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    let mut projection = task_projection("task_legacy_search_presentation");
    projection
        .messages
        .push(crate::storage::records::StoredMessage {
            sequence: 1,
            chat: crate::protocol::model::ChatMessage {
                cursor: "1".to_string(),
                identity: "tool:search".to_string(),
                message_type: "activity".to_string(),
                message_id: "tool:search".to_string(),
                message: crate::protocol::model::NormalizedMessage::Activity {
                    id: "tool:search".to_string(),
                    title: "Search storage".to_string(),
                    status: crate::protocol::model::ActivityStatus::Completed,
                    created_at: "2026-07-29T00:00:00Z".to_string(),
                    collapsed: true,
                    steps: vec![crate::protocol::model::ActivityStep::Tool {
                        background_outcome: None,
                        tool_call_id: Some("search".to_string()),
                        name: "search".to_string(),
                        status: crate::protocol::model::ActivityStatus::Completed,
                        presentation: Some(crate::protocol::model::ToolPresentation {
                            actions: vec![crate::protocol::model::ToolPresentationAction::Search {
                                query: "FramedRecord".to_string(),
                                scopes: vec!["openaide-rs/app-server/src/storage".to_string()],
                                target: crate::protocol::model::ToolSearchTarget::Contents,
                            }],
                        }),
                        description: None,
                        input_summary: Some("FramedRecord".to_string()),
                        output_preview: None,
                        detail_artifact_id: None,
                        details: None,
                        permission_outcomes: Vec::new(),
                        pending: false,
                    }],
                },
                timing: Default::default(),
            },
        });
    projection.message_meta.message_count = 1;
    projection.message_meta.version = 1;
    store
        .submit(TaskWrite::barrier_create(projection))
        .unwrap()
        .wait()
        .unwrap();
    store.shutdown().unwrap();

    let snapshot_path = super::super::generation_layout::test_support::downgrade(
        &root
            .path()
            .join("task-store-v1/tasks/task_legacy_search_presentation"),
    )
    .snapshot;
    let mut released: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&snapshot_path).unwrap()).unwrap();
    released["schemaVersion"] = serde_json::json!(1);
    *released
        .pointer_mut("/messages/0/chat/message/steps/0/presentation")
        .expect("stored Tool presentation") = released_search_presentation_v1();
    std::fs::write(&snapshot_path, serde_json::to_vec(&released).unwrap()).unwrap();

    let (store, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    let loaded = store
        .load("task_legacy_search_presentation")
        .expect("released search presentation migrates");
    let crate::protocol::model::NormalizedMessage::Activity { steps, .. } =
        &loaded.messages[0].chat.message
    else {
        panic!("expected activity");
    };
    let crate::protocol::model::ActivityStep::Tool {
        presentation: Some(presentation),
        ..
    } = &steps[0]
    else {
        panic!("expected Tool presentation");
    };
    assert_eq!(
        presentation.actions,
        vec![crate::protocol::model::ToolPresentationAction::Search {
            query: "FramedRecord in openaide-rs/app-server/src/storage".to_string(),
            scopes: Vec::new(),
            target: crate::protocol::model::ToolSearchTarget::Contents,
        }]
    );
    store.shutdown().unwrap();
}

#[test]
fn released_tool_presentation_journal_migrates_when_task_opens() {
    let root = TempDir::new().expect("create state root");
    let task_dir = root
        .path()
        .join("task-store-v1/tasks/task_legacy_presentation_journal");
    std::fs::create_dir_all(&task_dir).unwrap();
    let mut projection = task_projection("task_legacy_presentation_journal");
    projection
        .messages
        .push(crate::storage::records::StoredMessage {
            sequence: 1,
            chat: crate::protocol::model::ChatMessage {
                cursor: "1".to_string(),
                identity: "tool:read".to_string(),
                message_type: "activity".to_string(),
                message_id: "tool:read".to_string(),
                message: crate::protocol::model::NormalizedMessage::Activity {
                    id: "tool:read".to_string(),
                    title: "Read preview.png".to_string(),
                    status: crate::protocol::model::ActivityStatus::Completed,
                    created_at: "2026-07-29T00:00:00Z".to_string(),
                    collapsed: true,
                    steps: vec![crate::protocol::model::ActivityStep::Tool {
                        background_outcome: None,
                        tool_call_id: Some("read".to_string()),
                        name: "read".to_string(),
                        status: crate::protocol::model::ActivityStatus::Completed,
                        presentation: Some(crate::protocol::model::ToolPresentation::single(
                            crate::protocol::model::ToolPresentationKind::Read,
                            vec!["preview.png".to_string()],
                        )),
                        description: None,
                        input_summary: Some("preview.png".to_string()),
                        output_preview: None,
                        detail_artifact_id: None,
                        details: None,
                        permission_outcomes: Vec::new(),
                        pending: false,
                    }],
                },
                timing: Default::default(),
            },
        });
    projection.message_meta.message_count = 1;
    projection.message_meta.version = 1;
    let current = JournalFrame {
        format_version: 1,
        schema_version: super::super::split::CHAT_SCHEMA_VERSION,
        sequence: 1,
        operations: vec![TaskOperation::Create {
            projection: Box::new(projection.clone()),
        }],
    };
    let mut released = serde_json::to_value(current).unwrap();
    *released
        .pointer_mut("/operations/0/projection/messages/0/chat/message/steps/0/presentation")
        .expect("stored Tool presentation") = released_tool_presentation_v1();
    let released: LegacyJournalFrame = serde_json::from_value(released).unwrap();
    crate::storage::task_journal::frame::create(&task_dir.join("task.journal"), &released).unwrap();
    crate::storage::task_journal::catalog::publish(&task_dir, &projection.task).unwrap();

    let (store, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    let loaded = store
        .load("task_legacy_presentation_journal")
        .expect("released Task journal presentation migrates");
    let crate::protocol::model::NormalizedMessage::Activity { steps, .. } =
        &loaded.messages[0].chat.message
    else {
        panic!("expected activity");
    };
    let crate::protocol::model::ActivityStep::Tool {
        presentation: Some(presentation),
        ..
    } = &steps[0]
    else {
        panic!("expected Tool presentation");
    };
    assert_eq!(
        presentation.actions,
        vec![crate::protocol::model::ToolPresentationAction::Read {
            subjects: vec!["preview.png".to_string()],
        }]
    );
    assert!(!task_dir.join("task.journal").exists());
    let migrated = super::super::generation_layout::test_support::log_snapshot_json(&task_dir);
    assert_eq!(
        migrated["schemaVersion"],
        serde_json::json!(super::super::split::CHAT_SCHEMA_VERSION)
    );
    store.shutdown().unwrap();
}

#[test]
fn task_with_view_presentation_still_opens() {
    let root = TempDir::new().expect("create state root");
    let task_dir = root.path().join("task-store-v1/tasks/task_newer_view");
    std::fs::create_dir_all(&task_dir).unwrap();
    let mut projection = task_projection("task_newer_view");
    projection
        .messages
        .push(crate::storage::records::StoredMessage {
            sequence: 1,
            chat: crate::protocol::model::ChatMessage {
                cursor: "1".to_string(),
                identity: "tool:view_image".to_string(),
                message_type: "activity".to_string(),
                message_id: "tool:view_image".to_string(),
                message: crate::protocol::model::NormalizedMessage::Activity {
                    id: "tool:view_image".to_string(),
                    title: "View image".to_string(),
                    status: crate::protocol::model::ActivityStatus::Completed,
                    created_at: "2026-07-28T00:00:00Z".to_string(),
                    collapsed: true,
                    steps: vec![crate::protocol::model::ActivityStep::Tool {
                        background_outcome: None,
                        tool_call_id: Some("view_image".to_string()),
                        name: "read".to_string(),
                        status: crate::protocol::model::ActivityStatus::Completed,
                        presentation: Some(crate::protocol::model::ToolPresentation::single(
                            crate::protocol::model::ToolPresentationKind::Read,
                            vec!["preview.png".to_string()],
                        )),
                        description: None,
                        input_summary: Some("preview.png".to_string()),
                        output_preview: None,
                        detail_artifact_id: None,
                        details: None,
                        permission_outcomes: Vec::new(),
                        pending: false,
                    }],
                },
                timing: Default::default(),
            },
        });
    projection.message_meta.message_count = 1;
    projection.message_meta.version = 1;
    let current = JournalFrame {
        format_version: 1,
        schema_version: super::super::split::CHAT_SCHEMA_VERSION,
        sequence: 1,
        operations: vec![TaskOperation::Create {
            projection: Box::new(projection),
        }],
    };
    let mut persisted = serde_json::to_value(current).unwrap();
    *persisted
        .pointer_mut(
            "/operations/0/projection/messages/0/chat/message/steps/0/presentation/actions/0/kind",
        )
        .expect("presentation kind") = serde_json::Value::String("view".to_string());
    let newer: LegacyJournalFrame = serde_json::from_value(persisted).unwrap();
    crate::storage::task_journal::frame::create(&task_dir.join("task.journal"), &newer).unwrap();

    let (store, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    let loaded = store
        .load("task_newer_view")
        .expect("Task written by a newer presentation build remains openable");
    let crate::protocol::model::NormalizedMessage::Activity { steps, .. } =
        &loaded.messages[0].chat.message
    else {
        panic!("expected activity");
    };
    let crate::protocol::model::ActivityStep::Tool {
        presentation: Some(presentation),
        ..
    } = &steps[0]
    else {
        panic!("expected tool presentation");
    };
    assert_eq!(
        presentation.actions[0].kind(),
        crate::protocol::model::ToolPresentationKind::View
    );
    store.shutdown().unwrap();
}

#[test]
fn corrupt_split_metadata_does_not_prevent_other_tasks_from_opening() {
    let root = TempDir::new().expect("create state root");
    let (store, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    for task_id in ["task_healthy", "task_damaged"] {
        store
            .submit(TaskWrite::barrier_create(task_projection(task_id)))
            .unwrap()
            .wait()
            .unwrap();
    }
    store.shutdown().unwrap();
    std::fs::write(
        root.path()
            .join("task-store-v1/tasks/task_damaged/task.json"),
        b"not json",
    )
    .unwrap();

    let (reopened, _commits) = TaskJournalStore::open(root.path().to_path_buf())
        .expect("one damaged Task must not stop the storage root");
    let listed = reopened.list_task_records();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].task_id, "task_healthy");
    assert_eq!(
        reopened.load("task_healthy").unwrap().task.task_id,
        "task_healthy"
    );
    reopened.shutdown().unwrap();
}

#[test]
fn purging_a_tombstoned_task_reclaims_its_directory_and_catalog_entry() {
    let root = TempDir::new().expect("create state root");
    let task_id = "task_retention_purge";
    let (store, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    let mut projection = task_projection(task_id);
    projection.task.tombstoned = true;
    store
        .submit(TaskWrite::barrier_create(projection))
        .unwrap()
        .wait()
        .unwrap();
    let task_dir = root.path().join("task-store-v1/tasks").join(task_id);
    assert!(task_dir.is_dir());

    store.purge_tombstoned_task(task_id).unwrap();

    assert!(!task_dir.exists());
    assert!(matches!(
        store.load(task_id),
        Err(crate::protocol::errors::RuntimeError::TaskNotFound(_))
    ));
    assert!(store
        .list_task_records()
        .iter()
        .all(|task| task.task_id != task_id));
    store.shutdown().unwrap();

    let (reopened, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    assert!(matches!(
        reopened.load(task_id),
        Err(crate::protocol::errors::RuntimeError::TaskNotFound(_))
    ));
    reopened.shutdown().unwrap();
}

#[test]
fn tool_artifact_tail_is_reconciled_only_when_the_detail_is_loaded() {
    let root = TempDir::new().expect("create state root");
    let tasks_root = root.path().join("task-store-v1/tasks");
    let (setup, _commits) =
        TaskJournalStore::open(root.path().to_path_buf()).expect("open setup store");
    setup
        .submit(TaskWrite::barrier_create(task_projection("task_1")))
        .unwrap()
        .wait()
        .unwrap();
    setup.submit(terminal_write()).unwrap().wait().unwrap();
    setup.shutdown().unwrap();
    artifact::prepare(
        &tasks_root,
        "task_1",
        "artifact_1",
        1,
        vec![
            crate::storage::task_journal::model::ArtifactOperation::AppendTerminal {
                terminal_id: "terminal_1".to_string(),
                data: "-orphan".to_string(),
            },
        ],
    )
    .expect("append crash-orphaned artifact frame");
    let artifact_path = tasks_root.join("task_1/artifacts/artifact_1.journal");
    let orphaned_len = std::fs::metadata(&artifact_path).unwrap().len();

    let (store, _commits) =
        TaskJournalStore::open(root.path().to_path_buf()).expect("open lazy store");
    assert_eq!(
        std::fs::metadata(&artifact_path).unwrap().len(),
        orphaned_len,
        "startup must not touch unopened Tool details"
    );

    let loaded = store
        .load_tool_artifact("task_1", "artifact_1")
        .expect("load committed Tool detail");
    assert_eq!(loaded.terminal_outputs["terminal_1"], "accepted bytes");
    assert!(
        std::fs::metadata(&artifact_path).unwrap().len() < orphaned_len,
        "first detail access must discard the uncommitted tail"
    );
    store.shutdown().unwrap();
}

#[test]
fn journal_root_creation_requires_durable_parent_entries() {
    let root = TempDir::new().expect("create state root");
    let faults = Arc::new(FaultInjector::armed(
        JournalKind::Root,
        FaultPoint::DirectoryParentSync,
    ));

    let opened = TaskJournalStore::open_with_faults(root.path().to_path_buf(), faults.clone());
    assert!(
        opened.is_err(),
        "root directory sync failure must fail Store open"
    );

    assert!(
        !faults.pending(),
        "root directory sync boundary was not reached"
    );

    let retry_faults = Arc::new(FaultInjector::armed(
        JournalKind::Root,
        FaultPoint::DirectoryParentSync,
    ));
    let retried =
        TaskJournalStore::open_with_faults(root.path().to_path_buf(), retry_faults.clone());
    assert!(
        retried.is_err(),
        "retry must confirm directory entries left by the failed open"
    );
    assert!(
        !retry_faults.pending(),
        "retry bypassed the root directory sync boundary"
    );
}

#[test]
fn every_task_append_fault_freezes_the_task_across_restart() {
    for point in [
        FaultPoint::DirectoryParentSync,
        FaultPoint::CreateOpen,
        FaultPoint::CreateHeaderWrite,
        FaultPoint::FrameLengthWrite,
        FaultPoint::FramePayloadWrite,
        FaultPoint::FrameChecksumWrite,
        FaultPoint::FileSync,
        FaultPoint::ParentSync,
    ] {
        assert_commit_fault_quarantines(JournalKind::Task, point, |store| {
            let mut task = store.load("task_1").expect("load setup Task").task;
            task.updated_at = "2026-07-21T00:00:00Z".to_string();
            TaskWrite::barrier_replace_task(task)
        });
    }
}

#[test]
fn every_task_create_fault_freezes_the_task_across_restart() {
    for point in [
        FaultPoint::DirectoryParentSync,
        FaultPoint::CreateOpen,
        FaultPoint::CreateHeaderWrite,
        FaultPoint::FrameLengthWrite,
        FaultPoint::FramePayloadWrite,
        FaultPoint::FrameChecksumWrite,
        FaultPoint::FileSync,
        FaultPoint::ParentSync,
    ] {
        let root = TempDir::new().expect("create state root");
        let faults = Arc::new(FaultInjector::armed(JournalKind::Task, point));
        let (store, _commits) =
            TaskJournalStore::open_with_faults(root.path().to_path_buf(), faults.clone())
                .expect("open with deterministic create fault");
        store
            .submit(TaskWrite::barrier_create(task_projection("task_1")))
            .expect("admit Task create")
            .wait()
            .expect_err("armed Task create boundary must fail");
        assert!(!faults.pending(), "Task/{point:?} was not reached");
        assert!(store.load("task_1").is_err());
        store.shutdown().expect("worker remains healthy");

        let (reopened, _commits) =
            TaskJournalStore::open(root.path().to_path_buf()).expect("state root remains openable");
        assert!(
            reopened.load("task_1").is_err(),
            "Task/{point:?} quarantine must survive restart"
        );
        reopened.shutdown().expect("close verification store");
    }
}

#[test]
fn every_artifact_prepare_and_visibility_fault_freezes_across_restart() {
    for point in [
        FaultPoint::DirectoryParentSync,
        FaultPoint::CreateOpen,
        FaultPoint::CreateHeaderWrite,
        FaultPoint::FrameLengthWrite,
        FaultPoint::FramePayloadWrite,
        FaultPoint::FrameChecksumWrite,
        FaultPoint::FileSync,
        FaultPoint::ParentSync,
    ] {
        assert_commit_fault_quarantines(JournalKind::Artifact, point, |_| terminal_write());
    }
    for point in [
        FaultPoint::AppendOpen,
        FaultPoint::FrameLengthWrite,
        FaultPoint::FramePayloadWrite,
        FaultPoint::FrameChecksumWrite,
        FaultPoint::FileSync,
    ] {
        assert_existing_artifact_append_fault_quarantines(point);
    }
    // The Chat log already exists, so the reference is a frame append.
    for point in [
        FaultPoint::AppendOpen,
        FaultPoint::FrameLengthWrite,
        FaultPoint::FramePayloadWrite,
        FaultPoint::FrameChecksumWrite,
        FaultPoint::FileSync,
    ] {
        assert_commit_fault_quarantines(JournalKind::ArtifactReference, point, |_| {
            terminal_write()
        });
    }
}

fn assert_existing_artifact_append_fault_quarantines(point: FaultPoint) {
    let root = TempDir::new().expect("create state root");
    let (setup, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    setup
        .submit(TaskWrite::barrier_create(task_projection("task_1")))
        .unwrap()
        .wait()
        .unwrap();
    setup.submit(terminal_write()).unwrap().wait().unwrap();
    setup.shutdown().unwrap();

    let faults = Arc::new(FaultInjector::armed(JournalKind::Artifact, point));
    let (store, _commits) =
        TaskJournalStore::open_with_faults(root.path().to_path_buf(), faults.clone()).unwrap();
    store
        .submit(terminal_write())
        .unwrap()
        .wait()
        .expect_err("armed artifact append boundary must fail");
    assert!(!faults.pending(), "Artifact/{point:?} was not reached");
    store.shutdown().unwrap();

    let (reopened, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    assert!(reopened.load("task_1").is_err());
    reopened.shutdown().unwrap();
}

#[test]
fn every_compaction_publication_fault_freezes_across_restart() {
    for point in [
        FaultPoint::CreateOpen,
        FaultPoint::CreateHeaderWrite,
        FaultPoint::FrameLengthWrite,
        FaultPoint::FramePayloadWrite,
        FaultPoint::FrameChecksumWrite,
        FaultPoint::FileSync,
        FaultPoint::ParentSync,
        FaultPoint::CompactionValidate,
        FaultPoint::CompactionPublish,
        FaultPoint::CompactionPublishParentSync,
    ] {
        assert_commit_fault_quarantines(JournalKind::Compaction, point, |_| {
            TaskWrite::compaction_barrier("task_1")
        });
    }
}

#[test]
fn replay_rejects_operations_that_live_validation_would_reject() {
    let root = TempDir::new().expect("create state root");
    let tasks_root = root.path().join("task-store-v1/tasks");
    std::fs::create_dir_all(&tasks_root).expect("create tasks root");
    let mut projection = task_projection("different_task");
    projection.message_meta.task_id = "different_task".to_string();
    let frame = JournalFrame {
        format_version: 1,
        schema_version: super::super::split::CHAT_SCHEMA_VERSION,
        sequence: 1,
        operations: vec![TaskOperation::Create {
            projection: Box::new(projection),
        }],
    };
    let path = journal_path(&tasks_root, "task_1").expect("journal path");
    crate::storage::task_journal::frame::create(&path, &frame)
        .expect("write semantically invalid frame");

    let (store, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();

    assert!(store.load("task_1").is_err());
    store.shutdown().unwrap();
}

#[test]
fn corrupt_artifact_is_fenced_before_a_later_write() {
    assert_unavailable_artifact_rejects_later_write(|path| {
        use std::io::{Read, Seek, Write};
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap();
        file.seek(std::io::SeekFrom::End(-1)).unwrap();
        let mut byte = [0];
        file.read_exact(&mut byte).unwrap();
        file.seek(std::io::SeekFrom::End(-1)).unwrap();
        file.write_all(&[byte[0] ^ 0xff]).unwrap();
        file.sync_all().unwrap();
    });
}

#[test]
fn physically_short_artifact_is_fenced_before_a_later_write() {
    assert_unavailable_artifact_rejects_later_write(|path| {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_len(10).unwrap();
        file.sync_all().unwrap();
    });
}

fn assert_unavailable_artifact_rejects_later_write(damage: impl FnOnce(&Path)) {
    let root = TempDir::new().expect("create state root");
    let (setup, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    setup
        .submit(TaskWrite::barrier_create(task_projection("task_1")))
        .unwrap()
        .wait()
        .unwrap();
    setup.submit(terminal_write()).unwrap().wait().unwrap();
    setup.shutdown().unwrap();
    let path = root
        .path()
        .join("task-store-v1/tasks/task_1/artifacts/artifact_1.journal");
    damage(&path);
    let damaged = std::fs::read(&path).unwrap();

    let (store, _commits) = TaskJournalStore::open(root.path().to_path_buf()).unwrap();
    store
        .submit(terminal_write())
        .unwrap()
        .wait()
        .expect_err("unavailable artifact must reject later writes");

    assert_eq!(std::fs::read(path).unwrap(), damaged);
    assert!(
        store.load("task_1").is_err(),
        "failed write freezes its Task"
    );
    store.shutdown().unwrap();
}

fn assert_commit_fault_quarantines(
    kind: JournalKind,
    point: FaultPoint,
    write: impl FnOnce(&TaskJournalStore) -> TaskWrite,
) {
    let root = TempDir::new().expect("create state root");
    create_setup_task(root.path());
    let faults = Arc::new(FaultInjector::armed(kind, point));
    let (store, _commits) =
        TaskJournalStore::open_with_faults(root.path().to_path_buf(), faults.clone())
            .expect("reopen with deterministic fault");

    store
        .submit(write(&store))
        .expect("admit write")
        .wait()
        .expect_err("armed durability boundary must fail");
    assert!(!faults.pending(), "{kind:?}/{point:?} was not reached");
    assert!(store.load("task_1").is_err(), "failed Task must freeze");
    store.shutdown().expect("unrelated worker remains healthy");

    let (reopened, _commits) =
        TaskJournalStore::open(root.path().to_path_buf()).expect("state root remains openable");
    assert!(
        reopened.load("task_1").is_err(),
        "{kind:?}/{point:?} quarantine must survive restart"
    );
    reopened.shutdown().expect("close verification store");
}

fn create_setup_task(root: &Path) {
    let (store, _commits) = TaskJournalStore::open(root.to_path_buf()).expect("open setup store");
    store
        .submit(TaskWrite::barrier_create(task_projection("task_1")))
        .expect("admit setup Task")
        .wait()
        .expect("commit setup Task");
    store.shutdown().expect("close setup store");
}

fn corrupt_first_frame_payload(path: &Path) {
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .expect("open Task journal for corruption");
    // The Chat log header (18 bytes) and the snapshot record's length (8 bytes)
    // precede its JSON payload.
    file.seek(SeekFrom::Start(26))
        .expect("seek to first payload byte");
    let mut byte = [0_u8; 1];
    file.read_exact(&mut byte).expect("read payload byte");
    byte[0] ^= 0xff;
    file.seek(SeekFrom::Start(26))
        .expect("rewind to first payload byte");
    file.write_all(&byte).expect("corrupt payload byte");
    file.sync_all().expect("sync corrupt fixture");
}

fn terminal_write() -> TaskWrite {
    TaskWrite::stream_append_terminal("task_1", "artifact_1", "terminal_1", "accepted bytes")
}

fn compaction_checks(logs: &crate::logging::TestLogCapture, task_id: &str) -> Vec<(String, u64)> {
    logs.snapshot()
        .iter()
        .filter(|entry| entry["event"] == "task_compaction_checked")
        .filter(|entry| entry["fields"]["task_id"] == task_id)
        .map(|entry| {
            (
                entry["fields"]["artifact_scope"]
                    .as_str()
                    .unwrap()
                    .to_string(),
                entry["fields"]["checked_artifact_count"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn check_compaction(store: &TaskJournalStore, task_id: &str) {
    store
        .submit(TaskWrite::compaction_if_worthwhile_barrier(task_id))
        .unwrap()
        .wait()
        .unwrap();
}

fn append_terminal(store: &TaskJournalStore, task_id: &str, artifact_id: &str) {
    store
        .submit(TaskWrite::stream_append_terminal(
            task_id,
            artifact_id,
            "terminal_1",
            "bytes",
        ))
        .unwrap()
        .wait()
        .unwrap();
}

#[test]
fn later_compaction_checks_read_only_artifacts_written_since_the_last_one() {
    let task_id = "task_compaction_scope";
    let root = TempDir::new().expect("create state root");
    let (store, _commits) =
        TaskJournalStore::open(root.path().to_path_buf()).expect("open journal");
    store
        .submit(TaskWrite::barrier_create(task_projection(task_id)))
        .unwrap()
        .wait()
        .unwrap();
    append_terminal(&store, task_id, "artifact_1");
    append_terminal(&store, task_id, "artifact_2");
    let logs = crate::logging::capture_test_logs();

    check_compaction(&store, task_id);
    append_terminal(&store, task_id, "artifact_2");
    check_compaction(&store, task_id);
    check_compaction(&store, task_id);

    assert_eq!(
        compaction_checks(&logs, task_id),
        [
            ("all".to_string(), 2),
            ("written".to_string(), 1),
            ("written".to_string(), 0),
        ]
    );

    // The last check left a marker of what it covered, so a new process reads nothing.
    let store = reopen(store, root.path());
    check_compaction(&store, task_id);
    check_compaction(&store, task_id);
    assert_eq!(
        compaction_checks(&logs, task_id),
        [("written".to_string(), 0), ("written".to_string(), 0)]
    );
}

#[test]
fn a_restart_reads_every_artifact_when_one_was_written_after_the_last_check() {
    let task_id = "task_compaction_restart_unchecked";
    let root = TempDir::new().expect("create state root");
    let store = task_with_two_artifacts(root.path(), task_id);
    check_compaction(&store, task_id);
    // The process stops before the check that would have covered this write.
    append_terminal(&store, task_id, "artifact_2");
    let store = reopen(store, root.path());
    let checks = crate::logging::capture_test_logs();
    let starts = crate::logging::capture_test_logs();

    check_compaction(&store, task_id);
    check_compaction(&store, task_id);

    assert_eq!(
        compaction_checks(&checks, task_id),
        [("all".to_string(), 2), ("written".to_string(), 0)]
    );
    assert_eq!(
        full_check_reasons(&starts, task_id),
        [Some("changed_since_marker".to_string()), None]
    );
}

#[test]
fn a_write_after_a_restart_keeps_the_next_check_to_that_artifact() {
    let task_id = "task_compaction_restart_write";
    let root = TempDir::new().expect("create state root");
    let store = task_with_two_artifacts(root.path(), task_id);
    check_compaction(&store, task_id);
    let store = reopen(store, root.path());
    let logs = crate::logging::capture_test_logs();

    append_terminal(&store, task_id, "artifact_2");
    check_compaction(&store, task_id);

    assert_eq!(
        compaction_checks(&logs, task_id),
        [("written".to_string(), 1)]
    );
}

#[test]
fn an_invalid_check_marker_makes_the_next_check_read_every_artifact() {
    let task_id = "task_compaction_invalid_marker";
    let root = TempDir::new().expect("create state root");
    let store = task_with_two_artifacts(root.path(), task_id);
    let starts = crate::logging::capture_test_logs();
    check_compaction(&store, task_id);
    store.shutdown().unwrap();
    drop(store);
    // A crash can leave the marker torn; it is a hint, so a torn one only costs a full read.
    std::fs::write(
        root.path()
            .join("task-store-v1/tasks")
            .join(task_id)
            .join("artifact-check.sha256"),
        b"v1 0123",
    )
    .expect("tear check marker");
    let (store, _commits) =
        TaskJournalStore::open(root.path().to_path_buf()).expect("reopen journal");
    let checks = crate::logging::capture_test_logs();

    check_compaction(&store, task_id);

    assert_eq!(
        compaction_checks(&checks, task_id),
        [("all".to_string(), 2)]
    );
    assert_eq!(
        full_check_reasons(&starts, task_id),
        [
            Some("no_marker".to_string()),
            Some("invalid_marker".to_string())
        ]
    );
}

fn task_with_two_artifacts(root: &Path, task_id: &str) -> TaskJournalStore {
    let (store, _commits) = TaskJournalStore::open(root.to_path_buf()).expect("open journal");
    store
        .submit(TaskWrite::barrier_create(task_projection(task_id)))
        .unwrap()
        .wait()
        .unwrap();
    append_terminal(&store, task_id, "artifact_1");
    append_terminal(&store, task_id, "artifact_2");
    store
}

fn reopen(store: TaskJournalStore, root: &Path) -> TaskJournalStore {
    store.shutdown().unwrap();
    drop(store);
    let (store, _commits) = TaskJournalStore::open(root.to_path_buf()).expect("reopen journal");
    store
}

fn full_check_reasons(logs: &crate::logging::TestLogCapture, task_id: &str) -> Vec<Option<String>> {
    logs.snapshot()
        .iter()
        .filter(|entry| entry["event"] == "task_compaction_check_started")
        .filter(|entry| entry["fields"]["task_id"] == task_id)
        .map(|entry| {
            entry["fields"]["full_check_reason"]
                .as_str()
                .map(str::to_string)
        })
        .collect()
}

#[test]
fn compaction_check_scope_is_logged_before_reading() {
    let task_id = "task_compaction_started_log";
    let root = TempDir::new().expect("create state root");
    let store = task_with_two_artifacts(root.path(), task_id);
    let logs = crate::logging::capture_test_logs();

    check_compaction(&store, task_id);

    let events = logs
        .snapshot()
        .into_iter()
        .filter(|entry| entry["fields"]["task_id"] == task_id)
        .filter(|entry| {
            entry["event"] == "task_compaction_check_started"
                || entry["event"] == "task_compaction_checked"
        })
        .map(|entry| {
            (
                entry["event"].as_str().unwrap().to_string(),
                entry["fields"]["candidate_count"].as_u64(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        events,
        [
            ("task_compaction_check_started".to_string(), Some(2)),
            ("task_compaction_checked".to_string(), None),
        ]
    );
}

#[test]
fn an_artifact_written_after_the_first_check_still_compacts() {
    let task_id = "task_compaction_written";
    let root = TempDir::new().expect("create state root");
    let (store, _commits) =
        TaskJournalStore::open(root.path().to_path_buf()).expect("open journal");
    store
        .submit(TaskWrite::barrier_create(task_projection(task_id)))
        .unwrap()
        .wait()
        .unwrap();
    check_compaction(&store, task_id);

    for revision in 0..=128 {
        let projection = store.load(task_id).unwrap();
        store
            .submit(TaskWrite::barrier_replace_projection(
                projection,
                vec![
                    crate::storage::task_journal::model::ToolArtifactReplacement {
                        artifact_id: "artifact_1".to_string(),
                        details: crate::protocol::model::ActivityToolDetails {
                            locations: Vec::new(),
                            content: vec![crate::protocol::model::ActivityToolContent::Diff {
                                path: "/workspace/file.rs".to_string(),
                                old_text: None,
                                new_text: format!("revision {revision}"),
                            }],
                            input: None,
                            output: None,
                        },
                    },
                ],
            ))
            .unwrap()
            .wait()
            .unwrap();
    }
    let logs = crate::logging::capture_test_logs();

    check_compaction(&store, task_id);

    assert!(logs.snapshot().iter().any(|entry| {
        entry["event"] == "tool_artifact_compacted"
            && entry["fields"]["task_id"] == task_id
            && entry["fields"]["removed_replacements"] == 128
    }));
    let loaded = store.load_tool_artifact(task_id, "artifact_1").unwrap();
    assert!(matches!(
        &loaded.details.unwrap().content[0],
        crate::protocol::model::ActivityToolContent::Diff { new_text, .. }
            if new_text == "revision 128"
    ));
}

#[test]
fn durability_sync_metric_counts_exercised_file_syncs() {
    let root = TempDir::new().expect("create state root");
    let (store, _commits) =
        TaskJournalStore::open(root.path().to_path_buf()).expect("open journal");
    store
        .submit(TaskWrite::barrier_create(task_projection("task_1")))
        .unwrap()
        .wait()
        .unwrap();
    let baseline = store.durability_sync_calls();

    let mut replacement = task_projection("task_1").task;
    replacement.updated_at = "2026-07-21T00:00:00Z".to_string();
    store
        .submit(TaskWrite::barrier_replace_task(replacement))
        .unwrap()
        .wait()
        .unwrap();
    assert_eq!(store.durability_sync_calls() - baseline, 1);

    let before_artifact = store.durability_sync_calls();
    store.submit(terminal_write()).unwrap().wait().unwrap();
    assert_eq!(
        store.durability_sync_calls() - before_artifact,
        5,
        "first artifact commit anchors artifact bytes, Chat visibility, and Task metadata"
    );
    store.shutdown().unwrap();
}

#[test]
fn a_creating_commit_syncs_its_artifacts_as_one_batch() {
    // An adopted Native Session creates one artifact per replayed Tool call. They share one
    // pack, so the sync count stays well below one per artifact (the pack tests pin it constant).
    const ARTIFACTS: usize = 20;
    let root = TempDir::new().expect("create state root");
    let (store, _commits) =
        TaskJournalStore::open(root.path().to_path_buf()).expect("open journal");
    let artifacts = (0..ARTIFACTS)
        .map(
            |index| crate::storage::task_journal::model::ToolArtifactReplacement {
                artifact_id: format!("artifact_{index}"),
                details: crate::protocol::model::ActivityToolDetails {
                    locations: Vec::new(),
                    content: vec![crate::protocol::model::ActivityToolContent::Text {
                        text: format!("output {index}"),
                    }],
                    input: None,
                    output: None,
                },
            },
        )
        .collect();
    let baseline = store.durability_sync_calls();
    store
        .submit(TaskWrite::barrier_create_with_artifacts(
            task_projection("task_1"),
            artifacts,
        ))
        .unwrap()
        .wait()
        .unwrap();
    let syncs = store.durability_sync_calls() - baseline;
    assert!(
        syncs < ARTIFACTS as u64 * 2,
        "{syncs} syncs for {ARTIFACTS} artifacts"
    );
    for index in 0..ARTIFACTS {
        let loaded = store
            .load_tool_artifact("task_1", &format!("artifact_{index}"))
            .unwrap();
        assert!(matches!(
            &loaded.details.unwrap().content[0],
            crate::protocol::model::ActivityToolContent::Text { text } if *text == format!("output {index}")
        ));
    }
    store.shutdown().unwrap();
}

#[test]
fn replacing_a_large_message_history_completes_without_quadratic_delay() {
    let root = TempDir::new().expect("create state root");
    let (store, _commits) =
        TaskJournalStore::open(root.path().to_path_buf()).expect("open journal");
    let mut projection = task_projection("task_1");
    store
        .submit(TaskWrite::barrier_create(projection.clone()))
        .unwrap()
        .wait()
        .unwrap();
    projection.messages = (1..=20_000)
        .map(|sequence| crate::storage::records::StoredMessage {
            sequence,
            chat: crate::protocol::model::ChatMessage {
                cursor: sequence.to_string(),
                message_id: format!("message_{sequence}"),
                identity: format!("identity_{sequence}"),
                message_type: "agent_message".to_string(),
                message: crate::protocol::model::NormalizedMessage::AgentMessage {
                    phase: None,
                    id: format!("message_{sequence}"),
                    role: crate::protocol::model::AgentMessageRole::Agent,
                    parts: vec![crate::protocol::model::AgentMessagePart::Text {
                        text: "x".to_string(),
                    }],
                    created_at: "2026-07-21T00:00:00Z".to_string(),
                },
                timing: Default::default(),
            },
        })
        .collect();
    projection.message_meta.message_count = projection.messages.len() as u64;
    projection.message_meta.version = 1;

    let (result, finished) = std::sync::mpsc::channel();
    let worker_store = store.clone();
    let worker = std::thread::spawn(move || {
        result
            .send(
                worker_store
                    .submit(TaskWrite::barrier_operations_with_artifacts(
                        "task_1".to_string(),
                        vec![TaskOperation::ReplaceMessages {
                            messages: projection.messages,
                            message_meta: Box::new(projection.message_meta),
                        }],
                        Vec::new(),
                        Vec::new(),
                    ))
                    .unwrap()
                    .wait(),
            )
            .unwrap();
    });
    // timing: contract — replacement stays bounded; a quadratic pass exceeds any budget.
    let outcome = finished.recv_timeout(crate::test_sync::WATCHDOG);
    if outcome.is_err() {
        // The worker owns the write, so let it finish before reporting the
        // bounded user-visible latency failure.
        worker.join().unwrap();
        panic!("large history replacement exceeded five seconds");
    }
    outcome.unwrap().unwrap();
    worker.join().unwrap();
    store.shutdown().unwrap();
}

pub(in crate::storage::task_journal) fn task_projection(task_id: &str) -> TaskProjection {
    TaskProjection {
        task: TaskRecord {
            task_id: task_id.to_string(),
            title: Default::default(),
            status: TaskStatus::Inactive,
            task_version: 1,
            message_history_version: 0,
            unread: false,
            pinned: false,
            attention: None,
            created_at: "2026-07-20T00:00:00Z".to_string(),
            updated_at: "2026-07-20T00:00:00Z".to_string(),
            last_activity: "2026-07-20T00:00:00Z".to_string(),
            permission_policy: Default::default(),
            last_user_send_at: None,
            composer_history: Default::default(),
            message_queue: Default::default(),
            agent_id: "agent_1".to_string(),
            agent_name: "Agent".to_string(),
            isolation: IsolationKind::Local,
            workspace_root: "/workspace".to_string(),
            project_root: Some("/workspace".to_string()),
            worktree_id: None,
            lifecycle: TaskLifecycle::Open,
            agent_session_id: Some("session_1".to_string()),
            active_turn_id: None,
            active_turn_started_at: None,
            background_work: None,
            tombstoned: false,
            revision: 1,
            config_options_catalog: None,
            native_session_data_freshness: Default::default(),
            native_session_reload_requirement: None,
            native_session_own_activity_at: None,
            config_mutation: TaskConfigMutationState::default(),
            agent_commands_catalog: None,
            context_usage: None,
            current_plan: None,
            completed_plan_message_id: None,
            last_turn_usage: None,
            model_id: None,
            supports_image_input: false,
            supports_audio_input: false,
            preparation: TaskPreparationRecord::Ready,
        },
        messages: Vec::new(),
        message_meta: MessageMeta {
            task_id: task_id.to_string(),
            version: 0,
            message_count: 0,
            local_history_updated_at: "2026-07-20T00:00:00Z".to_string(),
            first_cursor: None,
            last_cursor: None,
        },
        artifact_heads: HashMap::new(),
        chat_version: 0,
    }
}

fn released_tool_presentation_v1() -> serde_json::Value {
    serde_json::from_str(include_str!("fixtures/tool-presentation-v1.json"))
        .expect("released v1 Tool presentation fixture")
}

fn released_search_presentation_v1() -> serde_json::Value {
    serde_json::from_str(include_str!("fixtures/tool-presentation-search-v1.json"))
        .expect("released v1 search presentation fixture")
}
