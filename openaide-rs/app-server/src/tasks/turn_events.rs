mod background_work;
mod commands;
mod compaction;
mod config;
mod permissions;
mod questions;
#[cfg(test)]
mod released_subagent_tests;
#[cfg(test)]
mod replayed_subagent_tests;
mod replayed_subagents;
mod scope;
mod session;
#[cfg(test)]
mod subagent_chat_tests;
#[cfg(test)]
mod subagent_sync_tests;
#[cfg(test)]
pub(crate) mod tests;
mod text_chunks;

use crate::agent::events::{
    AgentContextUsage, AgentEvent, AgentPermissionOutcome, AgentPermissionRequest, AgentTurnUsage,
};
use crate::agent::normalizer::normalize_event;
use crate::agent::status_cache::AgentStatusCache;
use crate::agent::{AgentEventSink, TurnCancellation};
use crate::protocol::errors::RuntimeError;
use crate::protocol::model::NormalizedMessage;
use crate::server_requests::ServerRequestRuntime;
use crate::tasks::mutation::{TaskCommitOptions, TaskMutationResult, TaskMutations};
use crate::time::now_string;

use self::commands::{update_task_commands, CommandsUpdateTarget};
use self::config::{update_task_config_options, ConfigUpdateTarget};
use self::scope::ChatScope;
use self::text_chunks::{TextChannel, TextChunkRoutes};
use crate::storage::chat_edit::{reduce_plan, PlanReduction, PlanState};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Clone, Copy)]
enum CatalogUpdateSource<'a> {
    BoundSession { session_id: &'a str },
}

impl CatalogUpdateSource<'_> {
    fn matches(self, task: &crate::storage::records::TaskRecord) -> bool {
        match self {
            Self::BoundSession { session_id } => {
                task.agent_session_id.as_deref() == Some(session_id)
            }
        }
    }
}

pub(crate) struct TaskEventSink {
    mutations: TaskMutations,
    task_id: String,
    turn_id: String,
    session_sink: Arc<TaskSessionEventSink>,
    server_requests: ServerRequestRuntime,
    cancellation: TurnCancellation,
}

impl TaskEventSink {
    pub(crate) fn with_session_sink(
        mutations: TaskMutations,
        task_id: String,
        turn_id: String,
        session_sink: Arc<TaskSessionEventSink>,
        server_requests: ServerRequestRuntime,
        cancellation: TurnCancellation,
    ) -> Self {
        Self {
            mutations,
            task_id,
            turn_id,
            session_sink,
            server_requests,
            cancellation,
        }
    }

    #[cfg(test)]
    pub(crate) fn new(
        mutations: TaskMutations,
        task_id: String,
        turn_id: String,
        server_requests: ServerRequestRuntime,
        cancellation: TurnCancellation,
    ) -> Self {
        let session_sink = Arc::new(TaskSessionEventSink::new(
            mutations.clone(),
            task_id.clone(),
            "session_1".to_string(),
            server_requests.clone(),
        ));
        Self::with_session_sink(
            mutations,
            task_id,
            turn_id,
            session_sink,
            server_requests,
            cancellation,
        )
    }
}

pub(crate) struct TaskSessionEventSink {
    mutations: TaskMutations,
    task_id: String,
    session_id: String,
    native_catalog: Option<crate::native_sessions::catalog::NativeSessionCatalog>,
    server_requests: ServerRequestRuntime,
    /// Receives account limits an Agent reports on this session; they belong to the Agent.
    agent_statuses: AgentStatusCache,
    text_chunk_routes: TextChunkRoutes,
    subagent_text_chunk_routes: Mutex<HashMap<String, TextChunkRoutes>>,
    emission_lock: Mutex<()>,
}

impl TaskSessionEventSink {
    pub(crate) fn session_id(&self) -> &str {
        &self.session_id
    }

    pub(crate) fn new(
        mutations: TaskMutations,
        task_id: String,
        session_id: String,
        server_requests: ServerRequestRuntime,
    ) -> Self {
        Self {
            mutations,
            task_id,
            session_id: session_id.clone(),
            native_catalog: None,
            server_requests,
            agent_statuses: AgentStatusCache::default(),
            text_chunk_routes: TextChunkRoutes::new(session_id),
            subagent_text_chunk_routes: Mutex::default(),
            emission_lock: Mutex::new(()),
        }
    }

