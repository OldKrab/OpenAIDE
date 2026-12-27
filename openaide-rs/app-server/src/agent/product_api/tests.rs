use super::*;
use crate::agent::registry::AgentRegistry;
use crate::agent::{AgentEventSink, AgentPrompt, AgentRuntime, AgentSession, AgentSessionStart};
use crate::protocol::model::{AgentProbeCapabilities, AgentProbeStatus, IsolationKind, TaskStatus};
use crate::storage::records::{
    TaskPreparationRecord, TaskRecord, TaskTitle, TaskTitleSource, TaskTitleState,
};
use crate::storage::Store;
use openaide_app_server_protocol::agent::{
    AgentActiveWorkConfirmation, AgentAuthenticateParams,
    AgentAuthenticateStatus as ProtocolAgentAuthenticateStatus, AgentCreateCustomParams,
    AgentDeleteCustomParams, AgentLogoutParams, AgentReplaceCustomConfirmation,
    AgentReplaceCustomHistoryPolicy, AgentReplaceCustomParams, AgentSetEnabledParams,
    AgentUpdateCustomMetadataParams,
};
use openaide_app_server_protocol::errors::ProtocolErrorCode;
use openaide_app_server_protocol::ids::AgentId;
use openaide_app_server_protocol::snapshot::AgentSignInPhase;
use openaide_app_server_protocol::snapshot::AgentStatus;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[test]
fn disabling_an_agent_stops_its_process_and_removes_it_from_the_runtime_catalog() {
    let shutdowns = Arc::new(Mutex::new(Vec::new()));
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        test_catalog_store(),
        Arc::new(ShutdownRecordingAgent(shutdowns.clone())),
        AgentStatusCache::default(),
    );

    let result = api
        .set_enabled(AgentSetEnabledParams {
            agent_id: AgentId::from("codex"),
            enabled: false,
            confirmation: AgentActiveWorkConfirmation::default(),
        })
        .unwrap();

    assert_eq!(shutdowns.lock().unwrap().as_slice(), ["codex"]);
    assert!(
        result
            .agents
            .agents
            .iter()
            .all(|agent| agent.agent_id.as_str() != "codex"),
        "disabled Agents leave the runtime catalog"
    );
}

#[test]
fn disabling_an_agent_with_a_running_task_requires_confirmation() {
    let catalog_store = test_catalog_store();
    catalog_store
        .backing_store()
        .write_task(&running_task_record("task-running"))
        .unwrap();
    let shutdowns = Arc::new(Mutex::new(Vec::new()));
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        catalog_store,
        Arc::new(ShutdownRecordingAgent(shutdowns.clone())),
        AgentStatusCache::default(),
    );

    let error = api
        .set_enabled(AgentSetEnabledParams {
            agent_id: AgentId::from("codex"),
            enabled: false,
            confirmation: AgentActiveWorkConfirmation::default(),
        })
        .unwrap_err();

    assert_eq!(error.code, ProtocolErrorCode::ValidationFailed);
    assert!(shutdowns.lock().unwrap().is_empty());
    assert!(
        api.snapshot()
            .unwrap()
            .agents
            .iter()
            .any(|agent| agent.agent_id.as_str() == "codex"),
        "a rejected disable leaves the Agent enabled"
    );

    api.set_enabled(AgentSetEnabledParams {
        agent_id: AgentId::from("codex"),
        enabled: false,
        confirmation: AgentActiveWorkConfirmation {
            accepted_active_work_interruption: true,
        },
    })
    .unwrap();
    assert_eq!(shutdowns.lock().unwrap().as_slice(), ["codex"]);
}

