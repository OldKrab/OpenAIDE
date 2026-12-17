use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use openaide_app_server_protocol::ids::TurnId;

use crate::agent::registry_handle::AgentRegistryHandle;
use crate::agent::{
    AgentPrompt, AgentSession, AgentSessionKey, AgentSessionLoad, AgentSessionResume,
    AgentSessionStart, TurnCancellation,
};
use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{Attachment, TaskStatus};
use crate::server_requests::ServerRequestRuntime;
use crate::storage::records::{TaskPreparationRecord, TaskRecord};
use crate::tasks::mutation::{
    TaskCommitOptions, TaskCommitOutcome, TaskMutationResult, TaskMutations,
};
use crate::tasks::product_api::secret_resolver::task_secret_resolver;
use crate::tasks::task_start_transaction::TaskSessionStartGuard;
use crate::tasks::turn_events::TaskSessionEventSink;
use crate::tasks::turns::TurnRunner;
use crate::time::now_string;

use crate::agent::gateway::AgentGateway;

mod open_recovery;
mod preferences;
mod preparation;
mod prepare_session;
pub(crate) use open_recovery::{HistoryRefreshRequest, OpenSessionResumeOutcome};

/// Owns Native Session acquisition, binding, update subscription, and prompt startup.
/// Product workflows provide intent; they do not choose ACP start/load/resume paths.
#[derive(Clone)]
pub(crate) struct NativeSessionService {
    store: crate::storage::Store,
    agent_registry: AgentRegistryHandle,
    agent_gateway: AgentGateway,
    mutations: TaskMutations,
    turn_runner: TurnRunner,
    server_requests: ServerRequestRuntime,
    preparing_session_ids: Arc<Mutex<HashSet<AgentSessionKey>>>,
    preparation_cancellations: Arc<Mutex<HashMap<String, Arc<TurnCancellation>>>>,
    subscriptions: Arc<Mutex<HashMap<String, NativeSessionSubscription>>>,
}

pub(crate) struct PrimaryPromptRequest {
    pub(crate) task: TaskRecord,
    pub(crate) turn_id: TurnId,
    pub(crate) text: String,
    pub(crate) attachments: Vec<Attachment>,
}

impl NativeSessionService {
    pub(crate) fn new(
        store: crate::storage::Store,
        agent_registry: AgentRegistryHandle,
        agent_gateway: AgentGateway,
        mutations: TaskMutations,
        turn_runner: TurnRunner,
        server_requests: ServerRequestRuntime,
        preparing_session_ids: Arc<Mutex<HashSet<AgentSessionKey>>>,
    ) -> Self {
        Self {
            store,
            agent_registry,
            agent_gateway,
            mutations,
            turn_runner,
            server_requests,
            preparing_session_ids,
            preparation_cancellations: Default::default(),
            subscriptions: Default::default(),
        }
    }

    /// Drop the subscription before closing the live draft attachment.
    pub(crate) fn detach_draft(&self, task_id: &str) {
        self.subscriptions
            .lock()
            .expect("native session subscriptions poisoned")
            .remove(task_id);
    }

    pub(crate) fn is_live(&self, task_id: &str) -> bool {
        let session = self
            .subscriptions
            .lock()
            .expect("native session subscriptions poisoned")
            .get(task_id)
            .map(|subscription| subscription.session.clone());
        session.is_some_and(|session| self.agent_gateway.hold_session(&session).is_some())
    }

    /// Ends legacy anonymous Agent and Thought messages at the durable User-message
    /// boundary. ACP chunks with a source message id retain their stable identity.
    pub(crate) fn user_message_accepted(&self, task_id: &str) {
        let sink = self
            .subscriptions
            .lock()
            .expect("native session subscriptions poisoned")
            .get(task_id)
            .map(|subscription| subscription.sink.clone());
        if let Some(sink) = sink {
            sink.finish_anonymous_text_routes();
        }
    }

