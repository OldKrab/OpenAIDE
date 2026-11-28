//! Answers Subagent History and Tool detail subscriptions (ADR-0086): every current field, and
//! the content as `current`, `deltas` after the client's known version, or `full`.
//!
//! A Subagent History is versioned like a Task's Chat, by the number of its last `chat.log`
//! frame, and a Tool detail by its artifact sequence. Both are durable, so a copy cached before
//! an App Server restart resumes the same way as one cached a moment ago.

use std::time::Instant;

use openaide_app_server_protocol::errors::{ProtocolError, ProtocolErrorCode};
use openaide_app_server_protocol::ids::{ClientInstanceId, SubagentId, TaskId};
use openaide_app_server_protocol::snapshot::{
    ChatSnapshot, SubagentHistoryAvailability, SubagentHistorySnapshot,
};
use openaide_app_server_protocol::state::{ChatSync, TerminalOutputAppend, ToolTerminalSync};
use serde_json::json;

use super::chat_sync::{deltas, resolve, FullReason, Resolved};
use super::TaskSnapshotStore;
use super::{project_agent_plan, project_chat_page, project_tool_artifact, task_snapshot_error};
use crate::snapshots::{SubagentHistorySubscription, ToolDetailSubscription};

impl TaskSnapshotStore {
    pub(super) fn tool_detail_subscription(
        &self,
        client_instance_id: &ClientInstanceId,
        task_id: &TaskId,
        artifact_id: &str,
        known_version: Option<u64>,
    ) -> Result<ToolDetailSubscription, ProtocolError> {
        let started = Instant::now();
        self.authorize_task(client_instance_id, task_id)?;
        let (artifact, appends) = self
            .store
            .read_tool_artifact_since(task_id.as_str(), artifact_id, known_version)
            .map_err(task_snapshot_error)?;
        let version = artifact.revision;
        let mut details = project_tool_artifact(artifact).ok_or_else(|| ProtocolError {
            code: ProtocolErrorCode::NotFound,
            message: "Tool detail baseline is unavailable".to_string(),
            recoverable: true,
            target: None,
        })?;
        let terminal_sync = match known_version {
            Some(known) if known == version => ToolTerminalSync::Current,
            Some(known) if known < version => ToolTerminalSync::Deltas {
                appends: appends
                    .into_iter()
                    .map(|append| TerminalOutputAppend {
                        terminal_id: append.terminal_id,
                        data: append.data,
                    })
                    .collect(),
            },
            // No version, or one ahead of the artifact: the client cannot be brought current.
            _ => ToolTerminalSync::Full,
        };
        if !matches!(terminal_sync, ToolTerminalSync::Full) {
            details.terminal_outputs.clear();
        }
        let (outcome, append_count) = match &terminal_sync {
            ToolTerminalSync::Current => ("current", 0),
            ToolTerminalSync::Deltas { appends } => ("deltas", appends.len()),
            ToolTerminalSync::Full => ("full", 0),
        };
        crate::logging::info(
            "tool_detail_subscription_resolved",
            json!({
                "operation": "tool_detail_subscribe",
                "task_id": task_id.as_str(),
                "artifact_id": artifact_id,
                "outcome": outcome,
                "known_version": known_version,
                "version": version,
                "append_count": append_count,
                "duration_ms": started.elapsed().as_millis(),
            }),
        );
        Ok(ToolDetailSubscription {
            details,
            terminal_sync,
        })
    }

