use super::*;
use crate::protocol::model::{
    ActivityStatus, ActivityStep, ActivityToolContent, ActivityToolDetails, ActivityToolField,
    ActivityToolInput, ActivityToolValue, AgentMessagePart, AgentMessageRole, ChatMessage,
    ConfigOption, ConfigOptionCurrentValue, ConfigOptionKind, ConfigOptionsCatalog,
    ConfigOptionsStatus, IsolationKind, NormalizedMessage, TaskStatus, ToolPresentation,
    ToolPresentationKind,
};
use crate::storage::records::{StoredMessage, TaskPreparationRecord, TaskRecord};
use crate::storage_runtime::RecoveryClassification;
use std::path::{Path, PathBuf};

#[path = "legacy_task_migration_tests.rs"]
mod legacy_migration;

#[test]
fn second_store_open_is_blocked_while_first_store_lives() {
    let dir = tempfile::tempdir().unwrap();
    let _first = Store::open(dir.path().to_path_buf()).unwrap();

    assert!(matches!(
        Store::open(dir.path().to_path_buf()),
        Err(StoreOpenError::LockedByLiveServer)
    ));
}

#[test]
fn task_title_persists_automatic_title_state() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let mut task = task_record("task-title", TaskStatus::Inactive, "1");
    task.title = crate::storage::records::TaskTitleState::from_title(
        crate::storage::records::TaskTitle::new(
            "  Agent title  ",
            crate::storage::records::TaskTitleSource::Agent,
        ),
    );

    store.write_task(&task).unwrap();

    let stored = serde_json::to_value(store.read_task("task-title").unwrap()).unwrap();
    assert_eq!(
        stored["title"],
        serde_json::json!({
            "ownership": "automatic",
            "title": { "value": "Agent title", "source": "agent" }
        })
    );
    assert!(stored.get("agent_title").is_none());
    assert_eq!(store.read_task("task-title").unwrap().title, task.title);
}

#[test]
fn task_composer_history_survives_store_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let state_root = dir.path().to_path_buf();
    let store = Store::open(state_root.clone()).unwrap();
    let mut task = task_record("task-history", TaskStatus::Inactive, "1");
    task.composer_history.record(
        crate::storage::composer_history::ComposerHistoryEntryRecord {
            entry_id: "message-1".to_string(),
            project_id: "project-1".to_string(),
            text: "durable prompt".to_string(),
            accepted_at: "100".to_string(),
        },
    );
    store.write_task(&task).unwrap();
    drop(store);

    let reopened = Store::open(state_root).unwrap();

    assert_eq!(
        reopened
            .read_task("task-history")
            .unwrap()
            .composer_history
            .entries()[0]
            .text,
        "durable prompt"
    );
}

#[test]
fn legacy_single_task_titles_migrate_without_changing_the_visible_owner() {
    let task = task_record("task-legacy-title", TaskStatus::Inactive, "1");
    let mut persisted = serde_json::to_value(task).unwrap();
    persisted["title"] = serde_json::json!({ "value": "Legacy automatic", "source": "agent" });

    let automatic: TaskRecord = serde_json::from_value(persisted.clone()).unwrap();
    assert_eq!(
        automatic.title.effective().map(|title| title.value()),
        Some("Legacy automatic")
    );
    assert!(!automatic.title.has_user_override());

    persisted["title"] = serde_json::json!({ "value": "Legacy user", "source": "user" });
    let user: TaskRecord = serde_json::from_value(persisted).unwrap();
    assert_eq!(
        user.title.effective().map(|title| title.value()),
        Some("Legacy user")
    );
    assert!(user.title.has_user_override());
}

#[test]
fn task_lifecycle_exclusively_owns_open_and_archived_list_membership() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let open = task_record("task-open", TaskStatus::Inactive, "2");
    let mut archived = task_record("task-archived", TaskStatus::Inactive, "1");
    archived.lifecycle = crate::storage::records::TaskLifecycle::Archived;

    store.write_task(&open).unwrap();
    store.write_task(&archived).unwrap();

    assert_eq!(store.list_tasks().unwrap()[0].task_id, "task-open");
    assert_eq!(
        store.list_archived_tasks().unwrap()[0].task_id,
        "task-archived"
    );
    let persisted = serde_json::to_value(store.read_task("task-archived").unwrap()).unwrap();
    assert_eq!(
        persisted["lifecycle"]["state"],
        serde_json::json!("archived")
    );
    assert!(persisted.get("archived").is_none());
}

#[test]
fn legacy_archived_flag_migrates_into_the_archived_lifecycle() {
    let task = task_record("task-legacy-archived", TaskStatus::Inactive, "1");
    let mut persisted = serde_json::to_value(task).unwrap();
    persisted["lifecycle"]["state"] = serde_json::json!("visible");
    persisted["archived"] = serde_json::json!(true);

    let loaded: TaskRecord = serde_json::from_value(persisted).unwrap();

    assert_eq!(
        loaded.lifecycle,
        crate::storage::records::TaskLifecycle::Archived
    );
    assert!(serde_json::to_value(loaded)
        .unwrap()
        .get("archived")
        .is_none());
}