#[test]
fn agents_disabled_at_once_all_stay_disabled() {
    let catalog_store = test_catalog_store();
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        catalog_store.clone(),
        Arc::new(ShutdownRecordingAgent(Default::default())),
        AgentStatusCache::default(),
    );
    let agents = ["codex", "claude-code", "opencode"];
    let start = std::sync::Barrier::new(agents.len());

    std::thread::scope(|scope| {
        for agent_id in agents {
            let (api, start) = (&api, &start);
            scope.spawn(move || {
                start.wait();
                api.set_enabled(AgentSetEnabledParams {
                    agent_id: AgentId::from(agent_id),
                    enabled: false,
                    confirmation: AgentActiveWorkConfirmation::default(),
                })
                .unwrap();
            });
        }
    });

    for registry in [api.registry.current(), catalog_store.registry().unwrap()] {
        assert!(agents.iter().all(|agent| registry.require(agent).is_err()));
    }
}

#[test]
fn saving_a_custom_agent_as_unavailable_stops_its_process_and_requires_confirmation() {
    let catalog_store = test_catalog_store();
    let shutdowns = Arc::new(Mutex::new(Vec::new()));
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        catalog_store.clone(),
        Arc::new(ShutdownRecordingAgent(shutdowns.clone())),
        AgentStatusCache::default(),
    );
    let created = api
        .create_custom(AgentCreateCustomParams {
            agent_id: None,
            label: "Local Agent".to_string(),
            icon: "bot".to_string(),
            command_line: "local-agent".to_string(),
            command: "local-agent".to_string(),
            args: Vec::new(),
            env: BTreeMap::new(),
            secret_env: Vec::new(),
            enabled: true,
        })
        .unwrap();
    let agent_id = created.agent_id.clone();
    let mut running = running_task_record("task-running");
    running.agent_id = agent_id.as_str().to_string();
    running.agent_name = "Local Agent".to_string();
    catalog_store.backing_store().write_task(&running).unwrap();

    // Availability is an editable field of the same save, so it must not become a
    // second way to disable an Agent that skips the safeguards.
    let error = api
        .update_custom_metadata(metadata_params(&agent_id, false, false))
        .unwrap_err();
    assert_eq!(error.code, ProtocolErrorCode::ValidationFailed);
    assert!(shutdowns.lock().unwrap().is_empty());
    assert!(
        api.agent_settings_details(
            openaide_app_server_protocol::agent::AgentSettingsDetailsParams {}
        )
        .unwrap()
        .agents
        .iter()
        .any(|agent| agent.agent_id == agent_id && agent.enabled),
        "a rejected save leaves the Agent available"
    );

    api.update_custom_metadata(metadata_params(&agent_id, false, true))
        .unwrap();
    assert_eq!(shutdowns.lock().unwrap().as_slice(), [agent_id.as_str()]);
    assert!(
        api.snapshot()
            .unwrap()
            .agents
            .iter()
            .all(|agent| agent.agent_id != agent_id),
        "a saved disable leaves the runtime catalog"
    );
}

#[test]
fn saving_an_unavailable_agent_as_unavailable_does_not_ask_for_confirmation() {
    // The Agent is already disabled, so it has no process to stop and nothing to confirm.
    let catalog_store = test_catalog_store();
    let shutdowns = Arc::new(Mutex::new(Vec::new()));
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        catalog_store.clone(),
        Arc::new(ShutdownRecordingAgent(shutdowns.clone())),
        AgentStatusCache::default(),
    );
    let created = api
        .create_custom(AgentCreateCustomParams {
            agent_id: None,
            label: "Local Agent".to_string(),
            icon: "bot".to_string(),
            command_line: "local-agent".to_string(),
            command: "local-agent".to_string(),
            args: Vec::new(),
            env: BTreeMap::new(),
            secret_env: Vec::new(),
            enabled: false,
        })
        .unwrap();
    let agent_id = created.agent_id.clone();
    let mut running = running_task_record("task-running");
    running.agent_id = agent_id.as_str().to_string();
    catalog_store.backing_store().write_task(&running).unwrap();

    api.update_custom_metadata(metadata_params(&agent_id, false, false))
        .expect("an already disabled Agent has no process to stop");

    // Retirement is requested and finds nothing, which is already the desired state.
    assert_eq!(shutdowns.lock().unwrap().as_slice(), [agent_id.as_str()]);
}

