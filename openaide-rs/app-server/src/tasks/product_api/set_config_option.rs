use openaide_app_server_protocol::errors::ProtocolError;
use openaide_app_server_protocol::ids::ClientInstanceId;
use openaide_app_server_protocol::task::TaskSetConfigOptionParams;
use std::time::Instant;

use crate::agent::{AgentSessionKey, AgentSessionSetConfigOptionRequest};
use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{ConfigOptionCurrentValue, ConfigOptionKind};
use crate::storage::records::{TaskLifecycle, TaskPreparationRecord, TaskRecord};
use crate::tasks::config_options::{
    apply_task_config_mutation_result, begin_task_config_mutation, clear_task_config_mutation,
    TaskConfigMutationToken,
};
use crate::tasks::mutation::TaskMutationResult;
use crate::tasks::snapshot::build_snapshot;
use crate::time::now_string;

use super::{
    conflict_error, internal_error, protocol_error_from_runtime, runtime_error, validation_error,
    TaskProductApi,
};

impl TaskProductApi {
    pub(super) fn set_config_option_on_task(
        &self,
        client_instance_id: &ClientInstanceId,
        params: TaskSetConfigOptionParams,
    ) -> Result<openaide_app_server_protocol::snapshot::TaskSnapshot, ProtocolError> {
        let task_id = params.task_id.as_str().to_string();
        let config_id = params.config_id.as_str().to_string();
        let operation_id = format!("config-option-{}", uuid::Uuid::new_v4());
        let started_at = Instant::now();
        crate::logging::info(
            "task_config_option_request_started",
            serde_json::json!({
                "task_id": task_id,
                "config_id": config_id,
                "operation_id": operation_id,
            }),
        );
        self.read_interactive_task_for_client(&task_id, client_instance_id)?;
        let queued_at = Instant::now();
        self.session_operations.serialize(&task_id, || {
            crate::logging::info(
                "task_config_option_serialization_acquired",
                serde_json::json!({
                    "task_id": task_id,
                    "config_id": config_id,
                    "operation_id": operation_id,
                    "queue_wait_ms": queued_at.elapsed().as_millis(),
                }),
            );
            self.set_config_option_on_task_serialized(&task_id, params, &operation_id, started_at)
        })
    }