#[test]
fn option_catalogs_are_live_only_and_legacy_catalogs_are_not_restored() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let mut task = task_record("task-legacy-config", TaskStatus::Inactive, "1");
    task.config_options_catalog = Some(ConfigOptionsCatalog {
        agent_id: "codex".to_string(),
        status: ConfigOptionsStatus::Ready,
        options: vec![ConfigOption {
            id: "model".to_string(),
            label: "Model".to_string(),
            description: None,
            category: None,
            kind: ConfigOptionKind::Select,
            current_value: ConfigOptionCurrentValue::id("gpt-5"),
            values: Vec::new(),
        }],
    });
    store.write_task(&task).unwrap();

    assert!(store
        .read_task("task-legacy-config")
        .unwrap()
        .config_options_catalog
        .is_some());
    let task_path = dir
        .path()
        .join("task-store-v1/tasks/task-legacy-config/task.json");
    let mut persisted: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&task_path).unwrap()).unwrap();
    assert!(persisted["task"].get("config_options_catalog").is_none());
    // An older release may have serialized a catalog without option kinds.
    persisted["task"]["config_options_catalog"] = serde_json::json!({
        "agent_id": "codex", "status": "ready", "options": [{
            "id": "model", "label": "Model", "current_value": "gpt-5", "values": []
        }]
    });
    drop(store);
    std::fs::write(&task_path, serde_json::to_vec(&persisted).unwrap()).unwrap();
    let reopened = Store::open(dir.path().to_path_buf()).unwrap();
    assert!(reopened
        .read_task("task-legacy-config")
        .unwrap()
        .config_options_catalog
        .is_none());
}

#[test]
fn legacy_shared_native_session_catalog_freshness_migrates_to_both_catalogs() {
    let task = task_record("task-legacy-catalog-freshness", TaskStatus::Inactive, "1");
    let mut persisted = serde_json::to_value(task).unwrap();
    persisted["native_session_data_freshness"] = serde_json::json!("stale");

    let loaded: TaskRecord = serde_json::from_value(persisted).unwrap();

    assert!(loaded.native_session_data_freshness.is_stale());
    assert_eq!(
        serde_json::to_value(loaded).unwrap()["native_session_data_freshness"],
        serde_json::json!({ "config": "stale", "commands": "stale" })
    );
}

#[test]
fn blocked_store_open_does_not_create_product_dirs() {
    let dir = tempfile::tempdir().unwrap();
    let runtime_dir = dir.path().join(".openaide-runtime");
    std::fs::create_dir_all(&runtime_dir).unwrap();
    let _lock =
        crate::storage_runtime::RuntimeLock::acquire(runtime_dir.join("storage-writer.lock"))
            .unwrap();

    assert!(matches!(
        Store::open(dir.path().to_path_buf()),
        Err(StoreOpenError::LockedByLiveServer)
    ));
    assert!(!dir.path().join("tasks").exists());
    assert!(!dir.path().join("diagnostics").exists());
}

#[test]
fn unsupported_legacy_task_storage_is_preserved_and_fails_startup_explicitly() {
    let dir = tempfile::tempdir().unwrap();
    let legacy_task = dir.path().join("tasks/task-old");
    std::fs::create_dir_all(legacy_task.join("tool-artifacts")).unwrap();
    std::fs::write(legacy_task.join("task.json"), b"legacy task").unwrap();
    std::fs::write(legacy_task.join("messages.jsonl"), b"legacy chat").unwrap();
    std::fs::write(
        legacy_task.join("tool-artifacts/tool-old.json"),
        b"legacy tool",
    )
    .unwrap();
    let agent_sentinel = dir.path().join("agents/catalog.json");
    std::fs::create_dir_all(agent_sentinel.parent().unwrap()).unwrap();
    std::fs::write(&agent_sentinel, b"preserve agent state").unwrap();

    let error = Store::open(dir.path().to_path_buf())
        .err()
        .expect("unsupported legacy data is reported");
    assert!(error.to_string().contains("original files were preserved"));
    assert_eq!(
        std::fs::read(legacy_task.join("task.json")).unwrap(),
        b"legacy task"
    );
    assert_eq!(
        std::fs::read(legacy_task.join("messages.jsonl")).unwrap(),
        b"legacy chat"
    );
    assert_eq!(
        std::fs::read(agent_sentinel).unwrap(),
        b"preserve agent state"
    );
    assert!(dir.path().join("task-store-v1/tasks").is_dir());
}

#[cfg(unix)]
#[test]
fn unreadable_legacy_storage_is_preserved_instead_of_starting_with_empty_history() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let legacy_tasks = dir.path().join("tasks");
    std::fs::create_dir_all(legacy_tasks.join("task-old")).unwrap();
    std::fs::write(legacy_tasks.join("task-old/task.json"), b"legacy task").unwrap();
    std::fs::set_permissions(&legacy_tasks, std::fs::Permissions::from_mode(0o000)).unwrap();

    let opened = Store::open(dir.path().to_path_buf());

    assert!(
        opened.is_err(),
        "unreadable previous history must not be silently replaced with an empty store"
    );
    assert!(
        legacy_tasks.exists(),
        "previous files remain available for recovery"
    );
    std::fs::set_permissions(&legacy_tasks, std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn diagnostics_include_redacted_active_task_session_state() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let mut active = task_record(
        "task-active",
        TaskStatus::Active,
        "2026-07-06T10:00:00.000Z",
    );
    active.agent_id = "codex".to_string();
    active.active_turn_id = Some("turn-1".to_string());
    active.agent_session_id = Some("native-session-secret".to_string());
    store.write_task(&active).unwrap();
    store
        .write_task(&task_record(
            "task-idle",
            TaskStatus::Inactive,
            "2026-07-06T09:00:00.000Z",
        ))
        .unwrap();

    let diagnostics = crate::tasks::query_store::TaskReadStore::new(store)
        .diagnostics(7)
        .unwrap();

    assert_eq!(diagnostics.active_count, 1);
    assert_eq!(diagnostics.active_tasks.len(), 1);
    let active = &diagnostics.active_tasks[0];
    assert_eq!(active.task_id, "task-active");
    assert_eq!(active.agent_id, "codex");
    assert_eq!(active.status, TaskStatus::Active);
    assert_eq!(active.active_turn_id.as_deref(), Some("turn-1"));
    assert!(active.has_agent_session);
}

