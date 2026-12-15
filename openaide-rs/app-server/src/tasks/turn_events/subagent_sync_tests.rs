//! How a Subagent's Tool artifacts reach subscribers, and what they do to the Task's own Chat
//! version (ADR-0086): a Subagent's Tool detail is published like the Task's, and the
//! artifact-only Task frame that commits it moves the Task's Chat version without a Chat
//! change, which a Task subscriber must never mistake for a gap.

use std::sync::mpsc::TryRecvError;

use openaide_app_server_protocol::events::{TaskChatChange, ToolDetailDelta};
use openaide_app_server_protocol::ids::{ClientInstanceId, TaskId};
use openaide_app_server_protocol::state::ChatSync;

use crate::agent::events::{
    AgentEvent, AgentTerminalAppend, AgentToolCall, AgentToolCallStatus, AgentToolUpdate,
};
use crate::agent::AgentSessionEventSink;
use crate::protocol::model::{
    ActivityStep, ActivityToolDetails, ActivityToolOutput, AgentMessagePart, AgentMessageRole,
    NormalizedMessage,
};
use crate::snapshots::{TaskSnapshotSource, TaskSnapshotStore};
use crate::task_events::{TaskUpdate, TaskUpdateKind, TaskUpdateReceiver};

use super::released_subagent_tests::{publishing_sink, released_spawn};
use super::TaskSessionEventSink;

const TASK: &str = "task_1";

fn agent_text(text: &str) -> AgentEvent {
    AgentEvent::MessageChunk {
        phase: None,
        role: AgentMessageRole::Agent,
        part: AgentMessagePart::Text {
            text: text.to_string(),
        },
        source_message_id: Some("answer".to_string()),
    }
}

