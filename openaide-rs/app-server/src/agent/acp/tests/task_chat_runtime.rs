use std::fs;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use openaide_app_server_protocol::agent::AgentListSessionsParams;
use openaide_app_server_protocol::errors::ProtocolErrorCode;
use openaide_app_server_protocol::ids::{AgentId, SubagentId, TaskId, TurnId};
use openaide_app_server_protocol::snapshot::{ChatItem, ChatItemStatus, ChatRole, MessagePart};
use openaide_app_server_protocol::task::{
    ComposerMessage, TaskAcquireParams, TaskAdoptNativeSessionParams, TaskCancelParams,
    TaskSendParams,
};

use crate::agent::acp::{AcpAgentConfig, AcpAgentRuntime};
use crate::agent::registry::AgentRegistry;
use crate::attachment_runtime::AttachmentOwner;
use crate::client_lifecycle::AppServerTime;
use crate::projects::{project_id_for_workspace, ConfiguredProjectRoots, StorageProjectResolver};
use crate::protocol::model::{AgentMessagePart, AgentMessageRole, NormalizedMessage, TaskStatus};
use crate::server_requests::{ServerRequestAnswer, ServerRequestRuntime};
use crate::storage::records::TaskPreparationRecord;
use crate::storage::subagents::SubagentStatusRecord;
use crate::storage::{Store, StoreOpenError};
use crate::task_events::TaskUpdateNotifier;
use crate::tasks::product_api::AgentListSessionsWorkflow;
use crate::tasks::product_api::{TaskAdoptNativeSessionWorkflow, TaskProductApi};

#[test]
fn live_acp_message_ids_create_separate_chat_messages() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) = task_chat_fixture(&temp, "message_ids") else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });
    api.send(send_params(&task_id, "respond twice"))
        .expect("send prompt");

    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive)
            .unwrap_or(false)
    });
    let completed = api
        .open_for_test(openaide_app_server_protocol::task::TaskOpenParams {
            task_id: task_id.clone(),
        })
        .expect("open completed task");
    assert_eq!(
        agent_text_items(&completed.chat.items),
        [
            (
                "acp:task-chat-session:message:11111111-1111-4111-8111-111111111111".to_string(),
                "Commentary message".to_string(),
                ChatItemStatus::Complete,
            ),
            (
                "acp:task-chat-session:message:22222222-2222-4222-8222-222222222222".to_string(),
                "Final message".to_string(),
                ChatItemStatus::Complete,
            ),
        ]
    );
    use openaide_app_server_protocol::snapshot::AgentMessagePhase;
    assert_eq!(
        completed
            .chat
            .items
            .iter()
            .filter(|item| item.role == ChatRole::Agent)
            .map(|item| item.phase)
            .collect::<Vec<_>>(),
        [
            Some(AgentMessagePhase::Commentary),
            Some(AgentMessagePhase::CompletedAnswer)
        ]
    );
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn user_message_splits_anonymous_agent_text() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) =
        task_chat_fixture(&temp, "anonymous_across_user_boundary")
    else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });

    for prompt in ["first prompt", "second prompt"] {
        api.send(send_params(&task_id, prompt))
            .expect("send prompt");
        wait_until(|| {
            store
                .read_task(task_id.as_str())
                .map(|task| task.status == TaskStatus::Inactive)
                .unwrap_or(false)
        });
    }

    assert_eq!(
        logical_text_messages(&store, &task_id),
        [
            ("user", "first prompt".to_string()),
            ("agent", "Answer 1".to_string()),
            ("user", "second prompt".to_string()),
            ("agent", "Answer 2".to_string()),
        ]
    );
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn steering_message_splits_anonymous_agent_text() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) =
        task_chat_fixture(&temp, "anonymous_steering_boundary")
    else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });

    api.send(send_params(&task_id, "start primary work"))
        .expect("send primary prompt");
    wait_until(|| {
        visible_chat_rows(&store, &task_id)
            .iter()
            .any(|(_, text)| text == "Answer 1")
    });
    api.send(send_params(&task_id, "redirect the work"))
        .expect("send steering prompt");
    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive)
            .unwrap_or(false)
    });

    assert_eq!(
        logical_text_messages(&store, &task_id),
        [
            ("user", "start primary work".to_string()),
            ("agent", "Answer 1".to_string()),
            ("user", "redirect the work".to_string()),
            ("agent", "Answer 2".to_string()),
        ]
    );
    api.shutdown().expect("shutdown task runtime");
}

/// SDK 5 delivers a `session/prompt` error to the stream of an `ActiveSession` that sent it
/// with `send_prompt`; OpenAIDE sends the prompt itself and must still fail the turn with the
/// Agent's own explanation, keeping the connection for the next turn.
#[test]
fn prompt_error_fails_the_turn_with_the_agents_explanation() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) = task_chat_fixture(&temp, "prompt_error") else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });

    for turn in 1..=2 {
        api.send(send_params(&task_id, "do the work"))
            .expect("send prompt");
        let expected = format!("The Agent stopped: Usage limit reached ({turn}).");
        wait_until(|| {
            store
                .read_task(task_id.as_str())
                .is_ok_and(|task| task.status == TaskStatus::Inactive)
                && interruptions(&store, &task_id).contains(&expected)
        });
    }
    assert_eq!(
        interruptions(&store, &task_id),
        [
            "The Agent stopped: Usage limit reached (1).",
            "The Agent stopped: Usage limit reached (2).",
        ]
    );
    api.shutdown().expect("shutdown task runtime");
}