#[test]
fn dropping_store_releases_writer_guard() {
    let dir = tempfile::tempdir().unwrap();
    let first = Store::open(dir.path().to_path_buf()).unwrap();
    drop(first);

    let second = Store::open(dir.path().to_path_buf()).unwrap();

    assert_eq!(
        second.recovery_classification(),
        RecoveryClassification::UncleanPreviousShutdown
    );
}

#[test]
fn cloned_store_keeps_writer_guard_until_last_clone_drops() {
    let dir = tempfile::tempdir().unwrap();
    let first = Store::open(dir.path().to_path_buf()).unwrap();
    let clone = first.clone();
    drop(first);

    assert!(matches!(
        Store::open(dir.path().to_path_buf()),
        Err(StoreOpenError::LockedByLiveServer)
    ));
    drop(clone);
    assert!(Store::open(dir.path().to_path_buf()).is_ok());
}

#[test]
fn open_store_classifies_unclean_previous_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let marker = runtime_marker_path(dir.path());
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(&marker, br#"{"schemaVersion":1,"state":"open"}"#).unwrap();

    let store = Store::open(dir.path().to_path_buf()).unwrap();

    assert_eq!(
        store.recovery_classification(),
        RecoveryClassification::UncleanPreviousShutdown
    );
}

#[test]
fn clean_shutdown_writes_clean_marker() {
    let dir = tempfile::tempdir().unwrap();
    let marker = runtime_marker_path(dir.path());
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    store.mark_clean_shutdown().unwrap();
    drop(store);

    let marker: serde_json::Value =
        serde_json::from_slice(&std::fs::read(marker).unwrap()).unwrap();

    assert_eq!(marker["state"], "clean");
}

#[test]
fn persisted_tool_artifacts_keep_a_lightweight_file_summary() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    ensure_task(&store, "task_1");
    let mut message = NormalizedMessage::Activity {
        id: "activity_1".to_string(),
        title: "Updated file".to_string(),
        status: ActivityStatus::Completed,
        created_at: "2026-07-02T00:00:00Z".to_string(),
        collapsed: true,
        steps: vec![ActivityStep::Tool {
            background_outcome: None,
            tool_call_id: None,
            name: "edit".to_string(),
            status: ActivityStatus::Completed,
            presentation: None,
            description: None,
            input_summary: None,
            output_preview: None,
            detail_artifact_id: None,
            details: Some(Box::new(ActivityToolDetails {
                locations: Vec::new(),
                content: vec![ActivityToolContent::Diff {
                    path: "/workspace/src/chat.ts".to_string(),
                    old_text: Some("old".to_string()),
                    new_text: "new".to_string(),
                }],
                input: None,
                output: None,
            })),
            permission_outcomes: Vec::new(),
            pending: false,
        }],
    };

    store
        .persist_tool_artifacts("task_1", &mut message)
        .unwrap();

    let NormalizedMessage::Activity { steps, .. } = message else {
        panic!("expected activity");
    };
    let ActivityStep::Tool {
        input_summary,
        detail_artifact_id,
        details,
        ..
    } = &steps[0]
    else {
        panic!("expected tool step");
    };
    assert_eq!(input_summary.as_deref(), Some("chat.ts"));
    assert_eq!(
        detail_artifact_id.as_deref(),
        Some(crate::storage::tool_artifacts::tool_artifact_id("activity_1", 0).as_str())
    );
    assert!(details.is_none());
}

#[test]
fn pages_hydrate_missing_tool_file_summaries_from_artifacts() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let task_id = "task_tool_summary";
    ensure_task(&store, task_id);
    let mut message = activity_message_with_edit_details("activity_1");
    store
        .persist_tool_artifacts(task_id, &mut message.message)
        .unwrap();
    let NormalizedMessage::Activity { steps, .. } = &mut message.message else {
        panic!("expected activity");
    };
    let ActivityStep::Tool { input_summary, .. } = &mut steps[0] else {
        panic!("expected tool step");
    };
    *input_summary = None;
    write_stored_messages(
        &store,
        task_id,
        &[StoredMessage {
            sequence: 1,
            chat: message,
        }],
    );

    let page = store.tail_page(task_id, 1).unwrap();

    let NormalizedMessage::Activity { steps, .. } = &page.items[0].message else {
        panic!("expected activity");
    };
    let ActivityStep::Tool { input_summary, .. } = &steps[0] else {
        panic!("expected tool step");
    };
    assert_eq!(input_summary.as_deref(), Some("chat.ts"));
}