#[test]
fn saving_a_live_agent_metadata_does_not_stop_its_process() {
    let shutdowns = Arc::new(Mutex::new(Vec::new()));
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        test_catalog_store(),
        Arc::new(ShutdownRecordingAgent(shutdowns.clone())),
        AgentStatusCache::default(),
    );
    let created = api
        .create_custom(AgentCreateCustomParams {
            agent_id: None,
            label: "Local Agent".to_string(),
            icon: "bot".to_string(),
            command_line: "local-agent".to_string(),
            command: "local-agent".to_string(),
            args: Vec::new(),
            env: BTreeMap::new(),
            secret_env: Vec::new(),
            enabled: true,
        })
        .unwrap();

    api.update_custom_metadata(metadata_params(&created.agent_id, true, false))
        .unwrap();

    assert!(shutdowns.lock().unwrap().is_empty());
}

#[test]
fn cancelling_authentication_still_works_after_the_agent_is_disabled() {
    // Disabling removes registry membership while the sign-in the user cancels out of
    // is still running, so cancel must not require that membership.
    let statuses = AgentStatusCache::default();
    statuses.record_probe_error(
        "codex",
        &RuntimeError::AuthRequired("Authentication required".to_string()),
    );
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        test_catalog_store(),
        Arc::new(ShutdownRecordingAgent(Arc::new(Mutex::new(Vec::new())))),
        statuses.clone(),
    );
    statuses
        .begin_authentication("codex", "chat-gpt", false)
        .expect("begin authentication");
    api.set_enabled(AgentSetEnabledParams {
        agent_id: AgentId::from("codex"),
        enabled: false,
        confirmation: AgentActiveWorkConfirmation::default(),
    })
    .unwrap();

    api.cancel_authenticate(
        openaide_app_server_protocol::agent::AgentCancelAuthenticateParams {
            agent_id: AgentId::from("codex"),
        },
    )
    .expect("cancel after disable");

    assert!(
        api.snapshot()
            .unwrap()
            .agents
            .iter()
            .all(|agent| agent.agent_id.as_str() != "codex"),
        "the disabled Agent stays out of the runtime catalog"
    );
    assert!(
        api.cancel_authenticate(
            openaide_app_server_protocol::agent::AgentCancelAuthenticateParams {
                agent_id: AgentId::from("not-an-agent"),
            }
        )
        .is_err(),
        "cancel still rejects an unknown Agent"
    );
}

#[test]
fn disabling_an_agent_interrupts_sign_in_before_retiring_its_process() {
    // Authenticate holds the per-Agent process lock for the whole device-code flow, so
    // retirement must interrupt it first or it waits out the sign-in it just invalidated.
    let lifecycle = Arc::new(Mutex::new(Vec::new()));
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        test_catalog_store(),
        Arc::new(ProcessLifecycleAgent(lifecycle.clone())),
        AgentStatusCache::default(),
    );

    api.set_enabled(AgentSetEnabledParams {
        agent_id: AgentId::from("codex"),
        enabled: false,
        confirmation: AgentActiveWorkConfirmation::default(),
    })
    .unwrap();

    assert_eq!(
        lifecycle.lock().unwrap().as_slice(),
        ["cancel:codex", "shutdown:codex"]
    );
}

#[test]
fn settings_details_report_running_task_counts_for_every_project() {
    let catalog_store = test_catalog_store();
    catalog_store
        .backing_store()
        .write_task(&running_task_record("task-running"))
        .unwrap();
    catalog_store
        .backing_store()
        .write_task(&running_task_record("task-other"))
        .unwrap();
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        catalog_store,
        Arc::new(ReadyAgent),
        AgentStatusCache::default(),
    );

    let details = api
        .agent_settings_details(openaide_app_server_protocol::agent::AgentSettingsDetailsParams {})
        .unwrap();
    let codex = details
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == "codex")
        .unwrap();
    assert_eq!(codex.running_task_count, 2);
    let other = details
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() != "codex")
        .unwrap();
    assert_eq!(other.running_task_count, 0);
}