/// A session-scoped Agent request that OpenAIDE does not serve reaches the session's update
/// stream. SDK 5 answers it with method not found instead of leaving the Agent waiting.
#[test]
fn unhandled_session_request_is_answered_method_not_found() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) = task_chat_fixture(&temp, "unhandled_session_request")
    else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });

    api.send(send_params(&task_id, "ask the host"))
        .expect("send prompt");
    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .is_ok_and(|task| task.status == TaskStatus::Inactive)
            && logical_text_messages(&store, &task_id).len() == 2
    });
    assert_eq!(
        logical_text_messages(&store, &task_id),
        [
            ("user", "ask the host".to_string()),
            ("agent", "Extension request answered -32601".to_string()),
        ]
    );
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn permission_does_not_split_already_received_anonymous_agent_text() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let server_requests = ServerRequestRuntime::new();
    let Some((api, store, workspace_root)) = task_chat_fixture_with_requests(
        &temp,
        "anonymous_permission_burst",
        server_requests.clone(),
    ) else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });

    let answerer = std::thread::spawn({
        let server_requests = server_requests.clone();
        let task_id = task_id.clone();
        move || auto_allow_permission(&server_requests, task_id.as_str())
    });
    api.send(send_params(&task_id, "edit the config"))
        .expect("send prompt");
    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive)
            .unwrap_or(false)
    });
    answerer.join().expect("permission answerer joins");

    assert_eq!(
        visible_chat_rows(&store, &task_id),
        [
            ("user", "edit the config".to_string()),
            (
                "agent",
                "Setting `approvalMode` to `unrestricted`.".to_string()
            ),
            ("activity", "Edit File".to_string()),
            ("agent", "After the edit.".to_string()),
        ]
    );
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn one_acp_message_id_can_cross_visible_and_thought_channels() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) =
        task_chat_fixture(&temp, "shared_message_id_across_channels")
    else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });

    for prompt in ["first prompt", "second prompt"] {
        api.send(send_params(&task_id, prompt))
            .expect("send prompt");
        wait_until(|| {
            store
                .read_task(task_id.as_str())
                .map(|task| task.status == TaskStatus::Inactive)
                .unwrap_or(false)
        });
    }

    assert_eq!(
        logical_text_messages(&store, &task_id),
        [
            ("user", "first prompt".to_string()),
            (
                "agent",
                "Visible before thoughtVisible after thought".to_string()
            ),
            ("thought", "Private thought".to_string()),
            ("user", "second prompt".to_string()),
            (
                "agent",
                "Visible before thoughtVisible after thought".to_string()
            ),
            ("thought", "Private thought".to_string()),
        ]
    );
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn acp_usage_is_published_in_the_authoritative_task_snapshot() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) = task_chat_fixture(&temp, "usage") else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });

    api.send(send_params(&task_id, "report usage"))
        .expect("send prompt");
    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive)
            .unwrap_or(false)
    });

    let snapshot = api
        .open_for_test(openaide_app_server_protocol::task::TaskOpenParams {
            task_id: task_id.clone(),
        })
        .expect("open completed task");
    let snapshot = serde_json::to_value(snapshot).expect("serialize task snapshot");
    assert_eq!(
        snapshot.get("contextUsage"),
        Some(&serde_json::json!({
            "usedTokens": 31_000,
            "capacityTokens": 258_400,
            "cost": {
                "amount": "0.42",
                "currency": "USD",
            },
            "lastTurn": {
                "totalTokens": 168_500,
                "inputTokens": 1_700,
                "outputTokens": 118,
                "reasoningTokens": 14,
                "cachedReadTokens": 166_700,
                "cachedWriteTokens": 86,
            },
        }))
    );
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn agent_media_prompt_capabilities_reach_the_task_snapshot() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) = task_chat_fixture(&temp, "media_input") else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });

    let snapshot = api
        .open_for_test(openaide_app_server_protocol::task::TaskOpenParams {
            task_id: task_id.clone(),
        })
        .expect("open prepared task");
    let snapshot = serde_json::to_value(snapshot).expect("serialize task snapshot");
    assert_eq!(
        snapshot.get("inputCapabilities"),
        Some(&serde_json::json!({"image": true, "audio": true})),
        "the Agent's image and audio prompt capabilities reach clients"
    );
    let stored = store.read_task(task_id.as_str()).expect("read task");
    assert!(
        stored.supports_image_input && stored.supports_audio_input,
        "both capabilities are stored with the Task"
    );
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn incomplete_acp_plan_is_published_in_the_authoritative_task_snapshot() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) = task_chat_fixture(&temp, "incomplete_plan") else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });

    api.send(send_params(&task_id, "report a plan"))
        .expect("send prompt");
    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive)
            .unwrap_or(false)
    });

    let snapshot = api
        .open_for_test(openaide_app_server_protocol::task::TaskOpenParams {
            task_id: task_id.clone(),
        })
        .expect("open completed task");
    let snapshot = serde_json::to_value(snapshot).expect("serialize task snapshot");
    assert_eq!(
        snapshot.get("currentPlan"),
        Some(&serde_json::json!({
            "entries": [
                {
                    "content": "Inspect the projection",
                    "priority": "high",
                    "status": "completed",
                },
                {
                    "content": "Persist the replacement snapshot",
                    "priority": "medium",
                    "status": "inProgress",
                },
                {
                    "content": "Render the plan",
                    "priority": "low",
                    "status": "pending",
                },
            ],
        }))
    );
    api.shutdown().expect("shutdown task runtime");
    drop(api);
    drop(store);

    let reopened = reopen_store_after_fixture_shutdown(temp.path().join("store"));
    let restored = crate::tasks::snapshot::build_snapshot(&reopened, task_id.as_str(), 100)
        .expect("restore durable task snapshot");
    assert_eq!(
        restored.current_plan.map(|plan| plan.entries),
        Some(vec![
            crate::protocol::model::AgentPlanEntry {
                content: "Inspect the projection".to_string(),
                priority: crate::protocol::model::AgentPlanPriority::High,
                status: crate::protocol::model::AgentPlanStatus::Completed,
            },
            crate::protocol::model::AgentPlanEntry {
                content: "Persist the replacement snapshot".to_string(),
                priority: crate::protocol::model::AgentPlanPriority::Medium,
                status: crate::protocol::model::AgentPlanStatus::InProgress,
            },
            crate::protocol::model::AgentPlanEntry {
                content: "Render the plan".to_string(),
                priority: crate::protocol::model::AgentPlanPriority::Low,
                status: crate::protocol::model::AgentPlanStatus::Pending,
            },
        ])
    );
}