#[test]
fn a_tail_page_hydrates_many_tool_summaries_from_one_projection_read() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let task_id = "task_many_tool_summaries";
    ensure_task(&store, task_id);
    let messages = (1..=20)
        .map(|sequence| {
            let mut message = activity_message_with_edit_details(&format!("activity_{sequence}"));
            store
                .persist_tool_artifacts(task_id, &mut message.message)
                .unwrap();
            let NormalizedMessage::Activity { steps, .. } = &mut message.message else {
                panic!("expected activity");
            };
            let ActivityStep::Tool { input_summary, .. } = &mut steps[0] else {
                panic!("expected tool step");
            };
            *input_summary = None;
            StoredMessage {
                sequence,
                chat: message,
            }
        })
        .collect::<Vec<_>>();
    write_stored_messages(&store, task_id, &messages);

    let clones_before = store.task_journal().projection_clone_count_for_test();
    let page = store.tail_page(task_id, 20).unwrap();

    assert_eq!(page.items.len(), 20);
    let NormalizedMessage::Activity { steps, .. } = &page.items[19].message else {
        panic!("expected activity");
    };
    let ActivityStep::Tool { input_summary, .. } = &steps[0] else {
        panic!("expected tool step");
    };
    assert_eq!(input_summary.as_deref(), Some("chat.ts"));
    assert_eq!(
        store.task_journal().projection_clone_count_for_test() - clones_before,
        1,
        "each Tool row must not clone the whole Task projection"
    );
}

#[test]
fn pages_upgrade_saved_view_image_envelopes_to_view_presentations() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let task_id = "task_legacy_view_image";
    ensure_task(&store, task_id);
    let mut message = ChatMessage {
        cursor: "activity_1".to_string(),
        identity: "activity_1".to_string(),
        message_type: "activity".to_string(),
        message_id: "activity_1".to_string(),
        message: NormalizedMessage::Activity {
            id: "activity_1".to_string(),
            title: "Read files".to_string(),
            status: ActivityStatus::Completed,
            created_at: "2026-07-02T00:00:00Z".to_string(),
            collapsed: true,
            steps: vec![ActivityStep::Tool {
                background_outcome: None,
                tool_call_id: Some("view-call".to_string()),
                name: "read".to_string(),
                status: ActivityStatus::Completed,
                presentation: None,
                description: None,
                input_summary: Some("name view_image".to_string()),
                output_preview: None,
                detail_artifact_id: None,
                details: Some(Box::new(ActivityToolDetails {
                    locations: Vec::new(),
                    content: Vec::new(),
                    input: Some(ActivityToolInput {
                        command: Vec::new(),
                        cwd: None,
                        query: None,
                        queries: Vec::new(),
                        url: None,
                        path: None,
                        fields: vec![
                            ActivityToolField {
                                name: "arguments".to_string(),
                                value: ActivityToolValue::Object {
                                    fields: vec![ActivityToolField {
                                        name: "path".to_string(),
                                        value: ActivityToolValue::String {
                                            value: "/tmp/context-usage-live-animation.png"
                                                .to_string(),
                                        },
                                    }],
                                },
                            },
                            ActivityToolField {
                                name: "name".to_string(),
                                value: ActivityToolValue::String {
                                    value: "view_image".to_string(),
                                },
                            },
                        ],
                    }),
                    output: None,
                })),
                permission_outcomes: Vec::new(),
                pending: false,
            }],
        },
        timing: Default::default(),
    };
    store
        .persist_tool_artifacts(task_id, &mut message.message)
        .unwrap();
    let NormalizedMessage::Activity { steps, .. } = &mut message.message else {
        panic!("expected activity");
    };
    let ActivityStep::Tool {
        presentation,
        input_summary,
        ..
    } = &mut steps[0]
    else {
        panic!("expected tool");
    };
    *presentation = None;
    *input_summary = Some("name view_image".to_string());
    write_stored_messages(
        &store,
        task_id,
        &[StoredMessage {
            sequence: 1,
            chat: message,
        }],
    );

    let page = store.tail_page(task_id, 1).unwrap();

    let NormalizedMessage::Activity { steps, .. } = &page.items[0].message else {
        panic!("expected activity");
    };
    let ActivityStep::Tool {
        presentation,
        input_summary,
        ..
    } = &steps[0]
    else {
        panic!("expected tool");
    };
    assert_eq!(
        input_summary.as_deref(),
        Some("context-usage-live-animation.png")
    );
    let presentation = presentation.as_ref().expect("view presentation");
    let [action] = presentation.actions.as_slice() else {
        panic!("expected one view action");
    };
    assert_eq!(action.kind(), ToolPresentationKind::View);
    assert_eq!(
        action.subjects().expect("view subjects"),
        ["context-usage-live-animation.png"]
    );
}