    pub(crate) fn with_native_catalog(
        mut self,
        native_catalog: Option<crate::native_sessions::catalog::NativeSessionCatalog>,
    ) -> Self {
        self.native_catalog = native_catalog;
        self
    }

    pub(crate) fn with_agent_statuses(mut self, agent_statuses: AgentStatusCache) -> Self {
        self.agent_statuses = agent_statuses;
        self
    }
}

impl AgentEventSink for TaskEventSink {
    fn emit(&self, event: AgentEvent) -> Result<(), RuntimeError> {
        self.session_sink.handle_session_update(event)
    }

    fn request_permission(
        &self,
        request: AgentPermissionRequest,
    ) -> Result<AgentPermissionOutcome, RuntimeError> {
        self.handle_permission_request(request)
    }
}

impl TaskSessionEventSink {
    /// Handles one event of the Task's own session.
    fn handle_session_update(&self, event: AgentEvent) -> Result<(), RuntimeError> {
        let _guard = self.emission_lock.lock().expect("event sink lock poisoned");
        self.handle_scoped_update(&ChatScope::Main, event)
    }

    /// Handles one session event for the Chat it belongs to: the Task's own or a
    /// Subagent's. Both Chats follow one set of rules (ADR-0076); the scope
    /// decides only where a write lands and which Task-wide facts an event may
    /// change. A Subagent's Chat has no compaction, background-work or
    /// account-limit rows, and the Task owns its config, commands and usage.
    /// The caller holds the emission lock.
    fn handle_scoped_update(
        &self,
        scope: &ChatScope,
        mut event: AgentEvent,
    ) -> Result<(), RuntimeError> {
        let now = now_string();
        let main = matches!(scope, ChatScope::Main);
        // A status-only change: it must not close the text run it arrives inside.
        if let AgentEvent::BackgroundWork(work) = event {
            return if main {
                self.update_background_work(work, &now)
            } else {
                // Background commands of a child session never hold the Task turn.
                Ok(())
            };
        }
        if let AgentEvent::BackgroundCommandFinished {
            tool_call_id,
            outcome,
        } = event
        {
            return if main {
                self.record_background_command_outcome(&tool_call_id, outcome, &now)
            } else {
                Ok(())
            };
        }
        if let AgentEvent::AccountLimits(update) = event {
            // Agent-level state: it changes no Task record and must not break a text route.
            if main {
                self.agent_statuses
                    .record_account_limits(&update.agent_id, update.change);
            }
            return Ok(());
        }
        // These end a text run in either Chat but change Task-wide facts only
        // when the Task's own session reports them.
        if let AgentEvent::ConfigOptionsChanged(catalog) = event {
            self.finish_scoped_text_routes(scope);
            return if main {
                self.update_task_config_options(catalog, &now)
            } else {
                Ok(())
            };
        }
        if let AgentEvent::CommandsChanged(catalog) = event {
            self.finish_scoped_text_routes(scope);
            return if main {
                self.update_task_commands(catalog, &now)
            } else {
                Ok(())
            };
        }
        if let AgentEvent::ContextUsage(usage) = event {
            self.finish_scoped_text_routes(scope);
            return if main {
                self.update_context_usage(usage)
            } else {
                Ok(())
            };
        }
        if let AgentEvent::TurnUsage(usage) = event {
            self.finish_scoped_text_routes(scope);
            return if main {
                self.update_turn_usage(usage)
            } else {
                Ok(())
            };
        }
        if let AgentEvent::Compaction {
            compaction_id,
            change,
        } = event
        {
            self.finish_scoped_text_routes(scope);
            return if main {
                self.update_compaction(&compaction_id, change, &now)
            } else {
                Ok(())
            };
        }
        if let AgentEvent::Plan(plan) = event {
            self.finish_scoped_text_routes(scope);
            return self.write_plan(scope, plan, &now);
        }
        if let AgentEvent::MessageChunk {
            role,
            phase,
            part,
            source_message_id,
        } = event
        {
            let channel = match role {
                crate::protocol::model::AgentMessageRole::Agent => TextChannel::Agent,
                crate::protocol::model::AgentMessageRole::Thought => TextChannel::Thought,
            };
            match channel {
                TextChannel::User => {
                    self.finish_anonymous_text_run(scope);
                    self.finish_anonymous_thought_run(scope);
                }
                TextChannel::Agent => self.finish_anonymous_thought_run(scope),
                TextChannel::Thought => self.finish_anonymous_text_run(scope),
            }
            let anonymous_non_text = source_message_id.is_none()
                && !matches!(&part, crate::protocol::model::AgentMessagePart::Text { .. });
            let message_id = self.with_text_routes(scope, |routes| {
                routes.message_id(channel, source_message_id)
            });
            let result = self.write_agent_message_part(scope, role, phase, message_id, part, &now);
            if anonymous_non_text {
                self.with_text_routes(scope, |routes| routes.finish_anonymous(channel));
            }
            return result;
        }
        if let (
            AgentEvent::UserMessageChunk {
                text,
                source_message_id,
            },
            ChatScope::Subagent { .. },
        ) = (&event, scope)
        {
            self.finish_anonymous_text_run(scope);
            self.finish_anonymous_thought_run(scope);
            let message_id = self.with_text_routes(scope, |routes| {
                routes.message_id(TextChannel::User, source_message_id.clone())
            });
            return self.write_subagent_user_chunk(scope, message_id, text.clone(), &now);
        }
        self.finish_scoped_text_routes(scope);
        let scope_id = scope.scope_id(&self.session_id).to_string();
        if let AgentEvent::ToolUpdate(mut update) = event {
            let terminal_appends = update
                .terminal_appends
                .into_iter()
                .map(|append| crate::storage::task_journal::ToolTerminalAppend {
                    artifact_id: crate::storage::tool_artifacts::tool_artifact_id(
                        &format!("acp_tool:{scope_id}:{}", append.tool_call_id),
                        0,
                    ),
                    terminal_id: append.terminal_id,
                    data: append.data,
                })
                .collect::<Vec<_>>();
            let Some(mut tool_call) = update.summary.take() else {
                if terminal_appends.is_empty() {
                    return Ok(());
                }
                return self.write_terminal_outputs(scope, terminal_appends);
            };
            tool_call.scope_id = Some(scope_id);
            let message = normalize_event(AgentEvent::ToolCall(tool_call), &now);
            return self.write_tool(scope, message, terminal_appends, &now);
        }
        if let AgentEvent::ToolCall(tool_call) = &mut event {
            if main {
                tool_call.scope_id.get_or_insert(scope_id);
            } else {
                tool_call.scope_id = Some(scope_id);
            }
            return self.write_tool(scope, normalize_event(event, &now), Vec::new(), &now);
        }
        if let AgentEvent::Subagent(subagent) = &event {
            self.append_codex_subagent_interaction(
                subagent,
                if main { "Main Agent" } else { "Parent Agent" },
                &now,
            )?;
            return self.write_tool(scope, normalize_event(event, &now), Vec::new(), &now);
        }
        self.write_message(scope, normalize_event(event, &now), &now)
    }