fn metadata_params(
    agent_id: &AgentId,
    enabled: bool,
    accepted_active_work_interruption: bool,
) -> AgentUpdateCustomMetadataParams {
    AgentUpdateCustomMetadataParams {
        agent_id: agent_id.clone(),
        label: "Local Agent".to_string(),
        icon: "bot".to_string(),
        enabled,
        confirmation: AgentActiveWorkConfirmation {
            accepted_active_work_interruption,
        },
    }
}

#[test]
fn probe_success_returns_updated_agent_collection() {
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        test_catalog_store(),
        Arc::new(ReadyAgent),
        AgentStatusCache::default(),
    );

    let result = api
        .probe(ProtocolAgentProbeParams {
            agent_id: AgentId::from("codex"),
        })
        .unwrap();

    let codex = result
        .agents
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == "codex")
        .unwrap();
    assert_eq!(codex.status, AgentStatus::Connected);
    assert!(codex.capabilities.resume_tasks);
}

#[test]
fn expected_probe_failure_returns_updated_agent_collection() {
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        test_catalog_store(),
        Arc::new(AuthRequiredAgent),
        AgentStatusCache::default(),
    );

    let result = api
        .probe(ProtocolAgentProbeParams {
            agent_id: AgentId::from("codex"),
        })
        .unwrap();

    let codex = result
        .agents
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == "codex")
        .unwrap();
    assert_eq!(codex.status, AgentStatus::AuthRequired);
}

#[test]
fn internal_probe_failure_returns_failed_agent_status_for_explicit_retry() {
    let statuses = AgentStatusCache::default();
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        test_catalog_store(),
        Arc::new(InternalFailingAgent),
        statuses.clone(),
    );

    let result = api
        .probe(ProtocolAgentProbeParams {
            agent_id: AgentId::from("codex"),
        })
        .unwrap();

    let codex = result
        .agents
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == "codex")
        .unwrap();
    assert_eq!(codex.status, AgentStatus::Failed);
    assert_eq!(statuses.snapshot("codex").status, AgentStatus::Failed);
}

#[test]
fn explicit_authentication_clears_auth_required_status() {
    let statuses = AgentStatusCache::default();
    statuses.record_probe_error(
        "codex",
        &RuntimeError::AuthRequired("Authentication required".to_string()),
    );
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        test_catalog_store(),
        Arc::new(ExplicitAuthAgent),
        statuses.clone(),
    );

    let result = api
        .authenticate(AgentAuthenticateParams {
            agent_id: AgentId::from("codex"),
            method_id: "browser-login".to_string(),
            env: BTreeMap::new(),
            secret_env: Vec::new(),
            secret_storage_agent_id: None,
            terminal_confirmed: false,
        })
        .unwrap();

    assert_eq!(
        result.status,
        ProtocolAgentAuthenticateStatus::Authenticated
    );
    assert_eq!(statuses.snapshot("codex").status, AgentStatus::Connected);
}

#[test]
fn successful_authentication_persists_cleanup_provenance_for_settings() {
    let temp = tempfile::TempDir::new().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        AgentCatalogStore::new(store.clone()),
        Arc::new(ExplicitAuthAgent),
        AgentStatusCache::default(),
    );
    api.authenticate(AgentAuthenticateParams {
        agent_id: AgentId::from("codex"),
        method_id: "api-key".to_string(),
        env: BTreeMap::new(),
        secret_env: Vec::new(),
        secret_storage_agent_id: None,
        terminal_confirmed: false,
    })
    .unwrap();

    let reopened = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        AgentCatalogStore::new(store),
        Arc::new(ReadyAgent),
        AgentStatusCache::default(),
    );
    let details = reopened
        .agent_settings_details(openaide_app_server_protocol::agent::AgentSettingsDetailsParams {})
        .unwrap();
    let codex = details
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == "codex")
        .unwrap();

    assert_eq!(
        codex.last_authentication_method_id.as_deref(),
        Some("api-key")
    );
}

