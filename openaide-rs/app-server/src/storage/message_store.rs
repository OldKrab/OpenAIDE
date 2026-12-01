use std::time::{Duration, Instant};

use crate::agent::infer_saved_execute_presentation;
use crate::chat_history::ChatHistoryPolicy;
use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{
    ActivityStep, AgentMessageRole, ChatMessage, MessagePage, NormalizedMessage,
};
use crate::storage::records::{StoredMessage, TaskRecord};
use crate::storage::task_journal::{TaskProjection, TaskWrite};

use super::cursor;
use super::tool_artifacts::{
    legacy_view_presentation, lightweight_detail_summary, should_replace_input_summary,
};
use super::Store;

/// A Chat page is built under the protocol lock, so a slow one stalls every client's delivery.
const SLOW_CHAT_PAGE: Duration = Duration::from_millis(100);

#[cfg(test)]
mod agent_append;
#[cfg(test)]
mod mutations;
#[cfg(test)]
mod replace;
#[cfg(test)]
mod slow_page_tests;

#[cfg(test)]
pub(crate) use agent_append::AgentMessageAppend;

impl Store {
    #[cfg(test)]
    pub fn append_message(
        &self,
        task_id: &str,
        message: ChatMessage,
    ) -> Result<StoredMessage, RuntimeError> {
        let mut projection = self.task_journal().load(task_id)?;
        let sequence = projection
            .messages
            .last()
            .map(|item| item.sequence + 1)
            .unwrap_or(1);
        let stored = StoredMessage {
            sequence,
            chat: message,
        };
        projection.messages.push(stored.clone());
        advance_message_meta(&mut projection, 0);
        self.commit_task_projection(projection)?;
        Ok(stored)
    }

    #[cfg(test)]
    pub fn upsert_message_by_identity(
        &self,
        task_id: &str,
        mut message: ChatMessage,
    ) -> Result<StoredMessage, RuntimeError> {
        let mut projection = self.task_journal().load(task_id)?;
        let updated = if let Some(stored) = projection
            .messages
            .iter_mut()
            .find(|stored| stored.chat.identity == message.identity)
        {
            message
                .message
                .preserve_tool_permission_outcomes_from(&stored.chat.message);
            message.cursor = stored.chat.cursor.clone();
            message.message_id = stored.chat.message_id.clone();
            message
                .message
                .preserve_created_at_from(&stored.chat.message);
            stored.chat = message;
            stored.clone()
        } else {
            let sequence = projection
                .messages
                .last()
                .map(|item| item.sequence + 1)
                .unwrap_or(1);
            message.cursor = cursor::from_sequence(sequence);
            let stored = StoredMessage {
                sequence,
                chat: message,
            };
            projection.messages.push(stored.clone());
            stored
        };
        advance_message_meta(&mut projection, 0);
        self.commit_task_projection(projection)?;
        Ok(updated)
    }

    pub fn tail_page(&self, task_id: &str, limit: usize) -> Result<MessagePage, RuntimeError> {
        self.read_task_with_tail(task_id, limit)
            .map(|(_, page)| page)
    }

    /// The Task record and the Chat tail page cut from one committed projection, so the
    /// record's revision, the page and its Chat version describe the same state.
    pub fn read_task_with_tail(
        &self,
        task_id: &str,
        limit: usize,
    ) -> Result<(TaskRecord, MessagePage), RuntimeError> {
        let limit = limit.clamp(1, 500);
        let projection = self.task_journal().load(task_id)?;
        let total = projection.messages.len();
        let start = chat_page_start(&projection.messages, total.saturating_sub(limit), total);
        let page = self.page_from_projection(&projection, start, total)?;
        Ok((projection.task, page))
    }

    pub fn page_before(
        &self,
        task_id: &str,
        before_cursor: &str,
        limit: usize,
    ) -> Result<MessagePage, RuntimeError> {
        let projection = self.task_journal().load(task_id)?;
        self.page_before_in_chat(
            task_id,
            &projection.messages,
            &projection.message_meta,
            projection.chat_version,
            before_cursor,
            limit,
        )
    }

    /// The page of any Chat that ends before `before_cursor`.
    pub(crate) fn page_before_in_chat(
        &self,
        task_id: &str,
        messages: &[StoredMessage],
        meta: &crate::storage::records::MessageMeta,
        chat_version: u64,
        before_cursor: &str,
        limit: usize,
    ) -> Result<MessagePage, RuntimeError> {
        let limit = limit.clamp(1, 500);
        let end = page_before_index(messages, before_cursor)?;
        let start = chat_page_start(messages, end.saturating_sub(limit), end);
        self.page_from_chat(task_id, messages, meta, chat_version, start, end)
    }