    fn finish_anonymous_text_run(&self, scope: &ChatScope) {
        self.with_text_routes(scope, |routes| routes.finish_anonymous(TextChannel::Agent));
    }

    fn finish_anonymous_thought_run(&self, scope: &ChatScope) {
        self.with_text_routes(scope, |routes| {
            routes.finish_anonymous(TextChannel::Thought)
        });
    }

    fn finish_scoped_text_routes(&self, scope: &ChatScope) {
        self.with_text_routes(scope, |routes| routes.finish_all_anonymous());
    }

    /// Sourced messages need no inferred lifetime. Anonymous ACP chunks must also
    /// stop at accepted User messages, which are persisted outside session/update.
    pub(super) fn finish_anonymous_text_routes(&self) {
        self.finish_scoped_text_routes(&ChatScope::Main);
    }

    /// Runs `f` with the text routes of the Chat `scope` names; each Chat
    /// correlates its own anonymous chunks.
    fn with_text_routes<R>(&self, scope: &ChatScope, f: impl FnOnce(&TextChunkRoutes) -> R) -> R {
        match scope {
            ChatScope::Main => f(&self.text_chunk_routes),
            ChatScope::Subagent { subagent_id, .. } => {
                let mut routes = self
                    .subagent_text_chunk_routes
                    .lock()
                    .expect("Subagent text route lock poisoned");
                f(routes
                    .entry(subagent_id.clone())
                    .or_insert_with(|| TextChunkRoutes::new(subagent_id.clone())))
            }
        }
    }

