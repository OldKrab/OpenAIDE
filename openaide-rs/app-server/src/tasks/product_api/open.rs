use openaide_app_server_protocol::errors::ProtocolError;
use openaide_app_server_protocol::ids::ClientInstanceId;
use openaide_app_server_protocol::snapshot::TaskHistorySyncSnapshot;
use openaide_app_server_protocol::task::{
    TaskMarkReadParams, TaskOpenParams, TaskReloadNativeSessionParams,
};

use crate::logging;
use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{
    ActivityStatus, ActivityStep, AgentListedSession, NormalizedMessage,
    TaskStatus as LegacyTaskStatus,
};
use crate::storage::records::{TaskLifecycle, TaskRecord};
use crate::tasks::mutation::TaskMutationResult;
use crate::tasks::native_session_service::HistoryRefreshRequest;
use crate::tasks::native_session_service::OpenSessionResumeOutcome;

use super::unwatched_history::UnwatchedHistory;
use super::{protocol_error_from_runtime, TaskProductApi};

pub(crate) trait TaskOpenWorkflow: Send + Sync {
    /// Commits the open and acknowledges it (ADR-0074). The Task subscription carries
    /// every state change the open makes, so no Task copy is built here.
    fn open_for_client(
        &self,
        client_instance_id: &ClientInstanceId,
        params: TaskOpenParams,
    ) -> Result<(), ProtocolError>;
    /// Commits clearing unread and attention, and acknowledges it like the open.
    fn mark_read_for_client(
        &self,
        client_instance_id: &ClientInstanceId,
        params: TaskMarkReadParams,
    ) -> Result<(), ProtocolError>;
    /// Replays the Native Session and acknowledges it like the open.
    fn reload_native_session_for_client(
        &self,
        _client_instance_id: &ClientInstanceId,
        _params: TaskReloadNativeSessionParams,
    ) -> Result<(), ProtocolError> {
        Err(ProtocolError {
            code: openaide_app_server_protocol::errors::ProtocolErrorCode::CapabilityUnavailable,
            message: "Task Native Session reload is unavailable".to_string(),
            recoverable: false,
            target: None,
        })
    }
}

/// How opening restores a session that no reload requirement covers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenRestore {
    /// The stored Chat is current.
    Resume,
    /// Nothing says whether the stored Chat is current.
    Replay,
}

impl TaskProductApi {
    pub(super) fn mark_task_read(
        &self,
        client_instance_id: &ClientInstanceId,
        params: TaskMarkReadParams,
    ) -> Result<(), ProtocolError> {
        let task_id = params.task_id.as_str().to_string();
        self.read_task_for_client(&task_id, client_instance_id)?;
        self.mutations
            .commit_existing_task(&task_id, acknowledgement_only(), |ctx| {
                if ctx.task().tombstoned {
                    return Err(RuntimeError::TaskNotFound(task_id.clone()));
                }
                if !ctx.task().unread && ctx.task().attention.is_none() {
                    return Ok(TaskMutationResult::Unchanged);
                }
                let task = ctx.task_mut();
                task.unread = false;
                task.attention = None;
                Ok(TaskMutationResult::Changed)
            })
            .map_err(protocol_error_from_runtime)?;
        Ok(())
    }

    pub(super) fn open_task(
        &self,
        client_instance_id: &ClientInstanceId,
        params: TaskOpenParams,
    ) -> Result<(), ProtocolError> {
        let task_id = params.task_id.as_str().to_string();
        let task = self.read_task_for_client(&task_id, client_instance_id)?;
        let recovering_native_session =
            task_allows_history_recovery(&task) && task.agent_session_id.is_some();
        self.mark_task_used_now(&task_id)
            .map_err(protocol_error_from_runtime)?;

        if matches!(task.lifecycle, TaskLifecycle::Archived) {
            return Ok(());
        }

        self.mutations
            .commit_existing_task(&task_id, acknowledgement_only(), |ctx| {
                if ctx.task().tombstoned {
                    return Err(RuntimeError::TaskNotFound(task_id.clone()));
                }
                let mut changed = false;
                if ctx.task().unread || ctx.task().attention.is_some() {
                    let task = ctx.task_mut();
                    task.unread = false;
                    task.attention = None;
                    changed = true;
                }
                if recovering_native_session {
                    changed |= ctx.task_mut().mark_native_session_data_recovering();
                }
                Ok(if changed {
                    TaskMutationResult::Changed
                } else {
                    TaskMutationResult::Unchanged
                })
            })
            .map_err(protocol_error_from_runtime)?;
        self.spawn_adopted_task_refresh(task);
        Ok(())
    }

