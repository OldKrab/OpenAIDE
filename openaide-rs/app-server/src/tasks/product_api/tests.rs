use super::*;
use crate::agent::registry::{AgentCatalogRecord, AgentRegistry};
use crate::agent::registry_builtin::BUILT_IN_AGENT_METADATA;
use crate::agent::registry_handle::AgentRegistryHandle;
use crate::agent::{
    AgentEventSink, AgentForkedSession, AgentListSessionsRequest, AgentLoadedSession, AgentPrompt,
    AgentRuntime, AgentSession, AgentSessionEventSink, AgentSessionFork, AgentSessionKey,
    AgentSessionLoad, AgentSessionResume, AgentSessionSetConfigOptionRequest, AgentSessionStart,
};
use crate::attachment_runtime::AttachmentRuntimeError;
use crate::client_lifecycle::{AppServerTime, ConnectionId, Delivery};
use crate::projects::{
    project_id_for_workspace, ConfiguredProjectRoots, ProjectTaskContext, StorageProjectResolver,
};
use crate::protocol::model::{
    ActivityStatus, ActivityStep, ActivityToolContent, ActivityToolDetails, AgentCommand,
    AgentCommandsCatalog, AgentListSessionsResult, AgentListedSession, AgentMessagePart,
    AgentMessageRole, AgentPlan, AgentPlanEntry, AgentPlanPriority, AgentPlanStatus, Attachment,
    ChatMessage, ConfigOption, ConfigOptionCategory, ConfigOptionCurrentValue, ConfigOptionKind,
    ConfigOptionValue, ConfigOptionsCatalog, ConfigOptionsStatus, InterruptionReason,
    IsolationKind, NormalizedMessage, TaskStatus,
};
use crate::server_requests::{ServerRequestAnswer, ServerRequestRuntime};
use crate::snapshots::task_snapshot::project_stored_task_snapshot;
use crate::storage::composer_history::ComposerHistoryEntryRecord;
use crate::storage::records::{
    QueuedMessageRecord, TaskLifecycle, TaskMessageQueuePauseRecord,
    TaskNativeSessionCatalogFreshness, TaskPreparationRecord, TaskRecord, TaskTitle,
    TaskTitleSource,
};
use crate::storage::Store;
use crate::task_events::{TaskUpdateKind, TaskUpdateNotifier};
use crate::tasks::mutation::TaskMutationResult;
use openaide_app_server_protocol::agent::AgentListSessionsParams;
use openaide_app_server_protocol::errors::{ProtocolError, ProtocolErrorCode};
use openaide_app_server_protocol::ids::{AgentId, ClientInstanceId, ProjectId, TaskId};
use openaide_app_server_protocol::snapshot::{
    AgentConfigOptionCurrentValue, LiveSessionDataState, MessagePart, TaskHistorySyncSnapshot,
    TaskPermissionPolicy, TaskPreparationSnapshot, TaskSendCapabilityState,
    TaskStatus as ProtocolTaskStatus, TaskTitleSource as ProtocolTaskTitleSource,
};
use openaide_app_server_protocol::support::SupportRecoverStuckSessionsParams;
use openaide_app_server_protocol::task::{
    ComposerHistoryParams, ComposerHistoryScope, ComposerImage, ComposerMessage,
    NativeSessionArchiveParams, NativeSessionForkParams, NativeSessionForkSource,
    NativeSessionRestoreParams, TaskAcquireParams, TaskAdoptNativeSessionParams, TaskArchiveParams,
    TaskCancelParams, TaskClosePlanParams, TaskMarkReadParams, TaskOpenParams,
    TaskQueueAppendParams, TaskQueueMoveParams, TaskQueueRemoveParams, TaskQueueSendSelection,
    TaskQueueTakeParams, TaskReleaseParams, TaskReloadNativeSessionParams, TaskSendParams,
    TaskSetConfigOptionParams, TaskSetPermissionPolicyParams, TaskSetPinnedParams,
    TaskSetTitleParams, TaskTitleSelection,
};
use openaide_app_server_protocol::workspace::{
    WorkspaceCreateDirectoryParams, WorkspaceListDirectoryParams, WorkspaceListDirectoryResult,
};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[path = "adopt_native_session_tests.rs"]
mod adopt_native_session_tests;

#[path = "catalog_wake_tests.rs"]
mod catalog_wake_tests;

#[path = "released_session_recovery_tests.rs"]
mod released_session_recovery_tests;

#[path = "native_catalog_refresh_tests.rs"]
mod native_catalog_refresh_tests;

#[path = "prepared_session_recovery_tests.rs"]
mod prepared_session_recovery_tests;

#[path = "session_deletion_tests.rs"]
mod session_deletion_tests;

#[path = "session_reconciliation_tests.rs"]
mod session_reconciliation_tests;

#[path = "scheduled_queue_tests.rs"]
mod scheduled_queue_tests;

fn protocol_config_id(value: &str) -> AgentConfigOptionCurrentValue {
    AgentConfigOptionCurrentValue::Id {
        value: value.to_string(),
    }
}

fn protocol_value_id(value: &AgentConfigOptionCurrentValue) -> Option<&str> {
    match value {
        AgentConfigOptionCurrentValue::Id { value } => Some(value),
        AgentConfigOptionCurrentValue::Boolean { .. } => None,
    }
}

#[test]
fn startup_recovery_does_not_replay_stable_task_history() {
    let temp = tempfile::tempdir().unwrap();
    let state_root = temp.path().join("state");
    let workspace_root = temp.path().join("workspace");
    let task_id = "task-stable-corrupt-history";

    let store = Store::open(state_root.clone()).unwrap();
    store
        .write_task(&task_record(task_id, &workspace_root.to_string_lossy()))
        .unwrap();
    drop(store);
    corrupt_chat_snapshot(&state_root, task_id);

    let reopened = Store::open(state_root).unwrap();
    TaskProductApi::new(
        reopened.clone(),
        Arc::new(StorageProjectResolver::new(reopened)),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .expect("stable Task history stays lazy during startup recovery");
}

#[test]
fn startup_recovery_does_not_replay_task_history_to_hide_process_local_agent_controls() {
    let temp = tempfile::tempdir().unwrap();
    let state_root = temp.path().join("state");
    let workspace_root = temp.path().join("workspace");
    let task_id = "task-process-local-controls-corrupt-history";

    let store = Store::open(state_root.clone()).unwrap();
    let mut task = task_record(task_id, &workspace_root.to_string_lossy());
    task.agent_session_id = Some("persisted-session".to_string());
    task.config_options_catalog = Some(config_catalog("gpt-5"));
    task.agent_commands_catalog = Some(command_catalog());
    store.write_task(&task).unwrap();
    drop(store);
    corrupt_chat_snapshot(&state_root, task_id);

    let reopened = Store::open(state_root).unwrap();
    TaskProductApi::new(
        reopened.clone(),
        Arc::new(StorageProjectResolver::new(reopened)),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .expect("process-local controls are hidden without hydrating unopened Task history");
}

fn task_config_id<'a>(task: &'a TaskRecord, id: &str) -> Option<&'a str> {
    task.config_options_catalog
        .as_ref()?
        .options
        .iter()
        .find(|option| option.id == id)?
        .current_value
        .as_id()
}

#[test]
fn acquire_in_worktree_persists_workspace_identity_without_splitting_project() {
    let temp = tempfile::tempdir().unwrap();
    let project_root = temp.path().join("project");
    std::fs::create_dir(&project_root).unwrap();
    git(&project_root, &["init", "-b", "main"]);
    git(&project_root, &["config", "user.name", "OpenAIDE Test"]);
    git(
        &project_root,
        &["config", "user.email", "test@example.invalid"],
    );
    std::fs::write(project_root.join("README.md"), "test\n").unwrap();
    git(&project_root, &["add", "README.md"]);
    git(&project_root, &["commit", "-m", "initial"]);

    let store = Store::open(temp.path().join("state")).unwrap();
    let project_root_text = project_root.to_string_lossy().to_string();
    store
        .write_task(&task_record("task-project-anchor", &project_root_text))
        .unwrap();
    let manager = crate::worktrees::WorktreeManager::new(store.clone());
    let repository = manager.refresh_project(&project_root).unwrap().unwrap();
    let created = manager
        .create(crate::worktrees::CreateWorktree {
            repository_id: repository.repository.repository_id,
            source_project_root: project_root.clone(),
            name: "Sidebar scrolling".to_string(),
            base: crate::worktrees::WorktreeBase::CurrentHead,
            branch: None,
        })
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let snapshot = api
        .acquire_in_worktree_for_client(
            &crate::attachment_runtime::AttachmentOwner::test_client_instance_id(),
            openaide_app_server_protocol::task::TaskAcquireInWorktreeParams {
                project_id: project_id_for_workspace(&project_root_text),
                agent_id: AgentId::from("codex"),
                worktree_id: created.worktree_id.clone(),
            },
        )
        .unwrap();

    assert_eq!(snapshot.task.worktree_id, Some(created.worktree_id.clone()));
    assert_eq!(
        snapshot.task.project_id,
        project_id_for_workspace(&project_root_text)
    );
    let record = store.read_task(snapshot.task.task_id.as_str()).unwrap();
    assert_eq!(
        record.worktree_id.as_deref(),
        Some(created.worktree_id.as_str())
    );
    assert_ne!(record.workspace_root, project_root_text);
    assert_eq!(
        record.project_root.as_deref(),
        Some(project_root_text.as_str())
    );
}

#[test]
fn send_rejects_a_task_after_its_worktree_folder_disappears() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("missing-worktree");
    let workspace_text = workspace.to_string_lossy().to_string();
    let mut record = task_record("task-missing-worktree", &workspace_text);
    record.worktree_id = Some("worktree_missing".to_string());
    record.project_root = Some(temp.path().to_string_lossy().to_string());
    std::fs::remove_dir_all(&workspace).unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    store.write_task(&record).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let error = api
        .send(send_params(&record.task_id, "continue"))
        .unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::Conflict);
    assert_eq!(
        error.message,
        "Task workspace is unavailable. Restore it before sending."
    );
    assert!(!store.read_task(&record.task_id).unwrap().tombstoned);
}

fn git(cwd: &std::path::Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {:?}: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn create_persists_idle_task_without_prompt_or_turn() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    record.title = Default::default();
    record.lifecycle = test_new_task_lifecycle();
    store.write_task(&record).unwrap();
    let project_id = project_id_for_workspace("/tmp/openaide-unit-workspace/app");
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let snapshot = api
        .create_for_test(TaskAcquireParams {
            project_id,
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .unwrap();
    assert_eq!(snapshot.task.title, None);

    let record = store.read_task(snapshot.task.task_id.as_str()).unwrap();
    assert_eq!(record.status, TaskStatus::Inactive);
    assert!(matches!(record.lifecycle, TaskLifecycle::Prepared { .. }));
    assert_eq!(record.active_turn_id, None);
    assert!(store.read_messages(&record.task_id).unwrap().is_empty());
    assert_eq!(snapshot.chat.items.len(), 0);
}

#[test]
fn create_reopens_the_existing_draft_for_the_same_project_and_agent() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut project_anchor = task_record("task-project-anchor", "/tmp/openaide-unit-workspace/app");
    project_anchor.lifecycle = TaskLifecycle::Open;
    store.write_task(&project_anchor).unwrap();
    let project_id = project_id_for_workspace("/tmp/openaide-unit-workspace/app");
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let params = TaskAcquireParams {
        project_id,
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    };

    let first = api.create_for_test(params.clone()).unwrap();
    let reopened = api.create_for_test(params).unwrap();

    assert_eq!(reopened.task.task_id, first.task.task_id);
    assert_eq!(store.task_record_count().unwrap(), 2);
}

#[test]
fn different_clients_get_distinct_new_tasks() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-project-anchor",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let params = TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    };

    let first = api
        .acquire_for_client(&ClientInstanceId::from("client-a"), params.clone())
        .unwrap();
    let second = api
        .acquire_for_client(&ClientInstanceId::from("client-b"), params)
        .unwrap();

    assert_ne!(first.task.task_id, second.task.task_id);
}

#[test]
fn new_task_context_change_is_a_conflict() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-project-anchor",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let client = ClientInstanceId::from("client-a");
    let params = |agent_id| TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from(agent_id),
        workspace_root: None,
    };
    api.acquire_for_client(&client, params("codex")).unwrap();

    let error = api
        .acquire_for_client(&client, params("opencode"))
        .unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::Conflict);
}

#[test]
fn concurrent_create_for_one_client_resolves_one_new_task() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-project-anchor",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let barrier = Arc::new(std::sync::Barrier::new(3));
    let mut workers = Vec::new();
    for _ in 0..2 {
        let api = api.clone();
        let barrier = barrier.clone();
        workers.push(std::thread::spawn(move || {
            barrier.wait();
            api.acquire_for_client(
                &ClientInstanceId::from("client-a"),
                TaskAcquireParams {
                    project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
                    agent_id: AgentId::from("codex"),
                    workspace_root: None,
                },
            )
            .unwrap()
            .task
            .task_id
        }));
    }
    barrier.wait();
    let first = workers.remove(0).join().unwrap();
    let second = workers.remove(0).join().unwrap();

    assert_eq!(first, second);
    assert_eq!(
        store
            .list_all_task_records()
            .unwrap()
            .into_iter()
            .filter(|task| matches!(task.lifecycle, TaskLifecycle::Prepared { .. }))
            .count(),
        1
    );
}

#[test]
fn released_prepared_task_is_never_reused_by_another_client() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-project-anchor",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let params = TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    };
    let first = api
        .acquire_for_client(&ClientInstanceId::from("client-a"), params.clone())
        .unwrap();
    wait_until(|| {
        matches!(
            store
                .read_task(first.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });
    api.release_for_client(
        &ClientInstanceId::from("client-a"),
        TaskReleaseParams {
            task_id: first.task.task_id.clone(),
        },
    )
    .unwrap();

    let second = api
        .acquire_for_client(&ClientInstanceId::from("client-b"), params)
        .unwrap();

    assert_ne!(first.task.task_id, second.task.task_id);
    assert!(
        store
            .read_task(first.task.task_id.as_str())
            .unwrap()
            .tombstoned
    );
}

#[test]
fn releasing_preparing_task_cancels_agent_start_and_next_acquire_becomes_ready() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-project-anchor",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_start: AtomicBool::new(true),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let client = ClientInstanceId::from("client-a");
    let params = TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    };
    let first = api.acquire_for_client(&client, params.clone()).unwrap();
    wait_until(|| agent.starts.load(Ordering::SeqCst) == 1);

    api.release_for_client(
        &client,
        TaskReleaseParams {
            task_id: first.task.task_id.clone(),
        },
    )
    .unwrap();
    wait_until(|| agent.start_cancellations.load(Ordering::SeqCst) == 1);
    agent.block_start.store(false, Ordering::SeqCst);

    let second = api.acquire_for_client(&client, params).unwrap();
    wait_until(|| {
        matches!(
            store
                .read_task(second.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });

    assert_ne!(first.task.task_id, second.task.task_id);
    assert!(
        store
            .read_task(first.task.task_id.as_str())
            .unwrap()
            .tombstoned
    );
    assert_eq!(agent.starts.load(Ordering::SeqCst), 2);
}

#[test]
fn preparation_that_starts_after_release_does_not_contact_the_agent() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let client = ClientInstanceId::from("client-a");
    let mut stale = task_record("task-stale-preparation", "/tmp/openaide-unit-workspace/app");
    stale.lifecycle = TaskLifecycle::Prepared {
        lease: Some(client.clone()),
    };
    stale.preparation = TaskPreparationRecord::Preparing;
    store.write_task(&stale).unwrap();

    api.release_for_client(
        &client,
        TaskReleaseParams {
            task_id: stale.task_id.clone().into(),
        },
    )
    .unwrap();
    api.native_sessions.prepare_task(&stale).unwrap();

    assert!(store.read_task(&stale.task_id).unwrap().tombstoned);
    assert_eq!(agent.starts.load(Ordering::SeqCst), 0);
}

#[test]
fn restart_does_not_lend_another_clients_draft() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-project-anchor",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let params = TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    };
    let first_api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let first = first_api
        .acquire_for_client(
            &ClientInstanceId::from("client-before-restart"),
            params.clone(),
        )
        .unwrap();
    wait_until(|| {
        matches!(
            store
                .read_task(first.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });
    drop(first_api);

    let restarted_api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let reused = restarted_api
        .acquire_for_client(&ClientInstanceId::from("client-after-restart"), params)
        .unwrap();

    assert_ne!(reused.task.task_id, first.task.task_id);
}

#[test]
fn new_task_cannot_be_archived_or_replaced() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-project-anchor",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let params = TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    };
    let created = api.create_for_test(params.clone()).unwrap();

    let error = api
        .archive_for_test(TaskArchiveParams {
            task_id: created.task.task_id.clone(),
        })
        .unwrap_err();
    let reopened = api.create_for_test(params).unwrap();

    assert_eq!(error.code, ProtocolErrorCode::Conflict);
    assert_eq!(reopened.task.task_id, created.task.task_id);
}

#[test]
fn archived_task_is_read_only_until_restored() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-archive-read-only",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.archive_for_test(TaskArchiveParams {
        task_id: "task-archive-read-only".into(),
    })
    .unwrap();
    let error = api
        .read_interactive_task_for_client(
            "task-archive-read-only",
            &crate::attachment_runtime::AttachmentOwner::test_client_instance_id(),
        )
        .unwrap_err();
    assert_eq!(error.code, ProtocolErrorCode::Conflict);

    let restored = api
        .restore_for_test(openaide_app_server_protocol::task::TaskRestoreParams {
            task_id: "task-archive-read-only".into(),
        })
        .unwrap();
    assert_eq!(
        restored.task.lifecycle,
        openaide_app_server_protocol::snapshot::TaskLifecycle::Open
    );
}

#[test]
fn startup_isolates_a_malformed_task_and_keeps_unrelated_tasks_available() {
    struct FixedProjectResolver;

    impl ProjectResolver for FixedProjectResolver {
        fn resolve_task_context(
            &self,
            project_id: &ProjectId,
        ) -> Result<ProjectTaskContext, ProtocolError> {
            Ok(ProjectTaskContext {
                project_id: project_id.clone(),
                workspace_root: "/tmp/openaide-unit-workspace/app".to_string(),
                label: "app".to_string(),
                isolation: IsolationKind::Local,
            })
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "corrupt-task",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    drop(store);
    corrupt_last_byte(
        &temp
            .path()
            .join("task-store-v1/tasks/corrupt-task/task.json"),
    );
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(FixedProjectResolver),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .expect("one malformed Task must not prevent runtime startup");
    let acquired = api
        .create_for_test(TaskAcquireParams {
            project_id: ProjectId::from("project-after-corruption"),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("malformed Task must not block unrelated acquisition");

    assert!(store.read_task("corrupt-task").is_err());
    assert_ne!(acquired.task.task_id.as_str(), "corrupt-task");
    assert!(store.list_all_task_records_strict().is_err());
}

fn corrupt_last_byte(path: &std::path::Path) {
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
}

#[test]
fn create_reactivates_the_leased_draft_native_session() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut draft = task_record("task-draft", "/tmp/openaide-unit-workspace/app");
    draft.lifecycle = test_new_task_lifecycle();
    draft.agent_session_id = Some("session-draft".to_string());
    draft.preparation = TaskPreparationRecord::Ready;
    draft.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&draft).unwrap();
    let agent = Arc::new(RecordingAgent {
        config_catalog: Some(config_catalog("gpt-5")),
        resume_config_catalog: Some(config_catalog("gpt-5")),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.create_for_test(TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    })
    .unwrap();

    wait_until(|| agent.resumes.load(Ordering::SeqCst) == 1);
    wait_until(|| {
        matches!(
            store.read_task("task-draft").unwrap().preparation,
            TaskPreparationRecord::Ready
        )
    });
    assert_eq!(
        store
            .read_task("task-draft")
            .unwrap()
            .agent_session_id
            .as_deref(),
        Some("session-draft")
    );
    let reopened = store.read_task("task-draft").unwrap();
    assert_eq!(task_config_id(&reopened, "model"), Some("gpt-5"));
    assert_eq!(
        reopened.native_session_data_freshness.config(),
        TaskNativeSessionCatalogFreshness::Fresh
    );
    let prepared_snapshot = project_stored_task_snapshot(
        crate::tasks::snapshot::build_snapshot(&store, "task-draft", 100).unwrap(),
    )
    .unwrap();
    assert_eq!(
        prepared_snapshot.agent_config.state,
        LiveSessionDataState::Ready
    );
    let updated = api
        .set_config_option_for_test(TaskSetConfigOptionParams {
            task_id: "task-draft".into(),
            config_id: "model".into(),
            value: protocol_config_id("gpt-5.5"),
            client_mutation_id: "reactivated-draft-config".into(),
        })
        .unwrap();
    assert_eq!(
        protocol_value_id(&updated.agent_config.options[0].current_value),
        Some("gpt-5.5")
    );
}

#[test]
fn create_replaces_a_persisted_draft_catalog_with_fresh_agent_defaults() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut draft = task_record("task-draft", "/tmp/openaide-unit-workspace/app");
    draft.lifecycle = test_new_task_lifecycle();
    draft.config_options_catalog = Some(mode_config_catalog("full-access"));
    store.write_task(&draft).unwrap();
    let agent = Arc::new(RecordingAgent {
        config_catalog: Some(mode_config_catalog("agent-full-access")),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.create_for_test(TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    })
    .unwrap();

    wait_until(|| {
        matches!(
            store.read_task("task-draft").unwrap().preparation,
            TaskPreparationRecord::Ready
        )
    });
    let recovered = store.read_task("task-draft").unwrap();
    assert_eq!(
        recovered
            .config_options_catalog
            .expect("fresh catalog")
            .options[0]
            .current_value
            .as_id(),
        Some("agent-full-access")
    );
}

#[test]
fn new_task_reuses_the_last_confirmed_agent_config_options() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let workspace = "/tmp/openaide-unit-workspace/app";
    store
        .write_task(&task_record("task-project-anchor", workspace))
        .unwrap();
    let agent = Arc::new(RememberedConfigAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let acquire = || TaskAcquireParams {
        project_id: project_id_for_workspace(workspace),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    };

    let first = api.create_for_test(acquire()).unwrap();
    wait_until(|| {
        matches!(
            store
                .read_task(first.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });
    api.set_config_option_for_test(TaskSetConfigOptionParams {
        task_id: first.task.task_id.clone(),
        config_id: "mode".into(),
        value: protocol_config_id("agent-full-access"),
        client_mutation_id: "remember-full-access".into(),
    })
    .unwrap();
    api.send(send_params(first.task.task_id.as_str(), "promote task"))
        .unwrap();

    let second = api.create_for_test(acquire()).unwrap();
    wait_until(|| {
        matches!(
            store
                .read_task(second.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });

    assert_eq!(
        task_config_id(
            &store.read_task(second.task.task_id.as_str()).unwrap(),
            "mode"
        ),
        Some("agent-full-access")
    );
    assert_eq!(
        agent.config_updates.lock().unwrap().as_slice(),
        [
            (
                first.task.task_id.as_str().to_string(),
                "agent-full-access".to_string()
            ),
            // The Send resumes the first session, which this Agent restores with its
            // default mode; the Task's chosen value is reapplied.
            (
                first.task.task_id.as_str().to_string(),
                "agent-full-access".to_string()
            ),
            (
                second.task.task_id.as_str().to_string(),
                "agent-full-access".to_string()
            ),
        ]
    );
}

#[test]
fn new_task_reconciles_dependent_options_from_complete_agent_responses() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let workspace = "/tmp/openaide-unit-workspace/app";
    store
        .write_task(&task_record("task-project-anchor", workspace))
        .unwrap();
    let agent = Arc::new(DependentConfigAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let acquire = || TaskAcquireParams {
        project_id: project_id_for_workspace(workspace),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    };

    let first = api.create_for_test(acquire()).unwrap();
    wait_until(|| {
        matches!(
            store
                .read_task(first.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });
    api.set_config_option_for_test(TaskSetConfigOptionParams {
        task_id: first.task.task_id.clone(),
        config_id: "model".into(),
        value: protocol_config_id("new-model"),
        client_mutation_id: "remember-model".into(),
    })
    .unwrap();
    api.set_config_option_for_test(TaskSetConfigOptionParams {
        task_id: first.task.task_id.clone(),
        config_id: "reasoning".into(),
        value: protocol_config_id("high"),
        client_mutation_id: "remember-reasoning".into(),
    })
    .unwrap();
    api.send(send_params(first.task.task_id.as_str(), "promote task"))
        .unwrap();

    let second = api.create_for_test(acquire()).unwrap();
    wait_until(|| {
        matches!(
            store
                .read_task(second.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });
    let second = store.read_task(second.task.task_id.as_str()).unwrap();

    assert_eq!(task_config_id(&second, "model"), Some("new-model"));
    assert_eq!(task_config_id(&second, "reasoning"), Some("high"));
    assert_eq!(
        agent
            .updates_for(second.task_id.as_str())
            .iter()
            .map(|(id, value)| (id.as_str(), value.as_str()))
            .collect::<Vec<_>>(),
        vec![("model", "new-model"), ("reasoning", "high")]
    );
}

#[test]
fn new_task_skips_a_remembered_value_the_agent_no_longer_offers() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let workspace = "/tmp/openaide-unit-workspace/app";
    store
        .write_task(&task_record("task-project-anchor", workspace))
        .unwrap();
    store
        .write_agent_config_preferences(&mode_config_catalog("retired-mode"))
        .unwrap();
    let agent = Arc::new(RememberedConfigAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(workspace),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .unwrap();
    wait_until(|| {
        matches!(
            store
                .read_task(created.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });

    assert_eq!(
        task_config_id(
            &store.read_task(created.task.task_id.as_str()).unwrap(),
            "mode"
        ),
        Some("agent")
    );
    assert!(agent.config_updates.lock().unwrap().is_empty());
}

#[test]
fn a_new_draft_after_release_receives_current_agent_preferences() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let workspace = "/tmp/openaide-unit-workspace/app";
    store
        .write_task(&task_record("task-project-anchor", workspace))
        .unwrap();
    let agent = Arc::new(RememberedConfigAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let acquire = || TaskAcquireParams {
        project_id: project_id_for_workspace(workspace),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    };

    let visible = api.create_for_test(acquire()).unwrap();
    wait_until(|| {
        matches!(
            store
                .read_task(visible.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });
    api.send(send_params(visible.task.task_id.as_str(), "promote task"))
        .unwrap();
    let stale = api.create_for_test(acquire()).unwrap();
    wait_until(|| {
        matches!(
            store
                .read_task(stale.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });
    api.release_for_test(TaskReleaseParams {
        task_id: stale.task.task_id.clone(),
    })
    .unwrap();

    api.set_config_option_for_test(TaskSetConfigOptionParams {
        task_id: visible.task.task_id.clone(),
        config_id: "mode".into(),
        value: protocol_config_id("agent-full-access"),
        client_mutation_id: "change-preference-after-release".into(),
    })
    .unwrap();
    let fresh = api.create_for_test(acquire()).unwrap();
    wait_until(|| {
        matches!(
            store
                .read_task(fresh.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });

    assert_ne!(fresh.task.task_id, stale.task.task_id);
    assert_eq!(
        task_config_id(
            &store.read_task(fresh.task.task_id.as_str()).unwrap(),
            "mode"
        ),
        Some("agent-full-access")
    );
}

#[test]
fn reopened_prepared_task_keeps_agent_options_after_runtime_restart() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let workspace = "/tmp/openaide-unit-workspace/app";
    store
        .write_task(&task_record("task-project-anchor", workspace))
        .unwrap();
    store
        .write_agent_config_preferences(&mode_config_catalog("agent-full-access"))
        .unwrap();
    let mut prepared = task_record("task-prepared", workspace);
    prepared.lifecycle = test_new_task_lifecycle();
    prepared.preparation = TaskPreparationRecord::Ready;
    prepared.agent_session_id = Some("session-task-prepared".to_string());
    prepared.config_options_catalog = Some(mode_config_catalog("agent"));
    store.write_task(&prepared).unwrap();
    let agent = Arc::new(RememberedConfigAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let reopened = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(workspace),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .unwrap();
    wait_until(|| {
        matches!(
            store
                .read_task(reopened.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });

    assert_eq!(reopened.task.task_id.as_str(), "task-prepared");
    assert_eq!(
        task_config_id(&store.read_task("task-prepared").unwrap(), "mode"),
        Some("agent")
    );
    assert!(agent.config_updates.lock().unwrap().is_empty());
}

#[test]
fn draft_preparation_keeps_catalogs_delivered_immediately_when_the_sink_attaches() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-project-anchor",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(ImmediatePreparationCatalogAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .unwrap();
    let task_id = created.task.task_id.clone();
    wait_until(|| {
        matches!(
            store.read_task(task_id.as_str()).unwrap().preparation,
            TaskPreparationRecord::Ready
        )
    });

    let prepared = api
        .open_for_test(TaskOpenParams {
            task_id: task_id.clone(),
        })
        .unwrap();

    assert_eq!(prepared.agent_config.state, LiveSessionDataState::Ready);
    assert_eq!(
        protocol_value_id(&prepared.agent_config.options[0].current_value),
        Some("gpt-5.5")
    );
    assert_eq!(prepared.agent_commands.state, LiveSessionDataState::Ready);
    assert_eq!(prepared.agent_commands.commands[0].name, "web");
}

#[test]
fn shutdown_marks_storage_clean_after_task_runtime_shutdown() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.shutdown().unwrap();

    let marker_path = temp.path().join(".openaide-runtime/storage-state.json");
    let marker: serde_json::Value =
        serde_json::from_slice(&std::fs::read(marker_path).unwrap()).unwrap();
    assert_eq!(marker["state"], "clean");
}

#[test]
fn startup_recovers_active_turn_left_by_previous_product_api_runtime() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-stale-turn", "/tmp/openaide-unit-workspace/app");
    record.status = TaskStatus::Active;
    record.active_turn_id = Some("turn-stale".to_string());
    record.agent_session_id = Some("session-stale".to_string());
    store.write_task(&record).unwrap();
    append_running_turn(&store, "task-stale-turn", "turn-stale");

    TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let recovered = store.read_task("task-stale-turn").unwrap();
    assert_eq!(recovered.status, TaskStatus::Inactive);
    assert_eq!(recovered.active_turn_id, None);
    assert_eq!(recovered.agent_session_id.as_deref(), Some("session-stale"));

    let messages = store.read_messages("task-stale-turn").unwrap();
    assert!(messages.iter().any(|message| {
        matches!(
            message.chat.message,
            NormalizedMessage::Activity {
                status: ActivityStatus::Interrupted,
                ..
            }
        )
    }));
    assert!(messages.iter().any(|message| {
        matches!(
            message.chat.message,
            NormalizedMessage::Interruption {
                reason: InterruptionReason::BackendUnavailable,
                recoverable: true,
                ..
            }
        )
    }));
}

#[test]
fn startup_settles_a_wait_left_without_a_turn() {
    // The previous process held a Question the Agent asked between turns.
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-stale-wait", "/tmp/openaide-unit-workspace/app");
    record.status = TaskStatus::Waiting;
    record.attention = Some(crate::tasks::attention::request_attention(
        "server-request-1",
        crate::storage::records::TaskAttentionReason::NeedsAnswer,
        "1".to_string(),
    ));
    store.write_task(&record).unwrap();

    TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let recovered = store.read_task("task-stale-wait").unwrap();
    assert_eq!(recovered.status, TaskStatus::Inactive);
    assert!(recovered.attention.is_none());
}

#[test]
fn create_persists_preparing_and_starts_one_native_session_asynchronously() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        config_catalog: Some(config_catalog("gpt-5")),
        commands_catalog: Some(command_catalog()),
        ..RecordingAgent::default()
    });
    agent.block_start.store(true, Ordering::SeqCst);
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let snapshot = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .unwrap();

    wait_until(|| agent.starts.load(Ordering::SeqCst) == 1);
    let preparing_record = store.read_task(snapshot.task.task_id.as_str()).unwrap();
    let too_early = api
        .send(send_params(snapshot.task.task_id.as_str(), "too soon"))
        .unwrap_err();
    agent.block_start.store(false, Ordering::SeqCst);

    assert!(matches!(
        snapshot.preparation,
        TaskPreparationSnapshot::Preparing { .. }
    ));
    assert_eq!(snapshot.agent_config.state, LiveSessionDataState::Loading);
    assert_eq!(
        snapshot.send_capability.state,
        TaskSendCapabilityState::Loading
    );
    assert!(matches!(
        preparing_record.preparation,
        TaskPreparationRecord::Preparing
    ));
    assert_eq!(preparing_record.agent_session_id, None);
    assert_eq!(too_early.code, ProtocolErrorCode::Conflict);
    assert!(store
        .read_messages(snapshot.task.task_id.as_str())
        .unwrap()
        .is_empty());

    wait_until(|| {
        matches!(
            store
                .read_task(snapshot.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });
    let ready = api
        .open_for_test(TaskOpenParams {
            task_id: snapshot.task.task_id.clone(),
        })
        .unwrap();

    assert!(matches!(ready.preparation, TaskPreparationSnapshot::Ready));
    assert_eq!(ready.agent_config.state, LiveSessionDataState::Ready);
    assert_eq!(
        protocol_value_id(&ready.agent_config.options[0].current_value),
        Some("gpt-5")
    );
    assert_eq!(ready.agent_commands.state, LiveSessionDataState::Ready);
    assert_eq!(ready.agent_commands.commands[0].name, "web");
    let accepted = api
        .send(send_params(snapshot.task.task_id.as_str(), "ready now"))
        .unwrap();
    assert!(accepted.turn_id.as_str().starts_with("turn_"));
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);
    assert_eq!(agent.starts.load(Ordering::SeqCst), 1);
    assert_eq!(agent.attaches.load(Ordering::SeqCst), 2);
    assert_eq!(
        store
            .read_task(snapshot.task.task_id.as_str())
            .unwrap()
            .agent_session_id,
        Some("recorded-session".to_string())
    );
}

#[test]
fn create_projects_native_session_start_failure_into_send_readiness() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        fail_start: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .unwrap();

    wait_until(|| {
        matches!(
            store
                .read_task(created.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Failed { .. }
        )
    });
    let failed_record = store.read_task(created.task.task_id.as_str()).unwrap();
    let failed = api
        .open_for_test(TaskOpenParams {
            task_id: created.task.task_id.clone(),
        })
        .unwrap();
    let rejected = api
        .send(send_params(created.task.task_id.as_str(), "do not commit"))
        .unwrap_err();

    assert!(matches!(
        failed.preparation,
        TaskPreparationSnapshot::Failed { .. }
    ));
    assert_eq!(failed.agent_config.state, LiveSessionDataState::Failed);
    assert_eq!(
        failed.send_capability.state,
        TaskSendCapabilityState::Failed
    );
    assert!(matches!(
        failed_record.preparation,
        TaskPreparationRecord::Failed { ref message, .. }
            if message.contains("agent failed to start")
    ));
    assert_eq!(failed_record.agent_session_id, None);
    assert_eq!(rejected.code, ProtocolErrorCode::Internal);
    assert_eq!(agent.starts.load(Ordering::SeqCst), 1);
    assert_eq!(agent.prompts.load(Ordering::SeqCst), 0);
    assert!(store
        .read_messages(created.task.task_id.as_str())
        .unwrap()
        .is_empty());
}

#[test]
fn task_preparation_resolves_custom_agent_secrets_through_typed_server_requests() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let resolved = Arc::new(Mutex::new(None));
    let agent = Arc::new(SecretResolvingAgent {
        resolved: resolved.clone(),
    });
    let registry = AgentRegistry::from_agent_catalog(vec![AgentCatalogRecord::custom(
        "custom.agent".to_string(),
        "Custom Agent".to_string(),
        "C".to_string(),
        true,
        "custom-agent".to_string(),
        "custom-agent".to_string(),
        Vec::new(),
        HashMap::new(),
        vec!["TOKEN".to_string()],
    )])
    .unwrap();
    let server_requests = ServerRequestRuntime::new();
    let api = TaskProductApi::new_with_server_requests(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        registry,
        agent,
        TaskUpdateNotifier::disabled(),
        server_requests.clone(),
    )
    .unwrap();

    // The client holds the key; it never subscribes to the Task.
    let delivery = Delivery {
        client_instance_id: ClientInstanceId::from("client-1"),
        connection_id: ConnectionId::new("connection-1"),
    };
    server_requests.observe_responder_available(delivery.clone(), AppServerTime::now());
    server_requests.declare_secret_keys(
        delivery.client_instance_id.clone(),
        vec!["openaide.agent.custom.agent.env.TOKEN".to_string()],
    );
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            agent_id: AgentId::from("custom.agent"),
            workspace_root: None,
        })
        .unwrap();
    let pending = crate::test_sync::wait_for("the routed secret request", || {
        server_requests
            .pending_for_client(&delivery.client_instance_id)
            .into_iter()
            .next()
    });
    let task_id = created.task.task_id.clone();
    server_requests.handle_response(
        delivery.client_instance_id,
        pending.request_id.clone(),
        ServerRequestAnswer::Result(serde_json::json!({ "value": "resolved-secret" })),
        AppServerTime::now(),
    );

    wait_until(|| {
        matches!(
            store.read_task(task_id.as_str()).unwrap().preparation,
            TaskPreparationRecord::Ready
        )
    });
    assert_eq!(
        resolved.lock().unwrap().as_ref(),
        Some(&HashMap::from([(
            "TOKEN".to_string(),
            "resolved-secret".to_string()
        )]))
    );
}

#[test]
fn create_closes_native_session_when_preparation_event_attachment_fails() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        fail_attach: true,
        config_catalog: Some(config_catalog("gpt-5")),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .unwrap();

    wait_until(|| {
        matches!(
            store
                .read_task(created.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Failed { .. }
        )
    });
    let failed = store.read_task(created.task.task_id.as_str()).unwrap();

    assert_eq!(failed.agent_session_id.as_deref(), Some("recorded-session"));
    assert_eq!(failed.config_options_catalog, None);
    assert_eq!(failed.agent_commands_catalog, None);
    assert_eq!(agent.starts.load(Ordering::SeqCst), 1);
    assert_eq!(agent.attaches.load(Ordering::SeqCst), 1);
    assert_eq!(agent.closes.load(Ordering::SeqCst), 1);
}

#[test]
fn first_send_reuses_the_native_session_prepared_during_create() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .unwrap();
    assert_eq!(created.task.title, None);
    wait_until(|| {
        matches!(
            store
                .read_task(created.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });
    api.send(send_params(created.task.task_id.as_str(), "hello"))
        .unwrap();

    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);
    assert_eq!(agent.starts.load(Ordering::SeqCst), 1);
    assert_eq!(agent.attaches.load(Ordering::SeqCst), 2);
    assert_eq!(
        agent.prompt_calls.lock().unwrap().as_slice(),
        &[("recorded-session".to_string(), "hello".to_string())]
    );
    assert_eq!(
        store
            .read_task(created.task.task_id.as_str())
            .unwrap()
            .agent_session_id
            .as_deref(),
        Some("recorded-session")
    );
    assert_eq!(
        store
            .read_task(created.task.task_id.as_str())
            .unwrap()
            .title,
        TaskTitle::new("hello", TaskTitleSource::Prompt)
    );
}

#[test]
fn first_send_promotes_new_task_with_prompt_title() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(RecordingAgent::default()),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .unwrap();
    wait_until(|| {
        matches!(
            store
                .read_task(created.task.task_id.as_str())
                .unwrap()
                .preparation,
            TaskPreparationRecord::Ready
        )
    });

    let accepted = api
        .send(send_params(
            created.task.task_id.as_str(),
            "  Explain why session titles are missing and repair their synchronization safely  ",
        ))
        .unwrap();

    let title = accepted
        .task
        .task
        .title
        .expect("first Send supplies a title");
    assert_eq!(
        title.value,
        "Explain why session titles are missing and repair their sync..."
    );
    assert_eq!(title.source, ProtocolTaskTitleSource::Prompt);
}

#[test]
fn set_title_preserves_and_restores_the_latest_automatic_title() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let workspace = "/tmp/openaide-title-workspace/app";
    let mut record = task_record("task-title", workspace);
    record.title = crate::storage::records::TaskTitleState::from_title(TaskTitle::new(
        "Agent title",
        TaskTitleSource::Agent,
    ));
    let last_activity = record.last_activity.clone();
    store.write_task(&record).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let client = crate::attachment_runtime::AttachmentOwner::test_client_instance_id();

    let renamed = api
        .set_task_title(
            &client,
            TaskSetTitleParams {
                task_id: "task-title".into(),
                title: TaskTitleSelection::User {
                    value: "  My\ncustom   title  ".to_string(),
                },
            },
        )
        .unwrap();
    assert_eq!(renamed.title.unwrap().value, "My custom title");

    let mut current = store.read_task("task-title").unwrap();
    assert!(current.set_agent_title("New Agent title"));
    store.write_task(&current).unwrap();

    let reset = api
        .set_task_title(
            &client,
            TaskSetTitleParams {
                task_id: "task-title".into(),
                title: TaskTitleSelection::Automatic,
            },
        )
        .unwrap();
    let title = reset.title.expect("reset restores the automatic title");
    assert_eq!(title.value, "New Agent title");
    assert_eq!(title.source, ProtocolTaskTitleSource::Agent);
    assert_eq!(
        store.read_task("task-title").unwrap().last_activity,
        last_activity
    );
}

#[test]
fn set_title_validates_user_input_and_rejects_archived_tasks() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let workspace = "/tmp/openaide-title-validation/app";
    store
        .write_task(&task_record("task-title", workspace))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let client = crate::attachment_runtime::AttachmentOwner::test_client_instance_id();

    let blank = api
        .set_task_title(
            &client,
            TaskSetTitleParams {
                task_id: "task-title".into(),
                title: TaskTitleSelection::User {
                    value: " \n ".to_string(),
                },
            },
        )
        .unwrap_err();
    assert_eq!(blank.code, ProtocolErrorCode::ValidationFailed);
    assert_eq!(
        blank.target.and_then(|target| target.field),
        Some("title.value".to_string())
    );

    let mut archived = store.read_task("task-title").unwrap();
    archived.lifecycle = TaskLifecycle::Archived;
    store.write_task(&archived).unwrap();
    let archived_error = api
        .set_task_title(
            &client,
            TaskSetTitleParams {
                task_id: "task-title".into(),
                title: TaskTitleSelection::Automatic,
            },
        )
        .unwrap_err();
    assert_eq!(archived_error.code, ProtocolErrorCode::Conflict);
}

#[test]
fn set_pinned_persists_without_advancing_task_activity_and_is_idempotent() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let record = task_record("task-pinned", "/tmp/openaide-pin-workspace/app");
    let last_activity = record.last_activity.clone();
    store.write_task(&record).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let client = crate::attachment_runtime::AttachmentOwner::test_client_instance_id();

    let pinned = api
        .set_task_pinned(
            &client,
            TaskSetPinnedParams {
                task_id: "task-pinned".into(),
                pinned: true,
            },
        )
        .unwrap();
    assert!(pinned.pinned);

    let stored = store.read_task("task-pinned").unwrap();
    assert!(stored.pinned);
    assert_eq!(stored.last_activity, last_activity);
    let committed_revision = stored.revision;

    let repeated = api
        .set_task_pinned(
            &client,
            TaskSetPinnedParams {
                task_id: "task-pinned".into(),
                pinned: true,
            },
        )
        .unwrap();
    assert!(repeated.pinned);
    assert_eq!(
        store.read_task("task-pinned").unwrap().revision,
        committed_revision
    );
}

#[test]
fn permission_policy_is_task_scoped_durable_and_does_not_advance_activity() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let record = task_record("task-policy", "/tmp/openaide-policy-workspace/app");
    let last_activity = record.last_activity.clone();
    store.write_task(&record).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let client = crate::attachment_runtime::AttachmentOwner::test_client_instance_id();

    let changed = api
        .set_task_permission_policy(
            &client,
            TaskSetPermissionPolicyParams {
                task_id: "task-policy".into(),
                policy: TaskPermissionPolicy::AutoApprove,
            },
        )
        .unwrap();
    assert_eq!(changed.permission_policy, TaskPermissionPolicy::AutoApprove);
    let stored = store.read_task("task-policy").unwrap();
    assert_eq!(stored.permission_policy, TaskPermissionPolicy::AutoApprove);
    assert_eq!(stored.last_activity, last_activity);
    let revision = stored.revision;

    api.set_task_permission_policy(
        &client,
        TaskSetPermissionPolicyParams {
            task_id: "task-policy".into(),
            policy: TaskPermissionPolicy::AutoApprove,
        },
    )
    .unwrap();
    assert_eq!(store.read_task("task-policy").unwrap().revision, revision);
}

#[test]
fn permission_policy_change_publishes_a_task_delta() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let record = task_record(
        "task-policy-delta",
        "/tmp/openaide-policy-delta-workspace/app",
    );
    store.write_task(&record).unwrap();
    let (notifier, updates) = TaskUpdateNotifier::channel();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        notifier,
    )
    .unwrap();
    let client = crate::attachment_runtime::AttachmentOwner::test_client_instance_id();

    api.set_task_permission_policy(
        &client,
        TaskSetPermissionPolicyParams {
            task_id: "task-policy-delta".into(),
            policy: TaskPermissionPolicy::AutoApprove,
        },
    )
    .unwrap();

    let update = updates
        .try_recv()
        .expect("permission change must publish a Task update");
    let TaskUpdateKind::Changed(change) = update.kind else {
        panic!("expected a changed Task update");
    };
    assert_eq!(
        change.changes.permission_policy,
        Some(TaskPermissionPolicy::AutoApprove)
    );
}

#[test]
fn user_can_close_an_incomplete_plan_and_retain_it_in_chat() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-close-plan", "/tmp/openaide-close-plan-workspace/app");
    record.current_plan = Some(AgentPlan {
        entries: vec![
            AgentPlanEntry {
                content: "Inspect projection".to_string(),
                priority: AgentPlanPriority::High,
                status: AgentPlanStatus::Completed,
            },
            AgentPlanEntry {
                content: "Render close action".to_string(),
                priority: AgentPlanPriority::Medium,
                status: AgentPlanStatus::InProgress,
            },
        ],
    });
    store.write_task(&record).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let client = crate::attachment_runtime::AttachmentOwner::test_client_instance_id();

    let snapshot = api
        .close_task_plan(
            &client,
            TaskClosePlanParams {
                task_id: "task-close-plan".into(),
            },
        )
        .unwrap();

    assert!(snapshot.current_plan.is_none());
    let closed_plan = snapshot
        .chat
        .items
        .iter()
        .flat_map(|item| &item.parts)
        .find_map(|part| match part {
            MessagePart::ClosedPlan { entries } => Some(entries),
            _ => None,
        })
        .expect("the user-closed Plan remains in Chat");
    assert_eq!(closed_plan.len(), 2);
    assert_eq!(closed_plan[1].content, "Render close action");
    assert_eq!(
        closed_plan[1].status,
        openaide_app_server_protocol::snapshot::AgentPlanStatusSnapshot::InProgress
    );
    assert!(store
        .read_task("task-close-plan")
        .unwrap()
        .current_plan
        .is_none());
}

#[test]
fn acquire_returns_while_prepared_session_resume_is_blocked() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut draft = task_record("task-draft", "/tmp/openaide-unit-workspace/app");
    draft.lifecycle = test_new_task_lifecycle();
    draft.agent_session_id = Some("prepared-session".to_string());
    store.write_task(&draft).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_resume: AtomicBool::new(true),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let acquired = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .unwrap();
    assert_eq!(acquired.task.task_id.as_str(), "task-draft");
    agent.block_resume.store(false, Ordering::SeqCst);
    wait_until(|| {
        matches!(
            store.read_task("task-draft").unwrap().preparation,
            TaskPreparationRecord::Ready
        )
    });
    let (finished_tx, finished_rx) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        let result = api.send(send_params("task-draft", "hello"));
        finished_tx.send(result).unwrap();
    });

    let accepted = finished_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("task/send must not wait for ACP session resume")
        .unwrap();
    assert!(accepted.task.chat.items.iter().any(|item| {
        item.role == openaide_app_server_protocol::snapshot::ChatRole::User
            && matches!(item.parts.first(), Some(MessagePart::Text { text }) if text == "hello")
    }));
}

#[test]
fn resumed_identity_only_session_preserves_known_image_capability() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut draft = task_record("task-draft", "/tmp/openaide-unit-workspace/app");
    draft.lifecycle = test_new_task_lifecycle();
    draft.agent_session_id = Some("known-session".to_string());
    draft.supports_image_input = true;
    store.write_task(&draft).unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.create_for_test(TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    })
    .unwrap();
    wait_until(|| {
        matches!(
            store.read_task("task-draft").unwrap().preparation,
            TaskPreparationRecord::Ready
        )
    });

    assert!(store.read_task("task-draft").unwrap().supports_image_input);
}