#[test]
fn completed_acp_plan_moves_once_to_chat_and_later_completed_snapshots_replace_it() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) = task_chat_fixture(&temp, "completed_plan") else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });

    api.send(send_params(&task_id, "complete a plan"))
        .expect("send prompt");
    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive)
            .unwrap_or(false)
    });

    let snapshot = api
        .open_for_test(openaide_app_server_protocol::task::TaskOpenParams {
            task_id: task_id.clone(),
        })
        .expect("open completed task");
    let snapshot = serde_json::to_value(snapshot).expect("serialize task snapshot");
    assert_eq!(snapshot.get("currentPlan"), None);
    let completed_parts = snapshot["chat"]["items"]
        .as_array()
        .expect("chat items")
        .iter()
        .flat_map(|item| item["parts"].as_array().expect("chat item parts"))
        .filter(|part| part.get("kind") == Some(&serde_json::json!("completedPlan")))
        .collect::<Vec<_>>();
    assert_eq!(
        completed_parts,
        vec![&serde_json::json!({
            "kind": "completedPlan",
            "entries": [
                {
                    "content": "Inspect the projection",
                    "priority": "high",
                    "status": "completed",
                },
                {
                    "content": "Persist the final replacement",
                    "priority": "low",
                    "status": "completed",
                },
            ],
        })]
    );
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn empty_acp_plan_clears_the_current_plan_without_adding_chat() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) = task_chat_fixture(&temp, "cleared_plan") else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });

    api.send(send_params(&task_id, "clear the plan"))
        .expect("send prompt");
    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive)
            .unwrap_or(false)
    });

    let snapshot = api
        .open_for_test(openaide_app_server_protocol::task::TaskOpenParams {
            task_id: task_id.clone(),
        })
        .expect("open completed task");
    let snapshot = serde_json::to_value(snapshot).expect("serialize task snapshot");
    assert_eq!(snapshot.get("currentPlan"), None);
    assert!(snapshot["chat"]["items"]
        .as_array()
        .expect("chat items")
        .iter()
        .flat_map(|item| item["parts"].as_array().expect("chat item parts"))
        .all(|part| part.get("kind") != Some(&serde_json::json!("completedPlan"))));
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn replayed_acp_chunks_use_live_logical_message_grouping() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) = task_chat_fixture(&temp, "replay") else {
        return;
    };

    api.list_agent_sessions(AgentListSessionsParams {
        agent_id: AgentId::from("codex"),
        project_id: project_id_for_workspace(&workspace_root),
        cursor: None,
    })
    .expect("list replayable ACP session");
    let adopted = api
        .adopt_native_session(TaskAdoptNativeSessionParams {
            agent_id: AgentId::from("codex"),
            native_session_id: "task-chat-session".to_string(),
        })
        .expect("adopt replayed ACP session");
    let task_id = adopted.task.task_id;

    assert_eq!(
        logical_text_messages(&store, &task_id),
        [
            ("user", "Prior question".to_string()),
            ("agent", "First answer".to_string()),
            ("agent", "Final answer".to_string()),
            ("thought", "Work it out".to_string()),
        ]
    );
    assert!(adopted.chat.items.iter().any(|item| {
        matches!(
            item.parts.as_slice(),
            [MessagePart::Image { media_type, .. }] if media_type == "image/png"
        )
    }));
    let identities = store
        .read_messages(task_id.as_str())
        .expect("read replayed messages")
        .into_iter()
        .map(|stored| stored.chat.identity)
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(identities.len(), 5);
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn adopting_a_native_session_restores_its_replayed_subagents() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) = task_chat_fixture(&temp, "subagent_replay") else {
        return;
    };
    api.list_agent_sessions(AgentListSessionsParams {
        agent_id: AgentId::from("codex"),
        project_id: project_id_for_workspace(&workspace_root),
        cursor: None,
    })
    .expect("list replayable ACP session");

    let adopted = api
        .adopt_native_session(TaskAdoptNativeSessionParams {
            agent_id: AgentId::from("codex"),
            native_session_id: "task-chat-session".to_string(),
        })
        .expect("adopt replayed ACP session");
    let task_id = adopted.task.task_id;

    // The restore runs after the reply, so the child arrives once its outcome is recorded.
    let child = crate::test_sync::wait_for("the replayed child completes", || {
        store
            .subagent_record_by_native(task_id.as_str(), "child-1")
            .ok()
            .filter(|child| {
                child.status == crate::storage::subagents::SubagentStatusRecord::Completed
            })
    });
    assert_eq!(child.name, "Reviewer");
    let history = store
        .subagent_history(task_id.as_str(), &child.subagent_id)
        .expect("read the replayed child history");
    assert!(matches!(
        history
            .messages
            .iter()
            .map(|stored| &stored.chat.message)
            .collect::<Vec<_>>()
            .as_slice(),
        [
            NormalizedMessage::User { text, .. },
            NormalizedMessage::AgentMessage { .. },
        ] if text == "Review it"
    ));
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn adopting_a_native_session_open_elsewhere_returns_a_recoverable_conflict() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, _store, workspace_root)) = task_chat_fixture(&temp, "active_writer") else {
        return;
    };

    api.list_agent_sessions(AgentListSessionsParams {
        agent_id: AgentId::from("codex"),
        project_id: project_id_for_workspace(&workspace_root),
        cursor: None,
    })
    .expect("list externally owned ACP session");

    let error = api
        .adopt_native_session(TaskAdoptNativeSessionParams {
            agent_id: AgentId::from("codex"),
            native_session_id: "task-chat-session".to_string(),
        })
        .expect_err("an active writer cannot be adopted into this App Server");

    assert_eq!(
        error.code,
        openaide_app_server_protocol::errors::ProtocolErrorCode::Conflict
    );
    assert!(error.recoverable);
    assert_eq!(
        error.message,
        "Native Session is currently in use elsewhere"
    );
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn non_text_acp_output_is_visible_as_typed_chat_parts() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) = task_chat_fixture(&temp, "content_blocks") else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });
    api.send(send_params(&task_id, "show rich output"))
        .expect("send prompt");
    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive)
            .unwrap_or(false)
    });
    wait_until(|| {
        api.open_for_test(openaide_app_server_protocol::task::TaskOpenParams {
            task_id: task_id.clone(),
        })
        .map(|snapshot| {
            snapshot
                .chat
                .items
                .iter()
                .filter(|item| item.role == ChatRole::Agent)
                .count()
                == 6
        })
        .unwrap_or(false)
    });
    let completed = api
        .open_for_test(openaide_app_server_protocol::task::TaskOpenParams {
            task_id: task_id.clone(),
        })
        .expect("open completed task");
    // The Agent's image is stored once under its SHA-256; Chat names it (ADR-0075).
    const AGENT_IMAGE_ID: &str = "6105d6cc76af400325e94d588ce511be5bfdbb73b437dc51eca43917d7a43e3d";
    assert_eq!(
        store
            .read_chat_image(task_id.as_str(), AGENT_IMAGE_ID)
            .expect("read stored image"),
        Some(b"image".to_vec())
    );
    let agent_parts = completed
        .chat
        .items
        .iter()
        .filter(|item| item.role == ChatRole::Agent)
        .flat_map(|item| item.parts.iter())
        .map(|part| serde_json::to_value(part).expect("serialize Chat part"))
        .collect::<Vec<_>>();

    assert_eq!(
        agent_parts,
        vec![
            serde_json::json!({
                "kind": "image",
                "mediaType": "image/png",
                "imageId": AGENT_IMAGE_ID,
                "sizeBytes": 5,
                "uri": "memory://diagram.png"
            }),
            serde_json::json!({
                "kind": "resource",
                "uri": "memory://notes.txt",
                "mediaType": "text/plain",
                "text": "Embedded notes"
            }),
            serde_json::json!({
                "kind": "resource",
                "uri": "https://example.test/report.pdf",
                "name": "report.pdf",
                "title": "Report",
                "description": "Generated report",
                "mediaType": "application/pdf",
                "sizeBytes": 42
            }),
            serde_json::json!({
                "kind": "unsupported",
                "contentType": "audio",
                "mediaType": "audio/wav"
            }),
            serde_json::json!({
                "kind": "unsupported",
                "contentType": "embedded_binary_resource",
                "mediaType": "application/octet-stream",
                "uri": "memory://archive.bin"
            }),
            serde_json::json!({
                "kind": "unsupported",
                "contentType": "image",
                "mediaType": "text/html",
                "uri": "memory://not-an-image"
            }),
        ]
    );
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn steering_end_turn_makes_the_task_idle_when_primary_never_returns() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((api, store, workspace_root)) = task_chat_fixture(&temp, "steering_end_turn") else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });

    api.send(send_params(&task_id, "start primary work"))
        .expect("send primary prompt");
    // A Task is Active before its primary prompt reaches the Agent, and only
    // a prompt the Agent holds can be steered.
    // TODO: a Send in that window is accepted as steering and then dropped
    // with only a log line. Decide what the Task does with it, then cover it.
    wait_until(|| {
        visible_chat_rows(&store, &task_id)
            .iter()
            .any(|(_, text)| text == "Primary prompt received")
    });
    api.send(send_params(&task_id, "replace it with this"))
        .expect("send steering prompt");

    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive && task.active_turn_id.is_none())
            .unwrap_or(false)
    });
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn steering_keeps_task_active_when_primary_is_cancelled() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let gate_path = temp.path().join("steering-turn-release");
    let Some((api, store, workspace_root)) = task_chat_fixture_with_runtime(
        &temp,
        "steering_primary_cancelled",
        ServerRequestRuntime::new(),
        vec![(
            "OPENAIDE_TASK_CHAT_GATE".to_string(),
            gate_path.to_string_lossy().to_string(),
        )],
        None,
    ) else {
        return;
    };
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(&workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });

    api.send(send_params(&task_id, "start primary work"))
        .expect("send primary prompt");
    // A Task is Active before its primary prompt reaches the Agent, and only
    // a prompt the Agent holds can be steered.
    wait_until(|| {
        visible_chat_rows(&store, &task_id)
            .iter()
            .any(|(_, text)| text == "Primary prompt received")
    });
    api.send(send_params(&task_id, "redirect the work"))
        .expect("send steering prompt");

    wait_until(|| {
        visible_chat_rows(&store, &task_id)
            .iter()
            .any(|(_, text)| text == "Primary prompt superseded")
    });
    // The fixture answered the primary prompt as cancelled before this chunk and
    // holds the steering turn open until released.
    crate::test_sync::observe_absence();
    assert_eq!(
        store
            .read_task(task_id.as_str())
            .expect("read active task")
            .status,
        TaskStatus::Active,
        "primary cancellation must not settle an accepted steering turn"
    );
    fs::write(&gate_path, "").expect("release steering turn");

    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive && task.active_turn_id.is_none())
            .unwrap_or(false)
    });
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn background_command_keeps_the_task_working_until_its_followup_cycle_ends() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let gate_path = temp.path().join("background-command-release");
    let Some((api, store, workspace_root)) = task_chat_fixture_with_runtime(
        &temp,
        "background_followup",
        ServerRequestRuntime::new(),
        vec![(
            "OPENAIDE_TASK_CHAT_GATE".to_string(),
            gate_path.to_string_lossy().to_string(),
        )],
        None,
    ) else {
        return;
    };
    let task_id = ready_task(&api, &store, &workspace_root);

    api.send(send_params(&task_id, "build in the background"))
        .expect("send prompt");
    wait_until(|| {
        visible_chat_rows(&store, &task_id)
            .iter()
            .any(|(_, text)| text == "Build started")
    });
    // The fixture answered the prompt with end_turn right after this chunk and
    // keeps its background command running until released.
    crate::test_sync::observe_absence();
    let held = store.read_task(task_id.as_str()).expect("read held task");
    assert_eq!(
        held.status,
        TaskStatus::Active,
        "a live background command must keep its turn open"
    );
    assert!(held.active_turn_id.is_some());
    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.background_work.is_some())
            .unwrap_or(false)
    });
    let held = store.read_task(task_id.as_str()).expect("read held task");
    assert!(
        held.background_only(),
        "the held turn shows as background work"
    );
    assert_eq!(
        held.background_work
            .as_ref()
            .map(|work| work.commands.len()),
        Some(1),
        "its live command is listed"
    );
    assert!(held.unread, "the answered prompt is readable while held");
    assert!(
        held.attention.is_none(),
        "finished is raised only when the turn settles"
    );
    fs::write(&gate_path, "").expect("finish the background command");

    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive && task.active_turn_id.is_none())
            .unwrap_or(false)
    });
    assert!(
        visible_chat_rows(&store, &task_id)
            .iter()
            .any(|(_, text)| text == "Build finished"),
        "the follow-up cycle belongs to the held turn"
    );
    let settled = store
        .read_task(task_id.as_str())
        .expect("read settled task");
    assert!(settled.background_work.is_none());
    assert!(
        settled.attention.is_some(),
        "the settled turn raises finished"
    );
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn a_running_subagent_keeps_the_task_turn_until_its_followup_cycle_ends() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let gate_path = temp.path().join("subagent-release");
    let Some((api, store, workspace_root)) = task_chat_fixture_with_runtime(
        &temp,
        "subagent_followup",
        ServerRequestRuntime::new(),
        vec![(
            "OPENAIDE_TASK_CHAT_GATE".to_string(),
            gate_path.to_string_lossy().to_string(),
        )],
        None,
    ) else {
        return;
    };
    let task_id = ready_task(&api, &store, &workspace_root);

    api.send(send_params(&task_id, "survey the code"))
        .expect("send prompt");
    wait_until(|| {
        store
            .subagent_catalog(task_id.as_str())
            .is_ok_and(|catalog| !catalog.entries.is_empty())
    });
    // The fixture answered the prompt with end_turn and keeps its Subagent
    // running until released.
    crate::test_sync::observe_absence();
    let held = store.read_task(task_id.as_str()).expect("read held task");
    assert_eq!(
        held.status,
        TaskStatus::Active,
        "a running Subagent must keep its turn open"
    );
    assert!(held.background_only(), "the held turn shows as background");
    assert_eq!(
        held.background_work
            .as_ref()
            .map(|work| work.commands.len()),
        Some(0),
        "a Subagent is not listed as a command"
    );
    fs::write(&gate_path, "").expect("finish the Subagent");

    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive && task.active_turn_id.is_none())
            .unwrap_or(false)
    });
    assert!(
        visible_chat_rows(&store, &task_id)
            .iter()
            .any(|(_, text)| text == "Survey reviewed"),
        "the cycle the Subagent's result started belongs to the held turn"
    );
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn stop_ends_a_turn_held_by_a_background_command_and_stops_the_command() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let stop_marker = temp.path().join("background-command-stopped");
    let Some((api, store, workspace_root)) = task_chat_fixture_with_runtime(
        &temp,
        "background_stop",
        ServerRequestRuntime::new(),
        vec![(
            "OPENAIDE_TASK_CHAT_GATE".to_string(),
            stop_marker.to_string_lossy().to_string(),
        )],
        None,
    ) else {
        return;
    };
    let task_id = ready_task(&api, &store, &workspace_root);

    api.send(send_params(&task_id, "build in the background"))
        .expect("send prompt");
    wait_until(|| {
        visible_chat_rows(&store, &task_id)
            .iter()
            .any(|(_, text)| text == "Build started")
    });
    // The fixture answered the prompt with end_turn right after this chunk and
    // never finishes its background command.
    crate::test_sync::observe_absence();
    let held = store.read_task(task_id.as_str()).expect("read held task");
    assert_eq!(held.status, TaskStatus::Active);

    api.cancel_for_test(TaskCancelParams {
        task_id: task_id.clone(),
        turn_id: held.active_turn_id.map(TurnId::from),
    })
    .expect("stop the held turn");

    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive && task.active_turn_id.is_none())
            .unwrap_or(false)
    });
    assert_eq!(
        fs::read_to_string(&stop_marker).expect("the Agent received the stop request"),
        "build-1"
    );
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn stopping_the_only_background_command_finishes_the_turn_normally() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let stop_marker = temp.path().join("background-command-stopped");
    let Some((api, store, workspace_root)) = task_chat_fixture_with_runtime(
        &temp,
        "background_stop",
        ServerRequestRuntime::new(),
        vec![(
            "OPENAIDE_TASK_CHAT_GATE".to_string(),
            stop_marker.to_string_lossy().to_string(),
        )],
        None,
    ) else {
        return;
    };
    let task_id = ready_task(&api, &store, &workspace_root);

    api.send(send_params(&task_id, "build in the background"))
        .expect("send prompt");
    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.background_only())
            .unwrap_or(false)
    });
    let held = store.read_task(task_id.as_str()).expect("read held task");
    let command = held.background_work.expect("background work").commands[0].clone();
    assert_eq!(command.description, "npm run build");
    assert!(command.can_stop);

    api.stop_background_command_for_test(
        openaide_app_server_protocol::task::TaskStopBackgroundCommandParams {
            task_id: task_id.clone(),
            command_id: command.command_id,
        },
    )
    .expect("stop the background command");

    // Nothing holds the turn any more: it ends as a finished turn, not a Stop.
    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive && task.active_turn_id.is_none())
            .unwrap_or(false)
    });
    let settled = store
        .read_task(task_id.as_str())
        .expect("read settled task");
    assert!(settled.background_work.is_none());
    assert!(
        settled.attention.is_some(),
        "a turn that ran out of background work raises finished"
    );
    assert_eq!(
        fs::read_to_string(&stop_marker).expect("the Agent received the stop request"),
        "build-1"
    );
    api.shutdown().expect("shutdown task runtime");
}