    /// Task opening acknowledges first, then restores the known binding directly.
    /// Only history that nobody watched while the Agent was stopped is listed first.
    fn spawn_adopted_task_refresh(&self, task: TaskRecord) {
        if !task_allows_history_recovery(&task) {
            return;
        }
        let Some(stored_session_id) = task.agent_session_id.clone() else {
            return;
        };
        if self
            .require_session_not_deleting(&crate::native_sessions::catalog::NativeSessionRef::new(
                &task.agent_id,
                &stored_session_id,
            ))
            .is_err()
        {
            self.mark_native_session_recovery_stale(&task.task_id, &stored_session_id);
            return;
        }
        let Some(generation) = self.history_sync.begin_passive(&task.task_id) else {
            return;
        };
        if let Some(requirement) = task.native_session_reload_requirement.clone() {
            self.spawn_adopted_task_load(
                task,
                stored_session_id,
                requirement.observed_activity_at,
                generation,
            );
        } else if self.task_history_was_unwatched(&task)
            && !self.native_sessions.is_live(&task.task_id)
        {
            self.spawn_unwatched_task_recovery(task, stored_session_id, generation);
        } else {
            self.spawn_adopted_task_resume(
                task,
                stored_session_id,
                generation,
                OpenRestore::Resume,
            );
        }
    }

    /// Chooses how to restore the session once a listing said what changed unwatched.
    fn spawn_unwatched_task_recovery(
        &self,
        task: TaskRecord,
        stored_session_id: String,
        generation: crate::tasks::history_sync::PassiveSyncGeneration,
    ) {
        let api = self.clone();
        std::thread::spawn(move || match api.observe_unwatched_history(&task) {
            UnwatchedHistory::Unchanged => api.spawn_adopted_task_resume(
                task,
                stored_session_id,
                generation,
                OpenRestore::Resume,
            ),
            UnwatchedHistory::Unknown => api.spawn_adopted_task_resume(
                task,
                stored_session_id,
                generation,
                OpenRestore::Replay,
            ),
            UnwatchedHistory::Changed(requirement) => api.spawn_adopted_task_load(
                task,
                stored_session_id,
                requirement.observed_activity_at,
                generation,
            ),
            UnwatchedHistory::Removed => {
                api.history_sync.finish_passive(&task.task_id, &generation)
            }
        });
    }

    /// A deferred requirement belongs to the next attachment recovery, so open loads first
    /// instead of resuming and later overwriting controls with a second restore.
    fn spawn_adopted_task_load(
        &self,
        task: TaskRecord,
        stored_session_id: String,
        observed_activity_at: String,
        generation: crate::tasks::history_sync::PassiveSyncGeneration,
    ) {
        let api = self.clone();
        let observation_generation = self.native_catalog.observation_generation();
        std::thread::spawn(move || {
            let native_updated_at = crate::time::activity_millis(&observed_activity_at)
                .and_then(|time| u128::try_from(time).ok());
            let result = native_updated_at.map(|native_updated_at| {
                api.history_sync
                    .run_passive(&task.task_id, &generation, || {
                        api.publish_history_sync(
                            &task.task_id,
                            TaskHistorySyncSnapshot::Syncing {
                                generation: generation.value(),
                            },
                        );
                        log_open_load_started(&task, generation.value(), "reload_requirement");
                        api.native_sessions
                            .refresh_history(HistoryRefreshRequest {
                                task: task.clone(),
                                stored_session_id: stored_session_id.clone(),
                                native_session: AgentListedSession {
                                    session_id: stored_session_id.clone(),
                                    cwd: task.workspace_root.clone(),
                                    title: None,
                                    last_activity: Some(observed_activity_at.clone()),
                                    updated_at: Some(observed_activity_at.clone()),
                                },
                                native_updated_at,
                                refreshed_at: crate::time::now_string(),
                                clear_reload_requirement_through: Some(
                                    observed_activity_at.clone(),
                                ),
                            })
                            .map_err(|error| {
                                api.reconcile_session_recovery_error(
                                    &task,
                                    observation_generation,
                                    error,
                                )
                            })
                    })
            });
            if !api.history_sync.is_current(&task.task_id, &generation) {
                return;
            }
            match result.flatten() {
                Some(Ok(Some(_))) => api.publish_history_sync(
                    &task.task_id,
                    TaskHistorySyncSnapshot::Updated {
                        generation: generation.value(),
                    },
                ),
                Some(Ok(None)) | None => api.publish_history_sync(
                    &task.task_id,
                    api.history_sync.reload_available_snapshot(&task.task_id),
                ),
                Some(Err(error)) => {
                    if api.task_history_removed(&task.task_id) {
                        api.history_sync.finish_passive(&task.task_id, &generation);
                        return;
                    }
                    api.mark_native_session_recovery_stale(&task.task_id, &stored_session_id);
                    api.publish_history_sync(
                        &task.task_id,
                        api.history_sync.reload_available_snapshot(&task.task_id),
                    );
                    log_open_load_failed(&task, &error);
                }
            }
            api.history_sync.finish_passive(&task.task_id, &generation);
        });
    }