    fn update_plan(
        &self,
        plan: crate::protocol::model::AgentPlan,
        now: &str,
    ) -> Result<(), RuntimeError> {
        let all_completed = !plan.entries.is_empty()
            && plan
                .entries
                .iter()
                .all(|entry| entry.status == crate::protocol::model::AgentPlanStatus::Completed);
        self.mutations.commit_existing_task(
            &self.task_id,
            TaskCommitOptions {
                refresh_message_history: all_completed,
                response_snapshot_tail_limit: None,
            },
            |ctx| {
                if ctx.task().agent_session_id.as_deref() != Some(self.session_id.as_str()) {
                    return Ok(TaskMutationResult::Unchanged);
                }
                let state = PlanState {
                    current_plan: ctx.task().current_plan.clone(),
                    completed_plan_message_id: ctx.task().completed_plan_message_id.clone(),
                };
                let PlanReduction::Changed {
                    state,
                    completed_row,
                } = reduce_plan(&state, plan, now, &self.session_id)
                else {
                    return Ok(TaskMutationResult::Unchanged);
                };
                if let Some(row) = completed_row {
                    ctx.upsert_message_with_details(row)?;
                }
                let task = ctx.task_mut();
                task.current_plan = state.current_plan;
                task.completed_plan_message_id = state.completed_plan_message_id;
                task.updated_at = now.to_string();
                Ok(TaskMutationResult::Changed)
            },
        )?;
        Ok(())
    }

    fn commit_agent_message_part(
        &self,
        role: crate::protocol::model::AgentMessageRole,
        phase: Option<crate::protocol::model::AgentMessagePhase>,
        message_id: String,
        part: crate::protocol::model::AgentMessagePart,
        now: &str,
    ) -> Result<(), RuntimeError> {
        let text_bytes = match &part {
            crate::protocol::model::AgentMessagePart::Text { text } => Some(text.len()),
            _ => None,
        };
        if let crate::protocol::model::AgentMessagePart::Text { text } = &part {
            match self.mutations.stream_agent_message_text(
                &self.task_id,
                &self.session_id,
                role,
                &message_id,
                text,
                now,
            )? {
                crate::tasks::mutation::AgentMessageTextStreamOutcome::Admitted
                | crate::tasks::mutation::AgentMessageTextStreamOutcome::IgnoredStaleSession => {
                    return Ok(())
                }
                crate::tasks::mutation::AgentMessageTextStreamOutcome::NeedsMessageCommit => {}
            }
        }
        let message = NormalizedMessage::AgentMessage {
            id: message_id,
            role,
            phase,
            parts: vec![part],
            created_at: now.to_string(),
        };
        let started = Instant::now();
        self.mutations.commit_existing_task(
            &self.task_id,
            TaskCommitOptions {
                refresh_message_history: true,
                response_snapshot_tail_limit: None,
            },
            |ctx| {
                if ctx.task().agent_session_id.as_deref() != Some(self.session_id.as_str()) {
                    return Ok(TaskMutationResult::Unchanged);
                }
                ctx.append_agent_message_part(message)?;
                ctx.task_mut().updated_at = now.to_string();
                Ok(TaskMutationResult::Changed)
            },
        )?;
        let elapsed = started.elapsed();
        if elapsed.as_millis() >= 50 {
            crate::logging::warn(
                "agent_message_part_commit_slow",
                serde_json::json!({
                    "task_id": self.task_id,
                    "duration_ms": elapsed.as_millis(),
                    "text_bytes": text_bytes,
                }),
            );
        }
        Ok(())
    }

    fn update_task_commands(
        &self,
        catalog: crate::protocol::model::AgentCommandsCatalog,
        now: &str,
    ) -> Result<(), RuntimeError> {
        update_task_commands(
            CommandsUpdateTarget {
                mutations: &self.mutations,
                task_id: &self.task_id,
            },
            catalog,
            now,
            CatalogUpdateSource::BoundSession {
                session_id: &self.session_id,
            },
        )
    }

    fn append_session_message(
        &self,
        message: NormalizedMessage,
        now: &str,
    ) -> Result<(), RuntimeError> {
        self.mutations.commit_existing_task(
            &self.task_id,
            TaskCommitOptions {
                refresh_message_history: true,
                response_snapshot_tail_limit: None,
            },
            |ctx| {
                if ctx.task().agent_session_id.as_deref() != Some(self.session_id.as_str()) {
                    return Ok(TaskMutationResult::Unchanged);
                }

                ctx.append_message(message)?;
                let task = ctx.task_mut();
                task.updated_at = now.to_string();
                Ok(TaskMutationResult::Changed)
            },
        )?;
        Ok(())
    }