    /// Acquires the Task's Native Session and starts the accepted primary prompt in background.
    pub(crate) fn start_primary_prompt(
        &self,
        request: PrimaryPromptRequest,
    ) -> Result<(), RuntimeError> {
        let PrimaryPromptRequest {
            task,
            turn_id,
            text,
            attachments,
        } = request;
        let task_id = task.task_id.clone();
        let prompt_started_at = Instant::now();
        let acquire_started = Instant::now();
        crate::logging::info(
            "task_primary_prompt_session_acquire_started",
            serde_json::json!({
                "task_id": task_id.as_str(),
                "turn_id": turn_id.as_str(),
                "has_bound_session": task.agent_session_id.is_some(),
            }),
        );
        let admission = self.turn_runner.turn_acceptance();
        if task.agent_session_id.as_ref().is_some_and(|id| {
            admission.session_deletion_unresolved(
                &crate::native_sessions::catalog::NativeSessionRef::new(&task.agent_id, id),
            )
        }) {
            return Err(RuntimeError::Conflict(
                "Session deletion is unresolved; retry Delete before starting more work".into(),
            ));
        }
        // Held from before the lookup, so an attached session cannot end between being
        // found and receiving the prompt. A session opened here was just used.
        let _session_hold = task.agent_session_id.as_ref().and_then(|session_id| {
            self.agent_gateway
                .hold_session(&AgentSessionKey::new(&task.agent_id, session_id))
        });
        let opened = match self.acquire_for_prompt(&task) {
            Ok(opened) => {
                crate::logging::info(
                    "task_primary_prompt_session_acquire_completed",
                    serde_json::json!({
                        "task_id": task_id.as_str(),
                        "turn_id": turn_id.as_str(),
                        "elapsed_ms": acquire_started.elapsed().as_millis(),
                        "prompt_elapsed_ms": prompt_started_at.elapsed().as_millis(),
                    }),
                );
                opened
            }
            Err(error) => {
                crate::logging::error(
                    "task_primary_prompt_session_acquire_failed",
                    serde_json::json!({
                        "task_id": task_id.as_str(),
                        "turn_id": turn_id.as_str(),
                        "elapsed_ms": acquire_started.elapsed().as_millis(),
                        "prompt_elapsed_ms": prompt_started_at.elapsed().as_millis(),
                        "error_code": error.code(),
                        "error_kind": error.reason(),
                        "error": error.to_string(),
                    }),
                );
                return Err(error);
            }
        };
        // Acquisition stays interruptible. Final binding and prompt admission share
        // Delete's gate, so a recovery finishing later cannot submit new work.
        admission.serialize(&task_id.clone(), || {
            // Recovery may have created a replacement; the original binding's
            // unresolved Delete must still fence this already accepted turn.
            if task.agent_session_id.as_ref().is_some_and(|id| {
                admission.session_deletion_unresolved(
                    &crate::native_sessions::catalog::NativeSessionRef::new(&task.agent_id, id),
                )
            }) || admission.session_deletion_unresolved(
                &crate::native_sessions::catalog::NativeSessionRef::new(
                    &opened.session().agent_id,
                    &opened.session().session_id,
                ),
            ) {
                return Err(RuntimeError::Conflict(
                    "Session deletion is unresolved; retry Delete before starting more work".into(),
                ));
            }
            let session_state = opened.task_state();
            let missing_session_id = opened.replaced_session_id().map(str::to_string);
            let replacement_session_id = opened.session().session_id.clone();
            let binding = match missing_session_id.as_deref() {
                Some(missing_session_id) => {
                    self.mutations.replace_missing_session_for_initial_prompt(
                        &task_id,
                        turn_id.as_str(),
                        missing_session_id,
                        TaskCommitOptions::metadata(),
                        |ctx| {
                            session_state.apply_to(ctx.task_mut());
                            Ok(TaskMutationResult::Changed)
                        },
                    )
                }
                None => self.mutations.commit_existing_task(
                    &task_id,
                    TaskCommitOptions::metadata(),
                    |ctx| {
                        if ctx.task().active_turn_id.as_deref() != Some(turn_id.as_str()) {
                            return Ok(TaskMutationResult::Rejected);
                        }
                        session_state.apply_to(ctx.task_mut());
                        Ok(TaskMutationResult::Changed)
                    },
                ),
            };
            let binding = match binding {
                Ok(binding) => binding,
                Err(error) => {
                    crate::logging::error(
                        "task_primary_prompt_session_binding_failed",
                        serde_json::json!({
                            "task_id": task_id.as_str(),
                            "turn_id": turn_id.as_str(),
                            "prompt_elapsed_ms": prompt_started_at.elapsed().as_millis(),
                            "error": error.to_string(),
                        }),
                    );
                    return Err(error);
                }
            };
            if !matches!(binding.outcome, TaskCommitOutcome::Committed(_)) {
                crate::logging::warn(
                    "task_primary_prompt_session_binding_rejected",
                    serde_json::json!({
                        "task_id": task_id.as_str(),
                        "turn_id": turn_id.as_str(),
                        "prompt_elapsed_ms": prompt_started_at.elapsed().as_millis(),
                    }),
                );
                return Err(RuntimeError::NotReady(
                    "Native Session changed before prompt start".to_string(),
                ));
            }
            crate::logging::info(
                "task_primary_prompt_session_binding_completed",
                serde_json::json!({
                    "task_id": task_id.as_str(),
                    "turn_id": turn_id.as_str(),
                    "prompt_elapsed_ms": prompt_started_at.elapsed().as_millis(),
                }),
            );
            if missing_session_id.is_some() {
                log_missing_session_replaced(
                    &task_id,
                    &task.agent_id,
                    &replacement_session_id,
                    "initial_prompt",
                );
            }

            crate::logging::info(
                "task_primary_prompt_session_events_attach_started",
                serde_json::json!({
                    "task_id": task_id.as_str(),
                    "turn_id": turn_id.as_str(),
                    "prompt_elapsed_ms": prompt_started_at.elapsed().as_millis(),
                }),
            );
            let session_sink =
                match self.ensure_update_subscription(&task_id, &opened.session().key()) {
                    Ok(session_sink) => {
                        crate::logging::info(
                            "task_primary_prompt_session_events_attached",
                            serde_json::json!({
                                "task_id": task_id.as_str(),
                                "turn_id": turn_id.as_str(),
                                "prompt_elapsed_ms": prompt_started_at.elapsed().as_millis(),
                            }),
                        );
                        session_sink
                    }
                    Err(error) => {
                        crate::logging::error(
                            "task_primary_prompt_session_events_attach_failed",
                            serde_json::json!({
                                "task_id": task_id.as_str(),
                                "turn_id": turn_id.as_str(),
                                "prompt_elapsed_ms": prompt_started_at.elapsed().as_millis(),
                                "error": error.to_string(),
                            }),
                        );
                        return Err(error);
                    }
                };
            let session = opened.commit();
            crate::logging::info(
                "task_primary_prompt_turn_spawning",
                serde_json::json!({
                    "task_id": task_id.as_str(),
                    "turn_id": turn_id.as_str(),
                    "prompt_elapsed_ms": prompt_started_at.elapsed().as_millis(),
                }),
            );
            self.turn_runner.spawn_agent_turn(
                task_id.clone(),
                text,
                attachments,
                turn_id.as_str().to_string(),
                session,
                session_sink,
            );
            crate::logging::info(
                "task_primary_prompt_turn_spawned",
                serde_json::json!({
                    "task_id": task_id.as_str(),
                    "turn_id": turn_id.as_str(),
                    "prompt_elapsed_ms": prompt_started_at.elapsed().as_millis(),
                }),
            );
            Ok(())
        })
    }