#[test]
fn acquiring_recovers_a_prepared_task_whose_native_session_is_missing() {
    let temp = tempfile::tempdir().unwrap();
    let state_root = temp.path().to_path_buf();
    let store = Store::open(state_root.clone()).unwrap();
    let mut draft = task_record("task-draft", "/tmp/openaide-unit-workspace/app");
    draft.lifecycle = test_new_task_lifecycle();
    draft.agent_session_id = Some("missing-session".to_string());
    draft.config_options_catalog = Some(config_catalog("gpt-5"));
    draft.agent_commands_catalog = Some(command_catalog());
    store.write_task(&draft).unwrap();
    drop(store);
    let store = Store::open(state_root).unwrap();
    let agent = Arc::new(RecordingAgent {
        fail_list: true,
        resume_session_missing: true,
        config_catalog: Some(config_catalog("gpt-5.5")),
        commands_catalog: Some(command_catalog()),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let params = TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    };
    let recovered = api.create_for_test(params).unwrap();
    assert_eq!(recovered.task.task_id.as_str(), "task-draft");
    wait_until(|| {
        matches!(
            store.read_task("task-draft").unwrap().preparation,
            TaskPreparationRecord::Ready
        )
    });

    assert!(!store.read_task("task-draft").unwrap().tombstoned);
    assert_eq!(agent.resumes.load(Ordering::SeqCst), 1);
    assert_eq!(agent.loads.load(Ordering::SeqCst), 0);
    assert_eq!(agent.starts.load(Ordering::SeqCst), 1);
    assert_eq!(agent.prompts.load(Ordering::SeqCst), 0);
    assert_eq!(
        store.read_task("task-draft").unwrap().agent_session_id,
        Some("recorded-session".to_string())
    );
    assert!(
        store
            .read_task("task-draft")
            .unwrap()
            .native_session_data_freshness
            .is_fresh(),
        "a replacement Native Session owns fresh config and command catalogs"
    );
    let snapshot = project_stored_task_snapshot(
        crate::tasks::snapshot::build_snapshot(&store, "task-draft", 100).unwrap(),
    )
    .unwrap();
    assert_eq!(snapshot.agent_config.state, LiveSessionDataState::Ready);
    assert_eq!(snapshot.agent_commands.state, LiveSessionDataState::Ready);
}

#[test]
fn acquiring_a_stale_prepared_task_republishes_controls_after_replacing_its_missing_session() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut draft = task_record("task-draft", "/tmp/openaide-unit-workspace/app");
    draft.lifecycle = test_new_task_lifecycle();
    draft.agent_session_id = Some("missing-session".to_string());
    draft.config_options_catalog = Some(config_catalog("gpt-5"));
    draft.agent_commands_catalog = Some(command_catalog());
    assert!(draft.clear_process_local_agent_state());
    store.write_task(&draft).unwrap();
    let agent = Arc::new(RecordingAgent {
        config_catalog: Some(config_catalog("gpt-5.5")),
        commands_catalog: Some(command_catalog()),
        resume_session_missing: true,
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.create_for_test(TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    })
    .unwrap();
    wait_until(|| {
        matches!(
            store.read_task("task-draft").unwrap().preparation,
            TaskPreparationRecord::Ready
        )
    });

    let stored = store.read_task("task-draft").unwrap();
    let snapshot = project_stored_task_snapshot(
        crate::tasks::snapshot::build_snapshot(&store, "task-draft", 100).unwrap(),
    )
    .unwrap();
    assert!(stored.native_session_data_freshness.is_fresh());
    assert_eq!(snapshot.agent_config.state, LiveSessionDataState::Ready);
    assert_eq!(
        protocol_value_id(&snapshot.agent_config.options[0].current_value),
        Some("gpt-5.5")
    );
    assert_eq!(snapshot.agent_commands.state, LiveSessionDataState::Ready);
}

#[test]
fn send_projects_agent_config_catalog_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        config_catalog: Some(config_catalog("gpt-5")),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.send(send_params("task-existing", "hello")).unwrap();
    let task_id = "task-existing";

    wait_until(|| {
        store
            .read_task(task_id)
            .ok()
            .and_then(|task| task.config_options_catalog)
            .is_some()
    });

    let opened = project_stored_task_snapshot(
        crate::tasks::snapshot::build_snapshot(&store, task_id, 100).unwrap(),
    )
    .unwrap();

    assert_eq!(opened.agent_config.options.len(), 1);
    let option = &opened.agent_config.options[0];
    assert_eq!(option.config_id.as_str(), "model");
    assert_eq!(option.label, "Model");
    assert_eq!(option.description.as_deref(), Some("Select model"));
    assert_eq!(option.category.as_deref(), Some("model"));
    assert_eq!(protocol_value_id(&option.current_value), Some("gpt-5"));
    assert_eq!(option.values.len(), 2);
    assert_eq!(option.values[1].value, "gpt-5.5");
    assert_eq!(option.values[1].label, "GPT 5.5");
}

#[test]
fn send_projects_agent_command_catalog_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        commands_catalog: Some(command_catalog()),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.send(send_params("task-existing", "hello")).unwrap();
    let task_id = "task-existing";

    wait_until(|| {
        store
            .read_task(task_id)
            .ok()
            .and_then(|task| task.agent_commands_catalog)
            .is_some()
    });

    let opened = project_stored_task_snapshot(
        crate::tasks::snapshot::build_snapshot(&store, task_id, 100).unwrap(),
    )
    .unwrap();

    assert_eq!(opened.agent_commands.state, LiveSessionDataState::Ready);
    assert_eq!(opened.agent_commands.commands.len(), 1);
    let command = &opened.agent_commands.commands[0];
    assert_eq!(command.name, "web");
    assert_eq!(command.description, "Search the web");
    assert_eq!(
        command.input.as_ref().map(|input| input.hint.as_str()),
        Some("query")
    );
}

#[test]
fn startup_marks_abandoned_preparation_failed_for_its_owner() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-preparing", "/tmp/openaide-unit-workspace/app");
    task.lifecycle = test_new_task_lifecycle();
    task.preparation = TaskPreparationRecord::Preparing;
    task.agent_session_id = Some("bound-before-attach".to_string());
    task.config_options_catalog = Some(config_catalog("gpt-5.5"));
    task.agent_commands_catalog = Some(command_catalog());
    task.model_id = Some("gpt-5.5".to_string());
    store.write_task(&task).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let record = store.read_task("task-preparing").unwrap();
    assert!(matches!(
        record.preparation,
        TaskPreparationRecord::Failed { .. }
    ));
    assert!(!record.tombstoned);
    assert_eq!(
        record.agent_session_id.as_deref(),
        Some("bound-before-attach")
    );
    assert_eq!(record.config_options_catalog, None);
    assert_eq!(record.agent_commands_catalog, None);
    assert_eq!(record.model_id.as_deref(), Some("gpt-5.5"));
    let rejected = api
        .send(send_params("task-preparing", "hello"))
        .unwrap_err();
    assert_eq!(rejected.code, ProtocolErrorCode::Internal);
    assert!(store.read_messages("task-preparing").unwrap().is_empty());
}

#[test]
fn create_rejects_unknown_project() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let error = api
        .create_for_test(TaskAcquireParams {
            project_id: ProjectId::from("project-missing"),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::NotFound);
}

#[test]
fn create_accepts_new_workspace_root_for_unknown_project() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let workspace_root = "/tmp/openaide-unit-workspace/new-app";
    std::fs::create_dir_all(workspace_root).unwrap();

    let snapshot = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: Some(workspace_root.to_string()),
        })
        .unwrap();

    let record = store.read_task(snapshot.task.task_id.as_str()).unwrap();
    assert_eq!(record.workspace_root, workspace_root);
    assert_eq!(
        snapshot.task.project_id,
        project_id_for_workspace(workspace_root)
    );
}

#[test]
fn create_rejects_mismatched_new_workspace_root_project_id() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let error = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/other"),
            agent_id: AgentId::from("codex"),
            workspace_root: Some("/tmp/openaide-unit-workspace/new-app".to_string()),
        })
        .unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::NotFound);
}

#[test]
fn workspace_directory_lists_child_directories_for_picker() {
    let temp = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let store = Store::open(state.path().to_path_buf()).unwrap();
    let workspace_parent = temp.path().join("workspaces");
    std::fs::create_dir(&workspace_parent).unwrap();
    std::fs::create_dir(workspace_parent.join("app")).unwrap();
    std::fs::write(workspace_parent.join("README.md"), "readme").unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let result = api
        .workspace_directory(WorkspaceListDirectoryParams {
            path: workspace_parent.to_string_lossy().to_string(),
        })
        .unwrap();

    assert_eq!(result.entries.len(), 1);
    assert_eq!(result.entries[0].label, "app");
    assert!(result.entries[0].path.ends_with("/app"));
}

fn workspace_browser_api(state: &std::path::Path) -> TaskProductApi {
    let store = Store::open(state.to_path_buf()).unwrap();
    TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap()
}

fn create_folder(
    api: &TaskProductApi,
    parent: &std::path::Path,
    name: &str,
) -> Result<WorkspaceListDirectoryResult, ProtocolError> {
    api.create_workspace_directory(WorkspaceCreateDirectoryParams {
        parent_path: parent.to_string_lossy().to_string(),
        name: name.to_string(),
    })
}

#[test]
fn workspace_create_directory_creates_and_lists_the_new_folder() {
    let temp = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let api = workspace_browser_api(state.path());

    let result = create_folder(&api, temp.path(), "  new-app  ").unwrap();

    assert!(temp.path().join("new-app").is_dir());
    assert_eq!(result.directory.label, "new-app");
    assert_eq!(
        result.directory.parent_path.as_deref(),
        Some(temp.path().to_string_lossy().as_ref())
    );
    assert!(result.entries.is_empty());
}

#[test]
fn workspace_create_directory_reports_an_existing_folder_instead_of_reusing_it() {
    let temp = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let api = workspace_browser_api(state.path());
    std::fs::create_dir(temp.path().join("app")).unwrap();

    let error = create_folder(&api, temp.path(), "app").unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::Conflict);
}

#[test]
fn workspace_create_directory_accepts_only_one_path_segment() {
    let temp = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let api = workspace_browser_api(state.path());

    for name in ["", "   ", ".", "..", "a/b", "a\\b", "../escape"] {
        let error = create_folder(&api, temp.path(), name).unwrap_err();
        assert_eq!(error.code, ProtocolErrorCode::ValidationFailed, "{name:?}");
    }
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
}

#[test]
fn workspace_create_directory_requires_an_existing_absolute_parent() {
    let temp = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let api = workspace_browser_api(state.path());

    let missing = create_folder(&api, &temp.path().join("gone"), "app").unwrap_err();
    let relative = create_folder(&api, std::path::Path::new("relative"), "app").unwrap_err();

    assert_eq!(missing.code, ProtocolErrorCode::NotFound);
    assert!(!temp.path().join("gone").exists());
    assert_eq!(relative.code, ProtocolErrorCode::ValidationFailed);
}

#[test]
fn create_rejects_unknown_agent() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let error = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            agent_id: AgentId::from("missing-agent"),
            workspace_root: None,
        })
        .unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::CapabilityUnavailable);
}

#[test]
fn list_agent_sessions_filters_already_adopted_native_sessions() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("mock-session".to_string());
    store.write_task(&task).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let result = api
        .list_agent_sessions(AgentListSessionsParams {
            agent_id: AgentId::from("codex"),
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            cursor: None,
        })
        .unwrap();

    assert!(result.sessions.is_empty());
}

#[test]
fn list_agent_sessions_does_not_replace_owned_task_title_from_catalog() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    task.title = crate::storage::records::TaskTitleState::from_title(TaskTitle::new(
        "Prompt fallback",
        TaskTitleSource::Prompt,
    ));
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "native-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: Some("Agent catalog title".to_string()),
            last_activity: None,
            updated_at: None,
        }]),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let result = api
        .list_agent_sessions(AgentListSessionsParams {
            agent_id: AgentId::from("codex"),
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            cursor: None,
        })
        .unwrap();

    assert!(result.sessions.is_empty());
    assert_eq!(
        store.read_task("task-existing").unwrap().title,
        TaskTitle::new("Prompt fallback", TaskTitleSource::Prompt)
    );
}

#[test]
fn native_session_adoption_is_scoped_by_agent_not_workspace() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "project-a-task",
            "/tmp/openaide-unit-workspace/a",
        ))
        .unwrap();
    store
        .write_task(&task_record(
            "project-b-task",
            "/tmp/openaide-unit-workspace/b",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "shared-native-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/b".to_string(),
            title: Some("Shared session".to_string()),
            updated_at: None,
            last_activity: None,
        }]),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.list_agent_sessions(AgentListSessionsParams {
        agent_id: AgentId::from("codex"),
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/a"),
        cursor: None,
    })
    .expect("discover shared session");
    let params = |_workspace: &str, agent_id: &str| TaskAdoptNativeSessionParams {
        agent_id: AgentId::from(agent_id),
        native_session_id: "shared-native-session".to_string(),
    };

    let adopted = api
        .adopt_native_session(params("/tmp/openaide-unit-workspace/a", "codex"))
        .expect("first Agent session owner");
    assert_eq!(
        adopted.lifecycle,
        openaide_app_server_protocol::snapshot::TaskLifecycle::Open
    );
    assert_eq!(
        adopted.task.title,
        Some(openaide_app_server_protocol::snapshot::TaskTitle {
            value: "Shared session".to_string(),
            source: openaide_app_server_protocol::snapshot::TaskTitleSource::Agent,
        })
    );
    let listed = api
        .list_agent_sessions(AgentListSessionsParams {
            agent_id: AgentId::from("codex"),
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/b"),
            cursor: None,
        })
        .expect("list Agent sessions in another workspace");
    assert!(
        listed.sessions.is_empty(),
        "an Agent session owned in another workspace must not be offered for adoption"
    );
    let duplicate = api
        .adopt_native_session(params("/tmp/openaide-unit-workspace/b", "codex"))
        .expect("repeat adoption converges on the existing Task");
    assert_eq!(duplicate.task.task_id, adopted.task.task_id);
    api.list_agent_sessions(AgentListSessionsParams {
        agent_id: AgentId::from("opencode"),
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/b"),
        cursor: None,
    })
    .expect("discover same id for the other Agent");
    api.adopt_native_session(params("/tmp/openaide-unit-workspace/b", "opencode"))
        .expect("another Agent may reuse the same native session id");
}

#[test]
fn adopting_native_session_preserves_its_listed_activity_time() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "project-task",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "native-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: Some("Existing session".to_string()),
            last_activity: None,
            updated_at: Some("2026-01-02T03:04:05.000Z".to_string()),
        }]),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.list_agent_sessions(AgentListSessionsParams {
        agent_id: AgentId::from("codex"),
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        cursor: None,
    })
    .unwrap();
    let adopted = api
        .adopt_native_session(TaskAdoptNativeSessionParams {
            agent_id: AgentId::from("codex"),
            native_session_id: "native-session".to_string(),
        })
        .unwrap();

    assert_eq!(adopted.task.last_activity, "2026-01-02T03:04:05.000Z");
}

#[test]
fn adopting_a_native_session_with_an_active_writer_returns_a_recoverable_conflict() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "project-task",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "native-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: Some("Existing session".to_string()),
            last_activity: None,
            updated_at: None,
        }]),
        fail_load_with_active_writer: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.list_agent_sessions(AgentListSessionsParams {
        agent_id: AgentId::from("codex"),
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        cursor: None,
    })
    .expect("discover active native session");

    let error = api
        .adopt_native_session(TaskAdoptNativeSessionParams {
            agent_id: AgentId::from("codex"),
            native_session_id: "native-session".to_string(),
        })
        .expect_err("another writer must prevent adoption");

    assert_eq!(error.code, ProtocolErrorCode::Conflict);
    assert_eq!(
        error.message,
        "Native Session is currently in use elsewhere"
    );
    assert!(error.recoverable);
    assert_eq!(store.list_tasks().unwrap().len(), 1);
}

#[test]
fn adopting_native_session_persists_replayed_tool_details_with_the_new_task() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "project-task",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "native-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: Some("Existing session".to_string()),
            last_activity: None,
            updated_at: None,
        }]),
        replayed_messages: Mutex::new(vec![NormalizedMessage::Activity {
            id: "activity-1".to_string(),
            title: "Edited a file".to_string(),
            status: ActivityStatus::Completed,
            created_at: "2026-01-02T03:04:05.000Z".to_string(),
            collapsed: true,
            steps: vec![ActivityStep::Tool {
                background_outcome: None,
                tool_call_id: Some("tool-1".to_string()),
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
                        path: "/tmp/openaide-unit-workspace/app/src/main.rs".to_string(),
                        old_text: Some("old".to_string()),
                        new_text: "new".to_string(),
                    }],
                    input: None,
                    output: None,
                })),
                permission_outcomes: Vec::new(),
                pending: false,
            }],
        }]),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.list_agent_sessions(AgentListSessionsParams {
        agent_id: AgentId::from("codex"),
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        cursor: None,
    })
    .expect("discover replayable session");
    let adopted = api
        .adopt_native_session(TaskAdoptNativeSessionParams {
            agent_id: AgentId::from("codex"),
            native_session_id: "native-session".to_string(),
        })
        .expect("adopt replayed session with tool details");

    assert_eq!(adopted.chat.items.len(), 1);
    let task_id = adopted.task.task_id.as_str();
    let stored = store.read_messages(task_id).unwrap();
    let NormalizedMessage::Activity { steps, .. } = &stored[0].chat.message else {
        panic!("expected replayed activity");
    };
    let ActivityStep::Tool {
        detail_artifact_id,
        details,
        ..
    } = &steps[0]
    else {
        panic!("expected replayed tool step");
    };
    assert!(detail_artifact_id.is_some());
    assert!(details.is_none());
}