#[test]
fn stopping_a_subagent_cancels_its_child_session_and_reports_cancelled() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let stop_marker = temp.path().join("subagent-stopped");
    let Some((api, store, workspace_root)) = task_chat_fixture_with_runtime(
        &temp,
        "subagent_stop",
        ServerRequestRuntime::new(),
        vec![(
            "OPENAIDE_TASK_CHAT_GATE".to_string(),
            stop_marker.to_string_lossy().to_string(),
        )],
        None,
    ) else {
        return;
    };
    let task_id = ready_task(&api, &store, &workspace_root);
    api.send(send_params(&task_id, "survey the code"))
        .expect("send prompt");
    let subagent = |store: &Store| {
        store
            .subagent_catalog(task_id.as_str())
            .ok()
            .and_then(|catalog| catalog.entries.into_iter().next())
    };
    // The prompt was answered; the running Subagent alone holds the turn.
    wait_until(|| {
        subagent(&store).is_some()
            && store
                .read_task(task_id.as_str())
                .map(|task| task.background_only())
                .unwrap_or(false)
    });
    let running = subagent(&store).expect("announced Subagent");
    assert_eq!(running.status, SubagentStatusRecord::Running);
    assert!(running.capabilities.cancel);

    let stop = |subagent_id: &str| {
        api.stop_subagent_for_test(openaide_app_server_protocol::task::TaskStopSubagentParams {
            task_id: task_id.clone(),
            subagent_id: SubagentId::from(subagent_id),
        })
    };
    let missing = stop("missing").expect_err("an unknown Subagent cannot be stopped");
    assert_eq!(missing.code, ProtocolErrorCode::NotFound);
    stop(&running.subagent_id).expect("stop the Subagent");

    wait_until(|| {
        subagent(&store).is_some_and(|record| record.status == SubagentStatusRecord::Cancelled)
    });
    assert_eq!(
        fs::read_to_string(&stop_marker).expect("the Agent received the child cancel"),
        "child-1"
    );
    let stopped = stop(&running.subagent_id).expect_err("a stopped Subagent is not running");
    assert_eq!(stopped.code, ProtocolErrorCode::Conflict);
    api.shutdown().expect("shutdown task runtime");
}

