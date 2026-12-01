//! Subagent catalogs and histories of a Task (ADR-0046). The Task journal worker
//! writes them in the Task's queue order, each history as a Chat log of the same
//! format and edit rules as the Task's own Chat (ADR-0076): a streamed change is
//! a write the caller does not wait for, and a lifecycle change is a barrier.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{AgentPlan, NormalizedMessage, ToolPermissionOutcome};
use crate::storage::records::{MessageMeta, StoredMessage};
use crate::storage::task_journal::{CommitReceipt, TaskWrite, ToolTerminalAppend};

use super::Store;

mod history;
mod legacy;
mod legacy_stream;
mod migration;
mod state;
mod writes;
use state::HistoryRead;
pub(crate) use state::SubagentState;
pub use state::{CommittedSubagentBatch, CommittedSubagentRevision};
pub(crate) use writes::{SubagentOperation, SubagentWrite};

pub(crate) const SUBAGENTS_DIR: &str = "subagents";
const CATALOG_FILE: &str = "catalog.json";
/// Version 3 marks a Task whose histories may be Chat logs (version 2 marked Chat
/// streams), so an App Server that reads only older histories rejects the
/// catalog without changing it.
pub(crate) const CATALOG_SCHEMA_VERSION: u16 = 3;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogFile {
    schema_version: u16,
    revision: u64,
    next_spawn_order: u64,
    entries: Vec<SubagentRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentRecord {
    pub subagent_id: String,
    pub native_session_id: String,
    pub parent_native_session_id: String,
    pub parent_subagent_id: Option<String>,
    pub name: String,
    pub delegated_task: String,
    pub status: SubagentStatusRecord,
    pub capabilities: SubagentCapabilitiesRecord,
    pub spawned_order: u64,
    pub history_revision: u64,
    pub history_available: bool,
    /// When the Subagent last started working; set only while it is `Running`, so a Client can
    /// show its working time the way the Task shows the active turn's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_since: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<SubagentDetailRecord>,
}

impl SubagentRecord {
    /// The one place a status changes, so `running_since` always matches it.
    pub(crate) fn set_status(&mut self, status: SubagentStatusRecord) {
        if status == SubagentStatusRecord::Running {
            if self.status != SubagentStatusRecord::Running || self.running_since.is_none() {
                self.running_since = Some(crate::time::now_string());
            }
        } else {
            self.running_since = None;
        }
        self.status = status;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SubagentStatusRecord {
    WaitingForActivity,
    Running,
    Completed,
    Failed,
    Cancelled,
    Disconnected,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentCapabilitiesRecord {
    pub cancel: bool,
    pub close: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentDetailRecord {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone)]
pub struct SubagentCatalogProjection {
    pub revision: u64,
    pub entries: Vec<SubagentRecord>,
}

#[derive(Debug, Clone)]
pub struct SubagentHistoryProjection {
    /// The Chat version: the number of the last frame of the history's log.
    pub revision: u64,
    pub messages: Vec<StoredMessage>,
    pub message_meta: MessageMeta,
    pub current_plan: Option<AgentPlan>,
}

impl Store {
    pub fn subagent_catalog(
        &self,
        task_id: &str,
    ) -> Result<SubagentCatalogProjection, RuntimeError> {
        crate::storage::id::validate_task_id(task_id)?;
        self.subagent_state()
            .catalog(&self.subagent_root(task_id), task_id)
    }

    pub fn subagent_history(
        &self,
        task_id: &str,
        subagent_id: &str,
    ) -> Result<SubagentHistoryProjection, RuntimeError> {
        let (version, state) = self.read_history(task_id, subagent_id, true)?;
        Ok(SubagentHistoryProjection {
            revision: version,
            messages: state.messages,
            message_meta: state.message_meta,
            current_plan: state.plan.current_plan,
        })
    }

    /// What changed in a Subagent's Chat after `known` up to `through`, the version of a
    /// `subagent_history` read: the committed frames' operations, or why the client must take
    /// the whole Chat (see `ChatChangesSince`). Works after a restart, since the frames are on
    /// disk.
    pub(crate) fn subagent_chat_changes_since(
        &self,
        task_id: &str,
        subagent_id: &str,
        known: u64,
        through: u64,
    ) -> Result<crate::storage::task_journal::ChatChangesSince, RuntimeError> {
        crate::storage::id::validate_task_id(task_id)?;
        validate_subagent_id(subagent_id)?;
        let dir = self.subagent_root(task_id).join(subagent_id);
        crate::storage::task_journal::subagent_log::changes_since(&dir, known, through).inspect_err(
            |error| {
                crate::logging::warn(
                    "chat_log_read_failed",
                    serde_json::json!({
                        "operation": "subagent_chat_changes_since",
                        "task_id": task_id,
                        "subagent_id": subagent_id,
                        "known_version": known,
                        "chat_version": through,
                        "error_kind": error.reason(),
                    }),
                );
            },
        )
    }

    pub fn subagent_page_before(
        &self,
        task_id: &str,
        subagent_id: &str,
        before_cursor: &str,
        limit: usize,
    ) -> Result<crate::protocol::model::MessagePage, RuntimeError> {
        let (version, state) = self.read_history(task_id, subagent_id, false)?;
        self.page_before_in_chat(
            task_id,
            &state.messages,
            &state.message_meta,
            version,
            before_cursor,
            limit,
        )
    }

    /// Reads a committed history. A history in an older format is migrated by the
    /// worker first, because only the worker may write it; the read then repeats.
    fn read_history(
        &self,
        task_id: &str,
        subagent_id: &str,
        require_available: bool,
    ) -> Result<
        (
            u64,
            crate::storage::task_journal::subagent_log::SubagentChatState,
        ),
        RuntimeError,
    > {
        crate::storage::id::validate_task_id(task_id)?;
        validate_subagent_id(subagent_id)?;
        let root = self.subagent_root(task_id);
        for attempt in 0..2 {
            match self
                .subagent_state()
                .history(&root, task_id, subagent_id, require_available)?
            {
                HistoryRead::Ready { version, state } => return Ok((version, *state)),
                HistoryRead::NeedsMigration { native_session_id } if attempt == 0 => {
                    self.commit_subagent_write(
                        task_id,
                        &native_session_id,
                        SubagentOperation::OpenHistory,
                    )?;
                }
                HistoryRead::NeedsMigration { .. } => break,
            }
        }
        Err(RuntimeError::Storage(
            "Subagent history is unavailable".to_string(),
        ))
    }

    pub fn subagent_record_by_native(
        &self,
        task_id: &str,
        native_session_id: &str,
    ) -> Result<SubagentRecord, RuntimeError> {
        self.subagent_catalog(task_id)?
            .entries
            .into_iter()
            .find(|entry| entry.native_session_id == native_session_id)
            .ok_or_else(|| RuntimeError::TaskNotFound("subagent native session".to_string()))
    }

    /// Reconciles one Agent-announced lifecycle generation. Native session ids stay
    /// inside this storage seam and are never projected into App Server Protocol.
    #[allow(clippy::too_many_arguments)]
    pub fn record_subagent_spawn(
        &self,
        task_id: &str,
        parent_native_session_id: &str,
        native_session_id: &str,
        name: String,
        delegated_task: String,
        capabilities: SubagentCapabilitiesRecord,
        details: Vec<SubagentDetailRecord>,
    ) -> Result<SubagentRecord, RuntimeError> {
        if parent_native_session_id.is_empty() || native_session_id.is_empty() {
            return Err(RuntimeError::InvalidParams(
                "subagent native session id".to_string(),
            ));
        }
        self.commit_subagent_write(
            task_id,
            native_session_id,
            SubagentOperation::Spawn {
                parent_native_session_id: parent_native_session_id.to_string(),
                name,
                delegated_task,
                capabilities,
                details,
            },
        )
    }

    pub fn update_subagent_status(
        &self,
        task_id: &str,
        native_session_id: &str,
        status: SubagentStatusRecord,
    ) -> Result<SubagentRecord, RuntimeError> {
        self.commit_subagent_write(
            task_id,
            native_session_id,
            SubagentOperation::SetStatus(status),
        )
    }

    /// Applies an Agent-reported identity patch. `None` leaves a field as it is.
    pub fn update_subagent_identity(
        &self,
        task_id: &str,
        native_session_id: &str,
        name: Option<String>,
        delegated_task: Option<String>,
        cancel: Option<bool>,
    ) -> Result<SubagentRecord, RuntimeError> {
        self.commit_subagent_write(
            task_id,
            native_session_id,
            SubagentOperation::UpdateIdentity {
                name,
                delegated_task,
                cancel,
            },
        )
    }

    /// Replaces stored details that share a label with an incoming one and
    /// appends the rest, so a later Agent report refines the announced value.
    pub fn merge_subagent_details(
        &self,
        task_id: &str,
        native_session_id: &str,
        details: Vec<SubagentDetailRecord>,
    ) -> Result<SubagentRecord, RuntimeError> {
        self.commit_subagent_write(
            task_id,
            native_session_id,
            SubagentOperation::MergeDetails(details),
        )
    }

    /// Queues a message, or with `upsert` a replacement of the message with its
    /// identity. Returns once the write is queued; publication follows its commit.
    pub fn append_subagent_message(
        &self,
        task_id: &str,
        native_session_id: &str,
        message: NormalizedMessage,
        upsert: bool,
    ) -> Result<CommitReceipt, RuntimeError> {
        let operation = if upsert {
            SubagentOperation::UpsertMessage {
                message,
                terminal_appends: Vec::new(),
            }
        } else {
            SubagentOperation::AppendMessage(message)
        };
        self.stream_subagent_write(task_id, native_session_id, operation)
    }

    /// Queues a Tool row update with the terminal output that arrived with it.
    /// The row's details and the output go to the Task's artifacts, as a Task
    /// Tool's do.
    pub fn upsert_subagent_tool(
        &self,
        task_id: &str,
        native_session_id: &str,
        message: NormalizedMessage,
        terminal_appends: Vec<ToolTerminalAppend>,
    ) -> Result<CommitReceipt, RuntimeError> {
        self.stream_subagent_write(
            task_id,
            native_session_id,
            SubagentOperation::UpsertMessage {
                message,
                terminal_appends,
            },
        )
    }

    /// Queues terminal output of a Tool that changed no row.
    pub fn append_subagent_terminals(
        &self,
        task_id: &str,
        native_session_id: &str,
        terminal_appends: Vec<ToolTerminalAppend>,
    ) -> Result<CommitReceipt, RuntimeError> {
        self.stream_subagent_write(
            task_id,
            native_session_id,
            SubagentOperation::AppendTerminals(terminal_appends),
        )
    }

    /// Queues one streamed chunk of the message with its identity.
    pub fn append_subagent_message_part(
        &self,
        task_id: &str,
        native_session_id: &str,
        message: NormalizedMessage,
    ) -> Result<CommitReceipt, RuntimeError> {
        self.stream_subagent_write(
            task_id,
            native_session_id,
            SubagentOperation::AppendMessagePart(message),
        )
    }

    /// Queues an Agent plan update, which the Subagent's Chat reduces as the
    /// Task's does: a completed plan becomes a Completed Plan row.
    pub fn update_subagent_plan(
        &self,
        task_id: &str,
        native_session_id: &str,
        plan: AgentPlan,
    ) -> Result<CommitReceipt, RuntimeError> {
        self.stream_subagent_write(task_id, native_session_id, SubagentOperation::Plan(plan))
    }

    /// Records a permission decision as a barrier, so its caller learns whether
    /// it was saved.
    pub fn record_subagent_permission_outcome(
        &self,
        task_id: &str,
        native_session_id: &str,
        tool_call_id: &str,
        outcome: ToolPermissionOutcome,
    ) -> Result<(), RuntimeError> {
        self.commit_subagent_write(
            task_id,
            native_session_id,
            SubagentOperation::RecordPermissionOutcome {
                tool_call_id: tool_call_id.to_string(),
                outcome,
            },
        )
        .map(|_| ())
    }

    /// Commits one write after every earlier write of the Task and returns the
    /// Subagent's committed record.
    fn commit_subagent_write(
        &self,
        task_id: &str,
        native_session_id: &str,
        operation: SubagentOperation,
    ) -> Result<SubagentRecord, RuntimeError> {
        crate::storage::id::validate_task_id(task_id)?;
        let write = SubagentWrite {
            native_session_id: native_session_id.to_string(),
            operation,
        };
        self.inner
            .task_journal
            .submit(TaskWrite::barrier_subagent(task_id.to_string(), write))?
            .wait()?;
        self.subagent_record_by_native(task_id, native_session_id)
    }

    /// Queues one write without waiting for its commit; dropping the receipt
    /// leaves the write to the worker, which logs its failure.
    fn stream_subagent_write(
        &self,
        task_id: &str,
        native_session_id: &str,
        operation: SubagentOperation,
    ) -> Result<CommitReceipt, RuntimeError> {
        crate::storage::id::validate_task_id(task_id)?;
        let write = SubagentWrite {
            native_session_id: native_session_id.to_string(),
            operation,
        };
        self.inner
            .task_journal
            .submit(TaskWrite::stream_subagent(task_id.to_string(), write))
    }

    fn subagent_state(&self) -> &SubagentState {
        self.inner.task_journal.subagents()
    }

    fn subagent_root(&self, task_id: &str) -> PathBuf {
        self.root()
            .join("task-store-v1")
            .join("tasks")
            .join(task_id)
            .join(SUBAGENTS_DIR)
    }
}

/// Returns which of `image_ids` any Subagent history of the Task still names, so
/// the Chat compaction sweep keeps those image files (ADR-0075). It scans the
/// stored bytes of every history file, in any format, instead of parsing
/// them, and runs only for old files Chat no longer references.
pub(crate) fn subagent_image_references(
    task_dir: &Path,
    image_ids: &[String],
) -> Result<std::collections::HashSet<String>, RuntimeError> {
    let mut found = std::collections::HashSet::new();
    let entries = match fs::read_dir(task_dir.join(SUBAGENTS_DIR)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(found),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        for file in fs::read_dir(entry.path())? {
            let file = file?;
            if !file.file_type()?.is_file() {
                continue;
            }
            match fs::read(file.path()) {
                Ok(bytes) => {
                    crate::storage::chat_images::ids_mentioned_in(&bytes, image_ids, &mut found)
                }
                // A concurrent compaction removed an old generation.
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(found)
}

fn load_catalog(root: &Path) -> Result<CatalogFile, RuntimeError> {
    let path = root.join(CATALOG_FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(CatalogFile {
                schema_version: CATALOG_SCHEMA_VERSION,
                ..Default::default()
            })
        }
        Err(error) => return Err(error.into()),
    };
    let catalog: CatalogFile = serde_json::from_slice(&bytes)?;
    validate_schema(catalog.schema_version)?;
    Ok(catalog)
}

/// Writes the catalog at the current schema version, which it then holds.
fn write_catalog(root: &Path, catalog: &mut CatalogFile) -> Result<(), RuntimeError> {
    let previous = std::mem::replace(&mut catalog.schema_version, CATALOG_SCHEMA_VERSION);
    let written = crate::storage::atomic::write_json(&root.join(CATALOG_FILE), catalog);
    if written.is_err() {
        catalog.schema_version = previous;
    }
    written
}

fn validate_schema(version: u16) -> Result<(), RuntimeError> {
    if (1..=CATALOG_SCHEMA_VERSION).contains(&version) {
        Ok(())
    } else {
        Err(RuntimeError::Storage(
            "Unsupported Subagent history schema".to_string(),
        ))
    }
}

/// The catalog's version when a newer App Server wrote it, read without loading
/// the catalog. Any Subagent format change raises it (ADR-0078).
pub(crate) fn newer_catalog_version(task_dir: &Path) -> Option<u16> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct CatalogVersion {
        schema_version: u16,
    }
    let bytes = fs::read(task_dir.join(SUBAGENTS_DIR).join(CATALOG_FILE)).ok()?;
    let version = serde_json::from_slice::<CatalogVersion>(&bytes)
        .ok()?
        .schema_version;
    (version > CATALOG_SCHEMA_VERSION).then_some(version)
}

fn validate_subagent_id(value: &str) -> Result<(), RuntimeError> {
    let valid = value.strip_prefix("subagent_").is_some_and(|suffix| {
        suffix.len() == 32 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
    });
    if valid {
        Ok(())
    } else {
        Err(RuntimeError::InvalidParams("subagent_id".to_string()))
    }
}

#[cfg(test)]
#[path = "subagents_tests.rs"]
mod tests;