#[test]
fn list_agent_sessions_hides_a_native_session_while_draft_ownership_is_committing() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_attach: AtomicBool::new(true),
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "recorded-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: Some("New task".to_string()),
            updated_at: None,
            last_activity: None,
        }]),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.create_for_test(TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    })
    .unwrap();
    wait_until(|| agent.attaches.load(Ordering::SeqCst) == 1);

    let result = api
        .list_agent_sessions(AgentListSessionsParams {
            agent_id: AgentId::from("codex"),
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            cursor: None,
        })
        .unwrap();
    agent.block_attach.store(false, Ordering::SeqCst);

    assert!(result.sessions.is_empty());
}

#[test]
fn list_agent_sessions_skips_filtered_empty_pages() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(PagedSessionAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let result = api
        .list_agent_sessions(AgentListSessionsParams {
            agent_id: AgentId::from("codex"),
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            cursor: None,
        })
        .unwrap();

    assert_eq!(
        agent.requested_cursors(),
        vec![None, Some("page-2".to_string())]
    );
    assert_eq!(
        result
            .sessions
            .iter()
            .map(|session| session.session_id.as_str())
            .collect::<Vec<_>>(),
        vec!["matching-session"]
    );
    assert_eq!(result.next_cursor.as_deref(), Some("page-3"));
}

#[test]
fn native_session_archive_and_restore_do_not_contact_the_agent() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let reference = crate::native_sessions::catalog::NativeSessionRef::new("codex", "native-1");
    api.native_session_catalog()
        .record_page(
            project_id_for_workspace("/tmp/openaide-unit-workspace/app").as_str(),
            "/tmp/openaide-unit-workspace/app",
            vec![crate::native_sessions::catalog::NativeSessionObservation {
                reference: reference.clone(),
                title: Some("Native Session".to_string()),
                last_activity: None,
            }],
        )
        .unwrap();

    let archived = api
        .archive_native_session(NativeSessionArchiveParams {
            agent_id: AgentId::from("codex"),
            native_session_id: "native-1".to_string(),
        })
        .unwrap();
    let restored = api
        .restore_native_session(NativeSessionRestoreParams {
            agent_id: AgentId::from("codex"),
            native_session_id: "native-1".to_string(),
        })
        .unwrap();

    assert!(archived.archived);
    assert!(!restored.archived);
    assert!(!api.native_session_catalog().is_archived(&reference));
    assert_eq!(agent.list_calls.load(Ordering::SeqCst), 0);
    assert_eq!(agent.loads.load(Ordering::SeqCst), 0);
}

#[test]
fn native_session_archive_rejects_task_owned_identity() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-owned", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-owned".to_string());
    store.write_task(&task).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        Arc::new(RecordingAgent::default()),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let reference = crate::native_sessions::catalog::NativeSessionRef::new("codex", "native-owned");
    api.native_session_catalog()
        .record_page(
            project_id_for_workspace("/tmp/openaide-unit-workspace/app").as_str(),
            "/tmp/openaide-unit-workspace/app",
            vec![crate::native_sessions::catalog::NativeSessionObservation {
                reference: reference.clone(),
                title: None,
                last_activity: None,
            }],
        )
        .unwrap();

    let error = api
        .archive_native_session(NativeSessionArchiveParams {
            agent_id: AgentId::from("codex"),
            native_session_id: "native-owned".to_string(),
        })
        .unwrap_err();

    assert_eq!(
        error.code,
        openaide_app_server_protocol::errors::ProtocolErrorCode::Conflict
    );
    assert!(!api.native_session_catalog().is_archived(&reference));
}

#[test]
fn task_native_session_fork_records_the_returned_agent_identity() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-source", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-source".to_string());
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let result = api
        .fork_native_session(
            &ClientInstanceId::from("client-a"),
            NativeSessionForkParams {
                source: NativeSessionForkSource::Task {
                    task_id: TaskId::from("task-source"),
                },
            },
        )
        .unwrap();

    assert_eq!(result.reference.agent_id.as_str(), "codex");
    assert_eq!(result.reference.session_id, "forked-session");
    assert_eq!(agent.forks.load(Ordering::SeqCst), 1);
    let entry = api
        .native_session_catalog()
        .entry(&crate::native_sessions::catalog::NativeSessionRef::new(
            "codex",
            "forked-session",
        ))
        .unwrap();
    assert_eq!(
        entry.local_fallback_title.as_deref(),
        Some("Fork of Existing")
    );
}

#[test]
fn list_agent_sessions_stops_when_empty_pages_cycle_between_cursors() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(CyclingEmptySessionAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let result = api
        .list_agent_sessions(AgentListSessionsParams {
            agent_id: AgentId::from("codex"),
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            cursor: None,
        })
        .expect("a cursor cycle is treated as exhausted history");

    assert!(result.sessions.is_empty());
    assert_eq!(result.next_cursor, None);
    assert_eq!(
        agent.requested_cursors(),
        vec![None, Some("page-2".to_string()), Some("page-3".to_string()),]
    );
}

#[test]
fn background_native_catalog_refresh_stops_when_a_page_adds_no_session_identity() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("missing-native-session".to_string());
    store.write_task(&task).unwrap();
    let agent = Arc::new(CyclingEmptySessionAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.refresh_native_session_catalogs().unwrap();
    assert_eq!(
        agent.requested_cursors(),
        vec![None; BUILT_IN_AGENT_METADATA.len()]
    );
}

#[test]
fn targeted_native_catalog_refresh_discovers_sessions_for_a_newly_added_project() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace_root = temp.path().join("project-with-agent-history");
    std::fs::create_dir_all(&workspace_root).unwrap();
    let configured_projects = ConfiguredProjectRoots::default();
    configured_projects
        .enable_persistence(store.clone())
        .unwrap();
    let resolver = StorageProjectResolver::new_with_configured_roots(
        store.clone(),
        configured_projects.clone(),
    );
    let agent = Arc::new(RecordingAgent {
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "native-existing".to_string(),
            cwd: workspace_root.to_string_lossy().to_string(),
            title: Some("Existing Agent session".to_string()),
            last_activity: Some("2026-08-01T00:00:00Z".to_string()),
            updated_at: Some("2026-08-01T00:00:00Z".to_string()),
        }]),
        filter_listed_sessions_by_cwd: true,
        ..Default::default()
    });
    let api = TaskProductApi::new_with_server_requests_and_projects(
        store,
        Arc::new(resolver),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
        ServerRequestRuntime::new(),
        configured_projects.clone(),
        crate::agent::status_cache::AgentStatusCache::default(),
    )
    .unwrap();
    let project = configured_projects
        .add_project(&workspace_root.to_string_lossy())
        .unwrap();

    request_discovery(&api, project.project_id.as_str(), 20);

    wait_until(|| {
        api.native_session_catalog().entries().iter().any(|entry| {
            entry.project_id == project.project_id.as_str()
                && entry.observation.reference.agent_id == "codex"
                && entry.observation.reference.session_id == "native-existing"
        })
    });
}

#[test]
fn full_native_catalog_refresh_discovers_sessions_in_known_task_workspaces() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let project_root = temp.path().join("project");
    let session_root = project_root.join("nested");
    std::fs::create_dir_all(&session_root).unwrap();
    let configured_projects = ConfiguredProjectRoots::default();
    configured_projects
        .enable_persistence(store.clone())
        .unwrap();
    let project = configured_projects
        .add_project(&project_root.to_string_lossy())
        .unwrap();
    let mut task = task_record("task-in-nested-workspace", &session_root.to_string_lossy());
    task.project_root = Some(project_root.to_string_lossy().to_string());
    store.write_task(&task).unwrap();
    let resolver = StorageProjectResolver::new_with_configured_roots(
        store.clone(),
        configured_projects.clone(),
    );
    let agent = Arc::new(RecordingAgent {
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "nested-session".to_string(),
            cwd: session_root.to_string_lossy().to_string(),
            title: Some("Nested session".to_string()),
            last_activity: None,
            updated_at: None,
        }]),
        filter_listed_sessions_by_cwd: true,
        ..Default::default()
    });
    let api = TaskProductApi::new_with_server_requests_and_projects(
        store,
        Arc::new(resolver),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
        ServerRequestRuntime::new(),
        configured_projects,
        crate::agent::status_cache::AgentStatusCache::default(),
    )
    .unwrap();

    api.refresh_native_session_catalogs().unwrap();

    assert!(api
        .native_session_catalog()
        .project(project.project_id.as_str())
        .iter()
        .any(|entry| entry.reference.session_id == "nested-session"));
}

#[test]
fn targeted_native_catalog_refresh_assigns_sessions_to_the_most_specific_project() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let parent_root = temp.path().join("projects");
    let child_root = parent_root.join("app");
    std::fs::create_dir_all(&child_root).unwrap();
    let configured_projects = ConfiguredProjectRoots::default();
    configured_projects
        .enable_persistence(store.clone())
        .unwrap();
    let resolver = StorageProjectResolver::new_with_configured_roots(
        store.clone(),
        configured_projects.clone(),
    );
    let agent = Arc::new(RecordingAgent {
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "child-session".to_string(),
            cwd: child_root.to_string_lossy().to_string(),
            title: Some("Child session".to_string()),
            last_activity: None,
            updated_at: None,
        }]),
        filter_listed_sessions_by_cwd: true,
        ..Default::default()
    });
    let api = TaskProductApi::new_with_server_requests_and_projects(
        store,
        Arc::new(resolver),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
        ServerRequestRuntime::new(),
        configured_projects.clone(),
        crate::agent::status_cache::AgentStatusCache::default(),
    )
    .unwrap();
    let parent = configured_projects
        .add_project(&parent_root.to_string_lossy())
        .unwrap();
    let child = configured_projects
        .add_project(&child_root.to_string_lossy())
        .unwrap();

    request_discovery(&api, parent.project_id.as_str(), 20);
    wait_until(|| agent.list_calls.load(Ordering::SeqCst) >= 1);
    assert!(api
        .native_session_catalog()
        .project(parent.project_id.as_str())
        .is_empty());

    request_discovery(&api, child.project_id.as_str(), 20);
    wait_until(|| {
        api.native_session_catalog()
            .project(child.project_id.as_str())
            .iter()
            .any(|entry| entry.reference.session_id == "child-session")
    });
}

#[test]
fn full_native_catalog_refresh_lists_a_worktree_project_only_for_itself() {
    let temp = tempfile::tempdir().unwrap();
    let main_root = temp.path().join("main");
    let linked_root = temp.path().join("linked");
    std::fs::create_dir(&main_root).unwrap();
    git(&main_root, &["init", "-b", "main"]);
    git(&main_root, &["config", "user.name", "OpenAIDE Test"]);
    git(
        &main_root,
        &["config", "user.email", "test@example.invalid"],
    );
    std::fs::write(main_root.join("README.md"), "test\n").unwrap();
    git(&main_root, &["add", "README.md"]);
    git(&main_root, &["commit", "-m", "initial"]);
    git(
        &main_root,
        &[
            "worktree",
            "add",
            "-b",
            "linked",
            &linked_root.to_string_lossy(),
        ],
    );

    let store = Store::open(temp.path().join("state")).unwrap();
    let configured_projects = ConfiguredProjectRoots::default();
    configured_projects
        .enable_persistence(store.clone())
        .unwrap();
    let main = configured_projects
        .add_project(&main_root.to_string_lossy())
        .unwrap();
    let linked = configured_projects
        .add_project(&linked_root.to_string_lossy())
        .unwrap();
    let resolver = StorageProjectResolver::new_with_configured_roots(
        store.clone(),
        configured_projects.clone(),
    );
    let agent = Arc::new(RecordingAgent {
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "linked-session".to_string(),
            cwd: linked.workspace_root.clone(),
            title: Some("Linked session".to_string()),
            last_activity: None,
            updated_at: None,
        }]),
        filter_listed_sessions_by_cwd: true,
        ..Default::default()
    });
    let api = TaskProductApi::new_with_server_requests_and_projects(
        store,
        Arc::new(resolver),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
        ServerRequestRuntime::new(),
        configured_projects,
        crate::agent::status_cache::AgentStatusCache::default(),
    )
    .unwrap();

    api.refresh_native_session_catalogs().unwrap();

    // Both Projects see both worktrees of the shared repository, yet each root is
    // listed once, so the session's owner does not depend on listing order.
    assert_eq!(
        agent.list_calls.load(Ordering::SeqCst),
        2 * BUILT_IN_AGENT_METADATA.len()
    );
    assert!(api
        .native_session_catalog()
        .project(main.project_id.as_str())
        .is_empty());
    assert!(api
        .native_session_catalog()
        .project(linked.project_id.as_str())
        .iter()
        .any(|entry| entry.reference.session_id == "linked-session"));
}

#[test]
fn deepening_continues_past_a_page_containing_only_archived_sessions() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut archived_task = task_record("task-archived", "/tmp/openaide-unit-workspace/app");
    archived_task.lifecycle = TaskLifecycle::Archived;
    store.write_task(&archived_task).unwrap();
    let agent = Arc::new(ArchivedFirstPageAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let project_id = project_id_for_workspace("/tmp/openaide-unit-workspace/app");
    for agent_id in BUILT_IN_AGENT_METADATA.map(|agent| agent.id) {
        let reference =
            crate::native_sessions::catalog::NativeSessionRef::new(agent_id, "archived-page");
        api.native_session_catalog()
            .record_page(
                project_id.as_str(),
                "/tmp/openaide-unit-workspace/app",
                vec![crate::native_sessions::catalog::NativeSessionObservation {
                    reference: reference.clone(),
                    title: None,
                    last_activity: None,
                }],
            )
            .unwrap();
        api.native_session_catalog().archive(&reference).unwrap();
    }

    request_discovery(&api, project_id.as_str(), 1);
    wait_until(|| {
        agent
            .requested_cursors()
            .iter()
            .any(|cursor| cursor.as_deref() == Some("page-2"))
    });

    assert!(agent
        .requested_cursors()
        .iter()
        .any(|cursor| cursor.as_deref() == Some("page-2")));
}

#[test]
fn project_load_stops_after_the_requested_navigation_window() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace_root = temp.path().join("bounded-project");
    std::fs::create_dir_all(&workspace_root).unwrap();
    let configured_projects = ConfiguredProjectRoots::default();
    configured_projects
        .enable_persistence(store.clone())
        .unwrap();
    let project = configured_projects
        .add_project(&workspace_root.to_string_lossy())
        .unwrap();
    let resolver = StorageProjectResolver::new_with_configured_roots(
        store.clone(),
        configured_projects.clone(),
    );
    let agent = Arc::new(BoundedGlobalSessionAgent {
        requested_cursors: Mutex::new(Vec::new()),
        workspace_root: workspace_root.to_string_lossy().to_string(),
    });
    let api = TaskProductApi::new_with_server_requests_and_projects(
        store,
        Arc::new(resolver),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
        ServerRequestRuntime::new(),
        configured_projects,
        crate::agent::status_cache::AgentStatusCache::default(),
    )
    .unwrap();

    request_discovery(&api, project.project_id.as_str(), 7);

    wait_until(|| !project_is_loading(&api, project.project_id.as_str()));
    for agent_id in BUILT_IN_AGENT_METADATA.map(|agent| agent.id) {
        assert_eq!(
            agent.requested_cursors_for(agent_id),
            vec![None, Some("page-2".to_string())]
        );
    }
    assert_eq!(
        api.native_session_catalog()
            .project(project.project_id.as_str())
            .len(),
        10 * BUILT_IN_AGENT_METADATA.len()
    );
    assert!(
        api.native_session_catalog()
            .discovery()
            .project(project.project_id.as_str())
            .undiscovered
    );
}

#[test]
fn navigation_refresh_is_bounded_and_a_deeper_target_advances_agent_history() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace_root = temp.path().join("bounded-navigation-project");
    std::fs::create_dir_all(&workspace_root).unwrap();
    let configured_projects = ConfiguredProjectRoots::default();
    configured_projects
        .enable_persistence(store.clone())
        .unwrap();
    let project = configured_projects
        .add_project(&workspace_root.to_string_lossy())
        .unwrap();
    let resolver = StorageProjectResolver::new_with_configured_roots(
        store.clone(),
        configured_projects.clone(),
    );
    let agent = Arc::new(BoundedGlobalSessionAgent {
        requested_cursors: Mutex::new(Vec::new()),
        workspace_root: workspace_root.to_string_lossy().to_string(),
    });
    let api = TaskProductApi::new_with_server_requests_and_projects(
        store,
        Arc::new(resolver),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
        ServerRequestRuntime::new(),
        configured_projects,
        crate::agent::status_cache::AgentStatusCache::default(),
    )
    .unwrap();

    api.native_session_catalog()
        .discovery()
        .replace_demand([(project.project_id.as_str().to_string(), 20)].into());
    api.request_native_session_catalog_refresh(NativeCatalogRefreshRequester::ClientRefresh);
    wait_until(|| !api.native_catalog_refresh.is_running());

    for agent_id in BUILT_IN_AGENT_METADATA.map(|agent| agent.id) {
        assert_eq!(
            agent.requested_cursors_for(agent_id),
            vec![
                None,
                Some("page-2".to_string()),
                Some("page-3".to_string()),
                Some("page-4".to_string()),
            ]
        );
    }
    assert!(
        api.native_session_catalog()
            .discovery()
            .project(project.project_id.as_str())
            .undiscovered
    );

    request_discovery(&api, project.project_id.as_str(), 30);
    wait_until(|| !project_is_loading(&api, project.project_id.as_str()));

    for agent_id in BUILT_IN_AGENT_METADATA.map(|agent| agent.id) {
        assert!(agent
            .requested_cursors_for(agent_id)
            .iter()
            .any(|cursor| cursor.as_deref() == Some("page-5")));
    }
}

#[test]
fn exhausted_project_deepening_does_not_restart_agent_history() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace_root = temp.path().join("exhausted-project");
    std::fs::create_dir_all(&workspace_root).unwrap();
    let configured_projects = ConfiguredProjectRoots::default();
    configured_projects
        .enable_persistence(store.clone())
        .unwrap();
    let project = configured_projects
        .add_project(&workspace_root.to_string_lossy())
        .unwrap();
    let resolver = StorageProjectResolver::new_with_configured_roots(
        store.clone(),
        configured_projects.clone(),
    );
    let agent = Arc::new(BoundedGlobalSessionAgent {
        requested_cursors: Mutex::new(Vec::new()),
        workspace_root: workspace_root.to_string_lossy().to_string(),
    });
    let api = TaskProductApi::new_with_server_requests_and_projects(
        store,
        Arc::new(resolver),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
        ServerRequestRuntime::new(),
        configured_projects,
        crate::agent::status_cache::AgentStatusCache::default(),
    )
    .unwrap();

    request_discovery(&api, project.project_id.as_str(), 100);
    wait_until(|| !project_is_loading(&api, project.project_id.as_str()));
    let calls_after_exhaustion = agent.requested_cursors().len();
    assert!(
        !api.native_session_catalog()
            .discovery()
            .project(project.project_id.as_str())
            .undiscovered
    );

    request_discovery(&api, project.project_id.as_str(), 110);
    wait_until(|| !project_is_loading(&api, project.project_id.as_str()));

    assert_eq!(agent.requested_cursors().len(), calls_after_exhaustion);
}

#[test]
fn deepening_no_deeper_than_already_listed_does_not_list_again() {
    // Collapsing a Project lowers its target to 0 and expanding raises it back; the rows that
    // target needs were listed already, so the Project must not list again or show loading.
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace_root = temp.path().join("listed-project");
    std::fs::create_dir_all(&workspace_root).unwrap();
    let configured_projects = ConfiguredProjectRoots::default();
    configured_projects
        .enable_persistence(store.clone())
        .unwrap();
    let project = configured_projects
        .add_project(&workspace_root.to_string_lossy())
        .unwrap();
    let project_id = project.project_id.as_str();
    let resolver = StorageProjectResolver::new_with_configured_roots(
        store.clone(),
        configured_projects.clone(),
    );
    let agent = Arc::new(BoundedGlobalSessionAgent {
        requested_cursors: Mutex::new(Vec::new()),
        workspace_root: workspace_root.to_string_lossy().to_string(),
    });
    let api = TaskProductApi::new_with_server_requests_and_projects(
        store,
        Arc::new(resolver),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
        ServerRequestRuntime::new(),
        configured_projects,
        crate::agent::status_cache::AgentStatusCache::default(),
    )
    .unwrap();

    request_discovery(&api, project_id, 7);
    wait_until(|| !project_is_loading(&api, project_id));
    let calls_after_first_listing = agent.requested_cursors().len();
    assert!(
        api.native_session_catalog()
            .discovery()
            .project(project_id)
            .undiscovered,
        "the history has more rows, so it is not exhausted"
    );

    request_discovery(&api, project_id, 0);
    request_discovery(&api, project_id, 7);

    assert!(!project_is_loading(&api, project_id));
    assert_eq!(agent.requested_cursors().len(), calls_after_first_listing);

    request_discovery(&api, project_id, 12);
    wait_until(|| !project_is_loading(&api, project_id));

    assert!(agent.requested_cursors().len() > calls_after_first_listing);
}

#[test]
fn background_native_catalog_refresh_does_not_replace_owned_task_title() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    task.title = crate::storage::records::TaskTitleState::from_title(TaskTitle::new(
        "Prompt fallback",
        TaskTitleSource::Prompt,
    ));
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "native-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: Some("Agent catalog title".to_string()),
            last_activity: None,
            updated_at: None,
        }]),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.refresh_native_session_catalogs().unwrap();

    assert_eq!(
        store.read_task("task-existing").unwrap().title,
        TaskTitle::new("Prompt fallback", TaskTitleSource::Prompt)
    );
}

#[test]
fn native_catalog_refresh_requests_coalesce_with_one_trailing_run() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        block_list: AtomicBool::new(true),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.demand_every_project_for_test(20);
    api.request_native_session_catalog_refresh(NativeCatalogRefreshRequester::ClientRefresh);
    // Entry is synchronized by the counter; independent contexts may all enter
    // before this thread wakes, while block_list holds their responses.
    wait_until(|| agent.list_calls.load(Ordering::SeqCst) >= 1);
    api.request_native_session_catalog_refresh(NativeCatalogRefreshRequester::ClientRefresh);
    agent.block_list.store(false, Ordering::SeqCst);

    wait_until(|| !api.native_catalog_refresh.is_running());
    assert_eq!(
        agent.list_calls.load(Ordering::SeqCst),
        2 * BUILT_IN_AGENT_METADATA.len()
    );
}

#[test]
fn background_native_session_refresh_logs_completion() {
    let diagnostic_logs = crate::logging::capture_test_logs();
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.request_native_session_catalog_refresh(NativeCatalogRefreshRequester::ClientRefresh);
    wait_until(|| !api.native_catalog_refresh.is_running());

    assert!(diagnostic_logs
        .snapshot()
        .iter()
        .any(|entry| entry["event"] == "native_session_catalog_refresh_completed"));
}

#[test]
fn open_resumes_a_known_session_without_waiting_for_catalog_listing() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        block_list: AtomicBool::new(true),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.open_for_test(TaskOpenParams {
        task_id: "task-existing".into(),
    })
    .unwrap();

    wait_until(|| agent.resumes.load(Ordering::SeqCst) == 1);
    assert_eq!(agent.list_calls.load(Ordering::SeqCst), 0);
    assert_eq!(agent.loads.load(Ordering::SeqCst), 0);
}

#[test]
fn newer_catalog_activity_marks_reload_available_without_loading_the_live_attachment() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    store.write_task(&task).unwrap();
    store
        .append_message(
            "task-existing",
            ChatMessage {
                cursor: "m:1".to_string(),
                identity: "cached:current".to_string(),
                message_type: "agent_message".to_string(),
                message_id: "cached-message".to_string(),
                message: NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "cached:current".to_string(),
                    role: AgentMessageRole::Agent,
                    parts: vec![AgentMessagePart::Text {
                        text: "Cached history.".to_string(),
                    }],
                    created_at: "2026-01-01T00:00:00.000Z".to_string(),
                },
                timing: Default::default(),
            },
        )
        .unwrap();
    let native_updated_at = store
        .local_history_updated_at("task-existing")
        .unwrap()
        .parse::<u128>()
        .unwrap()
        + 6_000;
    let agent = Arc::new(RecordingAgent {
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "native-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: None,
            last_activity: Some(native_updated_at.to_string()),
            updated_at: Some(native_updated_at.to_string()),
        }]),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.refresh_native_session_catalogs().unwrap();

    assert_eq!(agent.loads.load(Ordering::SeqCst), 0);
    assert_eq!(agent.closes.load(Ordering::SeqCst), 0);
    assert_eq!(
        store
            .read_task("task-existing")
            .unwrap()
            .native_session_reload_requirement
            .map(|requirement| requirement.observed_activity_at),
        Some(native_updated_at.to_string())
    );
    assert!(matches!(
        api.history_sync.history_sync_snapshot("task-existing"),
        TaskHistorySyncSnapshot::ReloadAvailable { .. }
    ));
}

#[test]
fn catalog_activity_is_external_only_beyond_the_last_own_session_operation() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    store.write_task(&task).unwrap();
    store
        .append_message(
            "task-existing",
            ChatMessage {
                cursor: "m:1".to_string(),
                identity: "cached:current".to_string(),
                message_type: "agent_message".to_string(),
                message_id: "cached-message".to_string(),
                message: NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "cached:current".to_string(),
                    role: AgentMessageRole::Agent,
                    parts: vec![AgentMessagePart::Text {
                        text: "Cached history.".to_string(),
                    }],
                    created_at: "2026-01-01T00:00:00.000Z".to_string(),
                },
                timing: Default::default(),
            },
        )
        .unwrap();
    // The session was opened or closed long after the last stored history.
    let own_operation_at = store
        .local_history_updated_at("task-existing")
        .unwrap()
        .parse::<u128>()
        .unwrap()
        + 60_000;
    let mut task = store.read_task("task-existing").unwrap();
    task.message_history_version = store.message_history_version("task-existing").unwrap();
    task.native_session_own_activity_at = Some(own_operation_at.to_string());
    store.write_task(&task).unwrap();
    let activity_before = task.last_activity;
    let listed = |activity: u128| AgentListedSession {
        session_id: "native-session".to_string(),
        cwd: "/tmp/openaide-unit-workspace/app".to_string(),
        title: None,
        last_activity: Some(activity.to_string()),
        updated_at: Some(activity.to_string()),
    };
    let agent = Arc::new(RecordingAgent {
        listed_sessions: Mutex::new(vec![listed(own_operation_at + 2_000)]),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.refresh_native_session_catalogs().unwrap();

    let task = store.read_task("task-existing").unwrap();
    assert_eq!(task.native_session_reload_requirement, None);
    assert_eq!(task.last_activity, activity_before);
    assert!(matches!(
        api.history_sync.history_sync_snapshot("task-existing"),
        TaskHistorySyncSnapshot::Idle { .. }
    ));

    let external_activity = own_operation_at + 6_000;
    *agent.listed_sessions.lock().unwrap() = vec![listed(external_activity)];
    api.refresh_native_session_catalogs().unwrap();

    let task = store.read_task("task-existing").unwrap();
    assert_eq!(
        task.native_session_reload_requirement
            .map(|requirement| requirement.observed_activity_at),
        Some(external_activity.to_string())
    );
    assert_eq!(task.last_activity, external_activity.to_string());
    assert!(matches!(
        api.history_sync.history_sync_snapshot("task-existing"),
        TaskHistorySyncSnapshot::ReloadAvailable { .. }
    ));
}

#[test]
fn listing_does_not_refresh_last_activity_for_an_in_progress_task() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let api = listing_activity_api(&store);
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    task.status = TaskStatus::Active;
    task.active_turn_id = Some("turn-active".to_string());
    store.write_task(&task).unwrap();

    api.reconcile_native_session_activity(
        "codex",
        "/tmp/openaide-unit-workspace/app",
        &[newer_listed_native_session()],
        &[store.read_task("task-existing").unwrap()],
    )
    .unwrap();

    assert_eq!(
        store.read_task("task-existing").unwrap().last_activity,
        "2026-01-01T00:00:00.000Z"
    );
}

#[test]
fn listing_advances_last_activity_for_an_idle_owned_task() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    store.write_task(&task).unwrap();
    let api = listing_activity_api(&store);

    api.reconcile_native_session_activity(
        "codex",
        "/tmp/openaide-unit-workspace/app",
        &[newer_listed_native_session()],
        &[store.read_task("task-existing").unwrap()],
    )
    .unwrap();

    assert_eq!(
        store.read_task("task-existing").unwrap().last_activity,
        "2026-01-02T00:00:00.000Z"
    );
}

#[test]
fn explicit_reload_replaces_history_and_clears_the_captured_requirement() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    store.write_task(&task).unwrap();
    store
        .append_message(
            "task-existing",
            ChatMessage {
                cursor: "m:1".to_string(),
                identity: "cached:stale".to_string(),
                message_type: "agent_message".to_string(),
                message_id: "cached-message".to_string(),
                message: NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "cached:stale".to_string(),
                    role: AgentMessageRole::Agent,
                    parts: vec![AgentMessagePart::Text {
                        text: "Stale cached history.".to_string(),
                    }],
                    created_at: "2026-01-01T00:00:00.000Z".to_string(),
                },
                timing: Default::default(),
            },
        )
        .unwrap();
    let native_updated_at = store
        .local_history_updated_at("task-existing")
        .unwrap()
        .parse::<u128>()
        .unwrap()
        + 6_000;
    let agent = Arc::new(RecordingAgent {
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "native-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: None,
            last_activity: Some(native_updated_at.to_string()),
            updated_at: Some(native_updated_at.to_string()),
        }]),
        replayed_messages: Mutex::new(vec![NormalizedMessage::AgentMessage {
            phase: None,
            id: "native:fresh".to_string(),
            role: AgentMessageRole::Agent,
            parts: vec![AgentMessagePart::Text {
                text: "Fresh native history.".to_string(),
            }],
            created_at: "2026-01-02T00:00:00.000Z".to_string(),
        }]),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.refresh_native_session_catalogs().unwrap();

    let snapshot = api
        .reload_native_session_for_test(TaskReloadNativeSessionParams {
            task_id: "task-existing".into(),
            client_mutation_id: "reload-once".into(),
        })
        .unwrap();

    assert_eq!(agent.closes.load(Ordering::SeqCst), 1);
    assert_eq!(agent.loads.load(Ordering::SeqCst), 1);
    assert!(matches!(
        snapshot.history_sync,
        TaskHistorySyncSnapshot::Updated { .. }
    ));
    assert!(store
        .read_task("task-existing")
        .unwrap()
        .native_session_reload_requirement
        .is_none());
    assert_eq!(
        store.read_task("task-existing").unwrap().last_activity,
        native_updated_at.to_string()
    );
    assert!(matches!(
        store.read_messages("task-existing").unwrap().as_slice(),
        [message] if matches!(
            &message.chat.message,
            NormalizedMessage::AgentMessage { id, .. } if id == "native:fresh"
        )
    ));
}

#[test]
fn open_with_a_deferred_requirement_loads_once_without_resuming_first() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    task.last_activity = "2026-01-01T00:00:00.000Z".to_string();
    task.native_session_reload_requirement = Some(
        crate::storage::records::TaskNativeSessionReloadRequirement {
            observed_activity_at: "2026-01-03T00:00:00.000Z".to_string(),
        },
    );
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        replayed_messages: Mutex::new(vec![NormalizedMessage::AgentMessage {
            phase: None,
            id: "native:fresh".to_string(),
            role: AgentMessageRole::Agent,
            parts: vec![AgentMessagePart::Text {
                text: "Fresh native history.".to_string(),
            }],
            created_at: "2026-01-02T00:00:00.000Z".to_string(),
        }]),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.open_for_test(TaskOpenParams {
        task_id: "task-existing".into(),
    })
    .unwrap();

    wait_until(|| agent.loads.load(Ordering::SeqCst) == 1);
    wait_until(|| {
        store
            .read_task("task-existing")
            .is_ok_and(|task| task.native_session_reload_requirement.is_none())
    });
    assert_eq!(agent.resumes.load(Ordering::SeqCst), 0);
    assert_eq!(agent.loads.load(Ordering::SeqCst), 1);
    assert_eq!(
        store.read_task("task-existing").unwrap().last_activity,
        "2026-01-03T00:00:00.000Z"
    );
}