#[test]
fn logout_calls_the_agent_and_marks_authentication_required() {
    let statuses = AgentStatusCache::default();
    statuses.record_probe_success(&AgentProbeResult {
        agent_id: "codex".to_string(),
        status: AgentProbeStatus::Ready,
        protocol_version: "1".to_string(),
        implementation_name: None,
        implementation_version: None,
        capabilities: Vec::new(),
        typed_capabilities: AgentProbeCapabilities::default(),
        auth_methods: Vec::new(),
        logout_supported: true,
    });
    let logout_count = Arc::new(AtomicUsize::new(0));
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        test_catalog_store(),
        Arc::new(LogoutAgent(logout_count.clone())),
        statuses.clone(),
    );
    api.authenticate(AgentAuthenticateParams {
        agent_id: AgentId::from("codex"),
        method_id: "api-key".to_string(),
        env: BTreeMap::new(),
        secret_env: Vec::new(),
        secret_storage_agent_id: None,
        terminal_confirmed: false,
    })
    .unwrap();

    let result = api
        .logout(AgentLogoutParams {
            agent_id: AgentId::from("codex"),
            expected_method_id: Some("api-key".to_string()),
        })
        .unwrap();

    assert_eq!(logout_count.load(Ordering::SeqCst), 1);
    assert_eq!(statuses.snapshot("codex").status, AgentStatus::AuthRequired);
    assert!(result.agents.agents.iter().any(|agent| {
        agent.agent_id.as_str() == "codex" && agent.status == AgentStatus::AuthRequired
    }));
    let details = api
        .agent_settings_details(openaide_app_server_protocol::agent::AgentSettingsDetailsParams {})
        .unwrap();
    let codex = details
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == "codex")
        .unwrap();
    assert_eq!(codex.last_authentication_method_id, None);
}

#[test]
fn logout_is_blocked_while_the_agent_has_a_running_task() {
    let statuses = AgentStatusCache::default();
    statuses.record_probe_success(&AgentProbeResult {
        agent_id: "codex".to_string(),
        status: AgentProbeStatus::Ready,
        protocol_version: "1".to_string(),
        implementation_name: None,
        implementation_version: None,
        capabilities: Vec::new(),
        typed_capabilities: AgentProbeCapabilities::default(),
        auth_methods: Vec::new(),
        logout_supported: true,
    });
    let catalog_store = test_catalog_store();
    catalog_store
        .backing_store()
        .write_task(&running_task_record("task-running"))
        .unwrap();
    let logout_count = Arc::new(AtomicUsize::new(0));
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        catalog_store,
        Arc::new(LogoutAgent(logout_count.clone())),
        statuses,
    );
    api.authenticate(AgentAuthenticateParams {
        agent_id: AgentId::from("codex"),
        method_id: "api-key".to_string(),
        env: BTreeMap::new(),
        secret_env: Vec::new(),
        secret_storage_agent_id: None,
        terminal_confirmed: false,
    })
    .unwrap();

    let details = api
        .agent_settings_details(openaide_app_server_protocol::agent::AgentSettingsDetailsParams {})
        .unwrap();
    assert!(
        details
            .agents
            .iter()
            .find(|agent| agent.agent_id.as_str() == "codex")
            .unwrap()
            .logout_blocked_by_running_task
    );
    let error = api
        .logout(AgentLogoutParams {
            agent_id: AgentId::from("codex"),
            expected_method_id: Some("api-key".to_string()),
        })
        .unwrap_err();
    assert_eq!(error.code, ProtocolErrorCode::Conflict);
    assert_eq!(logout_count.load(Ordering::SeqCst), 0);
}

#[test]
fn cancelling_authentication_restores_the_prior_status() {
    let statuses = AgentStatusCache::default();
    statuses.record_probe_error(
        "codex",
        &RuntimeError::AuthRequired("Authentication required".to_string()),
    );
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        test_catalog_store(),
        Arc::new(ReadyAgent),
        statuses.clone(),
    );
    statuses
        .begin_authentication("codex", "chat-gpt", false)
        .expect("begin authentication");

    let result = api
        .cancel_authenticate(
            openaide_app_server_protocol::agent::AgentCancelAuthenticateParams {
                agent_id: AgentId::from("codex"),
            },
        )
        .unwrap();

    assert_eq!(statuses.snapshot("codex").status, AgentStatus::AuthRequired);
    assert!(result.agents.agents.iter().any(
        |agent| agent.agent_id.as_str() == "codex" && agent.status == AgentStatus::AuthRequired
    ));
}