#[test]
fn pages_enrich_legacy_execute_presentation_without_changing_saved_tools() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let task_id = "task_legacy_execute_presentation";
    ensure_task(&store, task_id);
    let mut message = ChatMessage {
        cursor: "activity_1".to_string(),
        identity: "activity_1".to_string(),
        message_type: "activity".to_string(),
        message_id: "activity_1".to_string(),
        message: NormalizedMessage::Activity {
            id: "activity_1".to_string(),
            title: "Ran 2 commands".to_string(),
            status: ActivityStatus::Completed,
            created_at: "2026-07-02T00:00:00Z".to_string(),
            collapsed: true,
            steps: vec![
                execute_step(
                    "read-call",
                    "zsh -lc \"sed -n '45,75p' src/runtime.rs; sed -n '1,10p' src/model.rs\"",
                ),
                execute_step("build-call", "cargo test -p openaide-app-server"),
            ],
        },
        timing: Default::default(),
    };
    store
        .persist_tool_artifacts(task_id, &mut message.message)
        .unwrap();
    write_stored_messages(
        &store,
        task_id,
        &[StoredMessage {
            sequence: 1,
            chat: message,
        }],
    );

    let page = store.tail_page(task_id, 1).unwrap();

    let NormalizedMessage::Activity { steps, .. } = &page.items[0].message else {
        panic!("expected activity");
    };
    assert_eq!(steps.len(), 2);
    let ActivityStep::Tool {
        tool_call_id,
        name,
        presentation,
        details,
        ..
    } = &steps[0]
    else {
        panic!("expected first tool");
    };
    assert_eq!(tool_call_id.as_deref(), Some("read-call"));
    assert_eq!(name, "execute");
    assert!(details.is_none());
    let presentation = presentation.as_ref().expect("legacy read presentation");
    let [action] = presentation.actions.as_slice() else {
        panic!("expected one read action");
    };
    assert_eq!(action.kind(), ToolPresentationKind::Read);
    assert_eq!(
        action.subjects().expect("read subjects"),
        ["runtime.rs", "model.rs"]
    );
    let ActivityStep::Tool {
        tool_call_id,
        name,
        presentation,
        ..
    } = &steps[1]
    else {
        panic!("expected second tool");
    };
    assert_eq!(tool_call_id.as_deref(), Some("build-call"));
    assert_eq!(name, "execute");
    assert!(presentation.is_none());

    let stored = store.read_messages(task_id).unwrap();
    let NormalizedMessage::Activity { steps, .. } = &stored[0].chat.message else {
        panic!("expected saved activity");
    };
    assert_eq!(steps.len(), 2);
    assert!(matches!(
        &steps[0],
        ActivityStep::Tool {
            presentation: None,
            ..
        }
    ));
}

#[test]
fn pages_enrich_legacy_execute_presentation_from_inline_details() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let task_id = "task_inline_legacy_execute_presentation";
    ensure_task(&store, task_id);
    let message = ChatMessage {
        cursor: "activity_1".to_string(),
        identity: "activity_1".to_string(),
        message_type: "activity".to_string(),
        message_id: "activity_1".to_string(),
        message: NormalizedMessage::Activity {
            id: "activity_1".to_string(),
            title: "Ran command".to_string(),
            status: ActivityStatus::Completed,
            created_at: "2026-07-02T00:00:00Z".to_string(),
            collapsed: true,
            steps: vec![execute_step("read-call", "cat PRODUCT.md")],
        },
        timing: Default::default(),
    };
    write_stored_messages(
        &store,
        task_id,
        &[StoredMessage {
            sequence: 1,
            chat: message,
        }],
    );

    let page = store.tail_page(task_id, 1).unwrap();

    let NormalizedMessage::Activity { steps, .. } = &page.items[0].message else {
        panic!("expected activity");
    };
    let ActivityStep::Tool { presentation, .. } = &steps[0] else {
        panic!("expected tool");
    };
    let presentation = presentation.as_ref().expect("legacy read presentation");
    let [action] = presentation.actions.as_slice() else {
        panic!("expected one read action");
    };
    assert_eq!(action.kind(), ToolPresentationKind::Read);
    assert_eq!(action.subjects().expect("read subjects"), ["PRODUCT.md"]);
}

#[test]
fn pages_refresh_existing_execute_presentation_from_saved_details() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let task_id = "task_stale_execute_presentation";
    ensure_task(&store, task_id);
    let mut step = execute_step(
        "read-call",
        "sed -n '1,20p' packages/frontend/src/components/ChatMessageView.tsx",
    );
    let ActivityStep::Tool { presentation, .. } = &mut step else {
        panic!("expected tool");
    };
    *presentation = Some(ToolPresentation::single(
        ToolPresentationKind::Read,
        vec!["packages/frontend/src/components/ChatMessageView.tsx".to_string()],
    ));
    let mut message = ChatMessage {
        cursor: "activity_1".to_string(),
        identity: "activity_1".to_string(),
        message_type: "activity".to_string(),
        message_id: "activity_1".to_string(),
        message: NormalizedMessage::Activity {
            id: "activity_1".to_string(),
            title: "Read file".to_string(),
            status: ActivityStatus::Completed,
            created_at: "2026-07-02T00:00:00Z".to_string(),
            collapsed: true,
            steps: vec![step],
        },
        timing: Default::default(),
    };
    store
        .persist_tool_artifacts(task_id, &mut message.message)
        .unwrap();
    write_stored_messages(
        &store,
        task_id,
        &[StoredMessage {
            sequence: 1,
            chat: message,
        }],
    );

    let page = store.tail_page(task_id, 1).unwrap();

    let NormalizedMessage::Activity { steps, .. } = &page.items[0].message else {
        panic!("expected activity");
    };
    let ActivityStep::Tool { presentation, .. } = &steps[0] else {
        panic!("expected tool");
    };
    assert_eq!(
        presentation
            .as_ref()
            .expect("refreshed presentation")
            .actions[0]
            .subjects()
            .expect("read subjects"),
        ["ChatMessageView.tsx"]
    );
}