#[test]
fn open_loads_once_when_resume_is_unsupported() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    task.updated_at = "2026-01-01T00:00:00.000Z".to_string();
    task.last_activity = "2026-01-01T00:00:00.000Z".to_string();
    store.write_task(&task).unwrap();
    store
        .append_message(
            "task-existing",
            ChatMessage {
                cursor: "m:1".to_string(),
                identity: "cached:stale".to_string(),
                message_type: "agent_message".to_string(),
                message_id: "cached_message".to_string(),
                message: NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "cached:stale".to_string(),
                    role: AgentMessageRole::Agent,
                    parts: vec![AgentMessagePart::Text {
                        text: "Stale cached history.".to_string(),
                    }],
                    created_at: "2026-01-01T00:00:00.000Z".to_string(),
                },
                timing: Default::default(),
            },
        )
        .unwrap();
    let mut task = store.read_task("task-existing").unwrap();
    task.message_history_version = store.message_history_version("task-existing").unwrap();
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_after_restart_unavailable: true,
        replayed_messages: Mutex::new(vec![NormalizedMessage::AgentMessage {
            phase: None,
            id: "native:fresh".to_string(),
            role: AgentMessageRole::Agent,
            parts: vec![AgentMessagePart::Text {
                text: "Fresh native history.".to_string(),
            }],
            created_at: "2026-01-02T00:00:00.000Z".to_string(),
        }]),
        ..Default::default()
    });
    let (notifier, updates) = TaskUpdateNotifier::channel();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        notifier,
    )
    .unwrap();
    let snapshot = api
        .open_for_test(TaskOpenParams {
            task_id: "task-existing".into(),
        })
        .unwrap();

    assert_eq!(
        snapshot
            .task
            .title
            .as_ref()
            .map(|title| title.value.as_str()),
        Some("Existing")
    );
    assert!(matches!(
        snapshot.chat.items[0].parts.first(),
        Some(MessagePart::Text { text }) if text == "Stale cached history."
    ));
    let syncing_deadline = Instant::now() + crate::test_sync::WATCHDOG;
    let mut saw_history_sync = false;
    while Instant::now() < syncing_deadline {
        let remaining = syncing_deadline.saturating_duration_since(Instant::now());
        let Ok(update) = updates.recv_timeout(remaining) else {
            break;
        };
        if matches!(
            update.kind,
            crate::task_events::TaskUpdateKind::HistorySync(
                TaskHistorySyncSnapshot::Syncing { .. }
            )
        ) {
            saw_history_sync = true;
            break;
        }
    }
    assert!(
        saw_history_sync,
        "stale cached history should start loading"
    );
    // Loading, attaching the permanent sink, and persisting replay happen in order
    // on the background worker; observe the final durable boundary.
    wait_until(|| agent.loads.load(Ordering::SeqCst) == 1);
    wait_until(|| {
        agent.attaches.load(Ordering::SeqCst) == 1
            && store.read_messages("task-existing").is_ok_and(|messages| {
                matches!(
                    messages.as_slice(),
                    [message]
                        if matches!(
                            &message.chat.message,
                            NormalizedMessage::AgentMessage { id, .. }
                                if id == "native:fresh"
                        )
                )
            })
    });
    assert_eq!(agent.loads.load(Ordering::SeqCst), 1);
    assert_eq!(agent.resumes.load(Ordering::SeqCst), 1);
    assert_eq!(agent.attaches.load(Ordering::SeqCst), 1);
    let stored_messages = store.read_messages("task-existing").unwrap();
    assert_eq!(stored_messages.len(), 1);
    assert!(matches!(
        &stored_messages[0].chat.message,
        NormalizedMessage::AgentMessage {
            role: AgentMessageRole::Agent,
            parts,
            ..
        } if parts == &vec![AgentMessagePart::Text {
            text: "Fresh native history.".to_string(),
        }]
    ));
    let record = store.read_task("task-existing").unwrap();
    assert!(!record.unread);
    assert!(record.native_session_reload_requirement.is_none());
    assert_eq!(record.last_activity, "2026-01-01T00:00:00.000Z");
    api.open_for_test(TaskOpenParams {
        task_id: "task-existing".into(),
    })
    .unwrap();
    crate::test_sync::observe_absence();
    assert_eq!(agent.loads.load(Ordering::SeqCst), 1);
}

#[test]
fn catalog_refresh_marks_newer_history_for_explicit_reload() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    store.write_task(&task).unwrap();
    store
        .append_message(
            "task-existing",
            ChatMessage {
                cursor: "m:1".to_string(),
                identity: "cached:stale".to_string(),
                message_type: "agent_message".to_string(),
                message_id: "cached_message".to_string(),
                message: NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "cached:stale".to_string(),
                    role: AgentMessageRole::Agent,
                    parts: vec![AgentMessagePart::Text {
                        text: "Stale cached history.".to_string(),
                    }],
                    created_at: "2026-01-01T00:00:00.000Z".to_string(),
                },
                timing: Default::default(),
            },
        )
        .unwrap();
    let mut task = store.read_task("task-existing").unwrap();
    task.message_history_version = store.message_history_version("task-existing").unwrap();
    store.write_task(&task).unwrap();
    let native_updated_at = store
        .local_history_updated_at("task-existing")
        .unwrap()
        .parse::<u128>()
        .unwrap()
        + 6_000;
    let agent = Arc::new(RecordingAgent {
        config_catalog: Some(config_catalog("gpt-5.5")),
        resume_config_catalog: Some(config_catalog("gpt-5")),
        replayed_messages: Mutex::new(vec![NormalizedMessage::AgentMessage {
            phase: None,
            id: "native:fresh".to_string(),
            role: AgentMessageRole::Agent,
            parts: vec![AgentMessagePart::Text {
                text: "Fresh native history.".to_string(),
            }],
            created_at: "2026-01-02T00:00:00.000Z".to_string(),
        }]),
        ..Default::default()
    });
    let (notifier, updates) = TaskUpdateNotifier::channel();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        notifier,
    )
    .unwrap();

    api.open_for_test(TaskOpenParams {
        task_id: "task-existing".into(),
    })
    .unwrap();
    wait_until(|| agent.resumes.load(Ordering::SeqCst) == 1);
    api.set_config_option_for_test(TaskSetConfigOptionParams {
        task_id: "task-existing".into(),
        config_id: "model".into(),
        value: protocol_config_id("gpt-5.5"),
        client_mutation_id: "mutation-before-session-refresh".into(),
    })
    .unwrap();
    while updates.try_recv().is_ok() {}
    *agent.listed_sessions.lock().unwrap() = vec![AgentListedSession {
        session_id: "native-session".to_string(),
        cwd: "/tmp/openaide-unit-workspace/app".to_string(),
        title: None,
        last_activity: Some(native_updated_at.to_string()),
        updated_at: Some(native_updated_at.to_string()),
    }];

    api.refresh_native_session_catalogs().unwrap();

    wait_until(|| {
        store.read_task("task-existing").is_ok_and(|task| {
            task.native_session_reload_requirement
                .as_ref()
                .is_some_and(|requirement| {
                    requirement.observed_activity_at == native_updated_at.to_string()
                })
        })
    });
    assert!(updates.try_iter().any(|update| matches!(
        update.kind,
        TaskUpdateKind::HistorySync(TaskHistorySyncSnapshot::ReloadAvailable { .. })
    )));
    assert_eq!(agent.loads.load(Ordering::SeqCst), 0);
    assert_eq!(agent.closes.load(Ordering::SeqCst), 0);
    assert_eq!(
        task_config_id(&store.read_task("task-existing").unwrap(), "model"),
        Some("gpt-5.5")
    );
}

#[test]
fn catalog_refresh_defers_session_replacement_when_an_option_change_started_first() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    store.write_task(&task).unwrap();
    store
        .append_message(
            "task-existing",
            ChatMessage {
                cursor: "m:1".to_string(),
                identity: "cached:current".to_string(),
                message_type: "agent_message".to_string(),
                message_id: "cached_message".to_string(),
                message: NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "cached:current".to_string(),
                    role: AgentMessageRole::Agent,
                    parts: vec![AgentMessagePart::Text {
                        text: "Cached history.".to_string(),
                    }],
                    created_at: "2026-01-01T00:00:00.000Z".to_string(),
                },
                timing: Default::default(),
            },
        )
        .unwrap();
    let native_updated_at = store
        .local_history_updated_at("task-existing")
        .unwrap()
        .parse::<u128>()
        .unwrap()
        + 6_000;
    let agent = Arc::new(RecordingAgent {
        resume_config_catalog: Some(config_catalog("gpt-5")),
        block_set_config: AtomicBool::new(true),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.open_for_test(TaskOpenParams {
        task_id: "task-existing".into(),
    })
    .unwrap();
    wait_until(|| agent.resumes.load(Ordering::SeqCst) == 1);

    let config_api = api.clone();
    let config_thread = std::thread::spawn(move || {
        config_api.set_config_option_for_test(TaskSetConfigOptionParams {
            task_id: "task-existing".into(),
            config_id: "model".into(),
            value: protocol_config_id("gpt-5.5"),
            client_mutation_id: "mutation-before-session-refresh".into(),
        })
    });
    wait_until(|| {
        !agent
            .typed_session_config_updates
            .lock()
            .unwrap()
            .is_empty()
    });
    *agent.listed_sessions.lock().unwrap() = vec![AgentListedSession {
        session_id: "native-session".to_string(),
        cwd: "/tmp/openaide-unit-workspace/app".to_string(),
        title: None,
        last_activity: Some(native_updated_at.to_string()),
        updated_at: Some(native_updated_at.to_string()),
    }];

    api.refresh_native_session_catalogs().unwrap();
    crate::test_sync::observe_absence();

    assert_eq!(agent.closes.load(Ordering::SeqCst), 0);
    assert_eq!(agent.loads.load(Ordering::SeqCst), 0);
    agent.block_set_config.store(false, Ordering::SeqCst);
    config_thread.join().unwrap().unwrap();
}

#[test]
fn catalog_refresh_does_not_block_a_later_option_change() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    store.write_task(&task).unwrap();
    store
        .append_message(
            "task-existing",
            ChatMessage {
                cursor: "m:1".to_string(),
                identity: "cached:current".to_string(),
                message_type: "agent_message".to_string(),
                message_id: "cached_message".to_string(),
                message: NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "cached:current".to_string(),
                    role: AgentMessageRole::Agent,
                    parts: vec![AgentMessagePart::Text {
                        text: "Cached history.".to_string(),
                    }],
                    created_at: "2026-01-01T00:00:00.000Z".to_string(),
                },
                timing: Default::default(),
            },
        )
        .unwrap();
    let native_updated_at = store
        .local_history_updated_at("task-existing")
        .unwrap()
        .parse::<u128>()
        .unwrap()
        + 6_000;
    let agent = Arc::new(RecordingAgent {
        config_catalog: Some(config_catalog("gpt-5")),
        resume_config_catalog: Some(config_catalog("gpt-5")),
        commands_catalog: Some(command_catalog()),
        ..Default::default()
    });
    let (notifier, updates) = TaskUpdateNotifier::channel();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        notifier,
    )
    .unwrap();

    api.open_for_test(TaskOpenParams {
        task_id: "task-existing".into(),
    })
    .unwrap();
    wait_until(|| agent.resumes.load(Ordering::SeqCst) == 1);
    wait_until(|| !api.history_sync.has_in_flight_generation("task-existing"));
    while updates.try_recv().is_ok() {}
    *agent.listed_sessions.lock().unwrap() = vec![AgentListedSession {
        session_id: "native-session".to_string(),
        cwd: "/tmp/openaide-unit-workspace/app".to_string(),
        title: None,
        last_activity: Some(native_updated_at.to_string()),
        updated_at: Some(native_updated_at.to_string()),
    }];
    api.refresh_native_session_catalogs().unwrap();
    wait_until(|| {
        store.read_task("task-existing").is_ok_and(|task| {
            task.native_session_reload_requirement
                .as_ref()
                .is_some_and(|requirement| {
                    requirement.observed_activity_at == native_updated_at.to_string()
                })
        })
    });

    api.refresh_native_session_catalogs().unwrap();
    crate::test_sync::observe_absence();
    assert!(matches!(
        api.history_sync.history_sync_snapshot("task-existing"),
        TaskHistorySyncSnapshot::ReloadAvailable { .. }
    ));
    assert_eq!(agent.loads.load(Ordering::SeqCst), 0);
    api.set_config_option_for_test(TaskSetConfigOptionParams {
        task_id: "task-existing".into(),
        config_id: "model".into(),
        value: protocol_config_id("gpt-5.5"),
        client_mutation_id: "mutation-after-session-refresh".into(),
    })
    .unwrap();
    assert_eq!(agent.closes.load(Ordering::SeqCst), 0);
    assert_eq!(agent.typed_session_config_updates.lock().unwrap().len(), 1);
}

#[test]
fn open_known_session_does_not_wait_for_catalog_listing() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    store.write_task(&task).unwrap();
    store
        .append_message(
            "task-existing",
            ChatMessage {
                cursor: "m:1".to_string(),
                identity: "cached:stale".to_string(),
                message_type: "agent_message".to_string(),
                message_id: "cached_message".to_string(),
                message: NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "cached:stale".to_string(),
                    role: AgentMessageRole::Agent,
                    parts: vec![AgentMessagePart::Text {
                        text: "Cached history.".to_string(),
                    }],
                    created_at: "2026-01-01T00:00:00.000Z".to_string(),
                },
                timing: Default::default(),
            },
        )
        .unwrap();
    let native_updated_at = store
        .local_history_updated_at("task-existing")
        .unwrap()
        .parse::<u128>()
        .unwrap()
        + 6_000;
    let (operation_tx, operation_rx) = std::sync::mpsc::channel();
    let agent = Arc::new(RecordingAgent {
        fail_list: true,
        session_operation_tx: Some(operation_tx),
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "native-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: None,
            last_activity: Some(native_updated_at.to_string()),
            updated_at: Some(native_updated_at.to_string()),
        }]),
        replayed_messages: Mutex::new(vec![NormalizedMessage::AgentMessage {
            phase: None,
            id: "native:fresh".to_string(),
            role: AgentMessageRole::Agent,
            parts: vec![AgentMessagePart::Text {
                text: "Fresh history.".to_string(),
            }],
            created_at: "2026-01-02T00:00:00.000Z".to_string(),
        }]),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let snapshot = api
        .open_for_test(TaskOpenParams {
            task_id: "task-existing".into(),
        })
        .unwrap();
    assert_eq!(snapshot.task.task_id.as_str(), "task-existing");
    // Observe the asynchronous Agent operation directly. Listing returns an error
    // immediately, so an accidental list call fails this assertion without a timer.
    assert_eq!(operation_rx.recv().unwrap(), "resume");
    assert_eq!(agent.list_calls.load(Ordering::SeqCst), 0);
    assert_eq!(agent.loads.load(Ordering::SeqCst), 0);

    api.archive_for_test(TaskArchiveParams {
        task_id: "task-existing".into(),
    })
    .unwrap();

    assert_eq!(agent.loads.load(Ordering::SeqCst), 0);
    assert_eq!(agent.resumes.load(Ordering::SeqCst), 1);
}

#[test]
fn open_hides_old_agent_options_while_resume_is_running() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    task.config_options_catalog = Some(config_catalog("gpt-5"));
    task.agent_commands_catalog = Some(command_catalog());
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        block_resume: AtomicBool::new(true),
        resume_config_catalog: Some(config_catalog("gpt-5.5")),
        resume_commands_catalog: Some(command_catalog()),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let opened = api
        .open_for_test(TaskOpenParams {
            task_id: "task-existing".into(),
        })
        .expect("open task while resume is running");

    assert_eq!(opened.agent_config.state, LiveSessionDataState::Loading);
    assert!(opened.agent_config.options.is_empty());
    assert_eq!(opened.agent_commands.state, LiveSessionDataState::Loading);
    wait_until(|| agent.resumes.load(Ordering::SeqCst) == 1);

    agent.block_resume.store(false, Ordering::SeqCst);
    wait_until(|| {
        store
            .read_task("task-existing")
            .is_ok_and(|task| task.config_options_catalog == Some(config_catalog("gpt-5.5")))
    });
}

#[test]
fn failed_open_resume_leaves_last_known_agent_catalogs_stale() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    task.config_options_catalog = Some(config_catalog("gpt-5"));
    task.agent_commands_catalog = Some(command_catalog());
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_session_missing: true,
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let opened = api
        .open_for_test(TaskOpenParams {
            task_id: "task-existing".into(),
        })
        .expect("open task while resume is running");
    assert_eq!(opened.agent_config.state, LiveSessionDataState::Loading);

    wait_until(|| {
        store
            .read_task("task-existing")
            .is_ok_and(|task| task.native_session_data_freshness.is_stale())
    });
    assert_eq!(agent.list_calls.load(Ordering::SeqCst), 0);
    assert_eq!(agent.resumes.load(Ordering::SeqCst), 1);
}

#[test]
fn resumed_config_does_not_make_unconfirmed_commands_live() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    task.config_options_catalog = Some(config_catalog("gpt-5"));
    task.agent_commands_catalog = Some(command_catalog());
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_config_catalog: Some(config_catalog("gpt-5.5")),
        suppress_commands_on_attach: true,
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.open_for_test(TaskOpenParams {
        task_id: "task-existing".into(),
    })
    .expect("open existing task");

    wait_until(|| {
        store.read_task("task-existing").is_ok_and(|task| {
            task.native_session_data_freshness.config() == TaskNativeSessionCatalogFreshness::Fresh
                && task.native_session_data_freshness.commands()
                    == TaskNativeSessionCatalogFreshness::Recovering
        })
    });
    let snapshot = project_stored_task_snapshot(
        crate::tasks::snapshot::build_snapshot(&store, "task-existing", 100).unwrap(),
    )
    .unwrap();
    assert_eq!(snapshot.agent_config.state, LiveSessionDataState::Ready);
    assert_eq!(snapshot.agent_commands.state, LiveSessionDataState::Loading);
    assert_eq!(agent.resumes.load(Ordering::SeqCst), 1);
}

#[test]
fn open_without_a_cached_native_catalog_recovers_the_native_session() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_config_catalog: Some(config_catalog("gpt-5.5")),
        resume_commands_catalog: Some(command_catalog()),
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "native-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: None,
            last_activity: Some("9999999999999".to_string()),
            updated_at: Some("9999999999999".to_string()),
        }]),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.open_for_test(TaskOpenParams {
        task_id: "task-existing".into(),
    })
    .unwrap();
    wait_until(|| {
        agent.resumes.load(Ordering::SeqCst) == 1
            && agent.attaches.load(Ordering::SeqCst) == 1
            && store
                .read_task("task-existing")
                .is_ok_and(|task| task.config_options_catalog.is_some())
    });
    api.open_for_test(TaskOpenParams {
        task_id: "task-existing".into(),
    })
    .unwrap();
    wait_until(|| {
        store
            .read_task("task-existing")
            .is_ok_and(|task| task.native_session_data_freshness.is_fresh())
    });
    let recovered = project_stored_task_snapshot(
        crate::tasks::snapshot::build_snapshot(&store, "task-existing", 100).unwrap(),
    )
    .unwrap();

    assert!(agent.resumes.load(Ordering::SeqCst) >= 1);
    assert_eq!(agent.list_calls.load(Ordering::SeqCst), 0);
    assert_eq!(agent.loads.load(Ordering::SeqCst), 0);
    assert_eq!(recovered.agent_config.state, LiveSessionDataState::Ready);
    assert_eq!(
        protocol_value_id(&recovered.agent_config.options[0].current_value),
        Some("gpt-5.5")
    );
    assert_eq!(recovered.agent_commands.state, LiveSessionDataState::Ready);
}

#[test]
fn failed_native_session_listing_is_not_cached() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_after_restart_unavailable: true,
        fail_list: true,
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    for attempt in 1..=2 {
        assert!(api.refresh_native_session_catalogs().is_err());
        assert_eq!(
            agent.list_calls.load(Ordering::SeqCst),
            attempt * BUILT_IN_AGENT_METADATA.len()
        );
    }

    assert_eq!(
        agent.list_calls.load(Ordering::SeqCst),
        2 * BUILT_IN_AGENT_METADATA.len()
    );
}

#[test]
fn background_native_session_failure_marks_the_project_discovery_failed() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        fail_list: true,
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let project_id = project_id_for_workspace("/tmp/openaide-unit-workspace/app");
    api.native_session_catalog()
        .discovery()
        .replace_demand([(project_id.as_str().to_string(), 20)].into());

    api.request_native_session_catalog_refresh(NativeCatalogRefreshRequester::ClientRefresh);

    wait_until(|| {
        !api.native_catalog_refresh.is_running()
            && api
                .native_session_catalog()
                .discovery()
                .project(project_id.as_str())
                .failed
    });
    assert!(
        !api.native_session_catalog()
            .discovery()
            .project(project_id.as_str())
            .loading
    );
}

#[test]
fn send_does_not_wait_for_or_apply_a_blocked_history_listing() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    task.updated_at = "2026-01-01T00:00:00.000Z".to_string();
    task.last_activity = task.updated_at.clone();
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        block_list: AtomicBool::new(true),
        resume_after_restart_unavailable: true,
        loaded_session_id: Some("native-session".to_string()),
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "native-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: None,
            last_activity: Some("2026-01-02T00:00:00.000Z".to_string()),
            updated_at: Some("2026-01-02T00:00:00.000Z".to_string()),
        }]),
        replayed_messages: Mutex::new(vec![NormalizedMessage::AgentMessage {
            phase: None,
            id: "native-history".to_string(),
            role: AgentMessageRole::Agent,
            parts: vec![AgentMessagePart::Text {
                text: "History only the Agent had.".to_string(),
            }],
            created_at: "2026-01-02T00:00:00.000Z".to_string(),
        }]),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let refresh_api = api.clone();
    let refresh = std::thread::spawn(move || refresh_api.refresh_native_session_catalogs());
    wait_until(|| agent.list_calls.load(Ordering::SeqCst) >= 1);
    api.send(send_params("task-existing", "What next?"))
        .unwrap();
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);
    let prompted_while_listing_blocked = agent.prompts.load(Ordering::SeqCst);
    agent.block_list.store(false, Ordering::SeqCst);
    refresh.join().unwrap().unwrap();

    assert_eq!(prompted_while_listing_blocked, 1);
    assert_eq!(agent.loads.load(Ordering::SeqCst), 1);
    assert_eq!(agent.closes.load(Ordering::SeqCst), 0);
    let messages = store.read_messages("task-existing").unwrap();
    let texts = messages
        .iter()
        .filter_map(|message| match &message.chat.message {
            NormalizedMessage::AgentMessage {
                role: AgentMessageRole::Agent,
                parts,
                ..
            } => parts.iter().find_map(|part| match part {
                AgentMessagePart::Text { text } => Some(text.as_str()),
                _ => None,
            }),
            NormalizedMessage::User { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(texts, ["What next?"]);
}

#[test]
fn open_does_not_reload_native_history_for_an_acquired_prepared_task() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-draft", "/tmp/openaide-unit-workspace/app");
    task.lifecycle = test_new_task_lifecycle();
    task.agent_session_id = Some("prepared-session".to_string());
    task.updated_at = "2026-01-01T00:00:00.000Z".to_string();
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_after_restart_unavailable: true,
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "prepared-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: None,
            last_activity: Some("2026-01-02T00:00:00.000Z".to_string()),
            updated_at: Some("2026-01-02T00:00:00.000Z".to_string()),
        }]),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.create_for_test(TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    })
    .unwrap();
    wait_until(|| {
        matches!(
            store.read_task("task-draft").unwrap().preparation,
            TaskPreparationRecord::Ready
        )
    });
    let loads_after_acquire = agent.loads.load(Ordering::SeqCst);

    api.open_for_test(TaskOpenParams {
        task_id: "task-draft".into(),
    })
    .unwrap();

    assert_eq!(agent.loads.load(Ordering::SeqCst), loads_after_acquire);
}

#[test]
fn deferred_open_load_failure_preserves_the_explicit_reload_requirement() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    task.updated_at = "2026-01-01T00:00:00.000Z".to_string();
    task.last_activity = "2026-01-01T00:00:00.000Z".to_string();
    store.write_task(&task).unwrap();
    store
        .append_message(
            "task-existing",
            ChatMessage {
                cursor: "m:1".to_string(),
                identity: "cached:stale".to_string(),
                message_type: "agent_message".to_string(),
                message_id: "cached_message".to_string(),
                message: NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "cached:stale".to_string(),
                    role: AgentMessageRole::Agent,
                    parts: vec![AgentMessagePart::Text {
                        text: "Stale cached history.".to_string(),
                    }],
                    created_at: "2026-01-01T00:00:00.000Z".to_string(),
                },
                timing: Default::default(),
            },
        )
        .unwrap();
    let mut task = store.read_task("task-existing").unwrap();
    task.message_history_version = store.message_history_version("task-existing").unwrap();
    store.write_task(&task).unwrap();
    let native_updated_at = store
        .local_history_updated_at("task-existing")
        .unwrap()
        .parse::<u128>()
        .unwrap()
        + 6_000;
    let agent = Arc::new(RecordingAgent {
        resume_after_restart_unavailable: true,
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "native-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: Some("Native title".to_string()),
            last_activity: Some(native_updated_at.to_string()),
            updated_at: Some(native_updated_at.to_string()),
        }]),
        replayed_messages: Mutex::new(vec![NormalizedMessage::AgentMessage {
            phase: None,
            id: "native:fresh".to_string(),
            role: AgentMessageRole::Agent,
            parts: vec![AgentMessagePart::Text {
                text: "Fresh native history.".to_string(),
            }],
            created_at: "2026-01-02T00:00:00.000Z".to_string(),
        }]),
        fail_load_once_with_already_active: AtomicBool::new(true),
        ..Default::default()
    });
    let (notifier, updates) = TaskUpdateNotifier::channel();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        notifier,
    )
    .unwrap();
    api.list_agent_sessions(AgentListSessionsParams {
        agent_id: AgentId::from("codex"),
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        cursor: None,
    })
    .unwrap();
    while updates.try_recv().is_ok() {}

    let snapshot = api
        .open_for_test(TaskOpenParams {
            task_id: "task-existing".into(),
        })
        .unwrap();

    assert!(matches!(
        snapshot.chat.items[0].parts.first(),
        Some(MessagePart::Text { text }) if text == "Stale cached history."
    ));
    wait_until(|| agent.loads.load(Ordering::SeqCst) == 1);
    wait_until(|| {
        matches!(
            api.history_sync.history_sync_snapshot("task-existing"),
            TaskHistorySyncSnapshot::ReloadAvailable { .. }
        )
    });
    assert_eq!(agent.closes.load(Ordering::SeqCst), 1);
    assert_eq!(agent.attaches.load(Ordering::SeqCst), 0);
    let stored_messages = store.read_messages("task-existing").unwrap();
    assert!(matches!(
        &stored_messages[0].chat.message,
        NormalizedMessage::AgentMessage {
            role: AgentMessageRole::Agent,
            parts,
            ..
        } if parts == &vec![AgentMessagePart::Text {
            text: "Stale cached history.".to_string(),
        }]
    ));
    assert_eq!(stored_messages.len(), 1);
    assert!(store
        .read_task("task-existing")
        .unwrap()
        .native_session_reload_requirement
        .is_some());
    let current = api
        .project_task_snapshot(
            crate::tasks::snapshot::build_snapshot(&store, "task-existing", 100).unwrap(),
        )
        .unwrap();
    assert_eq!(
        current.send_capability.state,
        TaskSendCapabilityState::Ready
    );
    assert!(matches!(
        current.history_sync,
        TaskHistorySyncSnapshot::ReloadAvailable { .. }
    ));
}

#[test]
fn open_resumes_native_session_when_cached_history_is_fresh() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    task.unread = true;
    task.updated_at = "2026-01-02T00:00:00.000Z".to_string();
    task.last_activity = "2026-01-02T00:00:00.000Z".to_string();
    store.write_task(&task).unwrap();
    store
        .append_message(
            "task-existing",
            ChatMessage {
                cursor: "m:1".to_string(),
                identity: "cached:current".to_string(),
                message_type: "agent_message".to_string(),
                message_id: "cached_message".to_string(),
                message: NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "cached:current".to_string(),
                    role: AgentMessageRole::Agent,
                    parts: vec![AgentMessagePart::Text {
                        text: "Current cached history.".to_string(),
                    }],
                    created_at: "2026-01-02T00:00:00.000Z".to_string(),
                },
                timing: Default::default(),
            },
        )
        .unwrap();
    let mut task = store.read_task("task-existing").unwrap();
    task.message_history_version = store.message_history_version("task-existing").unwrap();
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_config_catalog: Some(config_catalog("gpt-5.5")),
        resume_commands_catalog: Some(command_catalog()),
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "native-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: Some("Older native title".to_string()),
            last_activity: Some("2026-01-01T00:00:00.000Z".to_string()),
            updated_at: Some("2026-01-01T00:00:00.000Z".to_string()),
        }]),
        replayed_messages: Mutex::new(vec![NormalizedMessage::AgentMessage {
            phase: None,
            id: "native:older".to_string(),
            role: AgentMessageRole::Agent,
            parts: vec![AgentMessagePart::Text {
                text: "Older native history.".to_string(),
            }],
            created_at: "2026-01-01T00:00:00.000Z".to_string(),
        }]),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.list_agent_sessions(AgentListSessionsParams {
        agent_id: AgentId::from("codex"),
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        cursor: None,
    })
    .unwrap();

    let snapshot = api
        .open_for_test(TaskOpenParams {
            task_id: "task-existing".into(),
        })
        .unwrap();

    wait_until(|| {
        agent.resumes.load(Ordering::SeqCst) == 1 && agent.attaches.load(Ordering::SeqCst) == 1
    });

    assert!(matches!(
        snapshot.history_sync,
        TaskHistorySyncSnapshot::Idle { .. }
    ));
    assert_eq!(agent.loads.load(Ordering::SeqCst), 0);
    assert_eq!(agent.resumes.load(Ordering::SeqCst), 1);
    assert_eq!(agent.attaches.load(Ordering::SeqCst), 1);
    assert_eq!(
        snapshot
            .task
            .title
            .as_ref()
            .map(|title| title.value.as_str()),
        Some("Existing")
    );
    assert!(matches!(
        snapshot.chat.items[0].parts.first(),
        Some(MessagePart::Text { text }) if text == "Current cached history."
    ));
    let record = store.read_task("task-existing").unwrap();
    assert!(!record.unread);
    assert_eq!(record.last_activity, "2026-01-02T00:00:00.000Z");
}

#[test]
fn open_loads_native_session_when_history_is_unordered_and_resume_is_unsupported() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    task.updated_at = "2026-01-02T00:00:00.000Z".to_string();
    task.last_activity = "2026-01-02T00:00:00.000Z".to_string();
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_after_restart_unavailable: true,
        // Recovery publishes its states after resume returns, so holding resume
        // keeps the open response on the cached state.
        block_resume: AtomicBool::new(true),
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "native-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: Some("Unordered native session".to_string()),
            last_activity: None,
            updated_at: None,
        }]),
        replayed_messages: Mutex::new(vec![NormalizedMessage::AgentMessage {
            phase: None,
            id: "native:unordered".to_string(),
            role: AgentMessageRole::Agent,
            parts: vec![AgentMessagePart::Text {
                text: "History with no ordering timestamp.".to_string(),
            }],
            created_at: "2026-01-01T00:00:00.000Z".to_string(),
        }]),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.list_agent_sessions(AgentListSessionsParams {
        agent_id: AgentId::from("codex"),
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        cursor: None,
    })
    .unwrap();

    let snapshot = api
        .open_for_test(TaskOpenParams {
            task_id: "task-existing".into(),
        })
        .unwrap();

    assert!(matches!(
        snapshot.history_sync,
        TaskHistorySyncSnapshot::Idle { .. }
    ));
    agent.block_resume.store(false, Ordering::SeqCst);
    wait_until(|| {
        agent.resumes.load(Ordering::SeqCst) == 1
            && agent.loads.load(Ordering::SeqCst) == 1
            && agent.attaches.load(Ordering::SeqCst) == 1
            && store.read_messages("task-existing").is_ok_and(|messages| {
                matches!(
                    messages.as_slice(),
                    [message]
                        if matches!(
                            &message.chat.message,
                            NormalizedMessage::AgentMessage { id, .. }
                                if id == "native:unordered"
                        )
                )
            })
    });
    assert_eq!(agent.resumes.load(Ordering::SeqCst), 1);
    assert_eq!(agent.loads.load(Ordering::SeqCst), 1);
    assert_eq!(agent.attaches.load(Ordering::SeqCst), 1);
}

#[test]
fn mark_read_clears_unread_without_refreshing_native_session_history() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.unread = true;
    task.attention = Some(crate::storage::records::TaskAttentionEvent::new(
        "attention-1",
        crate::storage::records::TaskAttentionReason::Finished,
        "2026-01-02T00:00:00Z",
    ));
    task.agent_session_id = Some("native-session".to_string());
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let snapshot = api
        .mark_read_for_test(TaskMarkReadParams {
            task_id: "task-existing".into(),
        })
        .unwrap();

    assert!(!snapshot.task.unread);
    assert!(snapshot.task.attention.is_none());
    assert!(!store.read_task("task-existing").unwrap().unread);
    assert!(store
        .read_task("task-existing")
        .unwrap()
        .attention
        .is_none());
    assert_eq!(agent.loads.load(Ordering::SeqCst), 0);
}

#[test]
fn opening_second_finished_task_keeps_first_inactive_and_unread() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    for (task_id, attention_id) in [
        ("task-first", "attention-first"),
        ("task-second", "attention-second"),
    ] {
        let mut task = task_record(task_id, "/tmp/openaide-unit-workspace/app");
        task.status = TaskStatus::Inactive;
        task.unread = true;
        task.attention = Some(crate::storage::records::TaskAttentionEvent::new(
            attention_id,
            crate::storage::records::TaskAttentionReason::Finished,
            "2026-01-02T00:00:00Z",
        ));
        store.write_task(&task).unwrap();
    }
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let opened = api
        .open_for_test(TaskOpenParams {
            task_id: "task-second".into(),
        })
        .unwrap();

    assert!(!opened.task.unread);
    assert!(opened.task.attention.is_none());
    let first = store.read_task("task-first").unwrap();
    assert_eq!(first.status, TaskStatus::Inactive);
    assert!(first.unread);
    assert_eq!(
        first
            .attention
            .as_ref()
            .map(|event| event.event_id.as_str()),
        Some("attention-first")
    );
}