#[test]
fn authentication_failure_does_not_expose_agent_error_details() {
    let statuses = AgentStatusCache::default();
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        test_catalog_store(),
        Arc::new(FailingAuthAgent),
        statuses.clone(),
    );

    let error = api
        .authenticate(AgentAuthenticateParams {
            agent_id: AgentId::from("codex"),
            method_id: "api-key".to_string(),
            env: BTreeMap::new(),
            secret_env: Vec::new(),
            secret_storage_agent_id: None,
            terminal_confirmed: false,
        })
        .unwrap_err();

    assert_eq!(
        error.message,
        "Codex could not sign in with api-key. Try again or choose another method."
    );
    assert!(!error.message.contains("CODEX_API_KEY"));
    let snapshot = statuses.snapshot("codex");
    assert_eq!(snapshot.status, AgentStatus::Disconnected);
    // The failure stays on the Sign-in Flow so every client renders it, still without Agent text.
    let flow = snapshot.sign_in.expect("failed flow is kept for the user");
    assert_eq!(flow.phase, AgentSignInPhase::Failed);
    assert_eq!(flow.method_id, "api-key");
    assert_eq!(flow.failure.as_deref(), Some(error.message.as_str()));
}

#[test]
fn custom_agent_replacement_reports_cleanup_and_preserves_history_policy() {
    let statuses = AgentStatusCache::default();
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        test_catalog_store(),
        Arc::new(ReadyAgent),
        statuses.clone(),
    );
    let created = api
        .create_custom(AgentCreateCustomParams {
            agent_id: None,
            label: "Local Agent".to_string(),
            icon: "bot".to_string(),
            command_line: "local-agent".to_string(),
            command: "local-agent".to_string(),
            args: Vec::new(),
            env: BTreeMap::new(),
            secret_env: vec!["OLD_TOKEN".to_string()],
            enabled: true,
        })
        .unwrap();
    statuses.record_probe_error(
        created.agent_id.as_str(),
        &RuntimeError::AuthRequired("Authentication required".to_string()),
    );

    let replaced = api
        .replace_custom(AgentReplaceCustomParams {
            source_agent_id: created.agent_id.clone(),
            target_agent_id: None,
            expected_source_secret_env: None,
            label: "Replacement Agent".to_string(),
            icon: "terminal".to_string(),
            command_line: "replacement-agent".to_string(),
            command: "replacement-agent".to_string(),
            args: Vec::new(),
            env: BTreeMap::new(),
            secret_env: vec!["NEW_TOKEN".to_string()],
            enabled: true,
            confirmation: AgentReplaceCustomConfirmation {
                accepted_launch_identity_change: true,
            },
        })
        .unwrap();

    assert_eq!(replaced.old_agent_id, created.agent_id);
    assert_ne!(replaced.new_agent_id, replaced.old_agent_id);
    assert!(replaced.cleanup.removed_catalog_record);
    assert!(replaced.cleanup.removed_cached_status);
    assert!(!replaced.cleanup.removed_settings_overlay);
    assert_eq!(replaced.cleanup.removed_secret_env, ["OLD_TOKEN"]);
    assert_eq!(
        replaced.cleanup.history_policy,
        AgentReplaceCustomHistoryPolicy::PreserveHistoricalTasks
    );
    assert_eq!(
        statuses.snapshot(replaced.old_agent_id.as_str()).status,
        AgentStatus::Disconnected
    );

    let deleted = api
        .delete_custom(AgentDeleteCustomParams {
            agent_id: replaced.new_agent_id,
            expected_secret_env: None,
        })
        .unwrap();
    assert_eq!(deleted.removed_secret_env, ["NEW_TOKEN"]);
}