    /// Restores an existing Task binding before session-scoped interactions such as
    /// Configuration Option changes. Recovery stays behind this module so product
    /// workflows do not need to choose between ACP resume and load.
    pub(crate) fn ensure_active_for_interaction(
        &self,
        task: &TaskRecord,
    ) -> Result<AgentSessionKey, RuntimeError> {
        let expected_session_id = task.agent_session_id.as_deref().ok_or_else(|| {
            RuntimeError::NotReady("Task has no Native Session to recover".to_string())
        })?;
        let opened = self.acquire_for_prompt(task)?;
        let session_key = opened.session().key();
        let session_state = opened.task_state();
        let binding = self.mutations.commit_existing_task(
            &task.task_id,
            TaskCommitOptions::metadata(),
            |ctx| {
                if ctx.task().tombstoned
                    || ctx.task().agent_session_id.as_deref() != Some(expected_session_id)
                {
                    return Ok(TaskMutationResult::Rejected);
                }
                session_state.apply_to(ctx.task_mut());
                Ok(TaskMutationResult::Changed)
            },
        )?;
        if !matches!(binding.outcome, TaskCommitOutcome::Committed(_)) {
            return Err(RuntimeError::NotReady(
                "Native Session changed during recovery".to_string(),
            ));
        }
        self.ensure_update_subscription(&task.task_id, &session_key)?;
        opened.commit();
        Ok(session_key)
    }