#[test]
fn unrelated_task_responses_preserve_current_history_sync_state() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.unread = true;
    store.write_task(&task).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let generation = api
        .history_sync
        .begin_passive("task-existing")
        .expect("history generation")
        .value();

    for expected in [
        TaskHistorySyncSnapshot::Syncing { generation },
        TaskHistorySyncSnapshot::Idle { generation },
        TaskHistorySyncSnapshot::Updated { generation },
    ] {
        api.publish_history_sync("task-existing", expected.clone());
        let mut task = store.read_task("task-existing").unwrap();
        task.unread = true;
        task.revision += 1;
        store.write_task(&task).unwrap();

        let snapshot = api
            .mark_read_for_test(TaskMarkReadParams {
                task_id: "task-existing".into(),
            })
            .unwrap();

        assert_eq!(snapshot.history_sync, expected);
    }
}

#[test]
fn first_send_accepts_starting_task_without_history_sync() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut new_task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    new_task.lifecycle = test_new_task_lifecycle();
    store.write_task(&new_task).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.create_for_test(TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    })
    .unwrap();
    wait_until(|| {
        matches!(
            store.read_task("task-existing").unwrap().preparation,
            TaskPreparationRecord::Ready
        )
    });

    let accepted = api.send(send_params("task-existing", "hello")).unwrap();

    assert_eq!(accepted.task.task.status, ProtocolTaskStatus::Starting);
    assert_eq!(
        accepted.task.history_sync,
        TaskHistorySyncSnapshot::Idle { generation: 0 }
    );
    let record = store.read_task("task-existing").unwrap();
    assert_eq!(record.lifecycle, TaskLifecycle::Open);
    if matches!(record.status, TaskStatus::Starting | TaskStatus::Active) {
        assert_eq!(
            record.active_turn_id.as_deref(),
            Some(accepted.turn_id.as_str())
        );
    } else {
        assert_eq!(record.status, TaskStatus::Inactive);
        assert_eq!(record.active_turn_id, None);
    }
    assert!(record.message_history_version >= 2);
    assert!(accepted.task.chat.items.len() >= 2);
    assert_eq!(
        accepted.task.chat.items[0].message_id,
        accepted.user_message_id
    );
    let defaults = store.read_new_task_defaults().unwrap();
    assert_eq!(
        defaults.project_id,
        Some(project_id_for_workspace("/tmp/openaide-unit-workspace/app"))
    );
    assert_eq!(defaults.agent_id, Some(AgentId::from("codex")));
}

#[test]
fn accepted_text_is_available_through_task_composer_history() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut new_task = task_record("task-history", "/tmp/openaide-unit-workspace/app");
    new_task.lifecycle = test_new_task_lifecycle();
    store.write_task(&new_task).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.create_for_test(TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    })
    .unwrap();
    wait_until(|| {
        matches!(
            store.read_task("task-history").unwrap().preparation,
            TaskPreparationRecord::Ready
        )
    });

    api.send(send_params("task-history", "  explain this  "))
        .unwrap();
    let result = api
        .composer_history_for_client(
            &crate::attachment_runtime::AttachmentOwner::test_client_instance_id(),
            ComposerHistoryParams {
                scope: ComposerHistoryScope::Task {
                    task_id: TaskId::from("task-history"),
                },
            },
        )
        .unwrap();

    assert_eq!(result.entries.len(), 1);
    assert_eq!(result.entries[0].text, "explain this");
}

#[test]
fn project_composer_history_merges_open_and_archived_tasks_without_cross_project_leaks() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let project_root = "/tmp/openaide-composer-history/project";
    let project_id = project_id_for_workspace(project_root);
    let mut open = task_record("task-history-open", project_root);
    open.composer_history.record(ComposerHistoryEntryRecord {
        entry_id: "open-old".to_string(),
        project_id: project_id.as_str().to_string(),
        text: "shared".to_string(),
        accepted_at: "100".to_string(),
    });
    open.composer_history.record(ComposerHistoryEntryRecord {
        entry_id: "open-new".to_string(),
        project_id: project_id.as_str().to_string(),
        text: "newest".to_string(),
        accepted_at: "300".to_string(),
    });
    let mut archived = task_record("task-history-archived", project_root);
    archived.lifecycle = TaskLifecycle::Archived;
    archived
        .composer_history
        .record(ComposerHistoryEntryRecord {
            entry_id: "archived-shared".to_string(),
            project_id: project_id.as_str().to_string(),
            text: "shared".to_string(),
            accepted_at: "200".to_string(),
        });
    let other_root = "/tmp/openaide-composer-history/other";
    let mut other = task_record("task-history-other", other_root);
    other.composer_history.record(ComposerHistoryEntryRecord {
        entry_id: "other".to_string(),
        project_id: project_id_for_workspace(other_root).as_str().to_string(),
        text: "must not leak".to_string(),
        accepted_at: "400".to_string(),
    });
    store.write_task(&open).unwrap();
    store.write_task(&archived).unwrap();
    store.write_task(&other).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let result = api
        .composer_history_for_client(
            &crate::attachment_runtime::AttachmentOwner::test_client_instance_id(),
            ComposerHistoryParams {
                scope: ComposerHistoryScope::Project { project_id },
            },
        )
        .unwrap();

    assert_eq!(
        result
            .entries
            .iter()
            .map(|entry| entry.text.as_str())
            .collect::<Vec<_>>(),
        vec!["newest", "shared"]
    );
}

#[test]
fn send_returns_after_durable_acceptance_without_waiting_for_session_start() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent::default());
    agent.block_start.store(true, Ordering::SeqCst);
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let (accepted_tx, accepted_rx) = std::sync::mpsc::channel();
    let send_api = api.clone();

    std::thread::spawn(move || {
        accepted_tx
            .send(send_api.send(send_params("task-existing", "hello")))
            .unwrap();
    });

    wait_until(|| agent.starts.load(Ordering::SeqCst) == 1);
    let accepted = accepted_rx.recv_timeout(crate::test_sync::WATCHDOG);
    let accepted = accepted
        .expect("Send should return before Native Session startup")
        .unwrap();
    let blockers = api.shutdown_blockers().unwrap();
    let second = api.send(send_params("task-existing", "second"));
    agent.block_start.store(false, Ordering::SeqCst);

    assert!(accepted.task.chat.items.len() >= 2);
    assert_eq!(blockers.active_turns, 1);
    assert_eq!(second.unwrap_err().code, ProtocolErrorCode::Conflict);
}

#[test]
fn accepted_task_becomes_running_only_when_agent_prompt_starts() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let accepted = api.send(send_params("task-existing", "hello")).unwrap();
    assert_eq!(accepted.task.task.status, ProtocolTaskStatus::Starting);
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);
    assert_eq!(
        store.read_task("task-existing").unwrap().status,
        TaskStatus::Active,
    );

    agent.release_prompt.store(true, Ordering::SeqCst);
}

#[test]
fn send_while_working_accepts_a_steering_message_without_replacing_primary_work() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let primary = api
        .send(send_params("task-existing", "start work"))
        .unwrap();
    wait_until(|| store.read_task("task-existing").unwrap().status == TaskStatus::Active);

    let steering = api
        .send(send_params("task-existing", "also check tests"))
        .expect("working Task should accept steering");

    let task = store.read_task("task-existing").unwrap();
    assert_eq!(task.status, TaskStatus::Active);
    assert_eq!(
        task.active_turn_id.as_deref(),
        Some(primary.turn_id.as_str())
    );
    assert_eq!(steering.turn_id, primary.turn_id);
    let messages = store.read_messages("task-existing").unwrap();
    assert!(messages.iter().any(|message| matches!(
        message.chat.message,
        NormalizedMessage::User { ref text, .. } if text == "also check tests"
    )));
    assert_eq!(
        task.composer_history
            .entries()
            .iter()
            .map(|entry| entry.text.as_str())
            .collect::<Vec<_>>(),
        vec!["also check tests", "start work"]
    );
    wait_until(|| agent.steers.load(Ordering::SeqCst) == 1);
    assert_eq!(
        agent.steer_calls.lock().unwrap().as_slice(),
        &[(
            "recorded-session".to_string(),
            "also check tests".to_string()
        )]
    );

    agent.release_prompt.store(true, Ordering::SeqCst);
    // Drain the turn before TempDir removes the journal beneath its writer.
    api.shutdown().expect("shutdown steering fixture");
}

#[test]
fn send_after_prompt_settlement_starts_a_new_turn() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let primary = api
        .send(send_params("task-existing", "start work"))
        .unwrap();
    wait_until(|| store.read_task("task-existing").unwrap().status == TaskStatus::Active);
    let earlier_steer = api
        .send(send_params("task-existing", "also check tests"))
        .unwrap();
    assert_eq!(earlier_steer.turn_id, primary.turn_id);

    api.turn_runner.pause_next_settlement_for_test();
    agent.release_prompt.store(true, Ordering::SeqCst);
    api.turn_runner.wait_for_settlement_pause_for_test();

    let send_api = api.clone();
    let (send_tx, send_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ =
            send_tx.send(send_api.send(send_params("task-existing", "continue after completion")));
    });
    // timing: absence — a Send may wait on the paused settlement; both orders are accepted.
    let early_send = send_rx.recv_timeout(crate::test_sync::ABSENCE_WINDOW).ok();
    api.turn_runner.release_settlement_for_test();
    let next = early_send
        .unwrap_or_else(|| send_rx.recv_timeout(crate::test_sync::WATCHDOG).unwrap())
        .unwrap();

    assert_ne!(next.turn_id, primary.turn_id);
    wait_until(|| agent.prompts.load(Ordering::SeqCst) >= 2);
    wait_until(|| agent.prompt_completions.load(Ordering::SeqCst) >= 2);
    wait_until(|| store.read_task("task-existing").unwrap().status == TaskStatus::Inactive);
}

#[test]
fn queued_message_append_and_remove_are_durable_without_entering_chat() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace = temp.path().join("workspace");
    store
        .write_task(&task_record(
            "task-queue-durable",
            &workspace.to_string_lossy(),
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.send(send_params("task-queue-durable", "start work"))
        .unwrap();
    wait_until(|| store.read_task("task-queue-durable").unwrap().status == TaskStatus::Active);

    let appended = api
        .queue_append_for_test(TaskQueueAppendParams {
            not_before: None,
            task_id: "task-queue-durable".into(),
            message: ComposerMessage {
                text: Some("follow up later".to_string()),
                ..ComposerMessage::default()
            },
        })
        .unwrap();
    assert_eq!(appended.message_queue.items.len(), 1);
    assert_eq!(appended.message_queue.items[0].text, "follow up later");
    assert_eq!(appended.chat.items.len(), 2);

    let persisted = project_stored_task_snapshot(
        crate::tasks::snapshot::build_snapshot(&store, "task-queue-durable", 100).unwrap(),
    )
    .unwrap();
    assert_eq!(persisted.message_queue, appended.message_queue);

    let removed = api
        .queue_remove_for_test(TaskQueueRemoveParams {
            task_id: "task-queue-durable".into(),
            queued_message_id: appended.message_queue.items[0].queued_message_id.clone(),
            queue_revision: appended.message_queue.revision,
            client_mutation_id: "mutation-remove-1".into(),
        })
        .unwrap();
    assert!(removed.message_queue.items.is_empty());
    assert_eq!(removed.chat.items.len(), 2);
    assert!(store
        .read_task("task-queue-durable")
        .unwrap()
        .message_queue
        .items
        .is_empty());

    agent.release_prompt.store(true, Ordering::SeqCst);
}

#[test]
fn queued_message_is_available_through_task_composer_history() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace = temp.path().join("workspace");
    store
        .write_task(&task_record(
            "task-queue-history",
            &workspace.to_string_lossy(),
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.send(send_params("task-queue-history", "start work"))
        .unwrap();
    wait_until(|| store.read_task("task-queue-history").unwrap().status == TaskStatus::Active);

    api.queue_append_for_test(TaskQueueAppendParams {
        not_before: None,
        task_id: "task-queue-history".into(),
        message: ComposerMessage {
            text: Some("  follow up later  ".to_string()),
            ..ComposerMessage::default()
        },
    })
    .unwrap();
    let history = api
        .composer_history_for_client(
            &crate::attachment_runtime::AttachmentOwner::test_client_instance_id(),
            ComposerHistoryParams {
                scope: ComposerHistoryScope::Task {
                    task_id: TaskId::from("task-queue-history"),
                },
            },
        )
        .unwrap();

    assert_eq!(history.entries[0].text, "follow up later");
    agent.release_prompt.store(true, Ordering::SeqCst);
}

#[test]
fn queue_take_atomically_returns_composer_content_and_rejects_stale_revisions() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let attachment_path = workspace.join("notes.md");
    std::fs::write(&attachment_path, "queued attachment").unwrap();
    store
        .write_task(&task_record(
            "task-queue-take",
            &workspace.to_string_lossy(),
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let task_id = TaskId::from("task-queue-take");
    let attachment = api.attachment_runtime().register_file_reference_for_test(
        &task_id,
        "notes.md",
        &attachment_path,
    );
    api.send(send_params("task-queue-take", "start work"))
        .unwrap();
    wait_until(|| store.read_task("task-queue-take").unwrap().status == TaskStatus::Active);

    let appended = api
        .queue_append_for_test(TaskQueueAppendParams {
            not_before: None,
            task_id: "task-queue-take".into(),
            message: ComposerMessage {
                text: Some("revise this".into()),
                images: vec![inline_image()],
                attachments: vec![attachment.handle_id],
            },
        })
        .unwrap();
    let queued_message_id = appended.message_queue.items[0].queued_message_id.clone();

    let stale = api.queue_take_for_test(TaskQueueTakeParams {
        task_id: "task-queue-take".into(),
        queued_message_id: queued_message_id.clone(),
        queue_revision: appended.message_queue.revision.saturating_sub(1),
        client_mutation_id: "take-stale".into(),
    });
    assert!(stale.is_err());
    assert_eq!(
        store
            .read_task("task-queue-take")
            .unwrap()
            .message_queue
            .items
            .len(),
        1
    );

    let taken = api
        .queue_take_for_test(TaskQueueTakeParams {
            task_id: "task-queue-take".into(),
            queued_message_id,
            queue_revision: appended.message_queue.revision,
            client_mutation_id: "take-current".into(),
        })
        .unwrap();
    assert!(taken.task.message_queue.items.is_empty());
    assert_eq!(taken.message.text, "revise this");
    assert_eq!(taken.message.images, vec![inline_image()]);
    assert_eq!(taken.message.attachments.len(), 1);
    assert_eq!(taken.message.attachments[0].label, "notes.md");
    let restored = api
        .attachment_runtime()
        .resolve_for_send(&task_id, &[taken.message.attachments[0].handle_id.clone()])
        .unwrap();
    assert_eq!(
        restored.agent_attachments()[0].path.as_deref(),
        Some(attachment_path.to_string_lossy().as_ref())
    );
    assert!(store
        .read_task("task-queue-take")
        .unwrap()
        .message_queue
        .items
        .is_empty());

    agent.release_prompt.store(true, Ordering::SeqCst);
}

#[test]
fn queued_message_move_rebases_by_stable_id_while_agent_turn_is_active() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace = temp.path().join("workspace");
    store
        .write_task(&task_record(
            "task-queue-mutate",
            &workspace.to_string_lossy(),
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.send(send_params("task-queue-mutate", "start work"))
        .unwrap();
    wait_until(|| store.read_task("task-queue-mutate").unwrap().status == TaskStatus::Active);
    let _first = api
        .queue_append_for_test(TaskQueueAppendParams {
            not_before: None,
            task_id: "task-queue-mutate".into(),
            message: ComposerMessage {
                text: Some("first".into()),
                ..Default::default()
            },
        })
        .unwrap();
    let second = api
        .queue_append_for_test(TaskQueueAppendParams {
            not_before: None,
            task_id: "task-queue-mutate".into(),
            message: ComposerMessage {
                text: Some("second".into()),
                ..Default::default()
            },
        })
        .unwrap();
    let moved = api
        .queue_move_for_test(TaskQueueMoveParams {
            task_id: "task-queue-mutate".into(),
            queued_message_id: second.message_queue.items[1].queued_message_id.clone(),
            target_index: 0,
            // Agent updates can advance the observed queue revision between drag start
            // and drop. Reordering remains safe because the row identity is durable.
            queue_revision: second.message_queue.revision.saturating_sub(1),
            client_mutation_id: "move-1".into(),
        })
        .unwrap();

    assert_eq!(
        moved
            .message_queue
            .items
            .iter()
            .map(|item| item.text.as_str())
            .collect::<Vec<_>>(),
        vec!["second", "first"]
    );
    agent.release_prompt.store(true, Ordering::SeqCst);
}

#[test]
fn send_now_accepts_and_removes_the_exact_queued_message_atomically() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace = temp.path().join("workspace");
    store
        .write_task(&task_record(
            "task-queue-send",
            &workspace.to_string_lossy(),
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.send(send_params("task-queue-send", "start work"))
        .unwrap();
    wait_until(|| store.read_task("task-queue-send").unwrap().status == TaskStatus::Active);
    let queued = api
        .queue_append_for_test(TaskQueueAppendParams {
            not_before: None,
            task_id: "task-queue-send".into(),
            message: ComposerMessage {
                text: Some("send this now".into()),
                ..Default::default()
            },
        })
        .unwrap();
    let item = queued.message_queue.items[0].clone();

    let accepted = api
        .send(TaskSendParams {
            task_id: "task-queue-send".into(),
            message: ComposerMessage {
                text: Some(item.text.clone()),
                ..Default::default()
            },
            queue_selection: Some(TaskQueueSendSelection {
                queued_message_id: item.queued_message_id,
                queue_revision: queued.message_queue.revision,
            }),
        })
        .unwrap();

    assert!(accepted.task.message_queue.items.is_empty());
    assert!(accepted
        .task
        .chat
        .items
        .iter()
        .any(|item| item.parts.iter().any(|part| {
            matches!(part, MessagePart::Text { text } if text == "send this now")
        })));
    agent.release_prompt.store(true, Ordering::SeqCst);
}

#[test]
fn restart_pauses_an_idle_nonempty_queue() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace = temp.path().join("workspace");
    let mut task = task_record("task-queue-restart", &workspace.to_string_lossy());
    task.message_queue.items.push(QueuedMessageRecord {
        not_before: None,
        queued_message_id: "queued-1".into(),
        text: "wait for resume".into(),
        created_at: "now".into(),
        chat_attachments: Vec::new(),
        agent_attachments: Vec::new(),
    });
    task.message_queue.revision = 1;
    store.write_task(&task).unwrap();

    let _api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(RecordingAgent::default()),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let recovered = store.read_task("task-queue-restart").unwrap();
    assert_eq!(
        recovered.message_queue.pause,
        Some(TaskMessageQueuePauseRecord::Restarted)
    );
    assert_eq!(recovered.message_queue.revision, 2);
}

#[test]
fn normal_turn_completion_accepts_the_queue_head_as_the_next_turn() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace = temp.path().join("workspace");
    store
        .write_task(&task_record(
            "task-queue-advance",
            &workspace.to_string_lossy(),
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let (notifier, updates) = TaskUpdateNotifier::channel();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        notifier,
    )
    .unwrap();

    api.send(send_params("task-queue-advance", "first turn"))
        .unwrap();
    wait_until(|| store.read_task("task-queue-advance").unwrap().status == TaskStatus::Active);
    api.queue_append_for_test(TaskQueueAppendParams {
        not_before: None,
        task_id: "task-queue-advance".into(),
        message: ComposerMessage {
            text: Some("queued second turn".to_string()),
            ..ComposerMessage::default()
        },
    })
    .unwrap();
    while updates.try_recv().is_ok() {}

    agent.release_prompt.store(true, Ordering::SeqCst);

    wait_until(|| agent.prompts.load(Ordering::SeqCst) >= 2);
    wait_until(|| store.read_task("task-queue-advance").unwrap().status == TaskStatus::Inactive);
    let task = store.read_task("task-queue-advance").unwrap();
    assert!(task.message_queue.items.is_empty());
    assert!(
        updates.try_iter().any(|update| matches!(
            update.kind,
            TaskUpdateKind::Changed(change)
                if change.changes.message_queue.as_ref().is_some_and(|queue| queue.items.is_empty())
        )),
        "automatic delivery must publish the updated Queue projection"
    );
    let user_texts = store
        .read_messages("task-queue-advance")
        .unwrap()
        .into_iter()
        .filter_map(|message| match message.chat.message {
            NormalizedMessage::User { text, .. } => Some(text),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        user_texts,
        vec!["first turn", "queued second turn"],
        "stored messages: {:#?}",
        store.read_messages("task-queue-advance").unwrap()
    );
}

#[test]
fn automatic_queue_delivery_preserves_inline_image_attachments() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace = temp.path().join("workspace");
    store
        .write_task(&task_record(
            "task-queue-image",
            &workspace.to_string_lossy(),
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.send(send_params("task-queue-image", "start work"))
        .unwrap();
    wait_until(|| store.read_task("task-queue-image").unwrap().status == TaskStatus::Active);
    api.queue_append_for_test(TaskQueueAppendParams {
        not_before: None,
        task_id: "task-queue-image".into(),
        message: ComposerMessage {
            text: Some("inspect image".into()),
            images: vec![inline_image()],
            attachments: Vec::new(),
        },
    })
    .unwrap();

    agent.release_prompt.store(true, Ordering::SeqCst);
    wait_until(|| agent.prompts.load(Ordering::SeqCst) >= 2);
    let prompt_attachments = agent.prompt_attachments.lock().unwrap();
    assert_eq!(prompt_attachments[1][0].kind, "image");
    assert!(prompt_attachments[1][0].payload.is_some());
}

#[test]
fn automatic_queue_delivery_accepts_a_managed_web_upload_outside_the_workspace() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace = temp.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    let upload_directory = temp.path().join("openaide/uploads/task-queue-upload");
    std::fs::create_dir_all(&upload_directory).unwrap();
    let upload_path = upload_directory.join("profile.json.gz");
    std::fs::write(&upload_path, b"profile bytes").unwrap();
    store
        .write_task(&task_record(
            "task-queue-upload",
            &workspace.to_string_lossy(),
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let task_id = TaskId::from("task-queue-upload");
    let attachment = api
        .create_uploaded_file_reference(
            &crate::attachment_runtime::AttachmentOwner::test_client_instance_id(),
            &task_id,
            upload_path.to_string_lossy().into_owned(),
            "profile.json.gz".to_string(),
        )
        .unwrap();

    api.send(send_params("task-queue-upload", "first turn"))
        .unwrap();
    wait_until(|| store.read_task("task-queue-upload").unwrap().status == TaskStatus::Active);
    api.queue_append_for_test(TaskQueueAppendParams {
        task_id,
        not_before: None,
        message: ComposerMessage {
            text: Some("inspect profile".into()),
            attachments: vec![attachment.handle_id],
            ..Default::default()
        },
    })
    .unwrap();

    agent.release_prompt.store(true, Ordering::SeqCst);

    wait_until(|| agent.prompts.load(Ordering::SeqCst) >= 2);
    let prompt_attachments = agent.prompt_attachments.lock().unwrap();
    assert_eq!(
        prompt_attachments[1][0].path.as_deref(),
        Some(upload_path.to_string_lossy().as_ref())
    );
    assert!(store
        .read_task("task-queue-upload")
        .unwrap()
        .message_queue
        .items
        .is_empty());
}

#[test]
fn unsuccessful_turn_completion_keeps_the_queue_intact() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let workspace = temp.path().join("workspace");
    store
        .write_task(&task_record(
            "task-queue-paused",
            &workspace.to_string_lossy(),
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        prompt_outcome: Mutex::new(Some(crate::agent::AgentPromptOutcome::MaxTokens)),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.send(send_params("task-queue-paused", "first turn"))
        .unwrap();
    wait_until(|| store.read_task("task-queue-paused").unwrap().status == TaskStatus::Active);
    api.queue_append_for_test(TaskQueueAppendParams {
        not_before: None,
        task_id: "task-queue-paused".into(),
        message: ComposerMessage {
            text: Some("keep this queued".to_string()),
            ..ComposerMessage::default()
        },
    })
    .unwrap();

    agent.release_prompt.store(true, Ordering::SeqCst);

    wait_until(|| store.read_task("task-queue-paused").unwrap().status == TaskStatus::Inactive);
    assert_eq!(agent.prompts.load(Ordering::SeqCst), 1);
    assert_eq!(
        store
            .read_task("task-queue-paused")
            .unwrap()
            .message_queue
            .items[0]
            .text,
        "keep this queued"
    );
}

#[test]
fn send_starts_agent_session_and_prompts_after_commit() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.send(send_params("task-existing", "hello")).unwrap();

    wait_until(|| {
        store
            .read_task("task-existing")
            .map(|task| task.status == TaskStatus::Inactive)
            .unwrap_or(false)
    });
    assert_eq!(agent.starts.load(Ordering::SeqCst), 1);
    assert_eq!(agent.attaches.load(Ordering::SeqCst), 1);
    assert_eq!(
        store.read_task("task-existing").unwrap().agent_session_id,
        Some("recorded-session".to_string())
    );
}

#[test]
fn send_does_not_request_native_catalog_refresh_after_prompt_start() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let accepted = api.send(send_params("task-existing", "hello")).unwrap();

    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);
    wait_until(|| {
        !api.turn_acceptance
            .owns_pending_turn("task-existing", accepted.turn_id.as_str())
    });
    assert_eq!(agent.list_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn send_recovers_stale_active_turn_and_starts_current_prompt() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let mut stale = store.read_task("task-existing").unwrap();
    stale.status = TaskStatus::Active;
    stale.active_turn_id = Some("turn-stale".to_string());
    store.write_task(&stale).unwrap();
    append_running_turn(&store, "task-existing", "turn-stale");
    let accepted = api.send(send_params("task-existing", "why stuck")).unwrap();

    wait_until(|| {
        store
            .read_task("task-existing")
            .map(|task| task.status == TaskStatus::Inactive)
            .unwrap_or(false)
    });
    let record = store.read_task("task-existing").unwrap();
    assert_eq!(record.status, TaskStatus::Inactive);
    assert_eq!(record.active_turn_id, None);
    assert_ne!(accepted.turn_id.as_str(), "turn-stale");
    assert_eq!(
        agent.prompt_calls.lock().unwrap().as_slice(),
        &[("recorded-session".to_string(), "why stuck".to_string())]
    );

    let messages = store.read_messages("task-existing").unwrap();
    assert!(messages.iter().any(|message| {
        matches!(
            message.chat.message,
            NormalizedMessage::Activity {
                ref id,
                status: ActivityStatus::Interrupted,
                ..
            } if id == "turn:turn-stale"
        )
    }));
    assert!(messages.iter().any(|message| {
        matches!(
            message.chat.message,
            NormalizedMessage::Interruption {
                reason: InterruptionReason::BackendUnavailable,
                recoverable: true,
                ..
            }
        )
    }));
    assert!(messages.iter().any(|message| {
        matches!(
            message.chat.message,
            NormalizedMessage::User { ref text, .. } if text == "why stuck"
        )
    }));
}

#[test]
fn first_send_replaces_a_missing_native_session_without_interrupting_chat() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_agent_config_preferences(&mode_config_catalog("agent-full-access"))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_session_missing: true,
        config_catalog: Some(mode_config_catalog("agent")),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let mut task = task_record("task-new", "/tmp/openaide-unit-workspace/app");
    task.lifecycle = test_new_task_lifecycle();
    task.agent_session_id = Some("missing-session".to_string());
    task.config_options_catalog = Some(mode_config_catalog("agent-full-access"));
    store.write_task(&task).unwrap();

    api.send(send_params("task-new", "hello")).unwrap();

    wait_until(|| store.read_task("task-new").unwrap().status == TaskStatus::Inactive);
    assert_eq!(
        agent.prompts.load(Ordering::SeqCst),
        1,
        "messages: {:?}",
        store
            .read_messages("task-new")
            .unwrap()
            .iter()
            .map(|message| &message.chat.message)
            .collect::<Vec<_>>()
    );
    let recovered = store.read_task("task-new").unwrap();
    assert_eq!(
        recovered.agent_session_id.as_deref(),
        Some("recorded-session")
    );
    assert_eq!(
        task_config_id(&recovered, "mode"),
        Some("agent-full-access")
    );
    assert_eq!(agent.resumes.load(Ordering::SeqCst), 1);
    assert_eq!(agent.starts.load(Ordering::SeqCst), 1);
    assert_eq!(
        agent.prompt_calls.lock().unwrap().as_slice(),
        &[("recorded-session".to_string(), "hello".to_string())]
    );
    assert_eq!(
        agent.session_config_updates.lock().unwrap().as_slice(),
        &[(
            "recorded-session".to_string(),
            "mode".to_string(),
            "agent-full-access".to_string()
        )]
    );
    let messages = store.read_messages("task-new").unwrap();
    assert_eq!(
        messages
            .iter()
            .filter(|message| matches!(message.chat.message, NormalizedMessage::User { .. }))
            .count(),
        1
    );
    assert!(!messages
        .iter()
        .any(|message| matches!(message.chat.message, NormalizedMessage::Interruption { .. })));
}

#[test]
fn send_loads_stored_agent_session_when_live_resume_is_unavailable() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("stored-session".to_string());
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_after_restart_unavailable: true,
        loaded_session_id: Some("stored-session".to_string()),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.send(send_params("task-existing", "hello")).unwrap();

    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);
    assert_eq!(agent.resumes.load(Ordering::SeqCst), 1);
    assert_eq!(agent.loads.load(Ordering::SeqCst), 1);
    assert_eq!(agent.starts.load(Ordering::SeqCst), 0);
    assert_eq!(
        store.read_task("task-existing").unwrap().agent_session_id,
        Some("stored-session".to_string())
    );
}

#[test]
fn send_after_restart_hydrates_loaded_native_session_state_authoritatively() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("stored-session".to_string());
    task.config_options_catalog = Some(config_catalog("gpt-5"));
    task.agent_commands_catalog = Some(command_catalog());
    task.model_id = Some("gpt-5".to_string());
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_after_restart_unavailable: true,
        loaded_session_id: Some("stored-session".to_string()),
        config_catalog: Some(config_catalog("gpt-5.5")),
        commands_catalog: Some(command_catalog()),
        suppress_commands_on_attach: true,
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.send(send_params("task-existing", "hello")).unwrap();
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);
    let snapshot = api
        .project_task_snapshot(
            crate::tasks::snapshot::build_snapshot(&store, "task-existing", 100).unwrap(),
        )
        .unwrap();
    let stored = store.read_task("task-existing").unwrap();

    assert_eq!(snapshot.agent_config.state, LiveSessionDataState::Ready);
    assert_eq!(
        protocol_value_id(&snapshot.agent_config.options[0].current_value),
        Some("gpt-5.5")
    );
    assert_eq!(snapshot.agent_commands.state, LiveSessionDataState::Ready);
    assert_eq!(snapshot.agent_commands.commands[0].name, "web");
    assert_eq!(task_config_id(&stored, "model"), Some("gpt-5.5"));
    assert_eq!(stored.model_id.as_deref(), Some("gpt-5.5"));
    assert_eq!(
        stored
            .config_options_catalog
            .as_ref()
            .and_then(|catalog| catalog.options.first())
            .and_then(|option| option.current_value.as_id()),
        Some("gpt-5.5")
    );
    assert_eq!(
        stored
            .agent_commands_catalog
            .as_ref()
            .and_then(|catalog| catalog.commands.first())
            .map(|command| command.name.as_str()),
        Some("web")
    );
}

#[test]
fn send_preserves_hydrated_session_state_when_resume_returns_identity_only() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let mut task = store.read_task("task-existing").unwrap();
    task.agent_session_id = Some("live-session".to_string());
    task.config_options_catalog = Some(config_catalog("gpt-5.5"));
    task.agent_commands_catalog = Some(command_catalog());
    task.model_id = Some("gpt-5.5".to_string());
    store.write_task(&task).unwrap();

    api.send(send_params("task-existing", "hello")).unwrap();
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);
    assert_eq!(agent.resumes.load(Ordering::SeqCst), 1);
    assert_eq!(agent.loads.load(Ordering::SeqCst), 0);
    assert_eq!(agent.starts.load(Ordering::SeqCst), 0);
    let snapshot = api
        .project_task_snapshot(
            crate::tasks::snapshot::build_snapshot(&store, "task-existing", 100).unwrap(),
        )
        .unwrap();
    let stored = store.read_task("task-existing").unwrap();

    assert_eq!(snapshot.agent_config.state, LiveSessionDataState::Ready);
    assert_eq!(
        protocol_value_id(&snapshot.agent_config.options[0].current_value),
        Some("gpt-5.5")
    );
    assert_eq!(snapshot.agent_commands.state, LiveSessionDataState::Ready);
    assert_eq!(snapshot.agent_commands.commands[0].name, "web");
    assert_eq!(task_config_id(&stored, "model"), Some("gpt-5.5"));
    assert_eq!(stored.model_id.as_deref(), Some("gpt-5.5"));
}

