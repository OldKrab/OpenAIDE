use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use openaide_app_server_protocol::agent::{
    AgentSettingsDetailsParams, AgentSettingsSourceKind, AgentSettingsStatus,
};
use openaide_app_server_protocol::snapshot::{AgentCapabilities, AgentSetupReason, AgentStatus};

use crate::agent::catalog_store::AgentCatalogStore;
use crate::agent::product_api::{AgentProductApi, AgentSettingsDetailsWorkflow};
use crate::agent::registry::{
    AgentCatalogRecord, AgentRegistry, CLAUDE_CODE_AGENT_ID, CODEX_AGENT_ID, OPENCODE_AGENT_ID,
};
use crate::agent::registry_handle::AgentRegistryHandle;
use crate::agent::runtime::{
    AgentEventSink, AgentProbeRequest, AgentPrompt, AgentRuntime, AgentSession, AgentSessionStart,
};
use crate::agent::status_cache::{AgentStatusCache, AgentStatusSnapshot};
use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{
    AgentAuthMethodSummary, AgentAuthVariableSummary, AgentProbeCapabilities, AgentProbeResult,
    AgentProbeStatus,
};
use crate::storage::Store;

#[test]
fn agent_settings_details_expose_the_structured_setup_reason() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let statuses = AgentStatusCache::default();
    statuses.record_for_test(
        CODEX_AGENT_ID.to_string(),
        AgentStatusSnapshot {
            status: AgentStatus::SetupRequired,
            setup_reason: Some(AgentSetupReason::NodeJsRequired),
            capabilities: AgentCapabilities::default(),
            auth_methods: Vec::new(),
            logout_supported: false,
            sign_in: None,
            status_before_authentication: None,
        },
    );
    let api = AgentProductApi::new(
        AgentRegistryHandle::new(AgentRegistry::default_built_ins()),
        AgentCatalogStore::new(store),
        Arc::new(ProbeNodeJsRequiredRuntime),
        statuses,
    );

    let result = api
        .agent_settings_details(AgentSettingsDetailsParams {})
        .unwrap();
    let codex = result
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == CODEX_AGENT_ID)
        .unwrap();

    assert_eq!(codex.status, AgentSettingsStatus::SetupRequired);
    assert_eq!(codex.setup_reason, Some(AgentSetupReason::NodeJsRequired));
}

#[test]
fn built_in_agent_settings_use_agent_specific_descriptions() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let api = AgentProductApi::new(
        AgentRegistryHandle::new(AgentRegistry::default_built_ins()),
        AgentCatalogStore::new(store),
        Arc::new(ProbeReadyAgentRuntime),
        AgentStatusCache::default(),
    );

    let result = api
        .agent_settings_details(AgentSettingsDetailsParams {})
        .unwrap();
    let description = |agent_id: &str| {
        result
            .agents
            .iter()
            .find(|agent| agent.agent_id.as_str() == agent_id)
            .map(|agent| agent.description.as_str())
            .unwrap()
    };

    assert_eq!(description(CODEX_AGENT_ID), "OpenAI coding agent.");
    assert_eq!(description(OPENCODE_AGENT_ID), "Open-source coding agent.");
    assert_eq!(description(CLAUDE_CODE_AGENT_ID), "Anthropic coding agent.");
}