    /// Sends steering to the already-working Native Session without creating
    /// another App Server-owned work lifecycle or awaiting its response.
    pub(crate) fn steer(
        &self,
        task: TaskRecord,
        text: String,
        attachments: Vec<Attachment>,
    ) -> Result<(), RuntimeError> {
        self.agent_registry.require(&task.agent_id)?;
        let session_id = task.agent_session_id.ok_or_else(|| {
            RuntimeError::NotReady("Working Task has no active Native Session".to_string())
        })?;
        self.turn_runner.steer_session(AgentPrompt {
            agent_id: task.agent_id,
            task_id: task.task_id,
            session_id,
            text,
            attachments,
            cancellation: TurnCancellation::new(),
        })
    }

    pub(crate) fn secret_resolver(
        &self,
        task_id: &str,
    ) -> Arc<dyn crate::agent::AgentSecretResolver> {
        task_secret_resolver(&self.server_requests, &self.store, task_id)
    }

    fn acquire_for_prompt(
        &self,
        task: &TaskRecord,
    ) -> Result<OpenedNativeSession<'_>, RuntimeError> {
        self.agent_registry.require(&task.agent_id)?;
        let cancellation = TurnCancellation::new();
        match &task.agent_session_id {
            Some(session_id) => match self.agent_gateway.resume_session(AgentSessionResume {
                agent_id: task.agent_id.clone(),
                task_id: task.task_id.clone(),
                session_id: session_id.clone(),
                cwd: task.workspace_root.clone(),
                model_id: task.model_id.clone(),
                cancellation: cancellation.clone(),
                secret_resolver: Some(self.secret_resolver(&task.task_id)),
            }) {
                Ok(session) => Ok(OpenedNativeSession::Resumed(
                    self.restore_chosen(task, session),
                )),
                Err(error) if is_session_resume_unsupported(&error) => self
                    .agent_gateway
                    .load_session(AgentSessionLoad {
                        agent_id: task.agent_id.clone(),
                        task_id: task.task_id.clone(),
                        session_id: session_id.clone(),
                        cwd: task.workspace_root.clone(),
                        model_id: task.model_id.clone(),
                        cancellation: cancellation.clone(),
                        secret_resolver: Some(self.secret_resolver(&task.task_id)),
                    })
                    .map(|loaded| {
                        OpenedNativeSession::Loaded(TaskSessionStartGuard::new(
                            &self.agent_gateway,
                            self.restore_chosen(task, loaded.session),
                        ))
                    })
                    .or_else(|error| {
                        if !matches!(
                            error,
                            RuntimeError::TaskNotFound(_) | RuntimeError::NativeSessionMissing(_)
                        ) {
                            return Err(error);
                        }
                        self.start_replacement(task, session_id, cancellation)
                    }),
                Err(RuntimeError::TaskNotFound(_) | RuntimeError::NativeSessionMissing(_)) => {
                    self.start_replacement(task, session_id, cancellation)
                }
                Err(error) => Err(error),
            },
            None => self.start_fresh(task, cancellation),
        }
    }

    /// A restored session gets back the values its Task chose; see `restore_chosen`.
    fn restore_chosen(&self, task: &TaskRecord, session: AgentSession) -> AgentSession {
        crate::tasks::config_preferences::restore_chosen(&self.agent_gateway, task, session)
    }

    fn start_replacement(
        &self,
        task: &TaskRecord,
        missing_session_id: &str,
        cancellation: TurnCancellation,
    ) -> Result<OpenedNativeSession<'_>, RuntimeError> {
        let started = self.start_new_session(task, cancellation)?;
        let started = TaskSessionStartGuard::new(&self.agent_gateway, started);
        let restored = crate::tasks::config_preferences::apply_to_replacement_session(
            &self.store,
            &self.agent_gateway,
            task,
            started.session().clone(),
        )?;
        started.commit();
        Ok(OpenedNativeSession::Replaced {
            session: TaskSessionStartGuard::new(&self.agent_gateway, restored),
            missing_session_id: missing_session_id.to_string(),
        })
    }

    fn start_fresh(
        &self,
        task: &TaskRecord,
        cancellation: TurnCancellation,
    ) -> Result<OpenedNativeSession<'_>, RuntimeError> {
        self.start_new_session(task, cancellation).map(|session| {
            OpenedNativeSession::Started(TaskSessionStartGuard::new(&self.agent_gateway, session))
        })
    }

    fn start_new_session(
        &self,
        task: &TaskRecord,
        cancellation: TurnCancellation,
    ) -> Result<AgentSession, RuntimeError> {
        self.agent_gateway.start_session(AgentSessionStart {
            agent_id: task.agent_id.clone(),
            task_id: task.task_id.clone(),
            cwd: task.workspace_root.clone(),
            model_id: task.model_id.clone(),
            context: Vec::new(),
            cancellation,
            secret_resolver: Some(self.secret_resolver(&task.task_id)),
        })
    }

    fn ensure_update_subscription(
        &self,
        task_id: &str,
        session: &AgentSessionKey,
    ) -> Result<Arc<TaskSessionEventSink>, RuntimeError> {
        let mut subscriptions = self.subscriptions.lock().map_err(|_| {
            RuntimeError::Internal("Native Session subscription lock poisoned".into())
        })?;
        if let Some(subscription) = subscriptions.get(task_id) {
            if &subscription.session == session {
                self.turn_runner
                    .reattach_session_events(session, &subscription.sink)?;
                return Ok(subscription.sink.clone());
            }
        }
        let sink = self
            .turn_runner
            .attach_session_events(task_id.to_string(), session)?;
        subscriptions.insert(
            task_id.to_string(),
            NativeSessionSubscription {
                session: session.clone(),
                sink: sink.clone(),
            },
        );
        Ok(sink)
    }

    fn forget_update_subscription(&self, task_id: &str, session: &AgentSession) {
        if let Ok(mut subscriptions) = self.subscriptions.lock() {
            if subscriptions
                .get(task_id)
                .is_some_and(|subscription| subscription.session == session.key())
            {
                subscriptions.remove(task_id);
            }
        }
    }
}