#[test]
fn send_after_restart_does_not_replace_session_when_stored_session_load_times_out() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("stored-session".to_string());
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_after_restart_unavailable: true,
        load_start_timeout: true,
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.send(send_params("task-existing", "hello")).unwrap();

    wait_until(|| store.read_task("task-existing").unwrap().status == TaskStatus::Inactive);
    assert_eq!(agent.resumes.load(Ordering::SeqCst), 1);
    assert_eq!(agent.loads.load(Ordering::SeqCst), 1);
    assert_eq!(agent.starts.load(Ordering::SeqCst), 0);
    assert_eq!(agent.prompts.load(Ordering::SeqCst), 0);
    assert_eq!(
        store.read_task("task-existing").unwrap().agent_session_id,
        Some("stored-session".to_string())
    );
}

#[test]
fn send_rejects_task_when_current_agent_registry_no_longer_has_agent() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("recorded-session".to_string());
    store.write_task(&task).unwrap();
    let registry = AgentRegistryHandle::new(AgentRegistry::default_built_ins());
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        registry.clone(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    registry.replace(
        AgentRegistry::from_catalog_overlay(vec![AgentCatalogRecord::disabled_builtin(
            "codex".to_string(),
        )])
        .unwrap(),
    );

    let error = api.send(send_params("task-existing", "hello")).unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::CapabilityUnavailable);
    assert_eq!(agent.prompts.load(Ordering::SeqCst), 0);
    assert!(store.read_messages("task-existing").unwrap().is_empty());
}

#[test]
fn send_tolerates_attach_time_command_catalog_revision_bump() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        commands_catalog: Some(command_catalog()),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let accepted = api.send(send_params("task-existing", "hello")).unwrap();

    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);
    let record = store.read_task("task-existing").unwrap();
    assert_eq!(
        accepted.user_message_id.as_str(),
        accepted.task.chat.items[0].message_id.as_str()
    );
    assert!(store
        .read_messages("task-existing")
        .unwrap()
        .iter()
        .any(|message| matches!(message.chat.message, NormalizedMessage::User { .. })));
    assert_eq!(
        record
            .agent_commands_catalog
            .as_ref()
            .and_then(|catalog| catalog.commands.first())
            .map(|command| command.name.as_str()),
        Some("web")
    );
}

#[test]
fn send_start_failure_returns_task_to_idle() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        fail_start: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let accepted = api
        .send(send_params("task-existing", "hello"))
        .expect("a durably committed send must remain accepted");

    wait_until(|| {
        store
            .read_task("task-existing")
            .map(|task| task.status == TaskStatus::Inactive)
            .unwrap_or(false)
    });

    assert!(accepted.turn_id.as_str().starts_with("turn_"));
    let messages = store.read_messages("task-existing").unwrap();
    assert!(messages.iter().any(|message| matches!(
        message.chat.message,
        NormalizedMessage::User { ref text, .. } if text == "hello"
    )));
    assert!(messages.iter().any(|message| matches!(
        message.chat.message,
        NormalizedMessage::Activity {
            status: ActivityStatus::Interrupted,
            ..
        }
    )));
    assert!(messages.iter().any(|message| matches!(
        message.chat.message,
        NormalizedMessage::Interruption {
            reason: InterruptionReason::Failed,
            recoverable: true,
            ..
        }
    )));
}

#[test]
fn send_session_attach_failure_returns_task_to_idle_and_closes_new_session() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        fail_attach: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let accepted = api
        .send(send_params("task-existing", "hello"))
        .expect("a durably committed send must remain accepted");

    wait_until(|| store.read_task("task-existing").unwrap().status == TaskStatus::Inactive);

    assert!(accepted.turn_id.as_str().starts_with("turn_"));
    assert_eq!(agent.starts.load(Ordering::SeqCst), 1);
    assert_eq!(agent.attaches.load(Ordering::SeqCst), 1);
    assert_eq!(agent.closes.load(Ordering::SeqCst), 1);
    assert_eq!(agent.prompts.load(Ordering::SeqCst), 0);
    let task = store.read_task("task-existing").unwrap();
    assert_eq!(task.status, TaskStatus::Inactive);
    assert_eq!(task.active_turn_id, None);
    assert_eq!(task.agent_session_id.as_deref(), Some("recorded-session"));
}

#[test]
fn send_post_commit_start_failure_allows_client_to_resend_inline_image() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let workspace = temp.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            workspace.to_string_lossy().as_ref(),
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        fail_start: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let params = TaskSendParams {
        task_id: "task-existing".into(),
        queue_selection: None,
        message: ComposerMessage {
            text: Some("hello".to_string()),
            images: vec![inline_image()],
            attachments: Vec::new(),
        },
    };
    let accepted = api
        .send(params)
        .expect("a durably committed send must remain accepted");
    wait_until(|| {
        store
            .read_task("task-existing")
            .map(|task| task.status == TaskStatus::Inactive)
            .unwrap_or(false)
    });
    let retry = api
        .send(TaskSendParams {
            task_id: "task-existing".into(),
            queue_selection: None,
            message: ComposerMessage {
                text: Some("reuse".to_string()),
                images: vec![inline_image()],
                attachments: Vec::new(),
            },
        })
        .expect("inline image bytes remain client-owned and can be resent");

    assert!(accepted.turn_id.as_str().starts_with("turn_"));
    assert!(retry.turn_id.as_str().starts_with("turn_"));
    assert_eq!(agent.prompts.load(Ordering::SeqCst), 0);
    let messages = store.read_messages("task-existing").unwrap();
    assert!(messages.iter().any(|message| matches!(
        message.chat.message,
        NormalizedMessage::User { ref text, .. } if text == "hello"
    )));
    assert!(messages.iter().any(|message| matches!(
        message.chat.message,
        NormalizedMessage::Activity {
            status: ActivityStatus::Interrupted,
            ..
        }
    )));
    assert!(messages.iter().any(|message| matches!(
        message.chat.message,
        NormalizedMessage::Interruption {
            reason: InterruptionReason::Failed,
            recoverable: true,
            ..
        }
    )));
}

#[test]
fn send_accepts_a_file_only_message_and_forwards_the_original_path() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    let selected = workspace.join("large-model.bin");
    std::fs::write(&selected, b"model bytes").unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            workspace.to_string_lossy().as_ref(),
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let task_id = openaide_app_server_protocol::ids::TaskId::from("task-existing");
    let attachment = api
        .attachment_runtime()
        .create_local_file_reference(
            crate::attachment_runtime::AttachmentOwner::new(
                &crate::attachment_runtime::AttachmentOwner::test_client_instance_id(),
                &task_id,
            ),
            &selected,
            None,
        )
        .unwrap();

    api.send(TaskSendParams {
        task_id,
        queue_selection: None,
        message: ComposerMessage {
            text: None,
            images: Vec::new(),
            attachments: vec![attachment.handle_id],
        },
    })
    .unwrap();
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);

    let prompts = agent.prompt_attachments.lock().unwrap();
    assert!(store
        .read_task("task-existing")
        .unwrap()
        .last_user_send_at
        .is_some());
    assert_eq!(prompts[0][0].kind, "file_reference");
    assert_eq!(
        prompts[0][0].path.as_deref(),
        Some(selected.to_string_lossy().as_ref())
    );
    let messages = store.read_messages("task-existing").unwrap();
    assert!(messages.iter().any(|message| matches!(
        &message.chat.message,
        NormalizedMessage::User { attachments, .. }
            if attachments.first().and_then(|attachment| attachment.path.as_deref())
                == Some(selected.to_string_lossy().as_ref())
    )));
    let user_message = messages
        .iter()
        .find(|message| matches!(message.chat.message, NormalizedMessage::User { .. }))
        .unwrap();
    let resolved = api
        .resolve_sent_file(
            &crate::attachment_runtime::AttachmentOwner::test_client_instance_id(),
            &TaskId::from("task-existing"),
            &user_message.chat.message_id,
            0,
        )
        .unwrap();
    assert_eq!(resolved.path, selected);
    assert_eq!(resolved.label, "large-model.bin");
}

#[test]
fn send_start_failure_does_not_poison_later_task_start() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-first",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    store
        .write_task(&task_record(
            "task-second",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        fail_start_once: AtomicBool::new(true),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let accepted = api
        .send(send_params("task-first", "first"))
        .expect("a durably committed send must remain accepted");

    assert!(accepted.turn_id.as_str().starts_with("turn_"));
    wait_until(|| {
        store
            .read_task("task-first")
            .map(|task| task.status == TaskStatus::Inactive)
            .unwrap_or(false)
    });
    let first = store.read_task("task-first").unwrap();
    assert_eq!(first.status, TaskStatus::Inactive);
    assert_eq!(first.active_turn_id, None);
    assert_eq!(first.agent_session_id, None);

    api.send(send_params("task-second", "second")).unwrap();
    wait_until(|| {
        agent.prompts.load(Ordering::SeqCst) == 1
            && store
                .read_task("task-second")
                .map(|task| task.status == TaskStatus::Inactive)
                .unwrap_or(false)
    });

    let second = store.read_task("task-second").unwrap();
    assert_eq!(second.status, TaskStatus::Inactive);
    assert_eq!(second.active_turn_id, None);
    assert_eq!(second.agent_session_id.as_deref(), Some("recorded-session"));
    assert_eq!(agent.starts.load(Ordering::SeqCst), 2);
}

#[test]
fn send_trims_surrounding_whitespace_from_prompt_text() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let accepted = api
        .send(send_params(
            "task-existing",
            "  first line\n  indented line  ",
        ))
        .unwrap();

    assert_eq!(
        accepted.task.chat.items[0].parts[0],
        openaide_app_server_protocol::snapshot::MessagePart::Text {
            text: "first line\n  indented line".to_string()
        }
    );
}

#[test]
fn send_rejects_a_second_prompt_while_active_turn_is_blocked_on_permission() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let first = api
        .send(send_params("task-existing", "start work"))
        .unwrap();
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);

    let mut blocked = store.read_task("task-existing").unwrap();
    blocked.status = TaskStatus::Waiting;
    store.write_task(&blocked).unwrap();
    let error = api
        .send(send_params("task-existing", "why no answer?"))
        .unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::Conflict);
    assert_eq!(agent.prompts.load(Ordering::SeqCst), 1);
    let record = store.read_task("task-existing").unwrap();
    assert_eq!(record.status, TaskStatus::Waiting);
    assert_eq!(
        record.active_turn_id.as_deref(),
        Some(first.turn_id.as_str())
    );
    assert!(!store
        .read_messages("task-existing")
        .unwrap()
        .iter()
        .any(|message| matches!(
            message.chat.message,
            NormalizedMessage::User { ref text, .. } if text == "why no answer?"
        )));

    api.cancel_for_test(TaskCancelParams {
        task_id: "task-existing".into(),
        turn_id: Some(first.turn_id),
    })
    .unwrap();
}

#[test]
fn send_accepts_the_current_task_after_an_unrelated_revision_change() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let mut current = store.read_task("task-existing").unwrap();
    current.title = crate::storage::records::TaskTitleState::from_title(
        crate::storage::records::TaskTitle::new(
            "Updated elsewhere",
            crate::storage::records::TaskTitleSource::User,
        ),
    );
    store.write_task(&current).unwrap();

    let accepted = api.send(send_params("task-existing", "hello")).unwrap();

    assert_eq!(accepted.task.chat.items.len(), 2);
    assert!(store
        .read_messages("task-existing")
        .unwrap()
        .iter()
        .any(|message| matches!(
            message.chat.message,
            NormalizedMessage::User { ref text, .. } if text == "hello"
        )));
}

#[test]
fn send_keeps_committed_message_when_config_changes_while_agent_session_opens() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(ConfigMutatingStartAgent {
        store: store.clone(),
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent,
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let accepted = api.send(send_params("task-existing", "hello")).unwrap();

    wait_until(|| {
        store
            .read_task("task-existing")
            .map(|task| task_config_id(&task, "model") == Some("new-model"))
            .unwrap_or(false)
    });

    let record = store.read_task("task-existing").unwrap();
    assert_eq!(task_config_id(&record, "model"), Some("new-model"));
    assert!(accepted.turn_id.as_str().starts_with("turn_"));
    assert!(store
        .read_messages("task-existing")
        .unwrap()
        .iter()
        .any(|message| matches!(
            message.chat.message,
            NormalizedMessage::User { ref text, .. } if text == "hello"
        )));
}

#[test]
fn send_rejects_invalid_inline_image_without_committing() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let mut image = inline_image();
    image.data = "not-base64".to_string();
    let error = api
        .send(TaskSendParams {
            task_id: "task-existing".into(),
            queue_selection: None,
            message: ComposerMessage {
                text: Some("hello".to_string()),
                images: vec![image],
                attachments: Vec::new(),
            },
        })
        .unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::ValidationFailed);
    assert_eq!(error.message, "Image data is invalid");
    assert!(store.read_messages("task-existing").unwrap().is_empty());
    assert_eq!(
        store.read_task("task-existing").unwrap().active_turn_id,
        None
    );
}

#[test]
fn send_commits_inline_image_as_image_chat_content() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let (notifier, updates) = TaskUpdateNotifier::channel();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        notifier,
    )
    .unwrap();
    let accepted = api
        .send(TaskSendParams {
            task_id: "task-existing".into(),
            queue_selection: None,
            message: ComposerMessage {
                text: Some("hello".to_string()),
                images: vec![inline_image()],
                attachments: Vec::new(),
            },
        })
        .unwrap();

    assert_eq!(accepted.task.chat.items[0].parts.len(), 2);
    let MessagePart::Image {
        media_type,
        image_id,
        size_bytes,
        uri,
        ..
    } = &accepted.task.chat.items[0].parts[1]
    else {
        panic!("expected Image part");
    };
    assert_eq!(media_type, "image/png");
    assert_eq!(*size_bytes, 5);
    assert_eq!(
        store.read_chat_image("task-existing", image_id).unwrap(),
        Some(b"image".to_vec()),
        "Chat names the Task's stored image instead of carrying its bytes"
    );
    // Live subscribers receive the change drafted before the journal stored the
    // bytes; it must name the same stored image as the committed Chat.
    let published = std::iter::from_fn(|| updates.try_recv().ok())
        .find_map(|update| {
            let TaskUpdateKind::Changed(change) = update.kind else {
                return None;
            };
            change.changes.chat.into_iter().find_map(|chat| match chat {
                openaide_app_server_protocol::events::TaskChatChange::Append { item }
                    if item.role == openaide_app_server_protocol::snapshot::ChatRole::User =>
                {
                    Some(item)
                }
                _ => None,
            })
        })
        .expect("Send must publish the user message");
    assert_eq!(
        published.parts[1], accepted.task.chat.items[0].parts[1],
        "the published user message names the stored image"
    );
    assert_eq!(uri, &None);
    wait_until(|| store.read_task("task-existing").unwrap().status == TaskStatus::Inactive);
    assert!(
        store
            .read_task("task-existing")
            .unwrap()
            .supports_image_input,
        "sending an image must not remove image capability from the Task"
    );
}

#[test]
fn send_commits_inline_image_without_an_empty_text_part() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.title = Default::default();
    task.lifecycle = test_new_task_lifecycle();
    store.write_task(&task).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let acquired = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .unwrap();
    assert_eq!(acquired.task.task_id.as_str(), "task-existing");
    wait_until(|| {
        matches!(
            store.read_task("task-existing").unwrap().preparation,
            TaskPreparationRecord::Ready
        )
    });
    let mut image_capable = store.read_task("task-existing").unwrap();
    image_capable.supports_image_input = true;
    store.write_task(&image_capable).unwrap();

    let accepted = api
        .send(TaskSendParams {
            task_id: "task-existing".into(),
            queue_selection: None,
            message: ComposerMessage {
                text: None,
                images: vec![inline_image()],
                attachments: Vec::new(),
            },
        })
        .unwrap();

    assert_eq!(accepted.task.chat.items[0].parts.len(), 1);
    let MessagePart::Image {
        media_type,
        image_id,
        size_bytes,
        uri,
        ..
    } = &accepted.task.chat.items[0].parts[0]
    else {
        panic!("expected inline Image message part");
    };
    assert_eq!(media_type, "image/png");
    assert_eq!(*size_bytes, 5);
    assert_eq!(
        store.read_chat_image("task-existing", image_id).unwrap(),
        Some(b"image".to_vec()),
        "Chat names the Task's stored image instead of carrying its bytes"
    );
    assert_eq!(uri, &None);
    assert_eq!(accepted.task.task.title, None);
    assert_eq!(store.read_task("task-existing").unwrap().title, None);
}

#[test]
fn rejected_send_keeps_inline_image_available_for_retry() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let message = ComposerMessage {
        text: Some("hello".to_string()),
        images: vec![inline_image()],
        attachments: Vec::new(),
    };

    let mut unavailable = store.read_task("task-existing").unwrap();
    unavailable.agent_id = "missing-agent".to_string();
    store.write_task(&unavailable).unwrap();
    let error = api
        .send(TaskSendParams {
            task_id: "task-existing".into(),
            queue_selection: None,
            message: message.clone(),
        })
        .unwrap_err();
    let mut available = store.read_task("task-existing").unwrap();
    available.agent_id = "codex".to_string();
    store.write_task(&available).unwrap();
    let accepted = api
        .send(TaskSendParams {
            task_id: "task-existing".into(),
            queue_selection: None,
            message,
        })
        .unwrap();

    assert_eq!(error.code, ProtocolErrorCode::CapabilityUnavailable);
    assert_eq!(accepted.task.chat.items[0].parts.len(), 2);
}

#[cfg(unix)]
#[test]
#[cfg(any())]
fn send_rejects_a_selected_file_replaced_with_an_escaping_symlink_without_committing() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    let outside = temp.path().join("outside");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::create_dir(&outside).unwrap();
    let selected = workspace.join("notes.txt");
    let secret = outside.join("secret.txt");
    std::fs::write(&selected, "inside").unwrap();
    std::fs::write(&secret, "outside").unwrap();

    let store = Store::open(temp.path().join("store")).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            workspace.to_string_lossy().as_ref(),
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let task_id = openaide_app_server_protocol::ids::TaskId::from("task-existing");
    let root = api
        .attachment_runtime()
        .list_roots(&task_id, &workspace)
        .roots
        .remove(0);
    let listing = api
        .attachment_runtime()
        .list_directory(&task_id, &workspace, &root.root_id, None)
        .unwrap();
    let handle = api
        .attachment_runtime()
        .create_file_reference(&task_id, &listing.entries[0].entry_id)
        .unwrap()
        .attachment
        .handle_id;

    std::fs::remove_file(&selected).unwrap();
    symlink(&secret, &selected).unwrap();

    let error = api
        .send(TaskSendParams {
            task_id,
            message: ComposerMessage {
                text: Some("hello".to_string()),
                images: vec![inline_image()],
                attachments: Vec::new(),
            },
        })
        .unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::ValidationFailed);
    assert!(!error
        .message
        .contains(temp.path().to_string_lossy().as_ref()));
    assert!(store.read_messages("task-existing").unwrap().is_empty());
}

#[test]
fn cancel_stays_stopping_until_the_agent_prompt_settles() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        hold_cancelled_prompt: AtomicBool::new(true),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.mutations
        .commit_existing_task(
            "task-existing",
            TaskCommitOptions {
                refresh_message_history: true,
                response_snapshot_tail_limit: None,
            },
            |ctx| {
                ctx.append_message(NormalizedMessage::Activity {
                    id: "turn:turn-active".to_string(),
                    title: "Working".to_string(),
                    status: ActivityStatus::Running,
                    created_at: "2026-01-01T00:00:00.000Z".to_string(),
                    collapsed: true,
                    steps: Vec::new(),
                })?;
                ctx.append_message(NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "agent-stream".to_string(),
                    role: AgentMessageRole::Agent,
                    parts: vec![AgentMessagePart::Text {
                        text: "partial response".to_string(),
                    }],
                    created_at: "2026-01-01T00:00:00.000Z".to_string(),
                })?;
                let task = ctx.task_mut();
                task.status = TaskStatus::Active;
                task.active_turn_id = Some("turn-active".to_string());
                Ok(TaskMutationResult::Changed)
            },
        )
        .unwrap();

    // Register a real live prompt so Stop must wait for its terminal response.
    let session = AgentSession::new("codex", "cancel-session");
    api.turn_runner.spawn_agent_turn(
        "task-existing".to_string(),
        "hello".to_string(),
        Vec::new(),
        "turn-active".to_string(),
        session,
        Arc::new(crate::tasks::turn_events::TaskSessionEventSink::new(
            api.mutations.clone(),
            "task-existing".to_string(),
            "cancel-session".to_string(),
            api.server_requests.clone(),
        )),
    );
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);

    let snapshot = api
        .cancel_for_test(TaskCancelParams {
            task_id: "task-existing".into(),
            turn_id: Some("turn-active".into()),
        })
        .unwrap();

    let record = store.read_task("task-existing").unwrap();
    assert_eq!(record.status, TaskStatus::Stopping);
    assert_eq!(record.active_turn_id.as_deref(), Some("turn-active"));
    assert!(store
        .read_messages("task-existing")
        .unwrap()
        .iter()
        .any(|message| matches!(
            &message.chat.message,
            NormalizedMessage::AgentMessage {
                role: AgentMessageRole::Agent,
                parts,
                ..
            } if parts == &vec![AgentMessagePart::Text {
                text: "partial response".to_string(),
            }]
        )));
    assert_eq!(
        snapshot.task.status,
        openaide_app_server_protocol::snapshot::TaskStatus::Stopping
    );
    assert!(!store
        .read_messages("task-existing")
        .unwrap()
        .iter()
        .any(|message| matches!(message.chat.message, NormalizedMessage::Interruption { .. })));

    agent.release_cancelled_prompt.store(true, Ordering::SeqCst);
    wait_until(|| store.read_task("task-existing").unwrap().status == TaskStatus::Inactive);
    let finished = store.read_task("task-existing").unwrap();
    assert_eq!(finished.active_turn_id, None);
    let messages = store.read_messages("task-existing").unwrap();
    assert!(messages.iter().any(|message| matches!(
        message.chat.message,
        NormalizedMessage::Activity {
            status: ActivityStatus::Interrupted,
            ..
        }
    )));
    assert!(messages.iter().any(|message| matches!(
        message.chat.message,
        NormalizedMessage::Interruption {
            reason: InterruptionReason::Canceled,
            ..
        }
    )));
}

#[test]
fn cancel_timeout_closes_live_session_but_preserves_task_binding_for_resume() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        hold_cancelled_prompt: AtomicBool::new(true),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.turn_runner
        .set_cancel_grace_period_for_test(crate::test_sync::EXPIRES);

    let sent = api.send(send_params("task-existing", "hello")).unwrap();
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);

    api.cancel_for_test(TaskCancelParams {
        task_id: "task-existing".into(),
        turn_id: Some(sent.turn_id),
    })
    .unwrap();

    wait_until(|| {
        store.read_task("task-existing").unwrap().status == TaskStatus::Inactive
            && agent.closes.load(Ordering::SeqCst) == 1
    });
    let task = store.read_task("task-existing").unwrap();
    assert_eq!(task.active_turn_id, None);
    assert_eq!(task.agent_session_id.as_deref(), Some("recorded-session"));
    assert_eq!(agent.closes.load(Ordering::SeqCst), 1);
    assert!(store
        .read_messages("task-existing")
        .unwrap()
        .iter()
        .any(|message| matches!(
            message.chat.message,
            NormalizedMessage::Activity {
                status: ActivityStatus::Interrupted,
                ..
            }
        )));

    agent.release_cancelled_prompt.store(true, Ordering::SeqCst);
    wait_until(|| agent.prompt_completions.load(Ordering::SeqCst) == 1);
    let task_after_late_prompt = store.read_task("task-existing").unwrap();
    assert_eq!(task_after_late_prompt.status, TaskStatus::Inactive);
    assert_eq!(task_after_late_prompt.active_turn_id, None);
    assert_eq!(
        task_after_late_prompt.agent_session_id.as_deref(),
        Some("recorded-session")
    );

    agent.release_prompt.store(true, Ordering::SeqCst);
    api.send(send_params("task-existing", "continue")).unwrap();
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 2);
    assert_eq!(agent.starts.load(Ordering::SeqCst), 1);
    assert_eq!(agent.resumes.load(Ordering::SeqCst), 1);
    assert_eq!(
        agent.prompt_calls.lock().unwrap().last(),
        Some(&("recorded-session".to_string(), "continue".to_string()))
    );
}

#[test]
fn cancel_signals_live_agent_turn_started_by_task_send() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let sent = api.send(send_params("task-existing", "hello")).unwrap();
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);

    api.cancel_for_test(TaskCancelParams {
        task_id: "task-existing".into(),
        turn_id: Some(sent.turn_id),
    })
    .unwrap();

    wait_until(|| agent.cancels.load(Ordering::SeqCst) == 1);
    assert_eq!(agent.cancels.load(Ordering::SeqCst), 1);
}

#[test]
fn stale_cancel_cannot_retire_a_newer_accepted_send() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let first = api.send(send_params("task-existing", "first")).unwrap();
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);

    let (stale_read_tx, stale_read_rx) = std::sync::mpsc::sync_channel(0);
    let (release_read_tx, release_read_rx) = std::sync::mpsc::sync_channel(0);
    store.after_next_task_read_for_test(move || {
        stale_read_tx.send(()).unwrap();
        release_read_rx.recv().unwrap();
    });
    let cancel_api = api.clone();
    let cancel = std::thread::spawn(move || {
        cancel_api.cancel_for_test(TaskCancelParams {
            task_id: "task-existing".into(),
            turn_id: Some(first.turn_id),
        })
    });
    stale_read_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("Cancel should read the active Turn");

    agent.release_prompt.store(true, Ordering::SeqCst);
    wait_until(|| {
        store
            .read_task("task-existing")
            .map(|task| task.active_turn_id.is_none())
            .unwrap_or(false)
    });
    agent.release_prompt.store(false, Ordering::SeqCst);
    // Cancel is paused by the read hook before it enters Task serialization, so
    // the second Send can deterministically replace the active prompt first.
    let second = api.send(send_params("task-existing", "second")).unwrap();

    release_read_tx.send(()).unwrap();
    let stale_cancel = cancel.join().unwrap();
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 2);

    assert_eq!(stale_cancel.unwrap_err().code, ProtocolErrorCode::Conflict);
    assert_eq!(
        agent.prompt_calls.lock().unwrap().last().cloned(),
        Some(("recorded-session".to_string(), "second".to_string()))
    );
    assert!(second.turn_id.as_str().starts_with("turn_"));

    agent.release_prompt.store(true, Ordering::SeqCst);
    wait_until(|| {
        store
            .read_task("task-existing")
            .map(|task| task.active_turn_id.is_none())
            .unwrap_or(false)
    });
}

#[test]
fn failed_cancel_commit_does_not_retire_an_accepted_send() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut project_anchor = task_record("task-project-anchor", "/tmp/openaide-unit-workspace/app");
    project_anchor.lifecycle = TaskLifecycle::Open;
    store.write_task(&project_anchor).unwrap();
    let agent = Arc::new(RecordingAgent {
        block_start: AtomicBool::new(true),
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let draft = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .unwrap();
    wait_until(|| agent.starts.load(Ordering::SeqCst) == 1);
    agent.block_start.store(false, Ordering::SeqCst);
    wait_until(|| {
        matches!(
            store
                .read_task(draft.task.task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });
    let accepted = api
        .send(send_params(draft.task.task_id.as_str(), "hello"))
        .unwrap();
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);

    store.fail_next_task_write_for_test();
    let error = api
        .cancel_for_test(TaskCancelParams {
            task_id: draft.task.task_id.clone(),
            turn_id: Some(accepted.turn_id.clone()),
        })
        .unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::Internal);
    assert_eq!(
        store
            .read_task(draft.task.task_id.as_str())
            .unwrap()
            .active_turn_id
            .as_deref(),
        Some(accepted.turn_id.as_str())
    );
    assert_eq!(api.shutdown_blockers().unwrap().active_turns, 1);

    api.cancel_for_test(TaskCancelParams {
        task_id: draft.task.task_id,
        turn_id: Some(accepted.turn_id),
    })
    .unwrap();
}

#[test]
fn support_recovery_clears_live_stuck_turn_without_waiting_for_agent() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.send(send_params("task-existing", "hello")).unwrap();
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);

    let result = api
        .recover_stuck_sessions(SupportRecoverStuckSessionsParams {})
        .unwrap();

    assert_eq!(result.recovered_tasks.len(), 1);
    wait_until(|| agent.cancels.load(Ordering::SeqCst) == 1);
    let record = store.read_task("task-existing").unwrap();
    assert_eq!(record.status, TaskStatus::Inactive);
    assert_eq!(record.active_turn_id, None);
    assert!(record.unread);
    // The cancelled prompt settles on its runner thread, which owns the Task's
    // next Turn slot while it checks the queue. Blockers are clear once it has.
    wait_until(|| api.shutdown_blockers().unwrap().active_turns == 0);
    assert!(
        store
            .read_messages("task-existing")
            .unwrap()
            .iter()
            .any(|message| matches!(
                &message.chat.message,
                NormalizedMessage::Interruption { message, recoverable: true, .. }
                    if message.contains("support recovery")
            )),
        "support recovery should leave a durable explanation in chat"
    );
}

#[test]
fn reset_task_history_settles_active_work_and_closes_without_deleting_native_session() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.send(send_params("task-existing", "hello")).unwrap();
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 1);

    api.reset_local_task_history().unwrap();

    assert!(store.task_journal().list_task_records().is_empty());
    assert_eq!(api.shutdown_blockers().unwrap().active_turns, 0);
    assert_eq!(agent.prompt_completions.load(Ordering::SeqCst), 1);
    assert_eq!(agent.closes.load(Ordering::SeqCst), 1);
}

#[test]
fn a_task_history_reset_settles_only_the_tasks_it_removed() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    for task_id in ["task-removed", "task-created-since"] {
        let task = task_record(task_id, "/tmp/openaide-unit-workspace/app");
        store.write_task(&task).unwrap();
    }
    let agent = Arc::new(RecordingAgent {
        block_prompt: true,
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.send(send_params("task-removed", "hello")).unwrap();
    api.send(send_params("task-created-since", "hello"))
        .unwrap();
    wait_until(|| agent.prompts.load(Ordering::SeqCst) == 2);

    api.turn_runner
        .settle_for_task_history_reset(|task_id| task_id == "task-removed")
        .unwrap();

    let running = api.turn_runner.active_turns();
    assert_eq!(running.len(), 1);
    assert!(running
        .iter()
        .all(|(task_id, _)| task_id == "task-created-since"));
    api.turn_runner
        .settle_for_task_history_reset(|_| true)
        .unwrap();
}

#[test]
fn bulk_archive_leaves_a_task_that_changed_while_it_waited() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let cutoff = crate::time::activity_millis("2026-01-03T00:00:00.000Z").unwrap();
    let mut used = task_record("task-used", "/tmp/openaide-unit-workspace/app");
    used.last_activity = "2026-01-04T00:00:00.000Z".to_string();
    let mut archived = task_record("task-archived", "/tmp/openaide-unit-workspace/app");
    archived.last_activity = "2026-01-01T00:00:00.000Z".to_string();
    archived.lifecycle = TaskLifecycle::Archived;
    let mut old = task_record("task-old", "/tmp/openaide-unit-workspace/app");
    old.last_activity = "2026-01-01T00:00:00.000Z".to_string();
    for task in [&used, &archived, &old] {
        store.write_task(task).unwrap();
    }
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(RecordingAgent::default()),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let client = ClientInstanceId::from("client-a");
    let archive = |task_id: &str| api.archive_older_task(&client, &TaskId::from(task_id), cutoff);

    for task_id in ["task-used", "task-archived"] {
        let error = archive(task_id).unwrap_err();
        assert_eq!(error.code, ProtocolErrorCode::Conflict, "{task_id}");
    }
    let error = archive("task-removed").unwrap_err();
    assert_eq!(error.code, ProtocolErrorCode::NotFound);
    archive("task-old").unwrap();
}

#[test]
fn removing_a_project_waits_for_the_commit_that_is_running() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let root = "/tmp/openaide-unit-workspace/app";
    store
        .write_task(&task_record("task-existing", root))
        .unwrap();
    let projects = ConfiguredProjectRoots::default();
    projects.enable_persistence(store.clone()).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(RecordingAgent::default()),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let commit = api.mutations.lock();
    let remover = api.clone();
    let removal = std::thread::spawn(move || {
        let project_id = crate::projects::project_id_for_workspace(root);
        remover.remove_project(&projects, &project_id).unwrap()
    });
    crate::test_sync::observe_absence();
    assert!(!store.read_task("task-existing").unwrap().tombstoned);
    drop(commit);

    assert_eq!(removal.join().unwrap(), 1);
    assert!(store.read_task("task-existing").unwrap().tombstoned);
}

#[test]
fn support_recovery_retires_an_accepted_turn_still_starting_its_session() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        block_resume: AtomicBool::new(true),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let accepted = api.send(send_params("task-existing", "hello")).unwrap();
    wait_until(|| agent.resumes.load(Ordering::SeqCst) == 1);

    let result = api
        .recover_stuck_sessions(SupportRecoverStuckSessionsParams {})
        .unwrap();
    let blockers = api.shutdown_blockers().unwrap();
    agent.block_resume.store(false, Ordering::SeqCst);

    assert_eq!(result.recovered_tasks.len(), 1);
    assert_eq!(blockers.active_turns, 0);
    assert_eq!(
        store.read_task("task-existing").unwrap().active_turn_id,
        None
    );
    assert_eq!(agent.prompts.load(Ordering::SeqCst), 0);
    assert_eq!(
        result.recovered_tasks[0].task.task_id.as_str(),
        accepted.task.task.task_id.as_str()
    );
}