    /// Session recovery is independent from history replay. A fresh or unordered
    /// Chat still needs its Agent connection and live catalogs restored.
    fn spawn_adopted_task_resume(
        &self,
        task: TaskRecord,
        stored_session_id: String,
        generation: crate::tasks::history_sync::PassiveSyncGeneration,
        restore: OpenRestore,
    ) {
        let api = self.clone();
        let observation_generation = self.native_catalog.observation_generation();
        std::thread::spawn(move || {
            let load_started = std::cell::Cell::new(false);
            let replay = |trigger| {
                load_started.set(true);
                api.replay_history_for_open(&task, &stored_session_id, &generation, trigger)
            };
            let result = api
                .history_sync
                .run_passive(&task.task_id, &generation, || {
                    if restore == OpenRestore::Replay {
                        match replay("history_unwatched") {
                            // An Agent that can only resume has no history to show.
                            Err(RuntimeError::CapabilityMissing(_)) => {
                                load_started.set(false);
                                api.publish_history_sync(
                                    &task.task_id,
                                    TaskHistorySyncSnapshot::Idle {
                                        generation: generation.value(),
                                    },
                                );
                            }
                            replayed => return replayed,
                        }
                    }
                    match api
                        .native_sessions
                        .resume_for_open(&task, &stored_session_id)?
                    {
                        OpenSessionResumeOutcome::Resumed => Ok(None),
                        OpenSessionResumeOutcome::Unsupported => replay("resume_unsupported"),
                    }
                })
                .map(|result| {
                    result.map_err(|error| {
                        api.reconcile_session_recovery_error(&task, observation_generation, error)
                    })
                });
            if !api.history_sync.is_current(&task.task_id, &generation) {
                return;
            }
            match (load_started.get(), result) {
                (true, Some(Ok(Some(_)))) => api.publish_history_sync(
                    &task.task_id,
                    TaskHistorySyncSnapshot::Updated {
                        generation: generation.value(),
                    },
                ),
                (true, Some(Ok(None))) | (true, None) => api.publish_history_sync(
                    &task.task_id,
                    TaskHistorySyncSnapshot::Idle {
                        generation: generation.value(),
                    },
                ),
                (true, Some(Err(error))) => {
                    if api.task_history_removed(&task.task_id) {
                        api.history_sync.finish_passive(&task.task_id, &generation);
                        return;
                    }
                    if restore == OpenRestore::Replay {
                        log_open_load_failed(&task, &error);
                    } else if let Err(persist_error) =
                        api.record_history_update_failure(&task.task_id, &error.message)
                    {
                        logging::warn(
                            "history_update_failure_activity_persist_failed",
                            serde_json::json!({
                                "task_id": task.task_id,
                                "error": persist_error.to_string(),
                            }),
                        );
                    }
                    api.mark_native_session_recovery_stale(&task.task_id, &stored_session_id);
                    api.publish_history_sync(
                        &task.task_id,
                        TaskHistorySyncSnapshot::Idle {
                            generation: generation.value(),
                        },
                    );
                }
                (false, Some(Err(error))) => {
                    if api.task_history_removed(&task.task_id) {
                        api.history_sync.finish_passive(&task.task_id, &generation);
                        return;
                    }
                    api.mark_native_session_recovery_stale(&task.task_id, &stored_session_id);
                    logging::warn(
                        "adopted_task_background_resume_failed",
                        serde_json::json!({
                            "task_id": task.task_id,
                            "agent_id": task.agent_id,
                            "error": error.message,
                        }),
                    );
                }
                (false, _) => {}
            }
            api.history_sync.finish_passive(&task.task_id, &generation);
        });
    }

