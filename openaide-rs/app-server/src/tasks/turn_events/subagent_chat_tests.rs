//! A Subagent's Chat is written by the same handler as the Task's: its Tools
//! carry artifacts, its plans complete into rows, and its text runs split.

use serde_json::Value;

use crate::agent::events::{
    AgentEvent, AgentTerminalAppend, AgentToolCall, AgentToolCallStatus, AgentToolUpdate,
};
use crate::agent::AgentSessionEventSink;
use crate::protocol::model::{
    ActivityToolDetails, ActivityToolOutput, AgentMessagePart, AgentMessageRole, AgentPlan,
    AgentPlanEntry, AgentPlanPriority, AgentPlanStatus, ToolPermissionDecision,
    ToolPermissionOutcome,
};

use super::released_subagent_tests::{publishing_sink, released_spawn};
use super::TaskSessionEventSink;

fn spawned() -> (
    tempfile::TempDir,
    crate::storage::Store,
    TaskSessionEventSink,
    String,
) {
    let (dir, store, _updates, sink) = publishing_sink();
    sink.subagent_spawned(released_spawn("general-purpose", None, true))
        .unwrap();
    let subagent_id = store
        .subagent_record_by_native("task_1", "child_1")
        .unwrap()
        .subagent_id;
    // The receiver is dropped: publication then has no listener, which the
    // writes tolerate.
    (dir, store, sink, subagent_id)
}

fn update(sink: &TaskSessionEventSink, event: AgentEvent) {
    sink.subagent_session_update("child_1", event).unwrap();
}

fn execute_tool(output: &str) -> AgentToolCall {
    AgentToolCall {
        tool_call_id: "call_1".to_string(),
        scope_id: None,
        title: "Run tests".to_string(),
        kind: "execute".to_string(),
        status: AgentToolCallStatus::InProgress,
        presentation: None,
        description: None,
        input_summary: Some("cargo test".to_string()),
        output_preview: Some(output.to_string()),
        details: Some(Box::new(ActivityToolDetails {
            locations: Vec::new(),
            content: Vec::new(),
            input: None,
            output: Some(ActivityToolOutput {
                stdout: Some(output.to_string()),
                stderr: None,
                formatted_output: None,
                aggregated_output: None,
                exit_code: None,
                success: None,
                fields: Vec::new(),
            }),
        })),
    }
}

/// Every message of the history as JSON, to inspect rows without matching
/// every variant.
fn rows(store: &crate::storage::Store, subagent_id: &str) -> Vec<Value> {
    store
        .subagent_history("task_1", subagent_id)
        .unwrap()
        .messages
        .iter()
        .map(|stored| serde_json::to_value(&stored.chat.message).unwrap())
        .collect()
}

fn tool_steps(rows: &[Value]) -> Vec<Value> {
    rows.iter()
        .flat_map(|row| row["steps"].as_array().cloned().unwrap_or_default())
        .filter(|step| step["kind"] == "tool")
        .collect()
}

fn wait_for_tool(store: &crate::storage::Store, subagent_id: &str) -> Value {
    let mut found = None;
    crate::test_sync::wait_until("the Subagent Tool row", || {
        found = tool_steps(&rows(store, subagent_id)).into_iter().next();
        found.is_some()
    });
    found.unwrap()
}

#[test]
fn a_subagent_tool_keeps_its_details_as_a_task_artifact() {
    let (_dir, store, sink, subagent_id) = spawned();
    update(&sink, AgentEvent::ToolCall(execute_tool("first")));

    let step = wait_for_tool(&store, &subagent_id);
    assert!(step.get("details").is_none(), "no inline details: {step}");
    let artifact_id = step["detailArtifactId"]
        .as_str()
        .or_else(|| step["detail_artifact_id"].as_str())
        .expect("artifact id")
        .to_string();
    let details = store.read_tool_artifact("task_1", &artifact_id).unwrap();
    assert_eq!(details.output.unwrap().stdout.as_deref(), Some("first"));
}