    fn set_config_option_on_task_serialized(
        &self,
        task_id: &str,
        params: TaskSetConfigOptionParams,
        operation_id: &str,
        started_at: Instant,
    ) -> Result<openaide_app_server_protocol::snapshot::TaskSnapshot, ProtocolError> {
        if params.config_id.as_str().trim().is_empty() {
            return Err(validation_error("configId", "Config option id is required"));
        }
        if params.client_mutation_id.as_str().trim().is_empty() {
            return Err(validation_error(
                "clientMutationId",
                "Client mutation id is required",
            ));
        }
        let mut task = self.store.read_task(task_id).map_err(runtime_error)?;
        super::reject_tombstoned_task(&task)?;
        super::prepare::reject_if_preparation_not_ready(&task)?;
        if task.config_options_catalog.is_none() && task.agent_session_id.is_some() {
            self.native_sessions
                .ensure_active_for_interaction(&task)
                .map_err(protocol_error_from_runtime)?;
            task = self.store.read_task(task_id).map_err(runtime_error)?;
        }
        let value = config_value_from_protocol(params.value);
        validate_requested_value(&task, params.config_id.as_str(), &value)?;
        if task.config_mutation.pending.is_none()
            && task.config_options_catalog.as_ref().is_some_and(|catalog| {
                catalog.options.iter().any(|option| {
                    option.id == params.config_id.as_str() && option.current_value == value
                })
            })
        {
            let snapshot =
                build_snapshot(&self.store, task_id, 100).map_err(super::storage_error)?;
            let snapshot = self.project_task_snapshot(snapshot)?;
            crate::logging::info(
                "task_config_option_request_completed",
                serde_json::json!({
                    "task_id": task_id,
                    "operation_id": operation_id,
                    "total_elapsed_ms": started_at.elapsed().as_millis(),
                    "outcome": "already_current",
                }),
            );
            return Ok(snapshot);
        }

        let now = now_string();
        let config_id = params.config_id.into_string();
        let client_mutation_id = params.client_mutation_id.into_string();
        let mut expected_session_id = task.agent_session_id.clone();
        let Some(session_id) = expected_session_id.clone() else {
            return Err(protocol_error_from_runtime(RuntimeError::NotReady(
                "Task Native Session is not ready".to_string(),
            )));
        };
        let Some(mut mutation) = self.begin_live_config_mutation(
            task_id,
            expected_session_id.as_deref(),
            client_mutation_id,
            config_id.clone(),
            value.clone(),
            &now,
        )?
        else {
            let snapshot =
                build_snapshot(&self.store, task_id, 100).map_err(super::storage_error)?;
            let snapshot = self.project_task_snapshot(snapshot)?;
            crate::logging::info(
                "task_config_option_request_completed",
                serde_json::json!({
                    "task_id": task_id,
                    "operation_id": operation_id,
                    "total_elapsed_ms": started_at.elapsed().as_millis(),
                    "outcome": "not_applied",
                }),
            );
            return Ok(snapshot);
        };
        let request = AgentSessionSetConfigOptionRequest {
            agent_id: task.agent_id.clone(),
            session_id,
            config_id: config_id.clone(),
            value: value.clone(),
            diagnostic_operation_id: Some(operation_id.to_string()),
        };
        crate::logging::info(
            "task_config_option_agent_dispatch_started",
            serde_json::json!({
                "task_id": task_id,
                "config_id": config_id,
                "operation_id": operation_id,
            }),
        );
        let agent_started_at = Instant::now();
        let first_attempt = self.agent_gateway.set_session_config_option(request);
        let mut recovery_attempted = false;
        let live_result = match first_attempt {
            Err(error) if inactive_session_can_recover(&error) => {
                recovery_attempted = true;
                let session = self.recover_config_session(&task);
                session.and_then(|session| {
                    expected_session_id = Some(session.session_id().to_string());
                    mutation = self.readmit_after_recovery(
                        task_id,
                        expected_session_id.as_deref(),
                        mutation.token.clone(),
                    )?;
                    self.agent_gateway.set_session_config_option(
                        AgentSessionSetConfigOptionRequest {
                            agent_id: session.agent_id().to_string(),
                            session_id: session.session_id().to_string(),
                            config_id,
                            value,
                            diagnostic_operation_id: Some(operation_id.to_string()),
                        },
                    )
                })
            }
            result => result,
        };
        crate::logging::info(
            "task_config_option_agent_dispatch_completed",
            serde_json::json!({
                "task_id": task_id,
                "operation_id": operation_id,
                "agent_elapsed_ms": agent_started_at.elapsed().as_millis(),
                "recovery_attempted": recovery_attempted,
                "result_status": if live_result.is_ok() { "ok" } else { "error" },
            }),
        );
        let live_catalog = match live_result {
            Ok(catalog) => catalog,
            Err(error) => {
                self.clear_failed_live_config_mutation(task_id, &mutation.token)?;
                return Err(protocol_error_from_runtime(error));
            }
        };
        let confirmed_catalog = live_catalog.clone();
        let snapshot = self.finish_live_config_mutation(
            task_id,
            expected_session_id.as_deref(),
            mutation,
            live_catalog,
            &now_string(),
        )?;
        crate::logging::info(
            "task_config_option_catalog_published",
            serde_json::json!({
                "task_id": task_id,
                "operation_id": operation_id,
                "total_elapsed_ms": started_at.elapsed().as_millis(),
            }),
        );
        match self
            .store
            .write_agent_config_preferences(&confirmed_catalog)
        {
            Ok(true) => self.retire_stale_prepared_tasks(&confirmed_catalog.agent_id, task_id),
            Ok(false) => {}
            Err(error) => crate::logging::warn(
                "agent_config_preferences_write_failed",
                serde_json::json!({
                    "agent_id": confirmed_catalog.agent_id,
                    "task_id": task_id,
                    "error": error.to_string(),
                }),
            ),
        }
        crate::logging::info(
            "task_config_option_request_completed",
            serde_json::json!({
                "task_id": task_id,
                "operation_id": operation_id,
                "total_elapsed_ms": started_at.elapsed().as_millis(),
            }),
        );
        Ok(snapshot)
    }