    fn replay_history_for_open(
        &self,
        task: &TaskRecord,
        stored_session_id: &str,
        generation: &crate::tasks::history_sync::PassiveSyncGeneration,
        trigger: &'static str,
    ) -> Result<Option<crate::protocol::model::TaskSnapshot>, RuntimeError> {
        self.publish_history_sync(
            &task.task_id,
            TaskHistorySyncSnapshot::Syncing {
                generation: generation.value(),
            },
        );
        log_open_load_started(task, generation.value(), trigger);
        let refreshed_at = crate::time::now_string();
        let native_updated_at = refreshed_at.parse::<u128>().map_err(|_| {
            RuntimeError::Internal("current history recovery timestamp is invalid".to_string())
        })?;
        self.native_sessions.refresh_history(HistoryRefreshRequest {
            task: task.clone(),
            stored_session_id: stored_session_id.to_string(),
            native_session: AgentListedSession {
                session_id: stored_session_id.to_string(),
                cwd: task.workspace_root.clone(),
                title: None,
                last_activity: None,
                updated_at: None,
            },
            native_updated_at,
            refreshed_at,
            clear_reload_requirement_through: None,
        })
    }

    fn record_history_update_failure(
        &self,
        task_id: &str,
        message: &str,
    ) -> Result<(), RuntimeError> {
        let now = crate::time::now_string();
        let activity_id = format!("history-sync-failure:{}", uuid::Uuid::new_v4());
        self.mutations.commit_existing_task(
            task_id,
            super::response_snapshot_options(),
            |ctx| {
                ctx.append_message(NormalizedMessage::Activity {
                    id: activity_id,
                    title: "History update failed".to_string(),
                    status: ActivityStatus::Error,
                    created_at: now.clone(),
                    collapsed: true,
                    steps: vec![ActivityStep::Text {
                        text: message.to_string(),
                        level: Some("error".to_string()),
                    }],
                })?;
                ctx.task_mut().updated_at = now.clone();
                Ok(TaskMutationResult::Changed)
            },
        )?;
        Ok(())
    }

    /// Ends the open-time loading state only if this is still the failed attachment attempt.
    pub(super) fn mark_native_session_recovery_stale(&self, task_id: &str, session_id: &str) {
        if let Err(error) = self.mutations.commit_existing_task(
            task_id,
            super::response_snapshot_options(),
            |ctx| {
                if ctx.task().agent_session_id.as_deref() != Some(session_id)
                    || !ctx.task().native_session_data_freshness.is_recovering()
                {
                    return Ok(TaskMutationResult::Unchanged);
                }
                ctx.task_mut().mark_native_session_data_stale();
                Ok(TaskMutationResult::Changed)
            },
        ) {
            logging::warn(
                "adopted_task_recovery_state_persist_failed",
                serde_json::json!({
                    "task_id": task_id,
                    "error_code": error.code(),
                    "error_kind": error.reason(),
                }),
            );
        }
    }
}

/// Names which open-time recovery chose `session/load`, matching the user-triggered reload event.
fn log_open_load_started(task: &TaskRecord, generation: u64, trigger: &'static str) {
    logging::info(
        "native_session_reload_started",
        serde_json::json!({
            "task_id": task.task_id,
            "agent_id": task.agent_id,
            "generation": generation,
            "trigger": trigger,
        }),
    );
}

fn log_open_load_failed(task: &TaskRecord, error: &ProtocolError) {
    logging::warn(
        "native_session_open_load_failed",
        serde_json::json!({
            "task_id": task.task_id,
            "agent_id": task.agent_id,
            "error_code": format!("{:?}", error.code),
        }),
    );
}

/// Commit options for a request that is acknowledged without a Task copy (ADR-0074).
fn acknowledgement_only() -> crate::tasks::mutation::TaskCommitOptions {
    crate::tasks::mutation::TaskCommitOptions {
        refresh_message_history: true,
        response_snapshot_tail_limit: None,
    }
}

fn task_allows_history_recovery(task: &TaskRecord) -> bool {
    !matches!(
        task.lifecycle,
        TaskLifecycle::Prepared { .. } | TaskLifecycle::Archived
    ) && !matches!(
        task.status,
        LegacyTaskStatus::Starting | LegacyTaskStatus::Active
    ) && task.active_turn_id.is_none()
}

impl TaskOpenWorkflow for TaskProductApi {
    fn open_for_client(
        &self,
        client_instance_id: &ClientInstanceId,
        params: TaskOpenParams,
    ) -> Result<(), ProtocolError> {
        self.open_task(client_instance_id, params)
    }

    fn mark_read_for_client(
        &self,
        client_instance_id: &ClientInstanceId,
        params: TaskMarkReadParams,
    ) -> Result<(), ProtocolError> {
        self.mark_task_read(client_instance_id, params)
    }

    fn reload_native_session_for_client(
        &self,
        client_instance_id: &ClientInstanceId,
        params: TaskReloadNativeSessionParams,
    ) -> Result<(), ProtocolError> {
        self.reload_native_session(client_instance_id, params)
    }
}