#[test]
fn subagent_terminal_output_is_stored_with_the_tool() {
    let (_dir, store, sink, subagent_id) = spawned();
    update(&sink, AgentEvent::ToolCall(execute_tool("")));
    update(
        &sink,
        AgentEvent::ToolUpdate(AgentToolUpdate {
            summary: None,
            terminal_appends: vec![AgentTerminalAppend {
                tool_call_id: "call_1".to_string(),
                terminal_id: "terminal_1".to_string(),
                data: "running".to_string(),
            }],
        }),
    );

    let step = wait_for_tool(&store, &subagent_id);
    let artifact_id = step["detailArtifactId"]
        .as_str()
        .or_else(|| step["detail_artifact_id"].as_str())
        .unwrap()
        .to_string();
    crate::test_sync::wait_until("the terminal output", || {
        store
            .read_tool_artifact_since("task_1", &artifact_id, None)
            .map(|(projection, _)| {
                projection
                    .terminal_outputs
                    .get("terminal_1")
                    .map(String::as_str)
                    == Some("running")
            })
            .unwrap_or(false)
    });
}

#[test]
fn a_permission_outcome_survives_a_later_subagent_tool_update() {
    let (_dir, store, sink, subagent_id) = spawned();
    update(&sink, AgentEvent::ToolCall(execute_tool("first")));
    wait_for_tool(&store, &subagent_id);
    store
        .record_subagent_permission_outcome(
            "task_1",
            "child_1",
            "call_1",
            ToolPermissionOutcome {
                request_id: "request_1".to_string(),
                decision: ToolPermissionDecision::Approved,
                option_id: None,
                option_label: None,
                resolved_at: "2026-01-01T00:00:00Z".to_string(),
            },
        )
        .unwrap();

    let mut later = execute_tool("second");
    later.status = AgentToolCallStatus::Completed;
    update(&sink, AgentEvent::ToolCall(later));

    crate::test_sync::wait_until("the later Tool update", || {
        let steps = tool_steps(&rows(&store, &subagent_id));
        steps[0]["status"] == "completed"
    });
    let step = tool_steps(&rows(&store, &subagent_id)).remove(0);
    let outcomes = step["permissionOutcomes"]
        .as_array()
        .or_else(|| step["permission_outcomes"].as_array())
        .expect("outcomes");
    assert_eq!(outcomes.len(), 1, "the decision is kept: {step}");
}

#[test]
fn a_completed_subagent_plan_becomes_a_row() {
    let (_dir, store, sink, subagent_id) = spawned();
    let entry = |status| AgentPlanEntry {
        content: "Run the suite".to_string(),
        priority: AgentPlanPriority::High,
        status,
    };
    update(
        &sink,
        AgentEvent::Plan(AgentPlan {
            entries: vec![entry(AgentPlanStatus::InProgress)],
        }),
    );
    update(
        &sink,
        AgentEvent::Plan(AgentPlan {
            entries: vec![entry(AgentPlanStatus::Completed)],
        }),
    );
    update(
        &sink,
        AgentEvent::Plan(AgentPlan {
            entries: Vec::new(),
        }),
    );

    crate::test_sync::wait_until("the completed plan row", || {
        rows(&store, &subagent_id)
            .iter()
            .any(|row| row["role"] == "completed_plan" || row["kind"] == "completed_plan")
    });
}

#[test]
fn subagent_text_around_a_tool_is_two_runs() {
    let (_dir, store, sink, subagent_id) = spawned();
    let text = |text: &str| AgentEvent::MessageChunk {
        role: AgentMessageRole::Agent,
        part: AgentMessagePart::Text {
            text: text.to_string(),
        },
        source_message_id: None,
    };
    update(&sink, text("before "));
    update(&sink, text("tool"));
    update(&sink, AgentEvent::ToolCall(execute_tool("out")));
    update(&sink, text("after"));

    crate::test_sync::wait_until("the second text run", || {
        let json = serde_json::to_string(&rows(&store, &subagent_id)).unwrap();
        json.contains("after") && json.contains("before tool")
    });
    let json = serde_json::to_string(&rows(&store, &subagent_id)).unwrap();
    assert!(
        !json.contains("before toolafter") && !json.contains("after before"),
        "the runs stay apart: {json}"
    );
}