fn test_catalog_store() -> AgentCatalogStore {
    let temp = tempfile::TempDir::new().unwrap();
    let path = temp.keep();
    let store = Store::open(path).unwrap();
    AgentCatalogStore::new(store)
}

fn running_task_record(task_id: &str) -> TaskRecord {
    TaskRecord {
        task_id: task_id.to_string(),
        title: TaskTitleState::from_title(TaskTitle::new(task_id, TaskTitleSource::User)),
        status: TaskStatus::Active,
        task_version: 1,
        message_history_version: 1,
        unread: false,
        pinned: false,
        attention: None,
        created_at: "1".to_string(),
        updated_at: "1".to_string(),
        last_activity: "1".to_string(),
        permission_policy: Default::default(),
        last_user_send_at: None,
        composer_history: Default::default(),
        message_queue: Default::default(),
        agent_id: "codex".to_string(),
        agent_name: "Codex".to_string(),
        isolation: IsolationKind::Local,
        workspace_root: "/workspace".to_string(),
        project_root: None,
        worktree_id: None,
        lifecycle: crate::storage::records::TaskLifecycle::Open,
        agent_session_id: None,
        active_turn_id: None,
        active_turn_started_at: None,
        background_work: None,
        tombstoned: false,
        revision: 1,
        config_options_catalog: None,
        native_session_data_freshness: Default::default(),
        native_session_reload_requirement: None,
        native_session_own_activity_at: None,
        config_mutation: Default::default(),
        agent_commands_catalog: None,
        context_usage: None,
        current_plan: None,
        completed_plan_message_id: None,
        last_turn_usage: None,
        model_id: None,
        supports_image_input: false,
        supports_audio_input: false,
        preparation: TaskPreparationRecord::Ready,
    }
}

struct ProcessLifecycleAgent(Arc<Mutex<Vec<String>>>);

impl AgentRuntime for ProcessLifecycleAgent {
    fn cancel_authentication(&self, agent_id: &str) -> Result<(), RuntimeError> {
        self.0.lock().unwrap().push(format!("cancel:{agent_id}"));
        Ok(())
    }

    fn shutdown_agent(&self, agent_id: &str) -> Result<(), RuntimeError> {
        self.0.lock().unwrap().push(format!("shutdown:{agent_id}"));
        Ok(())
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        Err(RuntimeError::CapabilityMissing("test".to_string()))
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Err(RuntimeError::CapabilityMissing("test".to_string()))
    }
}

struct ReadyAgent;

impl AgentRuntime for ReadyAgent {
    fn probe(&self, request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        Ok(AgentProbeResult {
            agent_id: request.agent_id,
            status: AgentProbeStatus::Ready,
            protocol_version: "1".to_string(),
            implementation_name: None,
            implementation_version: None,
            capabilities: vec!["Resume sessions".to_string()],
            typed_capabilities: AgentProbeCapabilities {
                resume_sessions: true,
                delete_sessions: false,
                fork_sessions: false,
            },
            auth_methods: Vec::new(),
            logout_supported: false,
        })
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        Err(RuntimeError::CapabilityMissing("test".to_string()))
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Err(RuntimeError::CapabilityMissing("test".to_string()))
    }
}

struct ShutdownRecordingAgent(Arc<Mutex<Vec<String>>>);

impl AgentRuntime for ShutdownRecordingAgent {
    fn shutdown_agent(&self, agent_id: &str) -> Result<(), RuntimeError> {
        self.0.lock().unwrap().push(agent_id.to_string());
        Ok(())
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        Err(RuntimeError::CapabilityMissing("test".to_string()))
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Err(RuntimeError::CapabilityMissing("test".to_string()))
    }
}

struct AuthRequiredAgent;

struct ExplicitAuthAgent;

struct LogoutAgent(Arc<AtomicUsize>);