    /// Reads a Task's Chat in place under the store's read lock, without cloning it. The
    /// callback must be short and must not call back into storage. Hydrates the Task when
    /// this process has not loaded it.
    pub(crate) fn inspect_messages<T>(
        &self,
        task_id: &str,
        inspect: impl FnOnce(&[StoredMessage]) -> T,
    ) -> Result<T, RuntimeError> {
        self.task_journal()
            .inspect_projection(task_id, |projection| inspect(&projection.messages))
    }

    pub fn read_messages(&self, task_id: &str) -> Result<Vec<StoredMessage>, RuntimeError> {
        #[cfg(test)]
        self.inner
            .message_file_read_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(self.task_journal().load(task_id)?.messages)
    }

    /// Checks measured Chat and Tool-artifact reclaim thresholds at an idle boundary.
    /// A Task this process has not loaded is skipped: it gained no reclaimable
    /// bytes here, and loading it would migrate its Chat beyond the reach of an
    /// older App Server, so startup and periodic maintenance migrate nothing
    /// (ADR-0078).
    pub(crate) fn maintain_task_storage(&self, task_id: &str) -> Result<(), RuntimeError> {
        if !self.task_journal().is_loaded(task_id) {
            return Ok(());
        }
        self.task_journal()
            .submit(TaskWrite::compaction_if_worthwhile_barrier(
                task_id.to_string(),
            ))?
            .wait()?;
        Ok(())
    }

    pub fn message_history_version(&self, task_id: &str) -> Result<u64, RuntimeError> {
        Ok(self.task_journal().load(task_id)?.message_meta.version)
    }

    pub fn local_history_updated_at(&self, task_id: &str) -> Result<String, RuntimeError> {
        Ok(self
            .task_journal()
            .load(task_id)?
            .message_meta
            .local_history_updated_at)
    }

    pub fn message_history_has_messages(&self, task_id: &str) -> Result<bool, RuntimeError> {
        Ok(!self.task_journal().load(task_id)?.messages.is_empty())
    }

    #[cfg(test)]
    pub(super) fn replace_projection_messages(
        &self,
        mut projection: TaskProjection,
        messages: Vec<StoredMessage>,
        minimum_updated_at: u128,
    ) -> Result<(), RuntimeError> {
        projection.messages = messages;
        advance_message_meta(&mut projection, minimum_updated_at);
        self.commit_task_projection(projection)
    }

    #[cfg(test)]
    pub(super) fn commit_task_projection(
        &self,
        projection: TaskProjection,
    ) -> Result<(), RuntimeError> {
        #[cfg(test)]
        self.inner
            .message_file_write_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.task_journal()
            .submit(TaskWrite::barrier_replace_projection(
                projection,
                Vec::new(),
            ))?
            .wait()?;
        Ok(())
    }

    pub(crate) fn page_from_projection(
        &self,
        projection: &TaskProjection,
        start: usize,
        end: usize,
    ) -> Result<MessagePage, RuntimeError> {
        self.page_from_chat(
            &projection.task.task_id,
            &projection.messages,
            &projection.message_meta,
            projection.chat_version,
            start,
            end,
        )
    }

    /// Builds one page of any Chat, the Task's or a Subagent's, with the same
    /// lightweight Tool rows: heavy details stay in the Task's artifacts.
    pub(crate) fn page_from_chat(
        &self,
        task_id: &str,
        messages: &[StoredMessage],
        meta: &crate::storage::records::MessageMeta,
        chat_version: u64,
        start: usize,
        end: usize,
    ) -> Result<MessagePage, RuntimeError> {
        let started = Instant::now();
        let mut artifact_reads = 0;
        let items = messages[start..end]
            .iter()
            .map(|message| {
                self.with_lightweight_tool_summaries(task_id, &message.chat, &mut artifact_reads)
            })
            .collect::<Vec<_>>();
        log_slow_chat_page(task_id, items.len(), artifact_reads, started.elapsed());
        Ok(MessagePage {
            task_id: task_id.to_string(),
            start_cursor: items.first().map(|message| message.cursor.clone()),
            end_cursor: items.last().map(|message| message.cursor.clone()),
            has_before: start > 0,
            total_count: messages.len() as u64,
            version: meta.version,
            chat_version,
            items,
        })
    }