    /// A leased Prepared Task may replace a confirmed-missing empty Native Session only through
    /// preparation. Re-enter that lifecycle so the binding invariant stays strict everywhere else.
    fn recover_config_session(&self, task: &TaskRecord) -> Result<AgentSessionKey, RuntimeError> {
        if !matches!(task.lifecycle, TaskLifecycle::Prepared { .. }) {
            return self.native_sessions.ensure_active_for_interaction(task);
        }

        let expected_session_id = task.agent_session_id.clone();
        let now = now_string();
        let transition = self.mutations.commit_existing_task(
            &task.task_id,
            crate::tasks::mutation::TaskCommitOptions::metadata(),
            |ctx| {
                if ctx.task().tombstoned
                    || ctx.task().agent_session_id != expected_session_id
                    || ctx.task().lifecycle != task.lifecycle
                    || !matches!(ctx.task().preparation, TaskPreparationRecord::Ready)
                {
                    return Ok(TaskMutationResult::Rejected);
                }
                let task = ctx.task_mut();
                task.preparation = TaskPreparationRecord::Preparing;
                task.updated_at = now;
                Ok(TaskMutationResult::Changed)
            },
        )?;
        if !matches!(
            transition.outcome,
            crate::tasks::mutation::TaskCommitOutcome::Committed(_)
        ) {
            return Err(RuntimeError::NotReady(
                "Prepared Task changed during Native Session recovery".to_string(),
            ));
        }

        let preparing = self.store.read_task(&task.task_id)?;
        if let Err(error) = self.native_sessions.prepare_task(&preparing) {
            if let Err(persist_error) = self.persist_preparation_failure(&task.task_id, &error) {
                crate::logging::error(
                    "task_config_option_recovery_failure_persist_failed",
                    serde_json::json!({
                        "task_id": task.task_id,
                        "error_code": persist_error.code(),
                        "error_reason": persist_error.reason(),
                    }),
                );
            }
            return Err(error);
        }
        let recovered = self.store.read_task(&task.task_id)?;
        if recovered.lifecycle != task.lifecycle
            || !matches!(recovered.preparation, TaskPreparationRecord::Ready)
        {
            return Err(RuntimeError::NotReady(
                "Prepared Task changed during Native Session recovery".to_string(),
            ));
        }
        let session_id = recovered.agent_session_id.ok_or_else(|| {
            RuntimeError::NotReady("Prepared Task has no Native Session after recovery".to_string())
        })?;
        Ok(AgentSessionKey::new(recovered.agent_id, session_id))
    }

    fn retire_stale_prepared_tasks(&self, agent_id: &str, source_task_id: &str) {
        match self
            .mutations
            .dispose_free_prepared_tasks_for_agent(agent_id)
        {
            Ok(disposed) => self.close_disposed_prepared_tasks(disposed),
            Err(error) => crate::logging::warn(
                "stale_prepared_tasks_retire_failed",
                serde_json::json!({
                    "agent_id": agent_id,
                    "source_task_id": source_task_id,
                    "error": error.to_string(),
                }),
            ),
        }
    }