#[test]
fn built_in_agent_settings_show_what_is_really_started() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let api = AgentProductApi::new(
        AgentRegistryHandle::new(AgentRegistry::default_built_ins()),
        AgentCatalogStore::new(store),
        Arc::new(ProbeReadyAgentRuntime),
        AgentStatusCache::default(),
    );

    let result = api
        .agent_settings_details(AgentSettingsDetailsParams {})
        .unwrap();
    let launch = |agent_id: &str| {
        result
            .agents
            .iter()
            .find(|agent| agent.agent_id.as_str() == agent_id)
            .map(|agent| agent.launch_label.as_str())
            .unwrap()
    };

    let codex = launch(CODEX_AGENT_ID);
    assert!(codex.starts_with("@openaide/codex-acp@"), "{codex}");
    assert!(codex.ends_with(", installed by OpenAIDE"), "{codex}");
    let claude = launch(CLAUDE_CODE_AGENT_ID);
    assert!(
        claude.starts_with("@openaide/claude-agent-acp@"),
        "{claude}"
    );
    assert!(claude.ends_with(", installed by OpenAIDE"), "{claude}");
    // An embedded adapter shows its version and short fork commit (ADR-0079).
    for label in [codex, claude] {
        let (_, build) = label
            .trim_end_matches(", installed by OpenAIDE")
            .split_once('+')
            .expect("the launch label names the fork commit");
        assert_eq!(build.len(), 12, "{label}");
    }
    assert!(launch(OPENCODE_AGENT_ID).starts_with("opencode-ai@"));
}

#[test]
fn agent_settings_details_include_disabled_builtins_and_custom_launch_details() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let catalog_store = AgentCatalogStore::new(store);
    catalog_store
        .save_records(&[
            AgentCatalogRecord::disabled_builtin(CODEX_AGENT_ID.to_string()),
            AgentCatalogRecord::disabled_builtin(CLAUDE_CODE_AGENT_ID.to_string()),
            AgentCatalogRecord::custom(
                "custom.local".to_string(),
                "Local Agent".to_string(),
                "terminal".to_string(),
                true,
                "local-agent".to_string(),
                "local-agent \"--flag with spaces\"".to_string(),
                vec!["--flag with spaces".to_string()],
                HashMap::from([("LOCAL_FLAG".to_string(), "1".to_string())]),
                vec!["LOCAL_TOKEN".to_string()],
            ),
        ])
        .unwrap();
    let statuses = AgentStatusCache::default();
    statuses.record_for_test(
        "custom.local".to_string(),
        AgentStatusSnapshot {
            status: AgentStatus::Connected,
            setup_reason: None,
            capabilities: AgentCapabilities::default(),
            auth_methods: Vec::new(),
            logout_supported: false,
            sign_in: None,
            status_before_authentication: None,
        },
    );
    statuses.record_probe_success(
        &ProbeReadyAgentRuntime
            .probe(AgentProbeRequest {
                agent_id: OPENCODE_AGENT_ID.to_string(),
            })
            .unwrap(),
    );
    let api = AgentProductApi::new(
        AgentRegistryHandle::new(AgentRegistry::default_built_ins()),
        catalog_store,
        Arc::new(ProbeReadyAgentRuntime),
        statuses,
    );

    let result = api
        .agent_settings_details(AgentSettingsDetailsParams {})
        .unwrap();

    let codex = result
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == CODEX_AGENT_ID)
        .unwrap();
    assert!(!codex.enabled);
    assert_eq!(codex.status, AgentSettingsStatus::Disabled);

    let claude = result
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == CLAUDE_CODE_AGENT_ID)
        .unwrap();
    assert!(!claude.enabled);
    assert_eq!(claude.status, AgentSettingsStatus::Disabled);
    assert_eq!(claude.source_kind, AgentSettingsSourceKind::BuiltIn);
    assert_eq!(claude.label, "Claude Code");
    assert_eq!(claude.icon, "claude");
    assert!(claude.command_line.is_none());

    let custom = result
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == "custom.local")
        .unwrap();
    assert_eq!(custom.source_kind, AgentSettingsSourceKind::Custom);
    assert_eq!(custom.icon, "terminal");
    assert_eq!(
        custom.command_line.as_deref(),
        Some("local-agent \"--flag with spaces\"")
    );
    assert_eq!(custom.status, AgentSettingsStatus::Connected);
    assert_eq!(custom.env.len(), 2);

    let opencode = result
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == "opencode")
        .unwrap();
    assert_eq!(opencode.status, AgentSettingsStatus::Connected);
    assert!(opencode.logout_supported);
    assert_eq!(opencode.auth_methods.len(), 1);
    let method = &opencode.auth_methods[0];
    assert_eq!(method.id, "api-key");
    assert_eq!(method.kind, "env_var");
    assert_eq!(method.link.as_deref(), Some("https://example.com/keys"));
    assert_eq!(method.variables.len(), 2);
    assert_eq!(method.variables[0].name, "API_KEY");
    assert!(method.variables[0].secret);
    assert!(!method.variables[0].optional);
    assert_eq!(method.variables[1].label.as_deref(), Some("Endpoint"));
    assert!(!method.variables[1].secret);
}

