//! Subagent writes as data, so the Task journal worker can apply them in the
//! Task's queue order (ADR-0076). Callers submit a [`SubagentWrite`]; nothing
//! here touches the disk.

use crate::protocol::model::{AgentPlan, NormalizedMessage, ToolPermissionOutcome};
use crate::storage::task_journal::ToolTerminalAppend;

use super::{
    SubagentCapabilitiesRecord, SubagentDetailRecord, SubagentRecord, SubagentStatusRecord,
};

/// One change to a Subagent of a Task, addressed by its native session id.
#[derive(Debug, Clone)]
pub(crate) struct SubagentWrite {
    pub(crate) native_session_id: String,
    pub(crate) operation: SubagentOperation,
}

#[derive(Debug, Clone)]
pub(crate) enum SubagentOperation {
    /// Reconciles one Agent-announced lifecycle generation; a known native
    /// session keeps its record.
    Spawn {
        parent_native_session_id: String,
        name: String,
        delegated_task: String,
        capabilities: SubagentCapabilitiesRecord,
        details: Vec<SubagentDetailRecord>,
    },
    SetStatus(SubagentStatusRecord),
    /// `None` leaves a field as it is.
    UpdateIdentity {
        name: Option<String>,
        delegated_task: Option<String>,
        cancel: Option<bool>,
    },
    /// Replaces details that share a label and appends the rest.
    MergeDetails(Vec<SubagentDetailRecord>),
    /// Appends a message.
    AppendMessage(NormalizedMessage),
    /// Replaces the message with this identity or appends it, keeping what the
    /// Agent does not resend, as the Task's Chat does. Terminal output that
    /// arrived with the update belongs to the Tool's artifact.
    UpsertMessage {
        message: NormalizedMessage,
        terminal_appends: Vec<ToolTerminalAppend>,
    },
    /// Appends one streamed chunk to the message with its identity.
    AppendMessagePart(NormalizedMessage),
    /// Applies an Agent plan update, which may complete the plan into a row.
    Plan(AgentPlan),
    RecordPermissionOutcome {
        tool_call_id: String,
        outcome: ToolPermissionOutcome,
    },
    /// Output a Tool streamed without changing its row.
    AppendTerminals(Vec<ToolTerminalAppend>),
    /// Opens the Subagent's Chat for writing, which migrates an older format.
    /// A reader that finds such a Chat asks for this and reads again.
    OpenHistory,
}

impl SubagentWrite {
    pub(crate) fn estimated_bytes(&self) -> usize {
        let payload = match &self.operation {
            SubagentOperation::AppendMessage(message)
            | SubagentOperation::UpsertMessage { message, .. }
            | SubagentOperation::AppendMessagePart(message) => {
                serde_json::to_vec(message).map_or(usize::MAX, |bytes| bytes.len())
            }
            SubagentOperation::Plan(plan) => {
                serde_json::to_vec(plan).map_or(usize::MAX, |bytes| bytes.len())
            }
            SubagentOperation::AppendTerminals(appends) => appends
                .iter()
                .map(|append| append.data.len().saturating_add(append.artifact_id.len()))
                .sum(),
            _ => 512,
        };
        payload.saturating_add(self.native_session_id.len())
    }

    /// A stable name for diagnostics.
    pub(crate) fn operation_kind(&self) -> &'static str {
        match self.operation {
            SubagentOperation::Spawn { .. } => "spawn",
            SubagentOperation::SetStatus(_) => "set_status",
            SubagentOperation::UpdateIdentity { .. } => "update_identity",
            SubagentOperation::MergeDetails(_) => "merge_details",
            SubagentOperation::AppendMessage(_) => "append_message",
            SubagentOperation::UpsertMessage { .. } => "upsert_message",
            SubagentOperation::AppendMessagePart(_) => "append_message_part",
            SubagentOperation::Plan(_) => "plan",
            SubagentOperation::RecordPermissionOutcome { .. } => "record_permission_outcome",
            SubagentOperation::AppendTerminals(_) => "append_terminals",
            SubagentOperation::OpenHistory => "open_history",
        }
    }

    /// Whether the write changes a Subagent History rather than only its catalog entry.
    pub(super) fn changes_history(&self) -> bool {
        matches!(
            self.operation,
            SubagentOperation::AppendMessage(_)
                | SubagentOperation::UpsertMessage { .. }
                | SubagentOperation::AppendMessagePart(_)
                | SubagentOperation::Plan(_)
                | SubagentOperation::RecordPermissionOutcome { .. }
                | SubagentOperation::AppendTerminals(_)
                | SubagentOperation::OpenHistory
        )
    }
}

/// Applies a catalog-only operation to its record.
pub(super) fn apply_to_record(record: &mut SubagentRecord, operation: SubagentOperation) {
    match operation {
        SubagentOperation::SetStatus(status) => record.set_status(status),
        SubagentOperation::UpdateIdentity {
            name,
            delegated_task,
            cancel,
        } => {
            if let Some(name) = name {
                record.name = name;
            }
            if let Some(delegated_task) = delegated_task {
                record.delegated_task = delegated_task;
            }
            if let Some(cancel) = cancel {
                record.capabilities.cancel = cancel;
            }
        }
        SubagentOperation::MergeDetails(details) => {
            for detail in details {
                match record
                    .details
                    .iter_mut()
                    .find(|stored| stored.label == detail.label)
                {
                    Some(stored) => stored.value = detail.value,
                    None => record.details.push(detail),
                }
            }
        }
        SubagentOperation::Spawn { .. }
        | SubagentOperation::AppendMessage(_)
        | SubagentOperation::UpsertMessage { .. }
        | SubagentOperation::AppendMessagePart(_)
        | SubagentOperation::Plan(_)
        | SubagentOperation::RecordPermissionOutcome { .. }
        | SubagentOperation::AppendTerminals(_)
        | SubagentOperation::OpenHistory => {
            unreachable!("history and spawn operations are not record patches")
        }
    }
}