    fn begin_live_config_mutation(
        &self,
        task_id: &str,
        expected_session_id: Option<&str>,
        client_mutation_id: String,
        config_id: String,
        requested_value: ConfigOptionCurrentValue,
        now: &str,
    ) -> Result<Option<LiveConfigMutation>, ProtocolError> {
        let mut admission = LiveConfigMutationAdmission::Missing;
        self.mutations
            .commit_existing_task(
                task_id,
                crate::tasks::mutation::TaskCommitOptions::metadata(),
                |ctx| {
                    if !live_config_target_is_current(ctx.task(), expected_session_id) {
                        admission = LiveConfigMutationAdmission::TaskChanged;
                        return Ok(TaskMutationResult::Rejected);
                    }
                    if let Some(pending) = &ctx.task().config_mutation.pending {
                        if pending.client_mutation_id == client_mutation_id {
                            if pending.config_id == config_id
                                && pending.requested_value == requested_value
                            {
                                admission = LiveConfigMutationAdmission::Duplicate;
                            } else {
                                admission = LiveConfigMutationAdmission::ClientMutationIdReused;
                            }
                            return Ok(TaskMutationResult::Unchanged);
                        }
                    }
                    let admitted_catalog = ctx.task().config_options_catalog.clone();
                    let task = ctx.task_mut();
                    let token = begin_task_config_mutation(
                        task,
                        client_mutation_id,
                        config_id,
                        requested_value,
                    )?;
                    admission = LiveConfigMutationAdmission::Started(LiveConfigMutation {
                        token,
                        admitted_catalog,
                    });
                    task.updated_at = now.to_string();
                    Ok(TaskMutationResult::Changed)
                },
            )
            .map_err(protocol_error_from_runtime)?;
        match admission {
            LiveConfigMutationAdmission::Started(mutation) => Ok(Some(mutation)),
            LiveConfigMutationAdmission::Duplicate => Ok(None),
            LiveConfigMutationAdmission::ClientMutationIdReused => Err(conflict_error(
                "Client mutation id already identifies another config change",
            )),
            LiveConfigMutationAdmission::TaskChanged => Ok(None),
            LiveConfigMutationAdmission::Missing => {
                Err(internal_error("missing Task config mutation admission"))
            }
        }
    }

    /// Puts the user's change back on top after recovery. Restoring the session applies
    /// remembered or chosen values through the same pending slot, and the per-Task
    /// serialization admits no newer user change meanwhile.
    fn readmit_after_recovery(
        &self,
        task_id: &str,
        expected_session_id: Option<&str>,
        token: TaskConfigMutationToken,
    ) -> Result<LiveConfigMutation, RuntimeError> {
        let mut readmitted = None;
        self.mutations.commit_existing_task(
            task_id,
            crate::tasks::mutation::TaskCommitOptions::metadata(),
            |ctx| {
                if !live_config_target_is_current(ctx.task(), expected_session_id) {
                    return Ok(TaskMutationResult::Rejected);
                }
                // Recovery can also refresh the catalog: it is the retry's baseline.
                let admitted_catalog = ctx.task().config_options_catalog.clone();
                let superseded = !token.is_current_for(ctx.task());
                let token = if superseded {
                    token.begin_again(ctx.task_mut())?
                } else {
                    token
                };
                readmitted = Some(LiveConfigMutation {
                    token,
                    admitted_catalog,
                });
                Ok(if superseded {
                    TaskMutationResult::Changed
                } else {
                    TaskMutationResult::Unchanged
                })
            },
        )?;
        readmitted.ok_or_else(|| {
            RuntimeError::NotReady("Task changed during Native Session recovery".to_string())
        })
    }

    fn clear_failed_live_config_mutation(
        &self,
        task_id: &str,
        token: &TaskConfigMutationToken,
    ) -> Result<(), ProtocolError> {
        let now = now_string();
        self.mutations
            .commit_existing_task(
                task_id,
                crate::tasks::mutation::TaskCommitOptions::metadata(),
                |ctx| {
                    Ok(if clear_task_config_mutation(ctx.task_mut(), token, &now) {
                        TaskMutationResult::Changed
                    } else {
                        TaskMutationResult::Unchanged
                    })
                },
            )
            .map_err(protocol_error_from_runtime)?;
        Ok(())
    }