/// Creates a Task and waits until it can accept its first prompt.
fn ready_task(api: &TaskProductApi, store: &Store, workspace_root: &str) -> TaskId {
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id_for_workspace(workspace_root),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });
    task_id
}

#[test]
fn agent_bookkeeping_on_idle_close_is_not_reported_as_an_external_change() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let activity_path = temp.path().join("native-activity");
    // The idle window must exceed the catalog comparison tolerance, so the Agent's
    // close-time write lands well after the last local history write.
    let Some((api, store, workspace_root)) = task_chat_fixture_with_runtime(
        &temp,
        "message_ids",
        ServerRequestRuntime::new(),
        vec![(
            "OPENAIDE_TASK_CHAT_ACTIVITY_FILE".to_string(),
            activity_path.to_string_lossy().to_string(),
        )],
        // timing: contract — the catalog compares activity with a tolerance this exceeds.
        Some(Duration::from_millis(5_500)),
    ) else {
        return;
    };
    let project_id = project_id_for_workspace(&workspace_root);
    let created = api
        .create_for_test(TaskAcquireParams {
            project_id: project_id.clone(),
            agent_id: AgentId::from("codex"),
            workspace_root: None,
        })
        .expect("create task");
    let task_id = created.task.task_id;
    wait_until(|| {
        matches!(
            store
                .read_task(task_id.as_str())
                .map(|task| task.preparation),
            Ok(TaskPreparationRecord::Ready)
        )
    });
    api.send(send_params(&task_id, "respond twice"))
        .expect("send prompt");
    wait_until(|| {
        store
            .read_task(task_id.as_str())
            .map(|task| task.status == TaskStatus::Inactive)
            .unwrap_or(false)
    });
    let activity_before_close = store.read_task(task_id.as_str()).unwrap().last_activity;
    let list_sessions = || {
        api.list_agent_sessions(AgentListSessionsParams {
            agent_id: AgentId::from("codex"),
            project_id: project_id.clone(),
            cursor: None,
        })
        .expect("list Native Sessions");
    };

    // The fixture writes its timestamp while handling the idle session/close.
    crate::test_sync::wait_until("idle close never happened", || activity_path.exists());
    list_sessions();

    let task = store.read_task(task_id.as_str()).unwrap();
    assert_eq!(task.native_session_reload_requirement, None);
    assert_eq!(task.last_activity, activity_before_close);

    // Activity that no App Server operation explains is still an external change.
    let external_activity =
        (crate::time::activity_millis(&crate::time::now_string()).unwrap() + 60_000).to_string();
    fs::write(&activity_path, &external_activity).expect("external activity");
    list_sessions();

    let task = store.read_task(task_id.as_str()).unwrap();
    assert_eq!(
        task.native_session_reload_requirement
            .map(|requirement| requirement.observed_activity_at),
        Some(external_activity.clone())
    );
    assert_eq!(task.last_activity, external_activity);
    api.shutdown().expect("shutdown task runtime");
}