    fn upsert_session_tool(
        &self,
        message: NormalizedMessage,
        now: &str,
    ) -> Result<(), RuntimeError> {
        self.mutations.commit_existing_task(
            &self.task_id,
            TaskCommitOptions {
                refresh_message_history: true,
                response_snapshot_tail_limit: None,
            },
            |ctx| {
                if ctx.task().agent_session_id.as_deref() != Some(self.session_id.as_str()) {
                    return Ok(TaskMutationResult::Unchanged);
                }
                ctx.upsert_message_with_details(message)?;
                ctx.task_mut().updated_at = now.to_string();
                Ok(TaskMutationResult::Changed)
            },
        )?;
        Ok(())
    }

    fn upsert_session_tool_with_terminal(
        &self,
        message: NormalizedMessage,
        terminal_appends: Vec<crate::storage::task_journal::ToolTerminalAppend>,
        now: &str,
    ) -> Result<(), RuntimeError> {
        self.mutations.commit_existing_task(
            &self.task_id,
            TaskCommitOptions {
                refresh_message_history: true,
                response_snapshot_tail_limit: None,
            },
            |ctx| {
                if ctx.task().agent_session_id.as_deref() != Some(self.session_id.as_str()) {
                    return Ok(TaskMutationResult::Unchanged);
                }
                ctx.upsert_message_with_details(message)?;
                for append in terminal_appends {
                    ctx.append_terminal(append.artifact_id, append.terminal_id, append.data);
                }
                ctx.task_mut().updated_at = now.to_string();
                Ok(TaskMutationResult::Changed)
            },
        )?;
        Ok(())
    }

    fn update_task_config_options(
        &self,
        catalog: crate::protocol::model::ConfigOptionsCatalog,
        now: &str,
    ) -> Result<(), RuntimeError> {
        update_task_config_options(
            ConfigUpdateTarget {
                mutations: &self.mutations,
                task_id: &self.task_id,
            },
            catalog,
            now,
            CatalogUpdateSource::BoundSession {
                session_id: &self.session_id,
            },
        )
    }

    fn update_context_usage(&self, usage: AgentContextUsage) -> Result<(), RuntimeError> {
        self.mutations.commit_existing_task(
            &self.task_id,
            TaskCommitOptions::metadata(),
            |ctx| {
                if ctx.task().agent_session_id.as_deref() != Some(self.session_id.as_str()) {
                    return Ok(TaskMutationResult::Unchanged);
                }
                let next = crate::protocol::model::TaskContextUsage {
                    used_tokens: usage.used_tokens,
                    capacity_tokens: usage.capacity_tokens,
                    cost: usage
                        .cost
                        .map(|cost| crate::protocol::model::TaskUsageCost {
                            amount: cost.amount,
                            currency: cost.currency,
                        }),
                    last_turn: None,
                };
                if ctx.task().context_usage.as_ref() == Some(&next) {
                    return Ok(TaskMutationResult::Unchanged);
                }
                ctx.task_mut().context_usage = Some(next);
                Ok(TaskMutationResult::Changed)
            },
        )?;
        Ok(())
    }

    fn update_turn_usage(&self, usage: AgentTurnUsage) -> Result<(), RuntimeError> {
        self.mutations.commit_existing_task(
            &self.task_id,
            TaskCommitOptions::metadata(),
            |ctx| {
                if ctx.task().agent_session_id.as_deref() != Some(self.session_id.as_str()) {
                    return Ok(TaskMutationResult::Unchanged);
                }
                let next = crate::protocol::model::TaskTurnUsage {
                    total_tokens: usage.total_tokens,
                    input_tokens: usage.input_tokens,
                    output_tokens: usage.output_tokens,
                    reasoning_tokens: usage.reasoning_tokens,
                    cached_read_tokens: usage.cached_read_tokens,
                    cached_write_tokens: usage.cached_write_tokens,
                };
                if ctx.task().last_turn_usage.as_ref() == Some(&next) {
                    return Ok(TaskMutationResult::Unchanged);
                }
                ctx.task_mut().last_turn_usage = Some(next);
                Ok(TaskMutationResult::Changed)
            },
        )?;
        Ok(())
    }
}