#[test]
fn pages_before_legacy_message_cursor_returned_to_frontend() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let task_id = "task_legacy_cursor";
    ensure_task(&store, task_id);
    store
        .append_message(task_id, chat_message("legacy-1", "First"))
        .unwrap();
    store
        .append_message(task_id, chat_message("legacy-2", "Second"))
        .unwrap();
    store
        .append_message(task_id, chat_message("legacy-3", "Third"))
        .unwrap();

    let tail = store.tail_page(task_id, 2).unwrap();
    assert_eq!(tail.start_cursor.as_deref(), Some("legacy-1"));

    let page = store.page_before(task_id, "legacy-2", 1).unwrap();

    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].message_id, "legacy-1");
    assert_eq!(page.start_cursor.as_deref(), Some("legacy-1"));
    assert!(!page.has_before);
}

#[test]
fn tail_page_keeps_the_user_prompt_before_a_large_activity_run() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let task_id = "task_large_activity_run";
    ensure_task(&store, task_id);
    let mut messages = vec![StoredMessage {
        sequence: 1,
        chat: agent_chat_message("older", "Older response"),
    }];
    messages.push(StoredMessage {
        sequence: 2,
        chat: chat_message("prompt", "Investigate this"),
    });
    for sequence in 3..=102 {
        messages.push(StoredMessage {
            sequence,
            chat: activity_message_with_edit_details(&format!("tool-{sequence}")),
        });
    }
    write_stored_messages(&store, task_id, &messages);

    let page = store.tail_page(task_id, 100).unwrap();

    assert_eq!(page.items.len(), 101);
    assert!(matches!(
        page.items[0].message,
        NormalizedMessage::User { .. }
    ));
    assert_eq!(page.items[0].message_id, "prompt");
    assert!(page.has_before);
}

#[test]
fn tail_page_targets_recent_conversation_turns_instead_of_raw_records() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let task_id = "task_recent_turns";
    ensure_task(&store, task_id);
    let messages: Vec<_> = (1..=12)
        .map(|sequence| StoredMessage {
            sequence,
            chat: chat_message(&format!("prompt-{sequence}"), "Prompt"),
        })
        .collect();
    write_stored_messages(&store, task_id, &messages);

    let page = store.tail_page(task_id, 1).unwrap();

    assert_eq!(page.items.len(), 10);
    assert_eq!(page.items[0].message_id, "prompt-3");
    assert!(page.has_before);
}

#[test]
fn task_navigation_orders_active_tasks_by_last_activity() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let mut earlier = task_record(
        "task_earlier",
        TaskStatus::Active,
        "2026-07-02T10:00:00.000Z",
    );
    let later = task_record("task_later", TaskStatus::Active, "2026-07-02T10:05:00.000Z");
    store.write_task(&earlier).unwrap();
    store.write_task(&later).unwrap();

    assert_eq!(
        listed_task_ids(&store),
        ["task_later".to_string(), "task_earlier".to_string()],
    );

    earlier.updated_at = "2026-07-02T10:10:00.000Z".to_string();
    store.write_task(&earlier).unwrap();

    assert_eq!(
        listed_task_ids(&store),
        ["task_later".to_string(), "task_earlier".to_string()],
    );

    earlier.last_activity = "2026-07-02T10:10:00.000Z".to_string();
    earlier.updated_at = earlier.last_activity.clone();
    store.write_task(&earlier).unwrap();

    assert_eq!(
        listed_task_ids(&store),
        ["task_earlier".to_string(), "task_later".to_string()],
    );
}

#[test]
fn plain_drop_preserves_unclean_marker() {
    let dir = tempfile::tempdir().unwrap();
    let marker = runtime_marker_path(dir.path());
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    drop(store);

    let marker: serde_json::Value =
        serde_json::from_slice(&std::fs::read(marker).unwrap()).unwrap();

    assert_eq!(marker["state"], "open");
}

#[test]
fn schema_mismatch_returns_structured_error() {
    let dir = tempfile::tempdir().unwrap();
    let marker = runtime_marker_path(dir.path());
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    let marker_json = serde_json::json!({
        "schemaVersion": 999_u32,
        "state": "clean"
    });
    std::fs::write(&marker, serde_json::to_vec(&marker_json).unwrap()).unwrap();

    assert!(matches!(
        Store::open(dir.path().to_path_buf()),
        Err(StoreOpenError::IncompatibleSchema { found: 999 })
    ));
}

fn runtime_marker_path(root: &Path) -> PathBuf {
    root.join(".openaide-runtime").join("storage-state.json")
}

fn write_stored_messages(store: &Store, task_id: &str, messages: &[StoredMessage]) {
    ensure_task(store, task_id);
    let projection = store.task_journal().load(task_id).unwrap();
    store
        .replace_projection_messages(projection, messages.to_vec(), 0)
        .unwrap();
}

fn ensure_task(store: &Store, task_id: &str) {
    if store.read_task(task_id).is_err() {
        store
            .write_task(&task_record(task_id, TaskStatus::Inactive, "1"))
            .unwrap();
    }
}