fn task_chat_fixture(
    temp: &tempfile::TempDir,
    mode: &str,
) -> Option<(TaskProductApi, Store, String)> {
    task_chat_fixture_with_requests(temp, mode, ServerRequestRuntime::new())
}

fn task_chat_fixture_with_requests(
    temp: &tempfile::TempDir,
    mode: &str,
    server_requests: ServerRequestRuntime,
) -> Option<(TaskProductApi, Store, String)> {
    task_chat_fixture_with_runtime(temp, mode, server_requests, Vec::new(), None)
}

fn task_chat_fixture_with_runtime(
    temp: &tempfile::TempDir,
    mode: &str,
    server_requests: ServerRequestRuntime,
    extra_env: Vec<(String, String)>,
    session_idle_timeout: Option<Duration>,
) -> Option<(TaskProductApi, Store, String)> {
    if Command::new("python3").arg("--version").output().is_err() {
        return None;
    }
    let script_path = temp.path().join("task_chat_agent.py");
    fs::write(&script_path, task_chat_agent_script()).expect("fixture agent script");
    let workspace = temp.path().join("workspace");
    fs::create_dir_all(&workspace).expect("workspace dir");
    let workspace_root = workspace.to_string_lossy().to_string();
    let config = AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "python3".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        env: std::iter::once(("OPENAIDE_TASK_CHAT_MODE".to_string(), mode.to_string()))
            .chain(extra_env)
            .collect(),
        secret_env: Vec::new(),
    };
    let runtime = AcpAgentRuntime::new(config.clone());
    let runtime = match session_idle_timeout {
        Some(timeout) => runtime.with_session_idle_timeout(timeout),
        None => runtime,
    };
    let store = Store::open(temp.path().join("store")).expect("store");
    let projects = ConfiguredProjectRoots::from_workspace_roots([workspace_root.clone()]);
    let api = TaskProductApi::new_with_server_requests(
        store.clone(),
        Arc::new(StorageProjectResolver::new_with_configured_roots(
            store.clone(),
            projects,
        )),
        AgentRegistry::codex(config),
        Arc::new(runtime),
        TaskUpdateNotifier::disabled(),
        server_requests,
    )
    .expect("task product api");
    Some((api, store, workspace_root))
}

fn send_params(task_id: &TaskId, text: &str) -> TaskSendParams {
    TaskSendParams {
        task_id: task_id.clone(),
        queue_selection: None,
        message: ComposerMessage {
            text: Some(text.to_string()),
            images: Vec::new(),
            attachments: Vec::new(),
        },
    }
}

fn agent_text_items(items: &[ChatItem]) -> Vec<(String, String, ChatItemStatus)> {
    items
        .iter()
        .filter(|item| item.role == ChatRole::Agent)
        .filter_map(|item| match item.parts.first() {
            Some(MessagePart::Text { text }) => Some((
                item.message_id.as_str().to_string(),
                text.clone(),
                item.status,
            )),
            _ => None,
        })
        .collect()
}

fn logical_text_messages(store: &Store, task_id: &TaskId) -> Vec<(&'static str, String)> {
    store
        .read_messages(task_id.as_str())
        .expect("read task messages")
        .into_iter()
        .filter_map(|stored| match stored.chat.message {
            NormalizedMessage::User { text, .. } => Some(("user", text)),
            NormalizedMessage::AgentMessage { role, parts, .. } => {
                parts.into_iter().find_map(|part| match part {
                    AgentMessagePart::Text { text } => Some((
                        match role {
                            AgentMessageRole::Agent => "agent",
                            AgentMessageRole::Thought => "thought",
                        },
                        text,
                    )),
                    _ => None,
                })
            }
            _ => None,
        })
        .collect()
}

fn visible_chat_rows(store: &Store, task_id: &TaskId) -> Vec<(&'static str, String)> {
    store
        .read_messages(task_id.as_str())
        .expect("read task messages")
        .into_iter()
        .filter_map(|stored| match stored.chat.message {
            NormalizedMessage::User { text, .. } => Some(("user", text)),
            NormalizedMessage::AgentMessage { role, parts, .. } => {
                parts.into_iter().find_map(|part| match part {
                    AgentMessagePart::Text { text } => Some((
                        match role {
                            AgentMessageRole::Agent => "agent",
                            AgentMessageRole::Thought => "thought",
                        },
                        text,
                    )),
                    _ => None,
                })
            }
            NormalizedMessage::Activity { title, .. } if title != "Working" => {
                Some(("activity", title))
            }
            _ => None,
        })
        .collect()
}

fn interruptions(store: &Store, task_id: &TaskId) -> Vec<String> {
    store
        .read_messages(task_id.as_str())
        .expect("read task messages")
        .into_iter()
        .filter_map(|stored| match stored.chat.message {
            NormalizedMessage::Interruption { message, .. } => Some(message),
            _ => None,
        })
        .collect()
}

fn auto_allow_permission(server_requests: &ServerRequestRuntime, task_id: &str) {
    let task_id = TaskId::from(task_id);
    let request = crate::test_sync::wait_for("a permission request", || {
        server_requests
            .pending_for_task(&task_id)
            .into_iter()
            .next()
    });
    assert!(matches!(
        server_requests.handle_response(
            AttachmentOwner::test_client_instance_id(),
            request.request_id.clone(),
            ServerRequestAnswer::Result(serde_json::json!({ "optionId": "allow-once" })),
            AppServerTime(1),
        ),
        crate::server_requests::ResponseOutcome::Accepted { .. }
    ));
}

#[track_caller]
fn wait_until(predicate: impl FnMut() -> bool) {
    crate::test_sync::wait_until("predicate", predicate);
}

fn reopen_store_after_fixture_shutdown(root: std::path::PathBuf) -> Store {
    // Detached ACP fixture teardown releases its last Store clone asynchronously.
    crate::test_sync::wait_for("the Store lock to be released", || {
        match Store::open(root.clone()) {
            Ok(store) => Some(store),
            Err(StoreOpenError::LockedByLiveServer) => None,
            Err(error) => panic!("reopen store after fixture shutdown: {error}"),
        }
    })
}

fn task_chat_agent_script() -> &'static str {
    r#"import json
import os
import sys
import time

mode = os.environ.get("OPENAIDE_TASK_CHAT_MODE", "message_ids")
activity_file = os.environ.get("OPENAIDE_TASK_CHAT_ACTIVITY_FILE")
gate_file = os.environ.get("OPENAIDE_TASK_CHAT_GATE")

def await_release():
    # The test orders the fixture with a release file instead of a delay.
    while not os.path.exists(gate_file):
        time.sleep(0.01)  # timing: poll
session_id = "task-chat-session"
prompt_count = 0
pending_primary_id = None
pending_prompt_id = None
permission_rpc_id = "permission-1"
unhandled_rpc_id = "unhandled-1"