#[test]
fn cancel_rejects_mismatched_turn_id() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.send(send_params("task-existing", "hello")).unwrap();

    let error = api
        .cancel_for_test(TaskCancelParams {
            task_id: "task-existing".into(),
            turn_id: Some("turn-other".into()),
        })
        .unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::Conflict);
    assert!(store
        .read_task("task-existing")
        .unwrap()
        .active_turn_id
        .is_some());
}

#[test]
fn set_config_option_rejects_a_task_without_a_native_session_or_live_catalog() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let error = api
        .set_config_option_for_test(TaskSetConfigOptionParams {
            task_id: "task-existing".into(),
            config_id: "model".into(),
            value: protocol_config_id("gpt-5.5"),
            client_mutation_id: "mutation-1".into(),
        })
        .unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::Internal);
    assert!(store
        .read_task("task-existing")
        .unwrap()
        .config_options_catalog
        .is_none());
}

#[test]
fn set_config_option_recovers_an_inactive_native_session_before_agent_io() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    task.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_config_catalog: Some(config_catalog("gpt-5")),
        config_requires_active_session: true,
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let snapshot = api
        .set_config_option_for_test(TaskSetConfigOptionParams {
            task_id: "task-existing".into(),
            config_id: "model".into(),
            value: protocol_config_id("gpt-5.5"),
            client_mutation_id: "mutation-after-idle-close".into(),
        })
        .unwrap();

    assert_eq!(agent.resumes.load(Ordering::SeqCst), 1);
    assert_eq!(agent.attaches.load(Ordering::SeqCst), 1);
    assert_eq!(
        protocol_value_id(&snapshot.agent_config.options[0].current_value),
        Some("gpt-5.5")
    );
}

#[test]
fn prepared_task_option_change_recovers_when_native_session_is_missing() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-prepared",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_session_missing: true,
        config_requires_active_session: true,
        config_catalog: Some(config_catalog("gpt-5")),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let mut task = store.read_task("task-prepared").unwrap();
    task.lifecycle = test_new_task_lifecycle();
    task.agent_session_id = Some("missing-session".to_string());
    task.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&task).unwrap();

    let snapshot = api
        .set_config_option_for_test(TaskSetConfigOptionParams {
            task_id: "task-prepared".into(),
            config_id: "model".into(),
            value: protocol_config_id("gpt-5.5"),
            client_mutation_id: "mutation-after-session-loss".into(),
        })
        .unwrap();

    assert_eq!(
        protocol_value_id(&snapshot.agent_config.options[0].current_value),
        Some("gpt-5.5")
    );
}

#[test]
fn config_recovery_loads_when_the_agent_does_not_support_resume() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut task = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    task.agent_session_id = Some("native-session".to_string());
    task.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&task).unwrap();
    let agent = Arc::new(RecordingAgent {
        resume_after_restart_unavailable: true,
        config_catalog: Some(config_catalog("gpt-5")),
        config_requires_active_session: true,
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.set_config_option_for_test(TaskSetConfigOptionParams {
        task_id: "task-existing".into(),
        config_id: "model".into(),
        value: protocol_config_id("gpt-5.5"),
        client_mutation_id: "mutation-load-fallback".into(),
    })
    .unwrap();

    assert_eq!(agent.resumes.load(Ordering::SeqCst), 1);
    assert_eq!(agent.loads.load(Ordering::SeqCst), 1);
    assert_eq!(agent.attaches.load(Ordering::SeqCst), 1);
}

#[test]
fn restart_hides_persisted_agent_options_until_native_session_recovery() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    record.agent_session_id = Some("persisted-session".to_string());
    record.config_options_catalog = Some(config_catalog("gpt-5"));
    record.agent_commands_catalog = Some(command_catalog());
    store.write_task(&record).unwrap();

    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let snapshot = api
        .open_for_test(TaskOpenParams {
            task_id: "task-existing".into(),
        })
        .unwrap();

    assert_eq!(snapshot.agent_config.state, LiveSessionDataState::Loading);
    assert!(snapshot.agent_config.options.is_empty());
    assert_eq!(snapshot.agent_commands.state, LiveSessionDataState::Loading);
    assert_eq!(snapshot.agent_commands.commands[0].name, "web");
}

#[test]
fn restart_clears_a_config_mutation_interrupted_during_agent_io() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    record.agent_session_id = Some("persisted-session".to_string());
    crate::tasks::config_options::begin_task_config_mutation(
        &mut record,
        "mutation-interrupted".to_string(),
        "model".to_string(),
        ConfigOptionCurrentValue::id("gpt-5.5"),
    )
    .unwrap();
    store.write_task(&record).unwrap();

    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let snapshot = api
        .open_for_test(TaskOpenParams {
            task_id: "task-existing".into(),
        })
        .unwrap();
    let recovered = store.read_task("task-existing").unwrap();

    assert_eq!(snapshot.agent_config.pending_change, None);
    assert_eq!(recovered.config_mutation.pending, None);
    assert_eq!(recovered.config_mutation.sequence, 1);
}

#[test]
fn task_open_republishes_controls_from_recovered_native_session() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    record.agent_session_id = Some("persisted-session".to_string());
    record.config_options_catalog = Some(config_catalog("gpt-5"));
    record.agent_commands_catalog = Some(command_catalog());
    record.updated_at = "2025-12-31T00:00:00.000Z".to_string();
    record.last_activity = record.updated_at.clone();
    store.write_task(&record).unwrap();
    store
        .append_message(
            "task-existing",
            ChatMessage {
                cursor: "m:1".to_string(),
                identity: "cached:controls".to_string(),
                message_type: "agent_message".to_string(),
                message_id: "cached-controls".to_string(),
                message: NormalizedMessage::AgentMessage {
                    phase: None,
                    id: "cached:controls".to_string(),
                    role: AgentMessageRole::Agent,
                    parts: vec![AgentMessagePart::Text {
                        text: "Cached history".to_string(),
                    }],
                    created_at: "2025-12-31T00:00:00.000Z".to_string(),
                },
                timing: Default::default(),
            },
        )
        .unwrap();
    let mut record = store.read_task("task-existing").unwrap();
    record.message_history_version = store.message_history_version("task-existing").unwrap();
    store.write_task(&record).unwrap();
    let native_updated_at = store
        .local_history_updated_at("task-existing")
        .unwrap()
        .parse::<u128>()
        .unwrap()
        + 6_000;
    let agent = Arc::new(RecordingAgent {
        config_catalog: Some(config_catalog("gpt-5.5")),
        commands_catalog: Some(command_catalog()),
        loaded_session_id: Some("persisted-session".to_string()),
        resume_after_restart_unavailable: true,
        listed_sessions: Mutex::new(vec![AgentListedSession {
            session_id: "persisted-session".to_string(),
            cwd: "/tmp/openaide-unit-workspace/app".to_string(),
            title: None,
            last_activity: Some(native_updated_at.to_string()),
            updated_at: Some(native_updated_at.to_string()),
        }]),
        ..Default::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.refresh_native_session_catalogs().unwrap();

    let initial = api
        .open_for_test(TaskOpenParams {
            task_id: "task-existing".into(),
        })
        .unwrap();
    assert_eq!(initial.agent_config.state, LiveSessionDataState::Loading);
    assert_eq!(initial.agent_commands.state, LiveSessionDataState::Loading);

    wait_until(|| agent.loads.load(Ordering::SeqCst) == 1);
    wait_until(|| {
        store
            .read_task("task-existing")
            .is_ok_and(|task| task.native_session_data_freshness.is_fresh())
    });
    let recovered = project_stored_task_snapshot(
        crate::tasks::snapshot::build_snapshot(&store, "task-existing", 100).unwrap(),
    )
    .unwrap();

    assert_eq!(recovered.agent_config.state, LiveSessionDataState::Ready);
    assert_eq!(
        protocol_value_id(&recovered.agent_config.options[0].current_value),
        Some("gpt-5.5")
    );
    assert_eq!(recovered.agent_commands.state, LiveSessionDataState::Ready);
    assert_eq!(recovered.agent_commands.commands[0].name, "web");
}

#[test]
fn set_config_option_without_native_session_retains_a_stale_persisted_catalog() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    let catalog = config_catalog("gpt-5");
    record.config_options_catalog = Some(catalog);
    store.write_task(&record).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let error = api
        .set_config_option_for_test(TaskSetConfigOptionParams {
            task_id: "task-existing".into(),
            config_id: "model".into(),
            value: protocol_config_id("gpt-5.5"),
            client_mutation_id: "mutation-1".into(),
        })
        .unwrap_err();

    let stored = store.read_task("task-existing").unwrap();
    assert!(stored.config_options_catalog.is_some());
    assert!(stored.native_session_data_freshness.is_stale());
    assert_eq!(error.code, ProtocolErrorCode::Internal);
}

#[test]
fn set_config_option_without_native_session_does_not_project_unsupported_fallback() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    record.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&record).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let error = api
        .set_config_option_for_test(TaskSetConfigOptionParams {
            task_id: "task-existing".into(),
            config_id: "custom".into(),
            value: protocol_config_id("enabled"),
            client_mutation_id: "mutation-1".into(),
        })
        .unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::ValidationFailed);
}

#[test]
fn set_config_option_applies_to_running_task_live_session() {
    let diagnostic_logs = crate::logging::capture_test_logs();
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record(
        "task-config-diagnostics",
        "/tmp/openaide-unit-workspace/app",
    );
    record.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&record).unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let mut record = store.read_task("task-config-diagnostics").unwrap();
    record.status = TaskStatus::Active;
    record.active_turn_id = Some("turn-active".to_string());
    record.agent_session_id = Some("session-active".to_string());
    record.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&record).unwrap();

    let snapshot = api
        .set_config_option_for_test(TaskSetConfigOptionParams {
            task_id: "task-config-diagnostics".into(),
            config_id: "model".into(),
            value: protocol_config_id("gpt-5.5"),
            client_mutation_id: "mutation-1".into(),
        })
        .unwrap();

    assert_eq!(
        agent.session_config_updates.lock().unwrap().as_slice(),
        [(
            "session-active".to_string(),
            "model".to_string(),
            "gpt-5.5".to_string()
        )]
    );
    let stored = store.read_task("task-config-diagnostics").unwrap();
    assert_eq!(task_config_id(&stored, "model"), Some("gpt-5.5"));
    assert_eq!(stored.model_id.as_deref(), Some("gpt-5.5"));
    assert_ne!(stored.updated_at, "2026-01-01T00:00:00.000Z");
    assert_eq!(stored.last_activity, "2026-01-01T00:00:00.000Z");
    assert_eq!(
        protocol_value_id(&snapshot.agent_config.options[0].current_value),
        Some("gpt-5.5")
    );

    let config_events = diagnostic_logs
        .snapshot()
        .into_iter()
        .filter(|entry| entry["fields"]["task_id"] == "task-config-diagnostics")
        .filter(|entry| {
            entry["event"]
                .as_str()
                .unwrap()
                .starts_with("task_config_option_")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        config_events
            .iter()
            .map(|entry| entry["event"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "task_config_option_request_started",
            "task_config_option_serialization_acquired",
            "task_config_option_agent_dispatch_started",
            "task_config_option_agent_dispatch_completed",
            "task_config_option_catalog_published",
            "task_config_option_request_completed",
        ]
    );
    let operation_id = config_events[0]["fields"]["operation_id"].as_str().unwrap();
    assert!(operation_id.starts_with("config-option-"));
    assert!(config_events.iter().all(|entry| {
        entry["fields"]["operation_id"].as_str() == Some(operation_id)
            && entry["fields"].get("client_mutation_id").is_none()
            && entry["fields"].get("value").is_none()
    }));
    assert!(config_events[1]["fields"]["queue_wait_ms"].is_number());
    assert!(config_events[3]["fields"]["agent_elapsed_ms"].is_number());
    assert!(config_events[5]["fields"]["total_elapsed_ms"].is_number());
}

#[test]
fn set_config_option_applies_boolean_to_the_same_native_session() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    record.config_options_catalog = Some(boolean_config_catalog(false));
    store.write_task(&record).unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    let mut record = store.read_task("task-existing").unwrap();
    record.agent_session_id = Some("session-existing".to_string());
    record.config_options_catalog = Some(boolean_config_catalog(false));
    store.write_task(&record).unwrap();

    let snapshot = api
        .set_config_option_for_test(TaskSetConfigOptionParams {
            task_id: "task-existing".into(),
            config_id: "brave_mode".into(),
            value: AgentConfigOptionCurrentValue::Boolean { value: true },
            client_mutation_id: "mutation-boolean".into(),
        })
        .unwrap();

    assert_eq!(
        agent
            .typed_session_config_updates
            .lock()
            .unwrap()
            .as_slice(),
        [(
            "session-existing".to_string(),
            "brave_mode".to_string(),
            ConfigOptionCurrentValue::boolean(true),
        )]
    );
    let stored = store.read_task("task-existing").unwrap();
    assert_eq!(stored.agent_session_id.as_deref(), Some("session-existing"));
    assert_eq!(
        snapshot.agent_config.options[0].current_value,
        AgentConfigOptionCurrentValue::Boolean { value: true },
    );
}

#[test]
fn set_config_option_applies_to_prepared_task_native_session() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-prepared", "/tmp/openaide-unit-workspace/app");
    record.agent_session_id = Some("session-prepared".to_string());
    record.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&record).unwrap();
    let agent = Arc::new(RecordingAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    set_live_config_catalog(&store, "task-prepared", config_catalog("gpt-5"));

    api.set_config_option_for_test(TaskSetConfigOptionParams {
        task_id: "task-prepared".into(),
        config_id: "model".into(),
        value: protocol_config_id("gpt-5.5"),
        client_mutation_id: "mutation-prepared".into(),
    })
    .unwrap();

    assert_eq!(
        agent.session_config_updates.lock().unwrap().as_slice(),
        [(
            "session-prepared".to_string(),
            "model".to_string(),
            "gpt-5.5".to_string()
        )]
    );
}

#[test]
fn set_config_option_projects_the_pending_client_mutation_during_agent_io() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    record.agent_session_id = Some("session-a".to_string());
    record.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&record).unwrap();
    let agent = Arc::new(RecordingAgent {
        block_set_config: AtomicBool::new(true),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    set_live_config_catalog(&store, "task-existing", config_catalog("gpt-5"));
    let setting_api = api.clone();
    let (result_tx, result_rx) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        result_tx
            .send(
                setting_api.set_config_option_for_test(TaskSetConfigOptionParams {
                    task_id: "task-existing".into(),
                    config_id: "model".into(),
                    value: protocol_config_id("gpt-5.5"),
                    client_mutation_id: "mutation-pending".into(),
                }),
            )
            .unwrap();
    });
    wait_until(|| agent.session_config_updates.lock().unwrap().len() == 1);

    let pending = api
        .open_for_test(TaskOpenParams {
            task_id: "task-existing".into(),
        })
        .unwrap();
    agent.block_set_config.store(false, Ordering::SeqCst);
    let settled = result_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("the config mutation should settle")
        .unwrap();

    let pending_change = pending
        .agent_config
        .pending_change
        .expect("Agent I/O should expose the originating client mutation");
    assert_eq!(
        pending_change.client_mutation_id.as_str(),
        "mutation-pending"
    );
    assert_eq!(pending_change.config_id.as_str(), "model");
    assert_eq!(
        protocol_value_id(&pending_change.requested_value),
        Some("gpt-5.5")
    );
    assert_eq!(settled.agent_config.pending_change, None);
}

#[test]
fn same_task_config_changes_reach_agent_and_storage_in_admission_order() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    record.agent_session_id = Some("session-a".to_string());
    record.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&record).unwrap();
    let agent = Arc::new(OrderedConfigAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    set_live_config_catalog(&store, "task-existing", ordered_config_catalog("gpt-5"));
    let older_api = api.clone();
    let older = std::thread::spawn(move || {
        older_api.set_config_option_for_test(TaskSetConfigOptionParams {
            task_id: "task-existing".into(),
            config_id: "model".into(),
            value: protocol_config_id("gpt-5.1"),
            client_mutation_id: "mutation-older".into(),
        })
    });
    wait_until(|| agent.first_request_started.load(Ordering::SeqCst));

    let newer_api = api.clone();
    let (submitted_tx, submitted_rx) = std::sync::mpsc::channel();
    let newer = std::thread::spawn(move || {
        submitted_tx.send(()).unwrap();
        newer_api.set_config_option_for_test(TaskSetConfigOptionParams {
            task_id: "task-existing".into(),
            config_id: "model".into(),
            value: protocol_config_id("gpt-5.2"),
            client_mutation_id: "mutation-newer".into(),
        })
    });
    submitted_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("newer config request should be submitted");
    // The first change is held at the Agent, so the newer one stays queued.
    crate::test_sync::observe_absence();
    let newer_reached_agent_before_first_completed = agent.started_values.lock().unwrap().len() > 1;

    agent.release_first.store(true, Ordering::SeqCst);
    let older = older.join().unwrap().unwrap();
    let newer = newer.join().unwrap().unwrap();

    let stored = store.read_task("task-existing").unwrap();
    assert!(
        !newer_reached_agent_before_first_completed,
        "a newer config change must not overtake an admitted change for the same Task"
    );
    assert_eq!(
        protocol_value_id(&older.agent_config.options[0].current_value),
        Some("gpt-5.1")
    );
    assert_eq!(
        protocol_value_id(&newer.agent_config.options[0].current_value),
        Some("gpt-5.2")
    );
    assert_eq!(stored.model_id.as_deref(), Some("gpt-5.2"));
    assert_eq!(task_config_id(&stored, "model"), Some("gpt-5.2"));
    assert_eq!(stored.config_mutation.sequence, 2);
    assert_eq!(stored.config_mutation.pending, None);
    assert_eq!(
        agent.started_values.lock().unwrap().as_slice(),
        ["gpt-5.1".to_string(), "gpt-5.2".to_string()]
    );
    assert_eq!(
        agent.completed_values.lock().unwrap().as_slice(),
        ["gpt-5.1".to_string(), "gpt-5.2".to_string()]
    );
}

#[test]
fn blocked_config_change_does_not_stall_an_unrelated_task() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut blocked_task = task_record("task-blocked", "/tmp/openaide-unit-workspace/blocked");
    blocked_task.agent_session_id = Some("session-blocked".to_string());
    blocked_task.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&blocked_task).unwrap();
    let mut unrelated_task =
        task_record("task-unrelated", "/tmp/openaide-unit-workspace/unrelated");
    unrelated_task.agent_session_id = Some("session-unrelated".to_string());
    unrelated_task.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&unrelated_task).unwrap();
    let agent = Arc::new(OrderedConfigAgent::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    set_live_config_catalog(&store, "task-blocked", ordered_config_catalog("gpt-5"));
    set_live_config_catalog(&store, "task-unrelated", ordered_config_catalog("gpt-5"));

    let blocked_api = api.clone();
    let blocked = std::thread::spawn(move || {
        blocked_api.set_config_option_for_test(TaskSetConfigOptionParams {
            task_id: "task-blocked".into(),
            config_id: "model".into(),
            value: protocol_config_id("gpt-5.1"),
            client_mutation_id: "mutation-blocked".into(),
        })
    });
    wait_until(|| agent.first_request_started.load(Ordering::SeqCst));

    let unrelated_api = api.clone();
    let (submitted_tx, submitted_rx) = std::sync::mpsc::channel();
    let (result_tx, result_rx) = std::sync::mpsc::channel();
    let unrelated = std::thread::spawn(move || {
        submitted_tx.send(()).unwrap();
        result_tx
            .send(
                unrelated_api.set_config_option_for_test(TaskSetConfigOptionParams {
                    task_id: "task-unrelated".into(),
                    config_id: "model".into(),
                    value: protocol_config_id("gpt-5.2"),
                    client_mutation_id: "mutation-unrelated".into(),
                }),
            )
            .unwrap();
    });
    submitted_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("unrelated config request should be submitted");
    let unrelated_result = result_rx.recv_timeout(crate::test_sync::WATCHDOG);

    agent.release_first.store(true, Ordering::SeqCst);
    blocked.join().unwrap().unwrap();
    unrelated.join().unwrap();
    let unrelated_snapshot = unrelated_result
        .expect("an unrelated Task must complete while the first Task is blocked")
        .unwrap();

    assert_eq!(
        protocol_value_id(&unrelated_snapshot.agent_config.options[0].current_value),
        Some("gpt-5.2")
    );
    assert_eq!(
        task_config_id(&store.read_task("task-unrelated").unwrap(), "model"),
        Some("gpt-5.2")
    );
    assert_eq!(
        agent.completed_values.lock().unwrap().as_slice(),
        ["gpt-5.2".to_string(), "gpt-5.1".to_string()]
    );
}

#[test]
fn set_config_option_continues_after_concurrent_session_replacement_is_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    record.agent_session_id = Some("session-a".to_string());
    record.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&record).unwrap();
    let agent = Arc::new(RecordingAgent {
        block_set_config: AtomicBool::new(true),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    set_live_config_catalog(&store, "task-existing", config_catalog("gpt-5"));
    let setting_api = api.clone();
    let (result_tx, result_rx) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        result_tx
            .send(
                setting_api.set_config_option_for_test(TaskSetConfigOptionParams {
                    task_id: "task-existing".into(),
                    config_id: "model".into(),
                    value: protocol_config_id("gpt-5.5"),
                    client_mutation_id: "session-a-change".into(),
                }),
            )
            .unwrap();
    });
    wait_until(|| agent.session_config_updates.lock().unwrap().len() == 1);
    let replacement_error = api
        .mutations
        .commit_existing_task("task-existing", TaskCommitOptions::metadata(), |ctx| {
            let task = ctx.task_mut();
            task.agent_session_id = Some("session-b".to_string());
            task.config_options_catalog = Some(config_catalog("gpt-5"));
            Ok(crate::tasks::mutation::TaskMutationResult::Changed)
        })
        .unwrap_err();
    assert!(
        matches!(replacement_error, RuntimeError::Internal(message) if
        message == "task mutation changed bound Native Session identity")
    );
    agent.block_set_config.store(false, Ordering::SeqCst);

    let snapshot = result_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("the stale session request should finish")
        .unwrap();
    let stored = store.read_task("task-existing").unwrap();

    assert_eq!(stored.agent_session_id.as_deref(), Some("session-a"));
    assert_eq!(task_config_id(&stored, "model"), Some("gpt-5.5"));
    assert_eq!(
        protocol_value_id(&snapshot.agent_config.options[0].current_value),
        Some("gpt-5.5")
    );
    assert_eq!(snapshot.agent_config.pending_change, None);
}

#[test]
fn set_config_option_is_a_noop_when_same_session_event_already_persisted_catalog() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    record.agent_session_id = Some("session-a".to_string());
    record.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&record).unwrap();
    let agent = Arc::new(RecordingAgent {
        block_set_config: AtomicBool::new(true),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    set_live_config_catalog(&store, "task-existing", config_catalog("gpt-5"));
    let setting_api = api.clone();
    let (result_tx, result_rx) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        result_tx
            .send(
                setting_api.set_config_option_for_test(TaskSetConfigOptionParams {
                    task_id: "task-existing".into(),
                    config_id: "model".into(),
                    value: protocol_config_id("gpt-5.5"),
                    client_mutation_id: "same-session-change".into(),
                }),
            )
            .unwrap();
    });
    wait_until(|| agent.session_config_updates.lock().unwrap().len() == 1);
    let session_events = crate::tasks::turn_events::TaskSessionEventSink::new(
        api.mutations.clone(),
        "task-existing".to_string(),
        "session-a".to_string(),
        ServerRequestRuntime::new(),
    );
    session_events
        .config_options_changed(config_catalog("gpt-5.5"))
        .unwrap();
    let event_revision = store.read_task("task-existing").unwrap().revision;
    agent.block_set_config.store(false, Ordering::SeqCst);

    let snapshot = result_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("the reconciled session request should finish")
        .unwrap();
    let stored = store.read_task("task-existing").unwrap();

    assert_eq!(snapshot.revision, event_revision);
    assert_eq!(stored.revision, event_revision);
    assert_eq!(stored.model_id.as_deref(), Some("gpt-5.5"));
}

#[test]
fn set_config_option_preserves_agent_catalog_that_arrives_after_its_response_catalog() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    record.agent_session_id = Some("session-a".to_string());
    record.config_options_catalog = Some(config_catalog("gpt-5"));
    store.write_task(&record).unwrap();
    let response_barrier = Arc::new(std::sync::Barrier::new(2));
    let agent = Arc::new(RecordingAgent {
        set_config_response_barrier: Some(response_barrier.clone()),
        ..RecordingAgent::default()
    });
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    set_live_config_catalog(&store, "task-existing", config_catalog("gpt-5"));
    let setting_api = api.clone();
    let setting = std::thread::spawn(move || {
        setting_api.set_config_option_for_test(TaskSetConfigOptionParams {
            task_id: "task-existing".into(),
            config_id: "model".into(),
            value: protocol_config_id("gpt-5.5"),
            client_mutation_id: "superseded-change".into(),
        })
    });
    // The response catalog is captured; hold its return until both newer events land.
    response_barrier.wait();
    let session_events = crate::tasks::turn_events::TaskSessionEventSink::new(
        api.mutations.clone(),
        "task-existing".to_string(),
        "session-a".to_string(),
        ServerRequestRuntime::new(),
    );
    session_events
        .config_options_changed(config_catalog("gpt-5.4"))
        .unwrap();
    session_events
        .config_options_changed(config_catalog("gpt-5.2"))
        .unwrap();
    response_barrier.wait();
    let snapshot = setting.join().expect("config worker panicked").unwrap();
    let stored = store.read_task("task-existing").unwrap();

    assert_eq!(
        protocol_value_id(&snapshot.agent_config.options[0].current_value),
        Some("gpt-5.2")
    );
    assert_eq!(snapshot.agent_config.pending_change, None);
    assert_eq!(stored.model_id.as_deref(), Some("gpt-5.2"));
}

#[test]
fn release_disposes_the_lease_and_preserves_conversations() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut draft = task_record("task-draft", "/tmp/openaide-unit-workspace/app");
    draft.lifecycle = test_new_task_lifecycle();
    store.write_task(&draft).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.create_for_test(TaskAcquireParams {
        project_id: project_id_for_workspace("/tmp/openaide-unit-workspace/app"),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    })
    .unwrap();
    wait_until(|| {
        matches!(
            store.read_task("task-draft").unwrap().preparation,
            TaskPreparationRecord::Ready
        )
    });

    api.release_for_test(TaskReleaseParams {
        task_id: "task-draft".into(),
    })
    .unwrap();

    let released = store.read_task("task-draft").unwrap();
    assert!(released.tombstoned);
    assert_eq!(released.lifecycle, TaskLifecycle::Prepared { lease: None });
    assert!(!store.read_task("task-existing").unwrap().tombstoned);
}

#[test]
fn release_cleans_all_legacy_presend_attachment_resources_for_the_new_task() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    let attachment_path = workspace.join("notes.txt");
    std::fs::write(&attachment_path, "hello").unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut draft = task_record("task-draft", workspace.to_string_lossy().as_ref());
    draft.lifecycle = test_new_task_lifecycle();
    store.write_task(&draft).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store)),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();
    api.create_for_test(TaskAcquireParams {
        project_id: project_id_for_workspace(workspace.to_string_lossy().as_ref()),
        agent_id: AgentId::from("codex"),
        workspace_root: None,
    })
    .unwrap();
    let attachments = api.attachment_runtime();
    let task_id = TaskId::from("task-draft");
    let handle =
        attachments.register_file_reference_for_test(task_id.clone(), "notes.txt", attachment_path);
    let root = attachments.list_roots(&task_id, &workspace).roots.remove(0);
    let listing = attachments
        .list_directory(&task_id, &workspace, &root.root_id, None)
        .unwrap();
    let candidate = attachments
        .create_embedded_candidate(&task_id, &listing.entries[0].entry_id)
        .unwrap()
        .candidate;

    api.release_for_test(TaskReleaseParams {
        task_id: task_id.clone(),
    })
    .unwrap();

    assert_eq!(
        attachments
            .refresh_handles(&task_id, &[handle.handle_id])
            .unwrap_err(),
        AttachmentRuntimeError::UnknownHandle
    );
    let confirmation = attachments.confirm_embedded(&task_id, &[candidate.candidate_id]);
    assert_eq!(confirmation.errors.len(), 1);
}

#[test]
fn release_is_a_noop_for_visible_task() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record(
            "task-existing",
            "/tmp/openaide-unit-workspace/app",
        ))
        .unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.release_for_test(TaskReleaseParams {
        task_id: "task-existing".into(),
    })
    .unwrap();

    assert!(!store.read_task("task-existing").unwrap().tombstoned);
}

#[test]
fn release_is_a_noop_for_task_with_chat_history() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    store.write_task(&record).unwrap();
    append_old_completed_turn(&store, "task-existing");
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.release_for_test(TaskReleaseParams {
        task_id: "task-existing".into(),
    })
    .unwrap();

    assert!(!store.read_task("task-existing").unwrap().tombstoned);
}

#[test]
fn release_is_a_noop_for_running_visible_task() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    record.status = TaskStatus::Active;
    record.active_turn_id = Some("turn-active".to_string());
    store.write_task(&record).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.release_for_test(TaskReleaseParams {
        task_id: "task-existing".into(),
    })
    .unwrap();

    assert!(!store.read_task("task-existing").unwrap().tombstoned);
}

#[test]
fn release_is_idempotent_for_tombstoned_task() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    record.tombstoned = true;
    store.write_task(&record).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.release_for_test(TaskReleaseParams {
        task_id: "task-existing".into(),
    })
    .unwrap();

    assert!(store.read_task("task-existing").unwrap().tombstoned);
}

#[test]
fn send_rejects_tombstoned_task() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-existing", "/tmp/openaide-unit-workspace/app");
    record.lifecycle = test_new_task_lifecycle();
    record.tombstoned = true;
    store.write_task(&record).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    let error = api.send(send_params("task-existing", "hello")).unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::NotFound);
    assert!(store.read_messages("task-existing").unwrap().is_empty());
}

#[test]
fn archiving_task_does_not_refresh_last_activity() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut older = task_record("task-old", "/tmp/openaide-unit-workspace/app");
    older.last_activity = "2026-01-01T00:00:00.000Z".to_string();
    older.updated_at = older.last_activity.clone();
    let mut newer_archived = task_record("task-newer-archived", "/tmp/openaide-unit-workspace/app");
    newer_archived.last_activity = "2026-02-01T00:00:00.000Z".to_string();
    newer_archived.updated_at = newer_archived.last_activity.clone();
    newer_archived.lifecycle = crate::storage::records::TaskLifecycle::Archived;
    store.write_task(&older).unwrap();
    store.write_task(&newer_archived).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.archive_for_test(TaskArchiveParams {
        task_id: "task-old".into(),
    })
    .unwrap();

    let archived = store.list_archived_tasks().unwrap();
    assert_eq!(archived[0].task_id, "task-newer-archived");
    let archived_old = archived
        .iter()
        .find(|task| task.task_id == "task-old")
        .expect("archived old task");
    assert_ne!(archived_old.updated_at, "2026-01-01T00:00:00.000Z");
    assert_eq!(archived_old.last_activity, "2026-01-01T00:00:00.000Z");
}

#[test]
fn archiving_clears_pinned_state_and_restore_does_not_revive_it() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut record = task_record("task-pinned", "/tmp/openaide-archive-pinned/app");
    record.pinned = true;
    store.write_task(&record).unwrap();
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(crate::agent::mock::MockAgent),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.archive_for_test(TaskArchiveParams {
        task_id: "task-pinned".into(),
    })
    .unwrap();
    assert!(!store.read_task("task-pinned").unwrap().pinned);

    api.restore_for_test(openaide_app_server_protocol::task::TaskRestoreParams {
        task_id: "task-pinned".into(),
    })
    .unwrap();
    assert!(!store.read_task("task-pinned").unwrap().pinned);
}

fn listing_activity_api(store: &Store) -> TaskProductApi {
    TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        Arc::new(RecordingAgent::default()),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap()
}

fn newer_listed_native_session() -> AgentListedSession {
    AgentListedSession {
        session_id: "native-session".to_string(),
        cwd: "/tmp/openaide-unit-workspace/app".to_string(),
        title: None,
        last_activity: Some("2026-01-02T00:00:00.000Z".to_string()),
        updated_at: Some("2026-01-02T00:00:00.000Z".to_string()),
    }
}

fn task_record(task_id: &str, workspace_root: &str) -> TaskRecord {
    // Product API tests use stable logical roots so Project ids remain readable.
    // Materialize them because production now rejects unavailable workspaces.
    std::fs::create_dir_all(workspace_root).unwrap();
    TaskRecord {
        task_id: task_id.to_string(),
        title: crate::storage::records::TaskTitleState::from_title(
            crate::storage::records::TaskTitle::new(
                "Existing",
                crate::storage::records::TaskTitleSource::User,
            ),
        ),
        status: TaskStatus::Inactive,
        task_version: 1,
        message_history_version: 0,
        unread: false,
        pinned: false,
        attention: None,
        created_at: "2026-01-01T00:00:00.000Z".to_string(),
        updated_at: "2026-01-01T00:00:00.000Z".to_string(),
        last_activity: "2026-01-01T00:00:00.000Z".to_string(),
        permission_policy: Default::default(),
        last_user_send_at: None,
        composer_history: Default::default(),
        message_queue: Default::default(),
        agent_id: "codex".to_string(),
        agent_name: "Codex".to_string(),
        isolation: IsolationKind::Local,
        workspace_root: workspace_root.to_string(),
        project_root: None,
        worktree_id: None,
        lifecycle: TaskLifecycle::Open,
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
        supports_image_input: true,
        supports_audio_input: false,
        preparation: TaskPreparationRecord::Ready,
    }
}