fn chat_message(id: &str, text: &str) -> ChatMessage {
    ChatMessage {
        cursor: id.to_string(),
        identity: id.to_string(),
        message_type: "user".to_string(),
        message_id: id.to_string(),
        message: NormalizedMessage::User {
            id: id.to_string(),
            text: text.to_string(),
            created_at: "2026-07-01T00:00:00Z".to_string(),
            attachments: Vec::new(),
        },
        timing: Default::default(),
    }
}

fn agent_chat_message(id: &str, text: &str) -> ChatMessage {
    ChatMessage {
        cursor: id.to_string(),
        identity: id.to_string(),
        message_type: "agent_message".to_string(),
        message_id: id.to_string(),
        message: NormalizedMessage::AgentMessage {
            phase: None,
            id: id.to_string(),
            role: AgentMessageRole::Agent,
            parts: vec![AgentMessagePart::Text {
                text: text.to_string(),
            }],
            created_at: "2026-07-01T00:00:00Z".to_string(),
        },
        timing: Default::default(),
    }
}

fn activity_message_with_edit_details(id: &str) -> ChatMessage {
    ChatMessage {
        cursor: id.to_string(),
        identity: id.to_string(),
        message_type: "activity".to_string(),
        message_id: id.to_string(),
        message: NormalizedMessage::Activity {
            id: id.to_string(),
            title: "Updated file".to_string(),
            status: ActivityStatus::Completed,
            created_at: "2026-07-02T00:00:00Z".to_string(),
            collapsed: true,
            steps: vec![ActivityStep::Tool {
                background_outcome: None,
                tool_call_id: None,
                name: "edit".to_string(),
                status: ActivityStatus::Completed,
                presentation: None,
                description: None,
                input_summary: None,
                output_preview: None,
                detail_artifact_id: None,
                details: Some(Box::new(ActivityToolDetails {
                    locations: Vec::new(),
                    content: vec![ActivityToolContent::Diff {
                        path: "/workspace/src/chat.ts".to_string(),
                        old_text: Some("old".to_string()),
                        new_text: "new".to_string(),
                    }],
                    input: None,
                    output: None,
                })),
                permission_outcomes: Vec::new(),
                pending: false,
            }],
        },
        timing: Default::default(),
    }
}

fn execute_step(tool_call_id: &str, command: &str) -> ActivityStep {
    ActivityStep::Tool {
        background_outcome: None,
        tool_call_id: Some(tool_call_id.to_string()),
        name: "execute".to_string(),
        status: ActivityStatus::Completed,
        presentation: None,
        description: None,
        input_summary: Some(command.to_string()),
        output_preview: Some("done".to_string()),
        detail_artifact_id: None,
        details: Some(Box::new(ActivityToolDetails {
            locations: Vec::new(),
            content: Vec::new(),
            input: Some(ActivityToolInput {
                command: vec![command.to_string()],
                cwd: Some("/workspace".to_string()),
                query: None,
                queries: Vec::new(),
                url: None,
                path: None,
                fields: Vec::new(),
            }),
            output: None,
        })),
        permission_outcomes: Vec::new(),
        pending: false,
    }
}

#[test]
fn visible_task_queries_exclude_client_private_new_tasks() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let visible = task_record("task-visible", TaskStatus::Inactive, "1");
    let mut new_task = task_record("task-new", TaskStatus::Inactive, "2");
    new_task.lifecycle = super::records::TaskLifecycle::Prepared {
        lease: Some(openaide_app_server_protocol::ids::ClientInstanceId::from(
            "client-a",
        )),
    };
    store.write_task(&visible).unwrap();
    store.write_task(&new_task).unwrap();

    assert_eq!(listed_task_ids(&store), vec!["task-visible"]);
    assert_eq!(store.list_all_task_records().unwrap().len(), 2);
}

fn listed_task_ids(store: &Store) -> Vec<String> {
    store
        .list_tasks()
        .unwrap()
        .into_iter()
        .map(|record| record.task_id)
        .collect()
}

#[test]
fn local_history_timestamp_advances_for_every_chat_write() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let task_id = "task-history-clock";
    ensure_task(&store, task_id);

    store
        .append_message(task_id, chat_message("message-1", "First"))
        .unwrap();
    let first = store.local_history_updated_at(task_id).unwrap();
    store
        .append_message(task_id, chat_message("message-2", "Second"))
        .unwrap();
    let second = store.local_history_updated_at(task_id).unwrap();

    assert!(second > first);
}

#[test]
fn agent_text_chunk_is_durable_without_rewriting_existing_history() {
    let temp = tempfile::tempdir().unwrap();
    let task_id = "task-agent-text-journal";
    let messages_path = temp
        .path()
        .join("tasks")
        .join(task_id)
        .join("messages.jsonl");
    {
        let store = Store::open(temp.path().to_path_buf()).unwrap();
        ensure_task(&store, task_id);
        store
            .append_message(task_id, agent_chat_message("agent-message", "Hello"))
            .unwrap();
        assert!(!messages_path.exists());

        store
            .append_agent_message_part(
                task_id,
                NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "agent-message".to_string(),
                    role: AgentMessageRole::Agent,
                    parts: vec![AgentMessagePart::Text {
                        text: " world".to_string(),
                    }],
                    created_at: "2026-07-01T00:00:01Z".to_string(),
                },
            )
            .unwrap();

        assert!(!messages_path.exists());
    }

    let reopened = Store::open(temp.path().to_path_buf()).unwrap();
    let page = reopened.tail_page(task_id, 10).unwrap();
    let NormalizedMessage::AgentMessage { parts, .. } = &page.items[0].message else {
        panic!("expected Agent message");
    };
    assert_eq!(
        parts,
        &[AgentMessagePart::Text {
            text: "Hello world".to_string(),
        }]
    );
}

