//! A Subagent's open Chat and the edits a worker batch makes to it (ADR-0076).
//!
//! The rows are edited by the same functions as the Task's Chat
//! (`storage::chat_edit`), so a Subagent's Tool rows, permission outcomes,
//! timing, plan and metadata follow one set of rules. A batch is one frame per
//! history; a Tool's heavy details go to the Task's artifact space before that
//! frame, so a row never names an artifact that was not committed.

use std::path::Path;

use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{ActivityStep, AgentMessagePart, AgentPlan, NormalizedMessage};
use crate::snapshots::task_snapshot::project_chat_item;
use crate::storage::chat_edit::{self, AgentMessageAppend, PlanReduction};
use crate::storage::chat_images;
use crate::storage::task_journal::subagent_log::{self, LogStats, SubagentChatState};
use crate::storage::task_journal::{ToolArtifactReplacement, ToolTerminalAppend};
use crate::storage::tool_artifacts::extract_tool_artifacts;
use crate::task_events::CommittedChatChange;

use super::writes::SubagentOperation;

/// Commits Tool artifacts to the Task's artifact space, which is where
/// Subagent Tool details live. Terminal output is appended after the details.
pub(super) type ArtifactSink<'a> = dyn FnMut(Vec<ToolArtifactReplacement>, Vec<ToolTerminalAppend>) -> Result<(), RuntimeError>
    + 'a;

/// One Subagent's Chat in memory with the shape of its log on disk.
pub(super) struct OpenHistory {
    pub(super) state: SubagentChatState,
    pub(super) stats: LogStats,
}

impl OpenHistory {
    /// The Chat version: the number of the last frame of its log.
    pub(super) fn version(&self) -> u64 {
        self.stats.version
    }
}

/// What one history changed in a batch, which becomes its one frame.
#[derive(Default)]
pub(super) struct PendingHistory {
    pub(super) changes: Vec<CommittedChatChange>,
    pub(super) plan_changed: bool,
    /// Indexes of the batch's writes that changed this history.
    pub(super) writes: Vec<usize>,
}

/// Tool artifacts a batch produced, committed together before any frame.
#[derive(Default)]
pub(super) struct BatchArtifacts {
    pub(super) replacements: Vec<ToolArtifactReplacement>,
    pub(super) terminals: Vec<ToolTerminalAppend>,
    /// Indexes of the writes that contributed, to fail them with the commit.
    pub(super) writes: Vec<usize>,
}

impl BatchArtifacts {
    pub(super) fn is_empty(&self) -> bool {
        self.replacements.is_empty() && self.terminals.is_empty()
    }
}

/// The identities one edit needs.
pub(super) struct EditScope<'a> {
    pub(super) task_id: &'a str,
    pub(super) subagent_id: &'a str,
    pub(super) task_dir: &'a Path,
}

/// Applies one history operation in memory, recording its change and artifacts.
pub(super) fn apply(
    open: &mut OpenHistory,
    scope: &EditScope<'_>,
    operation: SubagentOperation,
    pending: &mut PendingHistory,
    artifacts: &mut BatchArtifacts,
) -> Result<(), RuntimeError> {
    let now = crate::time::now_string();
    let state = &mut open.state;
    let changed = match operation {
        SubagentOperation::UpsertMessage {
            message,
            terminal_appends,
        } => {
            let message = take_artifacts(message, artifacts);
            let before = state.messages.len();
            let stored = chat_edit::upsert_message(&mut state.messages, message, &now);
            let item = externalized_item(scope, state, &stored.chat.identity)?;
            pending.changes.push(if state.messages.len() > before {
                CommittedChatChange::Append { item }
            } else {
                CommittedChatChange::Upsert { item }
            });
            artifacts.terminals.extend(terminal_appends);
            true
        }
        SubagentOperation::AppendMessage(message) => {
            let message = take_artifacts(message, artifacts);
            let stored = chat_edit::append_message(&mut state.messages, message);
            let item = externalized_item(scope, state, &stored.chat.identity)?;
            pending.changes.push(CommittedChatChange::Append { item });
            true
        }
        SubagentOperation::AppendMessagePart(message) => {
            let text = match &message {
                NormalizedMessage::AgentMessage { parts, .. } => match parts.as_slice() {
                    [AgentMessagePart::Text { text }] => Some(text.clone()),
                    _ => None,
                },
                _ => None,
            };
            match chat_edit::append_message_part(&mut state.messages, message)? {
                AgentMessageAppend::Appended(stored) => {
                    let item = externalized_item(scope, state, &stored.chat.identity)?;
                    pending.changes.push(CommittedChatChange::Append { item });
                }
                AgentMessageAppend::PartAppended(stored) => {
                    let item = externalized_item(scope, state, &stored.chat.identity)?;
                    pending.changes.push(CommittedChatChange::Upsert { item });
                }
                AgentMessageAppend::TextAppended { message_id } => {
                    pending.changes.push(CommittedChatChange::AppendText {
                        message_id: message_id.into(),
                        text: text.expect("a text append has one incoming text part"),
                    });
                }
            }
            true
        }
        SubagentOperation::Plan(plan) => apply_plan(state, scope, plan, &now, pending)?,
        SubagentOperation::RecordPermissionOutcome {
            tool_call_id,
            outcome,
        } => {
            let identity = tool_identity(&state.messages, &tool_call_id).ok_or_else(|| {
                RuntimeError::Storage(
                    "Subagent permission outcome has no matching tool call".to_string(),
                )
            })?;
            let stored = chat_edit::record_permission_outcome(
                &mut state.messages,
                &identity,
                &tool_call_id,
                outcome,
            )
            .ok_or_else(|| {
                RuntimeError::Storage(
                    "Subagent permission outcome has no matching tool call".to_string(),
                )
            })?;
            pending.changes.push(CommittedChatChange::Upsert {
                item: project_chat_item(&stored.chat),
            });
            true
        }
        SubagentOperation::OpenHistory => false,
        SubagentOperation::Spawn { .. }
        | SubagentOperation::SetStatus(_)
        | SubagentOperation::UpdateIdentity { .. }
        | SubagentOperation::MergeDetails(_)
        | SubagentOperation::AppendTerminals(_) => {
            unreachable!("catalog and terminal operations do not edit a history")
        }
    };
    if changed {
        chat_edit::advance_meta(scope.task_id, &state.messages, &mut state.message_meta, 0);
    }
    Ok(())
}

