//! Moves a Subagent History stored in an older format into a `chat.log`, the
//! format the Task's own Chat uses (ADR-0076). The worker migrates on the first
//! write access to a history, or when a reader asks for it, and never on a
//! reader's own thread.
//!
//! The older formats are the ADR-0046 `history.snapshot` + `history.journal`
//! and the first Chat-stream engine's `stream.json` + `chat.snapshot.<gen>` +
//! `chat.journal.<gen>`. Both held Tool details inline in the Chat rows; here
//! they move into the Task's artifact space, as new Tool rows do.

use std::fs;
use std::path::Path;

use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{ActivityStep, AgentPlan, NormalizedMessage};
use crate::storage::chat_edit::PlanState;
use crate::storage::records::{MessageMeta, StoredMessage};
use crate::storage::task_journal::subagent_log::{self, SubagentChatState};
use crate::storage::task_journal::ToolArtifactReplacement;
use crate::storage::tool_artifacts::{extract_tool_artifacts, tool_artifact_id};

use super::history::{ArtifactSink, OpenHistory};
use super::{legacy, legacy_stream};

/// A Chat read from an older format.
pub(super) struct OldChat {
    pub(super) format: &'static str,
    /// The version the old format reached; the new log continues from it, so a
    /// client that knew it never sees the version go back.
    pub(super) revision: u64,
    pub(super) messages: Vec<StoredMessage>,
    pub(super) message_meta: MessageMeta,
    pub(super) current_plan: Option<AgentPlan>,
    pub(super) old_frame_count: u64,
}

/// Whether the directory holds a history only an older format can read.
pub(super) fn needed(dir: &Path) -> bool {
    legacy_stream::exists(dir) || legacy::exists(dir)
}

/// Replays the old history, publishes it as a `chat.log`, and only then removes
/// the old files. A failure before the log is published leaves the old files
/// authoritative; artifacts committed before it are rewritten the same way by
/// the next attempt.
pub(super) fn migrate(
    task_id: &str,
    subagent_id: &str,
    dir: &Path,
    task_dir: &Path,
    sink: &mut ArtifactSink<'_>,
) -> Result<OpenHistory, RuntimeError> {
    let started_at = std::time::Instant::now();
    let old = if legacy_stream::exists(dir) {
        let stream = legacy_stream::load(dir)?;
        OldChat {
            format: "stream",
            revision: stream.revision,
            messages: stream.messages,
            message_meta: stream.message_meta,
            current_plan: stream.current_plan,
            old_frame_count: 0,
        }
    } else {
        legacy::load(dir)?
    };
    let OldChat {
        format,
        revision,
        mut messages,
        mut message_meta,
        current_plan,
        old_frame_count,
    } = old;
    // Histories written before ADR-0075 hold inline images; a Chat holds only
    // references to the Task's image files.
    let moved_images = crate::storage::chat_images::externalize_messages(task_dir, &mut messages)?;
    let described = crate::storage::chat_images::add_missing_dimensions(task_dir, &mut messages);
    let replacements = extract_artifacts(subagent_id, &mut messages);
    let artifact_count = replacements.len();
    if !replacements.is_empty() {
        sink(replacements, Vec::new())?;
    }
    message_meta.task_id = task_id.to_string();
    let state = SubagentChatState {
        messages,
        message_meta,
        plan: PlanState {
            current_plan,
            completed_plan_message_id: None,
        },
    };
    let stats = subagent_log::publish(dir, revision, &state, false)?;
    remove_old_files(dir);
    crate::logging::info(
        "subagent_history_migrated",
        serde_json::json!({
            "task_id": task_id,
            "subagent_id": subagent_id,
            "format": format,
            "old_frame_count": old_frame_count,
            "message_count": state.messages.len(),
            "moved_image_count": moved_images,
            "described_image_count": described,
            "artifact_count": artifact_count,
            "version": stats.version,
            "duration_ms": started_at.elapsed().as_millis(),
        }),
    );
    Ok(OpenHistory { state, stats })
}

/// Moves every Tool step's inline details out of the rows. Ids are scoped by the
/// Subagent: an older row's activity id may not carry one, and two Subagents
/// of a Task share its artifact space.
fn extract_artifacts(
    subagent_id: &str,
    messages: &mut [StoredMessage],
) -> Vec<ToolArtifactReplacement> {
    let mut replacements = Vec::new();
    for stored in messages {
        let NormalizedMessage::Activity { id, steps, .. } = &mut stored.chat.message else {
            continue;
        };
        let scope = format!("subagent:{subagent_id}:{id}");
        for (index, step) in steps.iter_mut().enumerate() {
            if let ActivityStep::Tool {
                details: Some(_),
                detail_artifact_id: detail_artifact_id @ None,
                ..
            } = step
            {
                *detail_artifact_id = Some(tool_artifact_id(&scope, index));
            }
        }
        replacements.extend(
            extract_tool_artifacts(&mut stored.chat.message)
                .into_iter()
                .map(|detail| ToolArtifactReplacement {
                    artifact_id: detail.artifact_id,
                    details: detail.details,
                }),
        );
    }
    replacements
}

fn remove_old_files(dir: &Path) {
    let removed = (|| -> Result<usize, std::io::Error> {
        let mut removed = 0;
        for entry in fs::read_dir(dir)? {
            let name = entry?.file_name();
            let Some(name) = name.to_str() else { continue };
            let old = name == legacy_stream::STREAM_HEAD_FILE
                || name == legacy::HISTORY_SNAPSHOT_FILE
                || name == legacy::HISTORY_JOURNAL_FILE
                || name.starts_with(legacy_stream::SNAPSHOT_PREFIX)
                || name.starts_with(legacy_stream::JOURNAL_PREFIX);
            if old {
                fs::remove_file(dir.join(name))?;
                removed += 1;
            }
        }
        Ok(removed)
    })();
    if let Err(error) = removed {
        // The log is authoritative from here; leftover files only take space.
        crate::logging::warn(
            "subagent_history_old_files_cleanup_failed",
            serde_json::json!({
                "subagent_id": dir.file_name().map(|name| name.to_string_lossy()),
                "error_kind": format!("{:?}", error.kind()),
            }),
        );
    }
}