struct NativeSessionSubscription {
    session: AgentSessionKey,
    sink: Arc<TaskSessionEventSink>,
}

enum OpenedNativeSession<'a> {
    Started(TaskSessionStartGuard<'a>),
    Loaded(TaskSessionStartGuard<'a>),
    Replaced {
        session: TaskSessionStartGuard<'a>,
        missing_session_id: String,
    },
    Resumed(AgentSession),
}

impl OpenedNativeSession<'_> {
    fn session(&self) -> &AgentSession {
        match self {
            Self::Started(guard) | Self::Loaded(guard) => guard.session(),
            Self::Replaced { session, .. } => session.session(),
            Self::Resumed(session) => session,
        }
    }

    fn replaced_session_id(&self) -> Option<&str> {
        match self {
            Self::Replaced {
                missing_session_id, ..
            } => Some(missing_session_id),
            _ => None,
        }
    }

    fn task_state(&self) -> OpenedSessionTaskState {
        OpenedSessionTaskState {
            session: self.session().clone(),
            metadata_is_authoritative: matches!(self, Self::Loaded(_) | Self::Replaced { .. }),
        }
    }

    fn commit(self) -> AgentSession {
        match self {
            Self::Started(guard) | Self::Loaded(guard) => guard.commit(),
            Self::Replaced { session, .. } => session.commit(),
            Self::Resumed(session) => session,
        }
    }
}