    pub(super) fn subagent_history_subscription(
        &self,
        client_instance_id: &ClientInstanceId,
        task_id: &TaskId,
        subagent_id: &SubagentId,
        known_version: Option<u64>,
    ) -> Result<SubagentHistorySubscription, ProtocolError> {
        let started = Instant::now();
        self.authorize_task(client_instance_id, task_id)?;
        let catalog = self
            .store
            .subagent_catalog(task_id.as_str())
            .map_err(task_snapshot_error)?;
        let Some(record) = catalog
            .entries
            .iter()
            .find(|entry| entry.subagent_id == subagent_id.as_str())
        else {
            return Err(ProtocolError {
                code: ProtocolErrorCode::NotFound,
                message: "Subagent is unavailable".to_string(),
                recoverable: false,
                target: None,
            });
        };
        let history = self
            .store
            .subagent_history(task_id.as_str(), subagent_id.as_str());
        let (snapshot, chat_version, chat_sync, full_reason) = match history {
            Ok(history) => {
                let version = history.revision;
                let availability = if history.messages.is_empty()
                    && matches!(
                        record.status,
                        crate::storage::subagents::SubagentStatusRecord::WaitingForActivity
                    ) {
                    SubagentHistoryAvailability::WaitingForActivity
                } else {
                    SubagentHistoryAvailability::Available
                };
                let current_plan = history.current_plan.map(project_agent_plan);
                let sync = self.subagent_chat_sync(
                    task_id,
                    subagent_id,
                    known_version,
                    version,
                    &history.messages,
                );
                match sync {
                    Ok(chat_sync) => (
                        SubagentHistorySnapshot {
                            task_id: task_id.clone(),
                            subagent_id: subagent_id.clone(),
                            availability,
                            chat: empty_chat(),
                            current_plan,
                            start_cursor: None,
                        },
                        version,
                        chat_sync,
                        None,
                    ),
                    Err(reason) => {
                        let total = history.messages.len();
                        // The same page rules as the Task's Chat: it starts on a turn
                        // boundary and its Tool rows are lightweight.
                        let start = crate::storage::message_store::chat_page_start(
                            &history.messages,
                            total.saturating_sub(self.tail_limit),
                            total,
                        );
                        let page = self
                            .store
                            .page_from_chat(
                                task_id.as_str(),
                                &history.messages,
                                &history.message_meta,
                                version,
                                start,
                                total,
                            )
                            .map_err(task_snapshot_error)?;
                        let chat = project_chat_page(page);
                        let start_cursor = chat.start_cursor.clone();
                        (
                            SubagentHistorySnapshot {
                                task_id: task_id.clone(),
                                subagent_id: subagent_id.clone(),
                                availability,
                                chat,
                                current_plan,
                                start_cursor,
                            },
                            version,
                            ChatSync::Full,
                            Some(reason),
                        )
                    }
                }
            }
            // The Chat cannot be read: the reply says so and carries version 0, which a client
            // holding no Chat offers as a base that no later reply may build on (the client
            // never retains an unavailable history).
            Err(_) => (
                SubagentHistorySnapshot {
                    task_id: task_id.clone(),
                    subagent_id: subagent_id.clone(),
                    availability: SubagentHistoryAvailability::Unavailable,
                    chat: empty_chat(),
                    current_plan: None,
                    start_cursor: None,
                },
                0,
                ChatSync::Full,
                Some(FullReason::Unresolvable),
            ),
        };
        let (outcome, change_count) = match &chat_sync {
            ChatSync::Current => ("current", 0),
            ChatSync::Deltas { changes } => ("deltas", changes.len()),
            ChatSync::Full => ("full", 0),
        };
        crate::logging::info(
            "subagent_history_subscription_resolved",
            json!({
                "operation": "subagent_history_subscribe",
                "task_id": task_id.as_str(),
                "subagent_id": subagent_id.as_str(),
                "outcome": outcome,
                "full_reason": full_reason.map(FullReason::name),
                "known_version": known_version,
                "chat_version": chat_version,
                "change_count": change_count,
                "available": snapshot.availability != SubagentHistoryAvailability::Unavailable,
                "duration_ms": started.elapsed().as_millis(),
            }),
        );
        Ok(SubagentHistorySubscription {
            history: snapshot,
            chat_version,
            chat_sync,
        })
    }

    /// How a reply brings the client's Chat to `version`, the version of the committed Chat
    /// that `messages` holds: nothing, the changes after the client's known version, or the
    /// reason it takes the whole Chat. The same rules as the Task's.
    fn subagent_chat_sync(
        &self,
        task_id: &TaskId,
        subagent_id: &SubagentId,
        known_version: Option<u64>,
        version: u64,
        messages: &[crate::storage::records::StoredMessage],
    ) -> Result<ChatSync, FullReason> {
        let known = known_version.ok_or(FullReason::NoKnownVersion)?;
        if known > version {
            return Err(FullReason::Ahead);
        }
        if known == version {
            return Ok(ChatSync::Current);
        }
        let frames = match resolve(self.store.subagent_chat_changes_since(
            task_id.as_str(),
            subagent_id.as_str(),
            known,
            version,
        ))? {
            Resolved::Current => return Ok(ChatSync::Current),
            Resolved::Frames(frames) => frames,
        };
        deltas(&frames, messages)
    }

    fn authorize_task(
        &self,
        client_instance_id: &ClientInstanceId,
        task_id: &TaskId,
    ) -> Result<(), ProtocolError> {
        let task = self
            .store
            .read_task(task_id.as_str())
            .map_err(task_snapshot_error)?;
        crate::tasks::access::require_client_task_access(&task, client_instance_id)
            .map_err(task_snapshot_error)
    }
}

/// The Chat of a `current` reply: the client keeps its own.
fn empty_chat() -> ChatSnapshot {
    ChatSnapshot {
        items: Vec::new(),
        has_more_before: false,
        has_messages: false,
        start_cursor: None,
        end_cursor: None,
    }
}
