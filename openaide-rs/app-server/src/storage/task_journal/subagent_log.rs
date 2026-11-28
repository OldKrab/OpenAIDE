//! A Subagent's Chat stored as a `chat.log` (ADR-0076): the file the Task's own
//! Chat uses, in its own directory. Each committed batch is one checksummed
//! frame, and the Chat version is the number of the last frame, so a version
//! survives restarts and compaction like the Task's. The Subagent's Tool
//! artifacts are not here: they belong to the Task's artifact space, so its
//! snapshot holds no artifact heads.

use std::path::Path;

use serde_json::Map;

use crate::protocol::errors::RuntimeError;
use crate::storage::chat_edit::PlanState;
use crate::storage::records::{MessageMeta, StoredMessage};

use super::chat_log::{self, ChatFrame, ChatSnapshotFile, ReplayedLog, TaskMetadataPatch};
use super::frame::{self, FaultInjector, JournalKind};
use super::model::{JournalFrame, TaskOperation};
use super::projection;
use super::split::CHAT_SCHEMA_VERSION;

/// ADR-0029's thresholds: replay stays short and rewrites stay proportional.
pub(crate) const COMPACT_AFTER_FRAMES: u64 = 128;
const MIN_COMPACTION_BYTES: u64 = 1 << 20;
const PLAN_STATE_FIELD: &str = "plan_state";

/// The materialized Chat of a Subagent.
#[derive(Debug, Clone, Default)]
pub(crate) struct SubagentChatState {
    pub(crate) messages: Vec<StoredMessage>,
    pub(crate) message_meta: MessageMeta,
    pub(crate) plan: PlanState,
}

/// Where a log stands, which decides its compaction.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LogStats {
    /// The last frame the snapshot record covers.
    pub(crate) covers: u64,
    /// The Chat version: the number of the last frame, or `covers` without one.
    pub(crate) version: u64,
    snapshot_bytes: u64,
    delta_bytes: u64,
}

impl LogStats {
    pub(crate) fn delta_frames(&self) -> u64 {
        self.version - self.covers
    }

    pub(crate) fn compaction_due(&self) -> bool {
        self.delta_frames() >= COMPACT_AFTER_FRAMES
            || (self.delta_bytes >= self.snapshot_bytes && self.delta_bytes >= MIN_COMPACTION_BYTES)
    }
}

pub(crate) fn exists(dir: &Path) -> bool {
    chat_log::exists(dir)
}

/// Publishes `state` as a new log covering frames through `covers`, replacing
/// any log there. Used to create a Subagent's Chat, to compact it, and to
/// migrate an older format; the replacement is read back before it is
/// published.
pub(crate) fn publish(
    dir: &Path,
    covers: u64,
    state: &SubagentChatState,
    compaction: bool,
) -> Result<LogStats, RuntimeError> {
    let snapshot = ChatSnapshotFile {
        schema_version: CHAT_SCHEMA_VERSION,
        messages: state.messages.clone(),
        message_meta: state.message_meta.clone(),
        artifact_heads: Default::default(),
        chat_state: Some(serde_json::to_value(&state.plan)?),
    };
    let kind = if compaction {
        JournalKind::Compaction
    } else {
        JournalKind::Task
    };
    std::fs::create_dir_all(dir)?;
    chat_log::publish_snapshot(dir, covers, &snapshot, kind, &FaultInjector::disabled())?;
    stats(dir)
}

fn stats(dir: &Path) -> Result<LogStats, RuntimeError> {
    let shape = chat_log::inspect(dir)?;
    Ok(LogStats {
        covers: shape.covers,
        version: shape.last_frame,
        snapshot_bytes: shape.snapshot_bytes,
        delta_bytes: shape.delta_bytes,
    })
}

/// The committed frames after `known`, up to `through` (the version of a read the caller
/// already made), or why the whole Chat must be sent instead. Reads the log without touching
/// it, so it runs beside the worker; compaction replaces the file atomically, so a read sees
/// either the log before it or the snapshot after it, which answers `TooOld`.
pub(crate) fn changes_since(
    dir: &Path,
    known: u64,
    through: u64,
) -> Result<chat_log::ChatChangesSince, RuntimeError> {
    chat_log::changes_since(dir, known, through)
}

/// Loads the Chat for its writer, which repairs an incomplete final frame a
/// crash left, or for a reader, which leaves the file as it is.
pub(crate) fn load(
    dir: &Path,
    task_id: &str,
    writer: bool,
) -> Result<(SubagentChatState, LogStats), RuntimeError> {
    let replayed = if writer {
        chat_log::replay_for_owner(dir)?
    } else {
        chat_log::replay_read_only(dir)?
    };
    let state = replay(replayed, task_id)?;
    Ok((state, stats(dir)?))
}