struct OpenedSessionTaskState {
    session: AgentSession,
    metadata_is_authoritative: bool,
}

impl OpenedSessionTaskState {
    fn apply_to(self, task: &mut TaskRecord) {
        let AgentSession {
            session_id,
            config_catalog,
            commands_catalog,
            model_id,
            prompt_capabilities,
            prompt_capabilities_authoritative,
            ..
        } = self.session;
        task.agent_session_id = Some(session_id);
        if prompt_capabilities_authoritative {
            task.supports_image_input = prompt_capabilities.image;
            task.supports_audio_input = prompt_capabilities.audio;
        }
        if self.metadata_is_authoritative {
            task.config_options_catalog = config_catalog;
            task.agent_commands_catalog = commands_catalog;
            task.model_id = model_id;
            task.native_session_data_freshness = Default::default();
            return;
        }
        if let Some(catalog) = config_catalog {
            task.config_options_catalog = Some(catalog);
            task.native_session_data_freshness.mark_config_fresh();
            task.model_id = model_id;
        } else if let Some(model_id) = model_id {
            task.model_id = Some(model_id);
        }
        if let Some(commands_catalog) = commands_catalog {
            task.agent_commands_catalog = Some(commands_catalog);
            task.native_session_data_freshness.mark_commands_fresh();
        }
    }
}

struct PreparingSessionOwnership {
    sessions: Arc<Mutex<HashSet<AgentSessionKey>>>,
    session: AgentSessionKey,
}

impl PreparingSessionOwnership {
    fn reserve(
        sessions: Arc<Mutex<HashSet<AgentSessionKey>>>,
        session: AgentSessionKey,
    ) -> Result<Self, RuntimeError> {
        sessions
            .lock()
            .map_err(|_| {
                RuntimeError::Internal("preparing session ownership lock poisoned".into())
            })?
            .insert(session.clone());
        Ok(Self { sessions, session })
    }
}

impl Drop for PreparingSessionOwnership {
    fn drop(&mut self) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.remove(&self.session);
        }
    }
}

fn is_session_resume_unsupported(error: &RuntimeError) -> bool {
    matches!(error, RuntimeError::CapabilityMissing(_))
}

fn log_missing_session_replaced(
    task_id: &str,
    agent_id: &str,
    replacement_session_id: &str,
    recovery_phase: &str,
) {
    crate::logging::info(
        "missing_native_session_replaced",
        serde_json::json!({
            "task_id": task_id,
            "agent_id": agent_id,
            "replacement_session_id": replacement_session_id,
            "recovery_phase": recovery_phase,
        }),
    );
}