def write(message):
    sys.stdout.write(json.dumps(message) + "\n")
    sys.stdout.flush()

def respond(message, result):
    write({"jsonrpc": "2.0", "id": message.get("id"), "result": result})

def agent_state(state):
    write({
        "jsonrpc": "2.0",
        "method": "_session/state_changed",
        "params": {"sessionId": session_id, "state": state},
    })

def update_raw(update):
    write({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {"sessionId": session_id, "update": update},
    })

def update_chunk(kind, text, message_id, phase=None):
    payload = {
        "sessionUpdate": kind,
        "content": {"type": "text", "text": text},
    }
    if message_id is not None:
        payload["messageId"] = message_id
    if phase is not None:
        payload["_meta"] = {"codex": {"phase": phase}}
    write({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {
            "sessionId": session_id,
            "update": payload,
        },
    })

def update_content(content, message_id):
    write({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {
            "sessionId": session_id,
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "messageId": message_id,
                "content": content,
            },
        },
    })

def update_usage():
    write({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {
            "sessionId": session_id,
            "update": {
                "sessionUpdate": "usage_update",
                "used": 31000,
                "size": 258400,
                "cost": {"amount": 0.42, "currency": "USD"},
            },
        },
    })

def update_plan(entries):
    write({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {
            "sessionId": session_id,
            "update": {
                "sessionUpdate": "plan",
                "entries": entries,
            },
        },
    })