#[test]
fn first_agent_text_chunk_appends_without_rewriting_existing_history() {
    let temp = tempfile::tempdir().unwrap();
    let task_id = "task-first-agent-text-journal";
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    ensure_task(&store, task_id);
    store
        .append_message(task_id, chat_message("user-message", "Prompt"))
        .unwrap();
    let messages_path = store.task_dir(task_id).unwrap().join("messages.jsonl");
    assert!(!messages_path.exists());

    let result = store
        .append_agent_message_part(
            task_id,
            NormalizedMessage::AgentMessage {
                phase: None,
                id: "agent-message".to_string(),
                role: AgentMessageRole::Agent,
                parts: vec![AgentMessagePart::Text {
                    text: "Answer".to_string(),
                }],
                created_at: "2026-07-01T00:00:01Z".to_string(),
            },
        )
        .unwrap();

    assert!(matches!(
        result,
        crate::storage::message_store::AgentMessageAppend::Appended(_)
    ));
    assert!(!messages_path.exists());
    assert_eq!(store.read_messages(task_id).unwrap().len(), 2);
}

#[test]
fn compacted_agent_text_accepts_later_durable_chunks() {
    let temp = tempfile::tempdir().unwrap();
    let task_id = "task-agent-text-compaction";
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    ensure_task(&store, task_id);
    store
        .append_message(task_id, agent_chat_message("agent-message", "one"))
        .unwrap();
    for text in [" two", " three"] {
        store
            .append_agent_message_part(
                task_id,
                NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "agent-message".to_string(),
                    role: AgentMessageRole::Agent,
                    parts: vec![AgentMessagePart::Text {
                        text: text.to_string(),
                    }],
                    created_at: "2026-07-01T00:00:01Z".to_string(),
                },
            )
            .unwrap();
    }

    store.maintain_task_storage(task_id).unwrap();
    assert!(!store
        .task_dir(task_id)
        .unwrap()
        .join("message_journal.jsonl")
        .exists());
    store
        .append_agent_message_part(
            task_id,
            NormalizedMessage::AgentMessage {
                phase: None,
                id: "agent-message".to_string(),
                role: AgentMessageRole::Agent,
                parts: vec![AgentMessagePart::Text {
                    text: " four".to_string(),
                }],
                created_at: "2026-07-01T00:00:02Z".to_string(),
            },
        )
        .unwrap();
    drop(store);

    let reopened = Store::open(temp.path().to_path_buf()).unwrap();
    let messages = reopened.read_messages(task_id).unwrap();
    let NormalizedMessage::AgentMessage { parts, .. } = &messages[0].chat.message else {
        panic!("expected Agent message");
    };
    assert_eq!(
        parts,
        &[AgentMessagePart::Text {
            text: "one two three four".to_string(),
        }]
    );
}

#[test]
fn native_history_replacement_records_the_native_history_clock() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let task_id = "task-native-history-clock";
    ensure_task(&store, task_id);
    let native_updated_at = u128::MAX - 1;

    store
        .replace_messages_with_normalized_at(
            task_id,
            vec![NormalizedMessage::AgentMessage {
                phase: None,
                id: "native-message".to_string(),
                role: AgentMessageRole::Agent,
                parts: vec![AgentMessagePart::Text {
                    text: "Loaded history".to_string(),
                }],
                created_at: "1".to_string(),
            }],
            native_updated_at,
        )
        .unwrap();

    assert_eq!(
        store.local_history_updated_at(task_id).unwrap(),
        native_updated_at.to_string()
    );
}

fn task_record(task_id: &str, status: TaskStatus, created_at: &str) -> TaskRecord {
    TaskRecord {
        task_id: task_id.to_string(),
        title: crate::storage::records::TaskTitleState::from_title(
            crate::storage::records::TaskTitle::new(
                task_id,
                crate::storage::records::TaskTitleSource::User,
            ),
        ),
        status,
        task_version: 1,
        message_history_version: 1,
        unread: false,
        pinned: false,
        attention: None,
        created_at: created_at.to_string(),
        updated_at: created_at.to_string(),
        last_activity: created_at.to_string(),
        permission_policy: Default::default(),
        last_user_send_at: None,
        composer_history: Default::default(),
        message_queue: Default::default(),
        agent_id: "codex".to_string(),
        agent_name: "Codex".to_string(),
        isolation: IsolationKind::Local,
        workspace_root: "/workspace".to_string(),
        project_root: None,
        worktree_id: None,
        lifecycle: super::records::TaskLifecycle::Open,
        agent_session_id: None,
        active_turn_id: None,
        active_turn_started_at: None,
        background_work: None,
        tombstoned: false,
        revision: 1,
        config_options_catalog: None,
        native_session_data_freshness: Default::default(),
        native_session_reload_requirement: None,
        native_session_own_activity_at: None,
        config_mutation: Default::default(),
        agent_commands_catalog: None,
        context_usage: None,
        current_plan: None,
        completed_plan_message_id: None,
        last_turn_usage: None,
        model_id: None,
        supports_image_input: false,
        supports_audio_input: false,
        preparation: TaskPreparationRecord::Ready,
    }
}