fn execute_tool(stdout: &str) -> AgentToolCall {
    AgentToolCall {
        tool_call_id: "call_1".to_string(),
        scope_id: None,
        title: "Run tests".to_string(),
        kind: "execute".to_string(),
        status: AgentToolCallStatus::InProgress,
        presentation: None,
        description: None,
        input_summary: Some("cargo test".to_string()),
        output_preview: Some(stdout.to_string()),
        details: Some(Box::new(ActivityToolDetails {
            locations: Vec::new(),
            content: Vec::new(),
            input: None,
            output: Some(ActivityToolOutput {
                stdout: Some(stdout.to_string()),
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

/// Drains the published updates until `enough` says the ones seen so far are all the test needs.
fn collect_until(
    updates: &TaskUpdateReceiver,
    outcome: &str,
    mut enough: impl FnMut(&[TaskUpdate]) -> bool,
) -> Vec<TaskUpdate> {
    let mut seen = Vec::new();
    crate::test_sync::wait_until(outcome, || {
        loop {
            match updates.try_recv() {
                Ok(update) => seen.push(update),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => panic!("the notifier hung up"),
            }
        }
        enough(&seen)
    });
    seen
}

/// The Task changes that carry Chat changes, as (task revision, chat version, changes).
fn task_chat_changes(updates: &[TaskUpdate]) -> Vec<(u64, Option<u64>, &[TaskChatChange])> {
    updates
        .iter()
        .filter_map(|update| match &update.kind {
            TaskUpdateKind::Changed(change) if !change.changes.chat.is_empty() => Some((
                update.revision,
                change.changes.chat_version,
                change.changes.chat.as_slice(),
            )),
            _ => None,
        })
        .collect()
}

fn tool_detail_updates<'a>(
    updates: &'a [TaskUpdate],
    artifact: &str,
) -> Vec<(u64, &'a [ToolDetailDelta])> {
    updates
        .iter()
        .filter_map(|update| match &update.kind {
            TaskUpdateKind::ToolDetailChanged {
                artifact_id,
                deltas,
            } if artifact_id == artifact => Some((update.revision, deltas.as_slice())),
            _ => None,
        })
        .collect()
}

/// The artifact id of the Subagent's one Tool row.
fn subagent_tool_artifact(store: &crate::storage::Store, subagent_id: &str) -> String {
    let history = store.subagent_history(TASK, subagent_id).unwrap();
    history
        .messages
        .iter()
        .find_map(|stored| match &stored.chat.message {
            NormalizedMessage::Activity { steps, .. } => steps.iter().find_map(|step| match step {
                ActivityStep::Tool {
                    detail_artifact_id: Some(id),
                    ..
                } => Some(id.clone()),
                _ => None,
            }),
            _ => None,
        })
        .expect("the Subagent's Tool row names its artifact")
}

fn spawn_subagent(sink: &TaskSessionEventSink, store: &crate::storage::Store) -> String {
    sink.subagent_spawned(released_spawn("general-purpose", None, true))
        .unwrap();
    store
        .subagent_record_by_native(TASK, "child_1")
        .unwrap()
        .subagent_id
}

#[test]
fn a_subagent_tool_is_published_as_a_tool_detail_change_with_its_terminal_output() {
    let (_dir, store, updates, sink) = publishing_sink();
    let subagent_id = spawn_subagent(&sink, &store);
    sink.subagent_session_update("child_1", AgentEvent::ToolCall(execute_tool("first")))
        .unwrap();
    sink.subagent_session_update(
        "child_1",
        AgentEvent::ToolUpdate(AgentToolUpdate {
            summary: None,
            terminal_appends: vec![AgentTerminalAppend {
                tool_call_id: "call_1".to_string(),
                terminal_id: "terminal_1".to_string(),
                data: "running".to_string(),
            }],
        }),
    )
    .unwrap();

    let mut artifact = None;
    let seen = collect_until(&updates, "the Subagent Tool's detail updates", |seen| {
        let appended = |seen: &[TaskUpdate], id: &str| {
            tool_detail_updates(seen, id).iter().any(|(_, deltas)| {
                deltas
                    .iter()
                    .any(|d| matches!(d, ToolDetailDelta::AppendTerminal { .. }))
            })
        };
        if artifact.is_none() {
            artifact = store
                .subagent_history(TASK, &subagent_id)
                .ok()
                .filter(|history| !history.messages.is_empty())
                .map(|_| subagent_tool_artifact(&store, &subagent_id));
        }
        artifact.as_deref().is_some_and(|id| appended(seen, id))
    });

    let artifact = artifact.unwrap();
    let changes = tool_detail_updates(&seen, &artifact);
    // The worker may commit the details and the output in one artifact sequence or two; the
    // deltas read the same either way: the details first, then the output.
    let deltas: Vec<_> = changes
        .iter()
        .flat_map(|(_, deltas)| deltas.iter())
        .collect();
    let [ToolDetailDelta::ReplaceDetails { details }, appended @ ..] = deltas.as_slice() else {
        panic!("the first delta replaces the details: {deltas:?}");
    };
    assert_eq!(
        details
            .output
            .as_ref()
            .and_then(|output| output.stdout.as_deref()),
        Some("first")
    );
    let appended: Vec<_> = appended
        .iter()
        .map(|delta| match delta {
            ToolDetailDelta::AppendTerminal { terminal_id, data } => {
                (terminal_id.as_str(), data.as_str())
            }
            ToolDetailDelta::ReplaceDetails { .. } => panic!("a second replacement: {deltas:?}"),
        })
        .collect();
    assert_eq!(appended, [("terminal_1", "running")]);
    let revisions: Vec<_> = changes.iter().map(|(revision, _)| *revision).collect();
    assert_eq!(revisions.first(), Some(&details.revision));
    assert!(
        revisions.windows(2).all(|pair| pair[1] == pair[0] + 1),
        "one artifact sequence per commit, in order: {revisions:?}"
    );
}

/// A Task with one Agent message, a Subagent, and everything the Task's own subscribers have
/// seen so far.
struct Scene {
    _dir: tempfile::TempDir,
    store: crate::storage::Store,
    updates: TaskUpdateReceiver,
    sink: TaskSessionEventSink,
    subagent_id: String,
    /// The Chat version and revision a Task subscriber holds after the Task's first message.
    held_chat_version: u64,
    held_revision: u64,
}

fn scene() -> Scene {
    let (dir, store, updates, sink) = publishing_sink();
    sink.session_update(agent_text("Hello")).unwrap();
    let subagent_id = spawn_subagent(&sink, &store);
    let seen = collect_until(&updates, "the Task's first message", |seen| {
        !task_chat_changes(seen).is_empty()
    });
    let (held_revision, held_chat_version, _) = *task_chat_changes(&seen).last().unwrap();
    let held_chat_version = held_chat_version.expect("a Chat change carries the Chat version");
    assert_eq!(
        store.task_journal().chat_version(TASK).unwrap(),
        held_chat_version
    );
    Scene {
        _dir: dir,
        store,
        updates,
        sink,
        subagent_id,
        held_chat_version,
        held_revision,
    }
}

/// Commits one Subagent Tool, then returns once its artifact is committed.
fn commit_subagent_tool(scene: &Scene) {
    scene
        .sink
        .subagent_session_update("child_1", AgentEvent::ToolCall(execute_tool("output")))
        .unwrap();
    crate::test_sync::wait_until("the Subagent Tool's artifact", || {
        scene
            .store
            .subagent_history(TASK, &scene.subagent_id)
            .is_ok_and(|history| !history.messages.is_empty())
            && scene
                .store
                .read_tool_artifact(
                    TASK,
                    &subagent_tool_artifact(&scene.store, &scene.subagent_id),
                )
                .is_ok()
    });
}

#[test]
fn a_subagent_artifact_commit_moves_the_chat_version_but_not_the_task_revision() {
    let scene = scene();
    let revision = |store: &crate::storage::Store| {
        store
            .task_journal()
            .inspect_projection(TASK, |projection| projection.task.revision)
            .unwrap()
    };
    assert_eq!(revision(&scene.store), scene.held_revision);

    commit_subagent_tool(&scene);

    // The artifact-only Task frame is the one frame a Chat version moved for with no Chat
    // change; the Task revision, which a Task subscriber checks for gaps, did not move.
    assert_eq!(
        scene.store.task_journal().chat_version(TASK).unwrap(),
        scene.held_chat_version + 1
    );
    assert_eq!(revision(&scene.store), scene.held_revision);
}

#[test]
fn a_live_task_subscriber_sees_no_gap_across_a_subagent_artifact_commit() {
    let scene = scene();
    commit_subagent_tool(&scene);
    scene.sink.session_update(agent_text(" there")).unwrap();

    let seen = collect_until(&scene.updates, "the Task's streamed text", |seen| {
        task_chat_changes(seen).iter().any(|(_, _, changes)| {
            changes
                .iter()
                .any(|c| matches!(c, TaskChatChange::AppendText { .. }))
        })
    });

    let changes = task_chat_changes(&seen);
    let [(revision, chat_version, chat)] = changes.as_slice() else {
        panic!("the artifact commit published no Task change, the text one: {changes:?}");
    };
    let [TaskChatChange::AppendText { message_id, text }] = chat else {
        panic!("expected one text append, got {chat:?}");
    };
    assert_eq!(text, " there");
    assert!(!message_id.as_str().is_empty());
    // Contiguous Task revisions: no resync. The Chat version skips the artifact frame, and
    // the notification still names the version the Chat is at.
    assert_eq!(*revision, scene.held_revision + 1);
    assert_eq!(*chat_version, Some(scene.held_chat_version + 2));
    assert_eq!(
        scene.store.task_journal().chat_version(TASK).unwrap(),
        scene.held_chat_version + 2
    );
}

fn resubscribe(store: &crate::storage::Store, known: u64) -> ChatSync {
    TaskSnapshotStore::new(store.clone())
        .subscription_for_client(
            &ClientInstanceId::from("client-1"),
            &TaskId::from(TASK),
            Some(known),
        )
        .unwrap()
        .chat_sync
}

#[test]
fn resubscribing_with_a_version_before_a_subagent_artifact_commit_never_replies_full() {
    let scene = scene();
    commit_subagent_tool(&scene);

    // The artifact frame holds no Chat change: the reply brings the client current.
    let after_artifact = resubscribe(&scene.store, scene.held_chat_version);
    assert!(
        matches!(&after_artifact, ChatSync::Deltas { changes } if changes.is_empty()),
        "{after_artifact:?}"
    );

    scene.sink.session_update(agent_text(" there")).unwrap();
    crate::test_sync::wait_until("the streamed text", || {
        scene.store.task_journal().chat_version(TASK).unwrap() == scene.held_chat_version + 2
    });
    let after_text = resubscribe(&scene.store, scene.held_chat_version);
    let ChatSync::Deltas { changes } = &after_text else {
        panic!("expected deltas, got {after_text:?}");
    };
    assert!(
        matches!(
            changes.as_slice(),
            [TaskChatChange::AppendText { text, .. }] if text == " there"
        ),
        "{changes:?}"
    );
    let current = resubscribe(&scene.store, scene.held_chat_version + 2);
    assert!(matches!(current, ChatSync::Current), "{current:?}");
}