    fn finish_live_config_mutation(
        &self,
        task_id: &str,
        expected_session_id: Option<&str>,
        mutation: LiveConfigMutation,
        catalog: crate::protocol::model::ConfigOptionsCatalog,
        now: &str,
    ) -> Result<openaide_app_server_protocol::snapshot::TaskSnapshot, ProtocolError> {
        let result = self
            .mutations
            .commit_existing_task(task_id, super::response_snapshot_options(), |ctx| {
                let newer_catalog_exists =
                    ctx.task().config_options_catalog != mutation.admitted_catalog;
                if !live_config_target_is_current(ctx.task(), expected_session_id)
                    || newer_catalog_exists
                {
                    return Ok(
                        if clear_task_config_mutation(ctx.task_mut(), &mutation.token, now) {
                            TaskMutationResult::Changed
                        } else {
                            TaskMutationResult::Unchanged
                        },
                    );
                }
                Ok(
                    if apply_task_config_mutation_result(
                        ctx.task_mut(),
                        &mutation.token,
                        catalog,
                        now,
                    ) {
                        TaskMutationResult::Changed
                    } else {
                        // A newer server-ordered mutation or confirming session event owns state.
                        TaskMutationResult::Unchanged
                    },
                )
            })
            .map_err(protocol_error_from_runtime)?;
        let snapshot = result
            .response_snapshot
            .ok_or_else(|| internal_error("missing task config snapshot"))?;
        self.project_task_snapshot(snapshot)
    }
}

fn inactive_session_can_recover(error: &RuntimeError) -> bool {
    matches!(
        error,
        RuntimeError::NotReady(message)
            if message == "ACP session is not active"
                || message == "Native Session attachment stopped"
    )
}

enum LiveConfigMutationAdmission {
    Missing,
    Started(LiveConfigMutation),
    Duplicate,
    ClientMutationIdReused,
    TaskChanged,
}

struct LiveConfigMutation {
    token: TaskConfigMutationToken,
    // ACP projects the complete response catalog through the ordered session sink
    // before this request resumes. These values reveal whether Agent-owned state
    // already advanced; fallback runtimes that only return a catalog still use the
    // direct response commit.
    admitted_catalog: Option<crate::protocol::model::ConfigOptionsCatalog>,
}

fn config_value_from_protocol(
    value: openaide_app_server_protocol::snapshot::AgentConfigOptionCurrentValue,
) -> ConfigOptionCurrentValue {
    match value {
        openaide_app_server_protocol::snapshot::AgentConfigOptionCurrentValue::Id { value } => {
            ConfigOptionCurrentValue::id(value)
        }
        openaide_app_server_protocol::snapshot::AgentConfigOptionCurrentValue::Boolean {
            value,
        } => ConfigOptionCurrentValue::boolean(value),
    }
}

fn validate_requested_value(
    task: &crate::storage::records::TaskRecord,
    config_id: &str,
    value: &ConfigOptionCurrentValue,
) -> Result<(), ProtocolError> {
    let catalog = task.config_options_catalog.as_ref().ok_or_else(|| {
        protocol_error_from_runtime(RuntimeError::NotReady(
            "Agent configuration options are not loaded".to_string(),
        ))
    })?;
    let option = catalog
        .options
        .iter()
        .find(|option| option.id == config_id)
        .ok_or_else(|| validation_error("configId", "Unknown Agent configuration option"))?;
    let valid = match (&option.kind, value) {
        (ConfigOptionKind::Select, ConfigOptionCurrentValue::Id { value }) => {
            option.values.iter().any(|candidate| candidate.id == *value)
        }
        (ConfigOptionKind::Boolean, ConfigOptionCurrentValue::Boolean { .. }) => true,
        _ => false,
    };
    if !valid {
        return Err(validation_error(
            "value",
            "Value does not match the Agent configuration option",
        ));
    }
    Ok(())
}

fn live_config_target_is_current(
    task: &crate::storage::records::TaskRecord,
    expected_session_id: Option<&str>,
) -> bool {
    !task.tombstoned
        && super::prepare::reject_if_preparation_not_ready(task).is_ok()
        && task.agent_session_id.as_deref() == expected_session_id
}