for line in sys.stdin:
    message = json.loads(line)
    if message.get("id") == unhandled_rpc_id:
        code = message.get("error", {}).get("code")
        update_chunk("agent_message_chunk", f"Extension request answered {code}", "unhandled")
        respond({"id": pending_prompt_id}, {"stopReason": "end_turn"})
        pending_prompt_id = None
        continue
    if message.get("id") == permission_rpc_id:
        if pending_prompt_id is not None:
            update_chunk("agent_message_chunk", "After the edit.", None)
            respond({"id": pending_prompt_id}, {"stopReason": "end_turn"})
            pending_prompt_id = None
        continue
    method = message.get("method")
    if method == "initialize":
        capabilities = {
            "loadSession": True,
            "sessionCapabilities": {"close": {}, "list": {}},
        }
        if mode == "media_input":
            capabilities["promptCapabilities"] = {"image": True, "audio": True}
        respond(message, {
            "protocolVersion": 1,
            "agentCapabilities": capabilities,
            "authMethods": [],
        })
    elif method == "session/new":
        respond(message, {"sessionId": session_id})
    elif method == "session/list":
        cwd = message.get("params", {}).get("cwd") or os.getcwd()
        listed = {"sessionId": session_id, "cwd": cwd, "title": "Task chat session"}
        if activity_file and os.path.exists(activity_file):
            with open(activity_file) as handle:
                listed["updatedAt"] = handle.read().strip()
        respond(message, {"sessions": [listed]})
    elif method == "session/load":
        if mode == "active_writer":
            write({
                "jsonrpc": "2.0",
                "id": message.get("id"),
                "error": {
                    "code": -32603,
                    "message": "Internal error: {\"details\":\"thread active-writer-fixture already has an active writer\"}",
                },
            })
            continue
        if mode == "replay":
            update_chunk("user_message_chunk", "Prior ", "33333333-3333-4333-8333-333333333333")
            update_chunk("user_message_chunk", "question", "33333333-3333-4333-8333-333333333333")
            update_chunk("agent_message_chunk", "First ", "44444444-4444-4444-8444-444444444444")
            update_chunk("agent_message_chunk", "answer", "44444444-4444-4444-8444-444444444444")
            update_chunk("agent_message_chunk", "Final ", "55555555-5555-4555-8555-555555555555")
            update_chunk("agent_message_chunk", "answer", "55555555-5555-4555-8555-555555555555")
            update_chunk("agent_thought_chunk", "Work ", "66666666-6666-4666-8666-666666666666")
            update_chunk("agent_thought_chunk", "it out", "66666666-6666-4666-8666-666666666666")
            update_content({"type": "image", "mimeType": "image/png", "data": "aW1hZ2U="}, "replayed-image")
        if mode == "subagent_replay":
            update_raw({"sessionUpdate": "subagent_update", "sessionId": "child-1", "title": "Reviewer", "state": {"state": "running"}})
            write({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "child-1", "update": {
                "sessionUpdate": "session_message", "messageId": "child-1-prompt", "senderSessionId": session_id, "recipientSessionId": "child-1",
                "content": [{"type": "text", "text": "Review it"}],
            }}})
            write({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "child-1", "update": {
                "sessionUpdate": "agent_message_chunk", "messageId": "child-1-reply", "content": {"type": "text", "text": "Looks good"},
            }}})
            update_raw({"sessionUpdate": "subagent_update", "sessionId": "child-1", "state": {"state": "idle", "stopReason": "end_turn"}})
        respond(message, {"configOptions": []})
    elif method == "session/prompt":
        prompt_count += 1
        if mode == "prompt_error":
            write({"jsonrpc": "2.0", "id": message.get("id"), "error": {
                "code": -32603, "message": "Internal error",
                "data": {"message": f"Usage limit reached ({prompt_count})."},
            }})
            continue
        if mode == "unhandled_session_request":
            # A session-scoped request no OpenAIDE handler serves; the turn ends once it is answered.
            pending_prompt_id = message.get("id")
            write({"jsonrpc": "2.0", "id": unhandled_rpc_id, "method": "_vendor/ask",
                   "params": {"sessionId": session_id}})
            continue
        if mode == "anonymous_steering_boundary":
            update_chunk("agent_message_chunk", f"Answer {prompt_count}", None)
            if prompt_count == 1:
                pending_primary_id = message.get("id")
                continue
            respond(message, {"stopReason": "end_turn"})
            continue
        if mode in ("steering_end_turn", "steering_primary_cancelled") and prompt_count == 1:
            # Tells the test that the primary prompt is the Agent's active one.
            update_chunk("agent_message_chunk", "Primary prompt received", "primary")
            pending_primary_id = message.get("id")
            continue
        if mode == "steering_primary_cancelled" and prompt_count == 2:
            respond({"id": pending_primary_id}, {"stopReason": "cancelled"})
            pending_primary_id = None
            update_chunk("agent_message_chunk", "Primary prompt superseded", "superseded")
            await_release()
            respond(message, {"stopReason": "end_turn"})
            continue
        if mode in ("background_followup", "background_stop"):
            agent_state("running")
            update_chunk("agent_message_chunk", "Build started", "started")
            update_raw({"sessionUpdate": "async_task_spawned", "asyncTaskId": "build-1", "name": "npm run build", "canStop": True})
            respond(message, {"stopReason": "end_turn"})
            agent_state("idle")
            if mode == "background_followup":
                await_release()
                update_raw({"sessionUpdate": "async_task_state_update", "asyncTaskId": "build-1", "state": "completed"})
                agent_state("running")
                update_chunk("agent_message_chunk", "Build finished", "finished")
                agent_state("idle")
            continue
        if mode == "subagent_followup":
            # A backgrounded Subagent outlives the prompt; its result wakes the
            # Main Agent after the response, in a cycle no prompt started.
            agent_state("running")
            update_chunk("agent_message_chunk", "Survey delegated", "delegated")
            update_raw({"sessionUpdate": "subagent_update", "sessionId": "child-1", "title": "general-purpose", "state": {"state": "running"}})
            respond(message, {"stopReason": "end_turn"})
            agent_state("idle")
            await_release()
            update_raw({"sessionUpdate": "subagent_update", "sessionId": "child-1", "state": {"state": "idle", "stopReason": "end_turn"}})
            agent_state("running")
            update_chunk("agent_message_chunk", "Survey reviewed", "reviewed")
            agent_state("idle")
            continue
        if mode == "subagent_stop":
            # The Subagent outlives the prompt, as a backgrounded one does.
            update_raw({"sessionUpdate": "subagent_update", "sessionId": "child-1", "title": "general-purpose", "description": "Survey the code", "capabilities": {"cancel": {}}, "state": {"state": "running"}})
            respond(message, {"stopReason": "end_turn"})
            continue
        if mode == "content_blocks":
            update_content({"type": "image", "mimeType": "image/png", "data": "aW1hZ2U=", "uri": "memory://diagram.png"}, "content-image")
            update_content({"type": "resource", "resource": {"uri": "memory://notes.txt", "mimeType": "text/plain", "text": "Embedded notes"}}, "content-text-resource")
            update_content({"type": "resource_link", "uri": "https://example.test/report.pdf", "name": "report.pdf", "title": "Report", "description": "Generated report", "mimeType": "application/pdf", "size": 42}, "content-resource-link")
            update_content({"type": "audio", "mimeType": "audio/wav", "data": "YXVkaW8="}, "content-audio")
            update_content({"type": "resource", "resource": {"uri": "memory://archive.bin", "mimeType": "application/octet-stream", "blob": "YmluYXJ5"}}, "content-binary-resource")
            update_content({"type": "image", "mimeType": "text/html", "data": "PGh0bWw+", "uri": "memory://not-an-image"}, "content-invalid-image")
        elif mode == "incomplete_plan":
            update_plan([
                {"content": "Old step that must disappear", "priority": "medium", "status": "pending"},
            ])
            update_plan([
                {"content": "Inspect the projection", "priority": "high", "status": "completed"},
                {"content": "Persist the replacement snapshot", "priority": "medium", "status": "in_progress"},
                {"content": "Render the plan", "priority": "low", "status": "pending"},
            ])
        elif mode == "completed_plan":
            update_plan([
                {"content": "Inspect the projection", "priority": "high", "status": "in_progress"},
                {"content": "Persist the replacement snapshot", "priority": "medium", "status": "pending"},
                {"content": "Remove this step", "priority": "low", "status": "pending"},
            ])
            update_plan([
                {"content": "Inspect the projection", "priority": "high", "status": "completed"},
                {"content": "Persist the replacement snapshot", "priority": "medium", "status": "completed"},
            ])
            update_plan([
                {"content": "Inspect the projection", "priority": "high", "status": "completed"},
                {"content": "Persist the final replacement", "priority": "low", "status": "completed"},
            ])
        elif mode == "cleared_plan":
            update_plan([
                {"content": "Temporary step", "priority": "medium", "status": "in_progress"},
            ])
            update_plan([])
        elif mode == "shared_message_id_across_channels":
            message_id = f"shared-message-{prompt_count}"
            update_chunk("agent_message_chunk", "Visible before thought", message_id)
            update_chunk("agent_thought_chunk", "Private thought", message_id)
            update_chunk("agent_message_chunk", "Visible after thought", message_id)
        elif mode == "anonymous_across_user_boundary":
            update_chunk("agent_message_chunk", f"Answer {prompt_count}", None)
        elif mode == "anonymous_permission_burst":
            for token in [
                "Setting", " `", "approval", "Mode", "`",
                " to ", "`", "unrestricted", "`.",
            ]:
                update_chunk("agent_message_chunk", token, None)
            write({
                "jsonrpc": "2.0",
                "id": permission_rpc_id,
                "method": "session/request_permission",
                "params": {
                    "sessionId": session_id,
                    "toolCall": {
                        "toolCallId": "edit-1",
                        "title": "Edit File",
                        "kind": "edit",
                        "status": "pending",
                    },
                    "options": [{
                        "optionId": "allow-once",
                        "name": "Allow once",
                        "kind": "allow_once",
                    }],
                },
            })
            pending_prompt_id = message.get("id")
            continue
        else:
            update_chunk("agent_message_chunk", "Commentary ", "11111111-1111-4111-8111-111111111111", "commentary")
            update_chunk("agent_message_chunk", "message", "11111111-1111-4111-8111-111111111111", "commentary")
            update_chunk("agent_message_chunk", "Final ", "22222222-2222-4222-8222-222222222222", "final_answer")
            update_chunk("agent_message_chunk", "message", "22222222-2222-4222-8222-222222222222", "final_answer")
        if mode == "usage":
            update_usage()
            respond(message, {
                "stopReason": "end_turn",
                "usage": {
                    "totalTokens": 168500,
                    "inputTokens": 1700,
                    "outputTokens": 118,
                    "thoughtTokens": 14,
                    "cachedReadTokens": 166700,
                    "cachedWriteTokens": 86,
                },
            })
        else:
            respond(message, {"stopReason": "end_turn"})
    elif method == "_session/async_task/stop":
        # Tells the test that Stop reached the background command.
        with open(gate_file, "w") as handle:
            handle.write(message.get("params", {}).get("asyncTaskId", ""))
        respond(message, {"stopped": True})
        update_raw({"sessionUpdate": "async_task_state_update", "asyncTaskId": message.get("params", {}).get("asyncTaskId", ""), "state": "stopped"})
        # The adapter acknowledges the stop in Chat and repeats its state.
        update_chunk("agent_message_chunk", "Task stopped by user", None)
        agent_state("idle")
    elif method == "session/cancel":
        cancelled = message.get("params", {}).get("sessionId", "")
        if cancelled != session_id:
            # Tells the test that Stop reached the child session.
            with open(gate_file, "w") as handle:
                handle.write(cancelled)
            update_raw({"sessionUpdate": "subagent_update", "sessionId": cancelled, "state": {"state": "idle", "stopReason": "cancelled"}})
    elif method == "session/close":
        if pending_primary_id is not None:
            respond({"id": pending_primary_id}, {"stopReason": "end_turn"})
        if activity_file:
            # Real Agents flush session bookkeeping while closing, which advances the
            # listed timestamp without adding history. Stay alive so the following
            # session/list observes that write.
            with open(activity_file, "w") as handle:
                handle.write(str(int(time.time() * 1000)))
            respond(message, {})
            continue
        respond(message, {})
        break
"#
}