fn replay(replayed: ReplayedLog, task_id: &str) -> Result<SubagentChatState, RuntimeError> {
    let ReplayedLog {
        snapshot, frames, ..
    } = replayed;
    let plan = match snapshot.chat_state {
        Some(value) => serde_json::from_value(value)?,
        None => PlanState::default(),
    };
    let mut state = SubagentChatState {
        messages: snapshot.messages,
        message_meta: snapshot.message_meta,
        plan,
    };
    projection::validate_message_set(&state.messages)?;
    for frame in frames {
        apply_frame(&mut state, task_id, frame)?;
    }
    Ok(state)
}

fn apply_frame(
    state: &mut SubagentChatState,
    task_id: &str,
    frame: ChatFrame,
) -> Result<(), RuntimeError> {
    let mut history_changed = false;
    let mut meta_replaced = false;
    for operation in frame.journal.operations {
        match operation {
            TaskOperation::AppendText {
                identity,
                text,
                local_history_updated_at,
                ..
            } => {
                projection::append_text(&mut state.messages, &identity, &text)?;
                state.message_meta.local_history_updated_at = local_history_updated_at;
                history_changed = true;
            }
            TaskOperation::AppendMessage { message } => {
                projection::validate_message_append(&state.messages, &message)?;
                state.messages.push(*message);
                history_changed = true;
            }
            TaskOperation::UpsertMessage { message } => {
                projection::upsert_message(&mut state.messages, *message)?;
                history_changed = true;
            }
            TaskOperation::ReplaceMessages {
                messages,
                message_meta,
            } => {
                projection::validate_message_set(&messages)?;
                projection::validate_message_meta(task_id, &message_meta)?;
                state.messages = messages;
                state.message_meta = *message_meta;
                meta_replaced = true;
            }
            TaskOperation::ReplaceMessageMeta { message_meta } => {
                projection::validate_message_meta(task_id, &message_meta)?;
                state.message_meta = *message_meta;
                meta_replaced = true;
            }
            other => {
                return Err(RuntimeError::Storage(format!(
                    "Subagent Chat log holds a {} operation",
                    operation_name(&other)
                )))
            }
        }
    }
    if history_changed && !meta_replaced {
        state.message_meta.version = state.message_meta.version.saturating_add(1);
    }
    if let Some(plan) = frame.task_patch.into_fields().remove(PLAN_STATE_FIELD) {
        state.plan = serde_json::from_value(plan)?;
    }
    Ok(())
}

fn operation_name(operation: &TaskOperation) -> &'static str {
    match operation {
        TaskOperation::Create { .. } => "create",
        TaskOperation::ReplaceTask { .. } => "replace_task",
        TaskOperation::ReplaceProjection { .. } => "replace_projection",
        TaskOperation::CommitArtifact { .. } => "commit_artifact",
        _ => "message",
    }
}

/// Appends and confirms one frame holding `operations` and, when the batch
/// changed it, the Chat's plan state. `frame_number` must follow the log's
/// last frame.
pub(crate) fn append(
    dir: &Path,
    frame_number: u64,
    operations: Vec<TaskOperation>,
    plan: Option<&PlanState>,
) -> Result<LogStats, RuntimeError> {
    let mut fields = Map::new();
    if let Some(plan) = plan {
        fields.insert(PLAN_STATE_FIELD.to_string(), serde_json::to_value(plan)?);
    }
    let record = ChatFrame {
        journal: JournalFrame {
            format_version: frame::FORMAT_VERSION,
            schema_version: CHAT_SCHEMA_VERSION,
            sequence: frame_number,
            operations,
        },
        task_patch: TaskMetadataPatch::from_fields(fields),
    };
    chat_log::append(dir, &record, JournalKind::Task, &FaultInjector::disabled())?;
    stats(dir)
}

/// The log's path, for tests that inspect or damage the file.
#[cfg(test)]
pub(crate) fn log_path(dir: &Path) -> std::path::PathBuf {
    chat_log::path(dir)
}

/// The operation names of each frame after the snapshot, in order.
#[cfg(test)]
pub(crate) fn test_frame_operations(dir: &Path) -> Vec<Vec<&'static str>> {
    chat_log::replay_read_only(dir)
        .unwrap()
        .frames
        .into_iter()
        .map(|frame| {
            frame
                .journal
                .operations
                .iter()
                .map(|operation| match operation {
                    TaskOperation::AppendText { .. } => "append_text",
                    TaskOperation::AppendMessage { .. } => "append_message",
                    TaskOperation::UpsertMessage { .. } => "upsert_message",
                    TaskOperation::ReplaceMessages { .. } => "replace_messages",
                    TaskOperation::ReplaceMessageMeta { .. } => "replace_message_meta",
                    other => operation_name(other),
                })
                .collect()
        })
        .collect()
}
