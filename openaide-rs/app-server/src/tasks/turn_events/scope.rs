//! Where one session event's Chat write lands (ADR-0076). The Task's own Chat
//! and each Subagent's Chat are written by the same event handler and the same
//! row-edit rules; this module is the only place that knows which store call a
//! write becomes.

use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{AgentMessagePart, AgentMessageRole, AgentPlan, NormalizedMessage};
use crate::storage::task_journal::ToolTerminalAppend;

use super::TaskSessionEventSink;

/// The Chat a session event belongs to.
#[derive(Debug, Clone)]
pub(super) enum ChatScope {
    /// The Task's own session.
    Main,
    Subagent {
        native_session_id: String,
        subagent_id: String,
    },
}

impl ChatScope {
    /// The id that scopes generated row and Tool ids: the session id for the
    /// Task's Chat, the Subagent id for a Subagent's. Ids of the two never meet.
    pub(super) fn scope_id<'a>(&'a self, session_id: &'a str) -> &'a str {
        match self {
            Self::Main => session_id,
            Self::Subagent { subagent_id, .. } => subagent_id,
        }
    }
}

impl TaskSessionEventSink {
    pub(super) fn write_plan(
        &self,
        scope: &ChatScope,
        plan: AgentPlan,
        now: &str,
    ) -> Result<(), RuntimeError> {
        match scope {
            ChatScope::Main => self.update_plan(plan, now),
            ChatScope::Subagent {
                native_session_id, ..
            } => self
                .mutations
                .store()
                .update_subagent_plan(&self.task_id, native_session_id, plan)
                .map(|_| ()),
        }
    }

    pub(super) fn write_agent_message_part(
        &self,
        scope: &ChatScope,
        role: AgentMessageRole,
        phase: Option<crate::protocol::model::AgentMessagePhase>,
        message_id: String,
        part: AgentMessagePart,
        now: &str,
    ) -> Result<(), RuntimeError> {
        match scope {
            ChatScope::Main => self.commit_agent_message_part(role, phase, message_id, part, now),
            ChatScope::Subagent {
                native_session_id, ..
            } => self
                .mutations
                .store()
                .append_subagent_message_part(
                    &self.task_id,
                    native_session_id,
                    NormalizedMessage::AgentMessage {
                        id: message_id,
                        role,
                        phase,
                        parts: vec![part],
                        created_at: now.to_string(),
                    },
                )
                .map(|_| ()),
        }
    }

    /// A chunk of the child's own prompt, which only a Subagent's Chat records
    /// from live events.
    pub(super) fn write_subagent_user_chunk(
        &self,
        scope: &ChatScope,
        message_id: String,
        text: String,
        now: &str,
    ) -> Result<(), RuntimeError> {
        let ChatScope::Subagent {
            native_session_id, ..
        } = scope
        else {
            return Ok(());
        };
        self.mutations
            .store()
            .append_subagent_message_part(
                &self.task_id,
                native_session_id,
                NormalizedMessage::User {
                    id: message_id,
                    text,
                    created_at: now.to_string(),
                    attachments: Vec::new(),
                },
            )
            .map(|_| ())
    }

    /// Replaces or adds a Tool row; its details and terminal output go to the
    /// Task's artifacts in either Chat.
    pub(super) fn write_tool(
        &self,
        scope: &ChatScope,
        message: NormalizedMessage,
        terminal_appends: Vec<ToolTerminalAppend>,
        now: &str,
    ) -> Result<(), RuntimeError> {
        match scope {
            ChatScope::Main if terminal_appends.is_empty() => {
                self.upsert_session_tool(message, now)
            }
            ChatScope::Main => {
                self.upsert_session_tool_with_terminal(message, terminal_appends, now)
            }
            ChatScope::Subagent {
                native_session_id, ..
            } => self
                .mutations
                .store()
                .upsert_subagent_tool(&self.task_id, native_session_id, message, terminal_appends)
                .map(|_| ()),
        }
    }

    pub(super) fn write_terminal_outputs(
        &self,
        scope: &ChatScope,
        terminal_appends: Vec<ToolTerminalAppend>,
    ) -> Result<(), RuntimeError> {
        match scope {
            ChatScope::Main => self.mutations.append_terminal_outputs(
                &self.task_id,
                &self.session_id,
                terminal_appends,
            ),
            ChatScope::Subagent {
                native_session_id, ..
            } => self
                .mutations
                .store()
                .append_subagent_terminals(&self.task_id, native_session_id, terminal_appends)
                .map(|_| ()),
        }
    }

    pub(super) fn write_message(
        &self,
        scope: &ChatScope,
        message: NormalizedMessage,
        now: &str,
    ) -> Result<(), RuntimeError> {
        match scope {
            ChatScope::Main => self.append_session_message(message, now),
            ChatScope::Subagent {
                native_session_id, ..
            } => self
                .mutations
                .store()
                .append_subagent_message(&self.task_id, native_session_id, message, false)
                .map(|_| ()),
        }
    }
}