fn corrupt_chat_snapshot(state_root: &std::path::Path, task_id: &str) {
    let path = state_root
        .join("task-store-v1/tasks")
        .join(task_id)
        .join("chat.log");
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut byte = [0_u8; 1];
    file.read_exact(&mut byte).unwrap();
    byte[0] ^= 0xff;
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&byte).unwrap();
    file.sync_all().unwrap();
}

fn test_new_task_lifecycle() -> TaskLifecycle {
    TaskLifecycle::Prepared {
        lease: Some(crate::attachment_runtime::AttachmentOwner::test_client_instance_id()),
    }
}

fn send_params(task_id: &str, text: &str) -> TaskSendParams {
    TaskSendParams {
        task_id: task_id.into(),
        queue_selection: None,
        message: ComposerMessage {
            text: Some(text.to_string()),
            images: Vec::new(),
            attachments: Vec::new(),
        },
    }
}

fn inline_image() -> ComposerImage {
    ComposerImage {
        label: "pasted.png".to_string(),
        mime_type: "image/png".to_string(),
        data: "aW1hZ2U=".to_string(),
    }
}

fn append_old_completed_turn(store: &Store, task_id: &str) {
    store
        .append_message(
            task_id,
            ChatMessage {
                cursor: "m:1".to_string(),
                identity: "send:old".to_string(),
                message_type: "user".to_string(),
                message_id: "message_old_user".to_string(),
                message: NormalizedMessage::User {
                    id: "send:old".to_string(),
                    text: "old prompt".to_string(),
                    created_at: "2026-01-01T00:00:00.000Z".to_string(),
                    attachments: Vec::new(),
                },
                timing: Default::default(),
            },
        )
        .unwrap();
    store
        .append_message(
            task_id,
            ChatMessage {
                cursor: "m:2".to_string(),
                identity: "turn:turn_old".to_string(),
                message_type: "activity".to_string(),
                message_id: "message_old_turn".to_string(),
                message: NormalizedMessage::Activity {
                    id: "turn:turn_old".to_string(),
                    title: "Working".to_string(),
                    status: ActivityStatus::Completed,
                    created_at: "2026-01-01T00:00:00.000Z".to_string(),
                    collapsed: true,
                    steps: vec![ActivityStep::Text {
                        text: "Done".to_string(),
                        level: Some("info".to_string()),
                    }],
                },
                timing: Default::default(),
            },
        )
        .unwrap();
}

fn append_running_turn(store: &Store, task_id: &str, turn_id: &str) {
    store
        .append_message(
            task_id,
            ChatMessage {
                cursor: "m:running".to_string(),
                identity: format!("turn:{turn_id}"),
                message_type: "activity".to_string(),
                message_id: "message_running_turn".to_string(),
                message: NormalizedMessage::Activity {
                    id: format!("turn:{turn_id}"),
                    title: "Working".to_string(),
                    status: ActivityStatus::Running,
                    created_at: "2026-01-01T00:00:00.000Z".to_string(),
                    collapsed: true,
                    steps: Vec::new(),
                },
                timing: Default::default(),
            },
        )
        .unwrap();
}

#[derive(Default)]
struct RecordingAgent {
    starts: AtomicUsize,
    start_cancellations: AtomicUsize,
    loads: AtomicUsize,
    resumes: AtomicUsize,
    prompts: AtomicUsize,
    prompt_completions: AtomicUsize,
    steers: AtomicUsize,
    attaches: AtomicUsize,
    cancels: AtomicUsize,
    closes: AtomicUsize,
    forks: AtomicUsize,
    list_calls: AtomicUsize,
    session_operation_tx: Option<std::sync::mpsc::Sender<&'static str>>,
    block_list: AtomicBool,
    fail_list: bool,
    block_start: AtomicBool,
    block_attach: AtomicBool,
    block_load: AtomicBool,
    block_close: AtomicBool,
    block_resume: AtomicBool,
    block_set_config: AtomicBool,
    set_config_response_barrier: Option<Arc<std::sync::Barrier>>,
    config_requires_active_session: bool,
    resumed_session_active: AtomicBool,
    config_catalog: Option<ConfigOptionsCatalog>,
    commands_catalog: Option<AgentCommandsCatalog>,
    resume_config_catalog: Option<ConfigOptionsCatalog>,
    resume_commands_catalog: Option<AgentCommandsCatalog>,
    suppress_commands_on_attach: bool,
    filter_listed_sessions_by_cwd: bool,
    listed_sessions: Mutex<Vec<AgentListedSession>>,
    replayed_messages: Mutex<Vec<NormalizedMessage>>,
    replayed_subagents: Mutex<Vec<crate::agent::events::AgentReplayedSubagentEvent>>,
    fail_start: bool,
    fail_attach: bool,
    fail_close: bool,
    fail_start_once: AtomicBool,
    fail_load_once_with_already_active: AtomicBool,
    fail_load_with_active_writer: bool,
    resume_after_restart_unavailable: bool,
    active_after_load: AtomicBool,
    resume_session_missing: bool,
    load_start_timeout: bool,
    loaded_session_id: Option<String>,
    block_prompt: bool,
    hold_cancelled_prompt: AtomicBool,
    release_cancelled_prompt: AtomicBool,
    release_prompt: AtomicBool,
    prompt_calls: Mutex<Vec<(String, String)>>,
    prompt_outcome: Mutex<Option<crate::agent::AgentPromptOutcome>>,
    steer_calls: Mutex<Vec<(String, String)>>,
    prompt_attachments: Mutex<Vec<Vec<Attachment>>>,
    session_config_updates: Mutex<Vec<(String, String, String)>>,
    typed_session_config_updates: Mutex<Vec<(String, String, ConfigOptionCurrentValue)>>,
}

#[derive(Default)]
struct OrderedConfigAgent {
    first_request_started: AtomicBool,
    release_first: AtomicBool,
    started_values: Mutex<Vec<String>>,
    completed_values: Mutex<Vec<String>>,
}

struct ImmediatePreparationCatalogAgent;

#[derive(Default)]
struct RememberedConfigAgent {
    config_updates: Mutex<Vec<(String, String)>>,
}

#[derive(Default)]
struct DependentConfigAgent {
    sessions: Mutex<HashMap<String, (String, String)>>,
    updates: Mutex<Vec<(String, String, String)>>,
}

impl DependentConfigAgent {
    fn updates_for(&self, task_id: &str) -> Vec<(String, String)> {
        self.updates
            .lock()
            .unwrap()
            .iter()
            .filter(|(recorded_task_id, _, _)| recorded_task_id == task_id)
            .map(|(_, id, value)| (id.clone(), value.clone()))
            .collect()
    }
}

impl AgentRuntime for DependentConfigAgent {
    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        let session_id = format!("session-{}", request.task_id);
        self.sessions.lock().unwrap().insert(
            session_id.clone(),
            ("old-model".to_string(), "medium".to_string()),
        );
        Ok(AgentSession::new(request.agent_id, session_id)
            .with_config_options(&dependent_config_catalog("old-model", "medium")))
    }

    fn set_session_config_option(
        &self,
        request: AgentSessionSetConfigOptionRequest,
    ) -> Result<ConfigOptionsCatalog, RuntimeError> {
        let value = request
            .value
            .as_id()
            .expect("dependent options use select values")
            .to_string();
        let task_id = request
            .session_id
            .strip_prefix("session-")
            .expect("test sessions carry their task identity")
            .to_string();
        self.updates
            .lock()
            .unwrap()
            .push((task_id, request.config_id.clone(), value.clone()));
        let mut sessions = self.sessions.lock().unwrap();
        let (model, reasoning) = sessions
            .get_mut(&request.session_id)
            .expect("started session has config state");
        match request.config_id.as_str() {
            "model" => {
                *model = value;
                *reasoning = "low".to_string();
            }
            "reasoning" => *reasoning = value,
            other => panic!("unexpected config option {other}"),
        }
        Ok(dependent_config_catalog(model, reasoning))
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Ok(crate::agent::AgentPromptOutcome::EndTurn)
    }
}

impl AgentRuntime for RememberedConfigAgent {
    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        Ok(
            AgentSession::new(request.agent_id, format!("session-{}", request.task_id))
                .with_config_options(&mode_config_catalog("agent")),
        )
    }

    fn set_session_config_option(
        &self,
        request: AgentSessionSetConfigOptionRequest,
    ) -> Result<ConfigOptionsCatalog, RuntimeError> {
        let value = request
            .value
            .as_id()
            .expect("mode is represented by a select value")
            .to_string();
        let task_id = request
            .session_id
            .strip_prefix("session-")
            .expect("test sessions carry their task identity")
            .to_string();
        self.config_updates
            .lock()
            .unwrap()
            .push((task_id, value.clone()));
        Ok(mode_config_catalog(&value))
    }

    fn resume_session(&self, request: AgentSessionResume) -> Result<AgentSession, RuntimeError> {
        Ok(AgentSession::new(request.agent_id, request.session_id)
            .with_config_options(&mode_config_catalog("agent")))
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Ok(crate::agent::AgentPromptOutcome::EndTurn)
    }
}

impl AgentRuntime for ImmediatePreparationCatalogAgent {
    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        Ok(AgentSession::new(
            request.agent_id,
            "immediate-catalog-session",
        ))
    }

    fn attach_session_event_sink(
        &self,
        _session: &AgentSessionKey,
        sink: Arc<dyn AgentSessionEventSink>,
    ) -> Result<(), RuntimeError> {
        sink.config_options_changed(config_catalog("gpt-5.5"))?;
        sink.commands_changed(command_catalog())
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Ok(crate::agent::AgentPromptOutcome::EndTurn)
    }
}

impl AgentRuntime for OrderedConfigAgent {
    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        Ok(AgentSession::new(request.agent_id, "ordered-session"))
    }

    fn set_session_config_option(
        &self,
        request: AgentSessionSetConfigOptionRequest,
    ) -> Result<ConfigOptionsCatalog, RuntimeError> {
        let value = request
            .value
            .as_id()
            .expect("ordered test uses select IDs")
            .to_string();
        self.started_values.lock().unwrap().push(value.clone());
        if value == "gpt-5.1" {
            self.first_request_started.store(true, Ordering::SeqCst);
            while !self.release_first.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
        }
        self.completed_values.lock().unwrap().push(value.clone());
        Ok(ordered_config_catalog(&value))
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Ok(crate::agent::AgentPromptOutcome::EndTurn)
    }
}

impl AgentRuntime for RecordingAgent {
    fn fork_session(&self, _request: AgentSessionFork) -> Result<AgentForkedSession, RuntimeError> {
        self.forks.fetch_add(1, Ordering::SeqCst);
        Ok(AgentForkedSession {
            session_id: "forked-session".to_string(),
            close_warning: false,
        })
    }

    fn list_sessions(
        &self,
        request: AgentListSessionsRequest,
    ) -> Result<AgentListSessionsResult, RuntimeError> {
        self.list_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(tx) = &self.session_operation_tx {
            let _ = tx.send("list");
        }
        crate::test_sync::hold_while(|| self.block_list.load(Ordering::SeqCst));
        if self.fail_list {
            return Err(RuntimeError::NotReady("session listing failed".to_string()));
        }
        let mut sessions = self.listed_sessions.lock().unwrap().clone();
        if self.filter_listed_sessions_by_cwd {
            if let Some(cwd) = request.cwd.as_deref() {
                sessions.retain(|session| session.cwd == cwd);
            }
        }
        for session in &mut sessions {
            if session.cwd.is_empty() && request.cwd.is_some() {
                session.cwd = request.cwd.clone().unwrap();
            }
        }
        Ok(AgentListSessionsResult {
            agent_id: request.agent_id,
            sessions,
            next_cursor: None,
        })
    }

    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        crate::test_sync::hold_while(|| {
            self.block_start.load(Ordering::SeqCst) && !request.cancellation.is_cancelled()
        });
        if self.block_start.load(Ordering::SeqCst) {
            self.start_cancellations.fetch_add(1, Ordering::SeqCst);
            return Err(RuntimeError::NotReady(
                "ACP session start cancelled".to_string(),
            ));
        }
        if self.fail_start {
            return Err(RuntimeError::NotReady("agent failed to start".to_string()));
        }
        if self.fail_start_once.swap(false, Ordering::SeqCst) {
            return Err(RuntimeError::NotReady(
                "ACP session start cancelled".to_string(),
            ));
        }
        self.active_after_load.store(true, Ordering::SeqCst);
        let session = AgentSession::new(request.agent_id, "recorded-session");
        Ok(match &self.config_catalog {
            Some(catalog) => session.with_config_options(catalog),
            None => session,
        })
    }

    fn resume_session(&self, request: AgentSessionResume) -> Result<AgentSession, RuntimeError> {
        self.resumes.fetch_add(1, Ordering::SeqCst);
        if let Some(tx) = &self.session_operation_tx {
            let _ = tx.send("resume");
        }
        crate::test_sync::hold_while(|| self.block_resume.load(Ordering::SeqCst));
        if self.resume_session_missing {
            return Err(RuntimeError::TaskNotFound(
                "Native Session missing-session".to_string(),
            ));
        }
        if self.resume_after_restart_unavailable && !self.active_after_load.load(Ordering::SeqCst) {
            return Err(RuntimeError::CapabilityMissing(
                "acp_session_resume_after_runtime_restart".to_string(),
            ));
        }
        self.resumed_session_active.store(true, Ordering::SeqCst);
        let session = AgentSession::new(request.agent_id, request.session_id);
        let session = match &self.resume_config_catalog {
            Some(catalog) => session.with_config_options(catalog),
            None => session,
        };
        Ok(match &self.resume_commands_catalog {
            Some(catalog) => session.with_commands_catalog(Some(catalog.clone())),
            None => session,
        })
    }

    fn load_session(&self, request: AgentSessionLoad) -> Result<AgentLoadedSession, RuntimeError> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        crate::test_sync::hold_while(|| self.block_load.load(Ordering::SeqCst));
        if self.load_start_timeout {
            return Err(RuntimeError::NotReady(
                "ACP session start timed out".to_string(),
            ));
        }
        if self.fail_load_with_active_writer {
            return Err(RuntimeError::Conflict(
                "Native Session is currently in use elsewhere".to_string(),
            ));
        }
        if self
            .fail_load_once_with_already_active
            .swap(false, Ordering::SeqCst)
        {
            return Err(RuntimeError::InvalidParams(
                "agent_session_id already active".to_string(),
            ));
        }
        let mut session = AgentSession::new(
            request.agent_id,
            self.loaded_session_id
                .clone()
                .unwrap_or_else(|| request.session_id.clone()),
        );
        if let Some(catalog) = &self.config_catalog {
            session = session.with_config_options(catalog);
        }
        session = session.with_commands_catalog(self.commands_catalog.clone());
        self.active_after_load.store(true, Ordering::SeqCst);
        Ok(AgentLoadedSession {
            session,
            replayed_messages: self.replayed_messages.lock().unwrap().clone(),
            replayed_subagents: self.replayed_subagents.lock().unwrap().clone(),
        })
    }

    fn prompt(
        &self,
        prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        self.prompt_attachments
            .lock()
            .unwrap()
            .push(prompt.attachments.clone());
        self.prompt_calls
            .lock()
            .unwrap()
            .push((prompt.session_id.clone(), prompt.text.clone()));
        // Tests wait on this count and then read the records above.
        self.prompts.fetch_add(1, Ordering::SeqCst);
        crate::test_sync::hold_while(|| {
            !prompt.cancellation.is_cancelled()
                && self.block_prompt
                && !self.release_prompt.load(Ordering::SeqCst)
        });
        let cancelled = prompt.cancellation.is_cancelled();
        crate::test_sync::hold_while(|| {
            cancelled
                && self.hold_cancelled_prompt.load(Ordering::SeqCst)
                && !self.release_cancelled_prompt.load(Ordering::SeqCst)
        });
        let outcome = if cancelled {
            crate::agent::AgentPromptOutcome::Cancelled
        } else {
            self.prompt_outcome
                .lock()
                .unwrap()
                .clone()
                .unwrap_or(crate::agent::AgentPromptOutcome::EndTurn)
        };
        self.prompt_completions.fetch_add(1, Ordering::SeqCst);
        Ok(outcome)
    }

    fn steer(&self, prompt: AgentPrompt) -> Result<(), RuntimeError> {
        self.steer_calls
            .lock()
            .unwrap()
            .push((prompt.session_id, prompt.text));
        self.steers.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn set_session_config_option(
        &self,
        request: AgentSessionSetConfigOptionRequest,
    ) -> Result<ConfigOptionsCatalog, RuntimeError> {
        if self.config_requires_active_session
            && !self.resumed_session_active.load(Ordering::SeqCst)
            && !self.active_after_load.load(Ordering::SeqCst)
        {
            return Err(RuntimeError::NotReady(
                "ACP session is not active".to_string(),
            ));
        }
        self.typed_session_config_updates.lock().unwrap().push((
            request.session_id.clone(),
            request.config_id.clone(),
            request.value.clone(),
        ));
        let response_catalog = match request.value {
            ConfigOptionCurrentValue::Id { value } => {
                self.session_config_updates.lock().unwrap().push((
                    request.session_id,
                    request.config_id.clone(),
                    value.clone(),
                ));
                if request.config_id == "mode" {
                    mode_config_catalog(&value)
                } else {
                    config_catalog(&value)
                }
            }
            ConfigOptionCurrentValue::Boolean { value } => boolean_config_catalog(value),
        };
        if let Some(barrier) = &self.set_config_response_barrier {
            // Rendezvous after capturing the response, then wait for the test to release it.
            barrier.wait();
            barrier.wait();
        }
        crate::test_sync::hold_while(|| self.block_set_config.load(Ordering::SeqCst));
        Ok(response_catalog)
    }

    fn attach_session_event_sink(
        &self,
        _session: &AgentSessionKey,
        sink: Arc<dyn AgentSessionEventSink>,
    ) -> Result<(), RuntimeError> {
        self.attaches.fetch_add(1, Ordering::SeqCst);
        crate::test_sync::hold_while(|| self.block_attach.load(Ordering::SeqCst));
        if self.fail_attach {
            return Err(RuntimeError::NotReady(
                "session event attachment failed".to_string(),
            ));
        }
        if !self.suppress_commands_on_attach {
            if let Some(catalog) = &self.commands_catalog {
                sink.commands_changed(catalog.clone())?;
            }
        }
        Ok(())
    }

    fn cancel_session(&self, _session: &AgentSessionKey) -> Result<(), RuntimeError> {
        self.cancels.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn close_session(&self, _session: &AgentSessionKey) -> Result<(), RuntimeError> {
        self.closes.fetch_add(1, Ordering::SeqCst);
        crate::test_sync::hold_while(|| self.block_close.load(Ordering::SeqCst));
        if self.fail_close {
            return Err(RuntimeError::NotReady("session close failed".to_string()));
        }
        Ok(())
    }
}

struct SecretResolvingAgent {
    resolved: Arc<Mutex<Option<HashMap<String, String>>>>,
}

impl AgentRuntime for SecretResolvingAgent {
    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        let resolver = request
            .secret_resolver
            .ok_or_else(|| RuntimeError::NotReady("task secret resolver missing".to_string()))?;
        let values = resolver.resolve_secret_env(&request.agent_id, &["TOKEN".to_string()])?;
        *self.resolved.lock().unwrap() = Some(values);
        Ok(AgentSession::new(request.agent_id, "secret-session"))
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Ok(crate::agent::AgentPromptOutcome::EndTurn)
    }
}

#[derive(Default)]
struct PagedSessionAgent {
    requested_cursors: Mutex<Vec<Option<String>>>,
}

#[derive(Default)]
struct CyclingEmptySessionAgent {
    requested_cursors: Mutex<Vec<(String, Option<String>)>>,
}

#[derive(Default)]
struct ArchivedFirstPageAgent {
    requested_cursors: Mutex<Vec<Option<String>>>,
}

struct BoundedGlobalSessionAgent {
    requested_cursors: Mutex<Vec<(String, Option<String>)>>,
    workspace_root: String,
}

impl BoundedGlobalSessionAgent {
    fn requested_cursors(&self) -> Vec<Option<String>> {
        self.requested_cursors
            .lock()
            .unwrap()
            .iter()
            .map(|(_, cursor)| cursor.clone())
            .collect()
    }

    fn requested_cursors_for(&self, agent_id: &str) -> Vec<Option<String>> {
        self.requested_cursors
            .lock()
            .unwrap()
            .iter()
            .filter(|(requested_agent_id, _)| requested_agent_id == agent_id)
            .map(|(_, cursor)| cursor.clone())
            .collect()
    }
}

impl AgentRuntime for BoundedGlobalSessionAgent {
    fn list_sessions(
        &self,
        request: AgentListSessionsRequest,
    ) -> Result<AgentListSessionsResult, RuntimeError> {
        self.requested_cursors
            .lock()
            .unwrap()
            .push((request.agent_id.clone(), request.cursor.clone()));
        let page = match request.cursor.as_deref() {
            None => 0,
            Some("page-2") => 1,
            Some("page-3") => 2,
            Some("page-4") => 3,
            Some("page-5") => 4,
            _ => 5,
        };
        let sessions = (0..5)
            .map(|index| AgentListedSession {
                session_id: format!("session-{}", page * 5 + index),
                cwd: self.workspace_root.clone(),
                title: Some(format!("Session {}", page * 5 + index)),
                last_activity: Some(format!("2026-08-{:02}T00:00:00Z", 6 - page)),
                updated_at: None,
            })
            .collect();
        let next_cursor = match page {
            0 => Some("page-2".to_string()),
            1 => Some("page-3".to_string()),
            2 => Some("page-4".to_string()),
            3 => Some("page-5".to_string()),
            4 => Some("page-6".to_string()),
            _ => None,
        };
        Ok(AgentListSessionsResult {
            agent_id: request.agent_id,
            sessions,
            next_cursor,
        })
    }

    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        Ok(AgentSession::new(request.agent_id, "bounded-session"))
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Ok(crate::agent::AgentPromptOutcome::EndTurn)
    }
}

impl ArchivedFirstPageAgent {
    fn requested_cursors(&self) -> Vec<Option<String>> {
        self.requested_cursors.lock().unwrap().clone()
    }
}

impl AgentRuntime for ArchivedFirstPageAgent {
    fn list_sessions(
        &self,
        request: AgentListSessionsRequest,
    ) -> Result<AgentListSessionsResult, RuntimeError> {
        self.requested_cursors
            .lock()
            .unwrap()
            .push(request.cursor.clone());
        let (sessions, next_cursor) = match request.cursor.as_deref() {
            None => (
                vec![AgentListedSession {
                    session_id: "archived-page".to_string(),
                    cwd: request
                        .cwd
                        .clone()
                        .unwrap_or_else(|| "/tmp/openaide-unit-workspace/app".to_string()),
                    title: Some("Archived".to_string()),
                    last_activity: None,
                    updated_at: None,
                }],
                Some("page-2".to_string()),
            ),
            Some("page-2") => (
                vec![AgentListedSession {
                    session_id: "active-page".to_string(),
                    cwd: request
                        .cwd
                        .clone()
                        .unwrap_or_else(|| "/tmp/openaide-unit-workspace/app".to_string()),
                    title: Some("Active".to_string()),
                    last_activity: None,
                    updated_at: None,
                }],
                None,
            ),
            _ => (Vec::new(), None),
        };
        Ok(AgentListSessionsResult {
            agent_id: request.agent_id,
            sessions,
            next_cursor,
        })
    }

    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        Ok(AgentSession::new(request.agent_id, "archive-pagination"))
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Ok(crate::agent::AgentPromptOutcome::EndTurn)
    }
}

impl CyclingEmptySessionAgent {
    fn requested_cursors(&self) -> Vec<Option<String>> {
        self.requested_cursors
            .lock()
            .unwrap()
            .iter()
            .map(|(_, cursor)| cursor.clone())
            .collect()
    }
}

impl AgentRuntime for CyclingEmptySessionAgent {
    fn list_sessions(
        &self,
        request: crate::agent::AgentListSessionsRequest,
    ) -> Result<crate::protocol::model::AgentListSessionsResult, RuntimeError> {
        let mut requested = self.requested_cursors.lock().unwrap();
        if requested
            .iter()
            .any(|(agent_id, cursor)| agent_id == &request.agent_id && cursor == &request.cursor)
        {
            return Err(RuntimeError::Internal(
                "repeated session cursor must not be requested".to_string(),
            ));
        }
        requested.push((request.agent_id.clone(), request.cursor.clone()));
        let next_cursor = match request.cursor.as_deref() {
            None => Some("page-2".to_string()),
            Some("page-2") => Some("page-3".to_string()),
            Some("page-3") => Some("page-2".to_string()),
            _ => None,
        };
        Ok(crate::protocol::model::AgentListSessionsResult {
            agent_id: request.agent_id,
            sessions: Vec::new(),
            next_cursor,
        })
    }

    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        Ok(AgentSession::new(request.agent_id, "cycling-session"))
    }

    fn resume_session(&self, _request: AgentSessionResume) -> Result<AgentSession, RuntimeError> {
        Err(RuntimeError::CapabilityMissing(
            "acp_session_resume_after_runtime_restart".to_string(),
        ))
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Ok(crate::agent::AgentPromptOutcome::EndTurn)
    }
}

impl PagedSessionAgent {
    fn requested_cursors(&self) -> Vec<Option<String>> {
        self.requested_cursors.lock().unwrap().clone()
    }
}

impl AgentRuntime for PagedSessionAgent {
    fn list_sessions(
        &self,
        request: crate::agent::AgentListSessionsRequest,
    ) -> Result<crate::protocol::model::AgentListSessionsResult, RuntimeError> {
        self.requested_cursors
            .lock()
            .unwrap()
            .push(request.cursor.clone());
        let sessions = match request.cursor.as_deref() {
            None => Vec::new(),
            Some("page-2") => vec![crate::protocol::model::AgentListedSession {
                session_id: "matching-session".to_string(),
                cwd: request.cwd.expect("test listing is workspace-scoped"),
                title: Some("Matching project".to_string()),
                last_activity: None,
                updated_at: None,
            }],
            _ => Vec::new(),
        };
        let next_cursor = match request.cursor.as_deref() {
            None => Some("page-2".to_string()),
            Some("page-2") => Some("page-3".to_string()),
            _ => None,
        };
        Ok(crate::protocol::model::AgentListSessionsResult {
            agent_id: request.agent_id,
            sessions,
            next_cursor,
        })
    }

    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        Ok(AgentSession::new(request.agent_id, "paged-session"))
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Ok(crate::agent::AgentPromptOutcome::EndTurn)
    }
}

fn config_catalog(current_value: &str) -> ConfigOptionsCatalog {
    ConfigOptionsCatalog {
        agent_id: "codex".to_string(),
        status: ConfigOptionsStatus::Ready,
        options: vec![ConfigOption {
            id: "model".to_string(),
            label: "Model".to_string(),
            description: Some("Select model".to_string()),
            category: Some(ConfigOptionCategory::Model),
            kind: ConfigOptionKind::Select,
            current_value: ConfigOptionCurrentValue::id(current_value),
            values: vec![
                ConfigOptionValue {
                    id: "gpt-5".to_string(),
                    label: "GPT 5".to_string(),
                    description: Some("Stable".to_string()),
                    group_id: None,
                    group_label: None,
                    input_modalities: None,
                },
                ConfigOptionValue {
                    id: "gpt-5.5".to_string(),
                    label: "GPT 5.5".to_string(),
                    description: Some("Frontier".to_string()),
                    group_id: None,
                    group_label: None,
                    input_modalities: None,
                },
            ],
        }],
    }
}

fn ordered_config_catalog(current_value: &str) -> ConfigOptionsCatalog {
    let mut catalog = config_catalog(current_value);
    catalog.options[0].values.extend([
        ConfigOptionValue {
            id: "gpt-5.1".to_string(),
            label: "GPT 5.1".to_string(),
            description: None,
            group_id: None,
            group_label: None,
            input_modalities: None,
        },
        ConfigOptionValue {
            id: "gpt-5.2".to_string(),
            label: "GPT 5.2".to_string(),
            description: None,
            group_id: None,
            group_label: None,
            input_modalities: None,
        },
    ]);
    catalog
}

fn set_live_config_catalog(store: &Store, task_id: &str, catalog: ConfigOptionsCatalog) {
    let mut task = store.read_task(task_id).unwrap();
    task.config_options_catalog = Some(catalog);
    store.write_task(&task).unwrap();
}

fn boolean_config_catalog(current_value: bool) -> ConfigOptionsCatalog {
    ConfigOptionsCatalog {
        agent_id: "codex".to_string(),
        status: ConfigOptionsStatus::Ready,
        options: vec![ConfigOption {
            id: "brave_mode".to_string(),
            label: "Brave mode".to_string(),
            description: Some("Skip confirmation prompts".to_string()),
            category: Some(ConfigOptionCategory::Other),
            kind: ConfigOptionKind::Boolean,
            current_value: ConfigOptionCurrentValue::boolean(current_value),
            values: Vec::new(),
        }],
    }
}

fn mode_config_catalog(current_value: &str) -> ConfigOptionsCatalog {
    ConfigOptionsCatalog {
        agent_id: "codex".to_string(),
        status: ConfigOptionsStatus::Ready,
        options: vec![ConfigOption {
            id: "mode".to_string(),
            label: "Approval Preset".to_string(),
            description: None,
            category: Some(ConfigOptionCategory::Mode),
            kind: ConfigOptionKind::Select,
            current_value: ConfigOptionCurrentValue::id(current_value),
            values: vec![
                ConfigOptionValue {
                    id: "agent".to_string(),
                    label: "Agent".to_string(),
                    description: None,
                    group_id: None,
                    group_label: None,
                    input_modalities: None,
                },
                ConfigOptionValue {
                    id: "agent-full-access".to_string(),
                    label: "Full Access".to_string(),
                    description: None,
                    group_id: None,
                    group_label: None,
                    input_modalities: None,
                },
            ],
        }],
    }
}

fn dependent_config_catalog(model: &str, reasoning: &str) -> ConfigOptionsCatalog {
    ConfigOptionsCatalog {
        agent_id: "codex".to_string(),
        status: ConfigOptionsStatus::Ready,
        options: vec![
            ConfigOption {
                id: "reasoning".to_string(),
                label: "Reasoning".to_string(),
                description: None,
                category: Some(ConfigOptionCategory::ThoughtLevel),
                kind: ConfigOptionKind::Select,
                current_value: ConfigOptionCurrentValue::id(reasoning),
                values: ["low", "medium", "high"]
                    .into_iter()
                    .map(|value| ConfigOptionValue {
                        id: value.to_string(),
                        label: value.to_string(),
                        description: None,
                        group_id: None,
                        group_label: None,
                        input_modalities: None,
                    })
                    .collect(),
            },
            ConfigOption {
                id: "model".to_string(),
                label: "Model".to_string(),
                description: None,
                category: Some(ConfigOptionCategory::Model),
                kind: ConfigOptionKind::Select,
                current_value: ConfigOptionCurrentValue::id(model),
                values: ["old-model", "new-model"]
                    .into_iter()
                    .map(|value| ConfigOptionValue {
                        id: value.to_string(),
                        label: value.to_string(),
                        description: None,
                        group_id: None,
                        group_label: None,
                        input_modalities: None,
                    })
                    .collect(),
            },
        ],
    }
}

fn command_catalog() -> AgentCommandsCatalog {
    AgentCommandsCatalog {
        commands: vec![AgentCommand {
            name: "web".to_string(),
            description: "Search the web".to_string(),
            input_hint: Some("query".to_string()),
        }],
    }
}

struct ConfigMutatingStartAgent {
    store: Store,
}

impl AgentRuntime for ConfigMutatingStartAgent {
    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        let mut task = self.store.read_task("task-existing")?;
        task.config_options_catalog = Some(config_catalog("new-model"));
        task.model_id = Some("new-model".to_string());
        task.revision += 1;
        self.store.write_task(&task)?;
        Ok(AgentSession::new(request.agent_id, "mutating-session"))
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Ok(crate::agent::AgentPromptOutcome::EndTurn)
    }
}

/// Publishes what a Tasks view's history limit would, then asks discovery to reach it.
fn request_discovery(api: &TaskProductApi, project_id: &str, target: usize) {
    api.native_session_catalog()
        .discovery()
        .replace_demand([(project_id.to_string(), target)].into());
    api.request_native_session_discovery_deepening(project_id);
}

fn project_is_loading(api: &TaskProductApi, project_id: &str) -> bool {
    api.native_session_catalog()
        .discovery()
        .project(project_id)
        .loading
}

fn wait_until(condition: impl Fn() -> bool) {
    crate::test_sync::wait_until("the awaited state", condition);
}

#[path = "config_preferences_tests.rs"]
mod config_preferences_tests;

#[path = "config_restore_tests.rs"]
mod config_restore_tests;

#[path = "voice_message_tests.rs"]
mod voice_message_tests;