/// Returns whether the plan update changed the Chat's rows (a completed plan).
fn apply_plan(
    state: &mut SubagentChatState,
    scope: &EditScope<'_>,
    plan: AgentPlan,
    now: &str,
    pending: &mut PendingHistory,
) -> Result<bool, RuntimeError> {
    let PlanReduction::Changed {
        state: plan_state,
        completed_row,
    } = chat_edit::reduce_plan(&state.plan, plan, now, scope.subagent_id)
    else {
        return Ok(false);
    };
    state.plan = plan_state;
    pending.plan_changed = true;
    let Some(row) = completed_row else {
        return Ok(false);
    };
    let before = state.messages.len();
    let stored = chat_edit::upsert_message(&mut state.messages, row, now);
    let item = project_chat_item(&stored.chat);
    pending.changes.push(if state.messages.len() > before {
        CommittedChatChange::Append { item }
    } else {
        CommittedChatChange::Upsert { item }
    });
    Ok(true)
}

/// Moves a row's Tool details into the batch's artifacts, as the Task's Chat
/// does for its own rows. A Tool's artifact id derives from its row identity,
/// which carries the Subagent, so ids cannot meet the Task's own or another
/// Subagent's.
fn take_artifacts(
    mut message: NormalizedMessage,
    artifacts: &mut BatchArtifacts,
) -> NormalizedMessage {
    artifacts.replacements.extend(
        extract_tool_artifacts(&mut message)
            .into_iter()
            .map(|detail| ToolArtifactReplacement {
                artifact_id: detail.artifact_id,
                details: detail.details,
            }),
    );
    message
}

/// Moves inline images of the stored row into the Task's image files and
/// projects the row for publication.
fn externalized_item(
    scope: &EditScope<'_>,
    state: &mut SubagentChatState,
    identity: &str,
) -> Result<openaide_app_server_protocol::snapshot::ChatItem, RuntimeError> {
    let stored = state
        .messages
        .iter_mut()
        .find(|stored| stored.chat.identity == identity)
        .ok_or_else(|| {
            RuntimeError::Storage("Subagent message change has no stored message".to_string())
        })?;
    chat_images::externalize_message(scope.task_dir, &mut stored.chat.message)?;
    Ok(project_chat_item(&stored.chat))
}

/// The identity of the row holding the Tool step of `tool_call_id`.
fn tool_identity(
    messages: &[crate::storage::records::StoredMessage],
    tool_call_id: &str,
) -> Option<String> {
    messages.iter().find_map(|stored| {
        let NormalizedMessage::Activity { steps, .. } = &stored.chat.message else {
            return None;
        };
        steps
            .iter()
            .any(|step| {
                matches!(
                    step,
                    ActivityStep::Tool { tool_call_id: Some(id), .. } if id == tool_call_id
                )
            })
            .then(|| stored.chat.identity.clone())
    })
}

/// A history's committed result for publication.
pub(super) struct PersistedHistory {
    pub(super) version: u64,
    pub(super) changes: Vec<CommittedChatChange>,
    pub(super) plan: Option<Option<AgentPlan>>,
}

/// Appends the history's one frame for the batch and compacts its log when due.
/// Returns `None` for a history the batch left as it was.
pub(super) fn persist(
    dir: &Path,
    open: &mut OpenHistory,
    pending: PendingHistory,
) -> Result<Option<PersistedHistory>, RuntimeError> {
    if pending.changes.is_empty() && !pending.plan_changed {
        return Ok(None);
    }
    let operations = chat_edit::chat_operations(
        &open.state.messages,
        &open.state.message_meta,
        &pending.changes,
    )?;
    open.stats = subagent_log::append(
        dir,
        open.version() + 1,
        operations,
        pending.plan_changed.then_some(&open.state.plan),
    )?;
    Ok(Some(PersistedHistory {
        version: open.version(),
        changes: pending.changes,
        plan: pending
            .plan_changed
            .then(|| open.state.plan.current_plan.clone()),
    }))
}

/// Replaces a log that reached its thresholds with a snapshot of the Chat.
/// A failure leaves the committed frames readable.
pub(super) fn compact_if_due(dir: &Path, open: &mut OpenHistory) -> Result<bool, RuntimeError> {
    if !open.stats.compaction_due() {
        return Ok(false);
    }
    open.stats = subagent_log::publish(dir, open.version(), &open.state, true)?;
    Ok(true)
}