impl AgentRuntime for LogoutAgent {
    fn authenticate(
        &self,
        request: AgentAuthenticateRequest,
    ) -> Result<AgentAuthenticateResult, RuntimeError> {
        Ok(AgentAuthenticateResult {
            agent_id: request.agent_id,
            method_id: request.method_id,
            status: crate::protocol::model::AgentAuthenticateStatus::Authenticated,
        })
    }

    fn logout(&self, _agent_id: &str) -> Result<(), RuntimeError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        unreachable!("logout must not start a session")
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        unreachable!("logout must not prompt")
    }
}

struct FailingAuthAgent;

impl AgentRuntime for FailingAuthAgent {
    fn authenticate(
        &self,
        _request: AgentAuthenticateRequest,
    ) -> Result<AgentAuthenticateResult, RuntimeError> {
        Err(RuntimeError::Internal(
            "CODEX_API_KEY is not set: { secret vendor metadata }".to_string(),
        ))
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        unreachable!("authentication must not start a session")
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        unreachable!("authentication must not prompt")
    }
}

impl AgentRuntime for ExplicitAuthAgent {
    fn authenticate(
        &self,
        request: AgentAuthenticateRequest,
    ) -> Result<AgentAuthenticateResult, RuntimeError> {
        Ok(AgentAuthenticateResult {
            agent_id: request.agent_id,
            method_id: request.method_id,
            status: crate::protocol::model::AgentAuthenticateStatus::Authenticated,
        })
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        unreachable!("authentication must not start a session")
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        unreachable!("authentication must not prompt")
    }
}

impl AgentRuntime for AuthRequiredAgent {
    fn probe(&self, _request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        Err(RuntimeError::AuthRequired(
            "Authentication required".to_string(),
        ))
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        Err(RuntimeError::CapabilityMissing("test".to_string()))
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Err(RuntimeError::CapabilityMissing("test".to_string()))
    }
}

struct InternalFailingAgent;

impl AgentRuntime for InternalFailingAgent {
    fn probe(&self, _request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        Err(RuntimeError::Internal("ACP connection failed".to_string()))
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        Err(RuntimeError::CapabilityMissing("test".to_string()))
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        Err(RuntimeError::CapabilityMissing("test".to_string()))
    }
}

#[test]
fn sign_in_rechecks_credentials_only_after_the_agent_reported_none() {
    let statuses = AgentStatusCache::default();
    statuses.record_reported_sign_in("codex", false);
    let agent = Arc::new(RecheckRecordingAgent::default());
    let api = AgentProductApi::new(
        AgentRegistry::default_built_ins(),
        test_catalog_store(),
        agent.clone(),
        statuses.clone(),
    );
    let sign_in = |terminal_confirmed| AgentAuthenticateParams {
        agent_id: AgentId::from("codex"),
        method_id: "terminal-login".to_string(),
        env: BTreeMap::new(),
        secret_env: Vec::new(),
        secret_storage_agent_id: None,
        terminal_confirmed,
    };

    api.authenticate(sign_in(false)).unwrap();
    // The sign-in succeeded, so the signed-out report is gone and nothing needs rechecking.
    api.authenticate(sign_in(false)).unwrap();
    statuses.record_reported_sign_in("codex", false);
    // A confirmation continues a running flow and never relaunches its process.
    let _ = api.authenticate(sign_in(true));

    assert_eq!(*agent.rechecks.lock().unwrap(), [true, false, false]);
}

#[derive(Default)]
struct RecheckRecordingAgent {
    rechecks: Mutex<Vec<bool>>,
}

impl AgentRuntime for RecheckRecordingAgent {
    fn authenticate(
        &self,
        request: AgentAuthenticateRequest,
    ) -> Result<AgentAuthenticateResult, RuntimeError> {
        self.rechecks.lock().unwrap().push(request.recheck_sign_in);
        Ok(AgentAuthenticateResult {
            agent_id: request.agent_id,
            method_id: request.method_id,
            status: crate::protocol::model::AgentAuthenticateStatus::Authenticated,
        })
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        unreachable!("authentication must not start a session")
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        unreachable!("authentication must not prompt")
    }
}