#[test]
fn agent_settings_details_read_cached_status_without_probing_processes() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let probes = Arc::new(Mutex::new(Vec::new()));
    let statuses = AgentStatusCache::default();
    statuses.record_for_test(
        CODEX_AGENT_ID.to_string(),
        AgentStatusSnapshot {
            status: AgentStatus::SetupRequired,
            setup_reason: Some(AgentSetupReason::NodeJsRequired),
            capabilities: AgentCapabilities::default(),
            auth_methods: Vec::new(),
            logout_supported: false,
            sign_in: None,
            status_before_authentication: None,
        },
    );
    let api = AgentProductApi::new(
        AgentRegistryHandle::new(AgentRegistry::default_built_ins()),
        AgentCatalogStore::new(store),
        Arc::new(RecordingProbeRuntime {
            probes: probes.clone(),
        }),
        statuses,
    );

    let result = api
        .agent_settings_details(AgentSettingsDetailsParams {})
        .unwrap();

    assert!(probes.lock().unwrap().is_empty());
    let codex = result
        .agents
        .iter()
        .find(|agent| agent.agent_id.as_str() == CODEX_AGENT_ID)
        .unwrap();
    assert_eq!(codex.status, AgentSettingsStatus::SetupRequired);
    assert_eq!(codex.setup_reason, Some(AgentSetupReason::NodeJsRequired));
}

struct ProbeReadyAgentRuntime;

struct ProbeNodeJsRequiredRuntime;

struct RecordingProbeRuntime {
    probes: Arc<Mutex<Vec<String>>>,
}

impl AgentRuntime for RecordingProbeRuntime {
    fn probe(&self, request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        self.probes.lock().unwrap().push(request.agent_id);
        Err(RuntimeError::Internal(
            "probe must not run during a Settings read".to_string(),
        ))
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        unreachable!("settings details must not start agent sessions")
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        unreachable!("settings details must not prompt agents")
    }
}

impl AgentRuntime for ProbeNodeJsRequiredRuntime {
    fn probe(&self, _request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        Err(RuntimeError::NodeJsRequired(
            "npx is unavailable".to_string(),
        ))
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        unreachable!("settings details must not start agent sessions")
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        unreachable!("settings details must not prompt agents")
    }
}

impl AgentRuntime for ProbeReadyAgentRuntime {
    fn probe(&self, request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        Ok(AgentProbeResult {
            agent_id: request.agent_id,
            status: AgentProbeStatus::Ready,
            protocol_version: "1".to_string(),
            implementation_name: None,
            implementation_version: None,
            capabilities: Vec::new(),
            typed_capabilities: AgentProbeCapabilities::default(),
            auth_methods: vec![AgentAuthMethodSummary {
                id: "api-key".to_string(),
                label: "API key".to_string(),
                kind: "env_var".to_string(),
                description: Some("Authenticate with environment variables".to_string()),
                variables: vec![
                    AgentAuthVariableSummary {
                        name: "API_KEY".to_string(),
                        label: None,
                        secret: true,
                        optional: false,
                    },
                    AgentAuthVariableSummary {
                        name: "ENDPOINT".to_string(),
                        label: Some("Endpoint".to_string()),
                        secret: false,
                        optional: true,
                    },
                ],
                link: Some("https://example.com/keys".to_string()),
                terminal_args: Vec::new(),
                terminal_env: HashMap::new(),
            }],
            logout_supported: true,
        })
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        unreachable!("settings details must not start agent sessions")
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        unreachable!("settings details must not prompt agents")
    }
}