    fn with_lightweight_tool_summaries(
        &self,
        task_id: &str,
        message: &ChatMessage,
        artifact_reads: &mut usize,
    ) -> ChatMessage {
        let mut message = message.clone();
        let NormalizedMessage::Activity { steps, .. } = &mut message.message else {
            return message;
        };
        for step in steps {
            let ActivityStep::Tool {
                name,
                presentation,
                input_summary,
                detail_artifact_id,
                details,
                ..
            } = step
            else {
                continue;
            };
            let needs_summary = should_replace_input_summary(name, input_summary.as_deref());
            // Legacy execute rows either have no semantic hint or retain the
            // pre-migration full paths used by read presentations.
            let needs_execute_presentation = name == "execute"
                && presentation.as_ref().is_none_or(|presentation| {
                    let [action] = presentation.actions.as_slice() else {
                        return false;
                    };
                    action.kind() == crate::protocol::model::ToolPresentationKind::Read
                        && action.subjects().is_some_and(|subjects| {
                            subjects
                                .iter()
                                .any(|subject| subject.contains('/') || subject.contains('\\'))
                        })
                });
            let needs_view_presentation = name == "read"
                && presentation.is_none()
                && input_summary
                    .as_deref()
                    .is_some_and(|summary| summary.eq_ignore_ascii_case("name view_image"));
            let needs_presentation = needs_execute_presentation || needs_view_presentation;
            if !needs_summary && !needs_presentation {
                continue;
            }
            if needs_execute_presentation {
                *presentation = details
                    .as_deref()
                    .and_then(|details| details.input.as_ref())
                    .and_then(|input| infer_saved_execute_presentation(&input.command));
            }
            if needs_view_presentation {
                *presentation = details.as_deref().and_then(legacy_view_presentation);
            }
            if details.is_some() {
                continue;
            }
            let Some(artifact_id) = detail_artifact_id.as_deref() else {
                continue;
            };
            *artifact_reads += 1;
            if let Ok(details) = self.read_tool_artifact(task_id, artifact_id) {
                if needs_summary {
                    if let Some(summary) = lightweight_detail_summary(&details) {
                        *input_summary = Some(summary);
                    }
                }
                if needs_execute_presentation {
                    *presentation = details
                        .input
                        .as_ref()
                        .and_then(|input| infer_saved_execute_presentation(&input.command));
                }
                if needs_view_presentation {
                    *presentation = legacy_view_presentation(&details);
                }
            }
        }
        message
    }
}

fn log_slow_chat_page(task_id: &str, item_count: usize, artifact_reads: usize, elapsed: Duration) {
    if elapsed < SLOW_CHAT_PAGE {
        return;
    }
    crate::logging::info(
        "chat_page_build_slow",
        serde_json::json!({
            "operation": "chat_page_build",
            "task_id": task_id,
            "item_count": item_count,
            "artifact_read_count": artifact_reads,
            "duration_ms": elapsed.as_millis() as u64,
        }),
    );
}

pub(crate) fn advance_message_meta(projection: &mut TaskProjection, minimum_updated_at: u128) {
    crate::storage::chat_edit::advance_meta(
        &projection.task.task_id,
        &projection.messages,
        &mut projection.message_meta,
        minimum_updated_at,
    );
}

const TARGET_CHAT_TURNS: usize = 10;
const MAX_SEMANTIC_WINDOW_RECORDS: usize = 500;

pub(crate) fn chat_page_start(
    messages: &[StoredMessage],
    requested_start: usize,
    end: usize,
) -> usize {
    if requested_start == 0 || requested_start >= messages.len() {
        return requested_start;
    }
    let scan_floor = end.saturating_sub(MAX_SEMANTIC_WINDOW_RECORDS);
    let mut turn_start = None;
    let mut user_turns = 0;
    for index in (scan_floor..end).rev() {
        if matches!(
            &messages[index].chat.message,
            NormalizedMessage::User { .. }
        ) {
            turn_start = Some(index);
            user_turns += 1;
            if user_turns == TARGET_CHAT_TURNS {
                break;
            }
        }
    }
    let requested_start = turn_start
        .map(|turn_start| requested_start.min(turn_start))
        .unwrap_or(requested_start);
    if !matches!(
        &messages[requested_start].chat.message,
        NormalizedMessage::Activity { .. }
            | NormalizedMessage::AgentMessage {
                role: AgentMessageRole::Thought,
                ..
            }
    ) {
        return requested_start;
    }
    let mut run_start = requested_start;
    while run_start > 0
        && matches!(
            &messages[run_start].chat.message,
            NormalizedMessage::Activity { .. }
                | NormalizedMessage::AgentMessage {
                    role: AgentMessageRole::Thought,
                    ..
                }
        )
    {
        run_start -= 1;
    }
    if matches!(
        &messages[run_start].chat.message,
        NormalizedMessage::User { .. }
    ) {
        run_start
    } else {
        run_start + 1
    }
}

fn page_before_index(
    messages: &[StoredMessage],
    before_cursor: &str,
) -> Result<usize, RuntimeError> {
    if let Ok(before) = cursor::to_sequence(before_cursor) {
        if let Some(index) = messages
            .iter()
            .position(|message| message.sequence == before)
        {
            return Ok(index);
        }
    }
    messages
        .iter()
        .position(|message| message.chat.cursor == before_cursor)
        .ok_or_else(|| RuntimeError::InvalidParams("before_cursor".to_string()))
}

#[allow(dead_code)]
fn _default_tail_limit() -> usize {
    ChatHistoryPolicy::default().task_snapshot_tail_limit()
}
