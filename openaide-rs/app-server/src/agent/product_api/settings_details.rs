use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use openaide_app_server_protocol::agent::{
    AgentSettingsAuthMethod, AgentSettingsAuthVariable, AgentSettingsDetail,
    AgentSettingsDetailsParams, AgentSettingsDetailsResult, AgentSettingsEnvRow,
    AgentSettingsSourceKind, AgentSettingsStatus, AgentSettingsTransport,
};
use openaide_app_server_protocol::errors::ProtocolError;
use openaide_app_server_protocol::ids::AgentId;
use openaide_app_server_protocol::snapshot::{AgentSetupReason, AgentStatus};

use crate::agent::registry::AgentCatalogRecord;
use crate::agent::registry_builtin::{
    known_built_in_launch, BuiltInAgentMetadata, BUILT_IN_AGENT_METADATA,
};

use super::{protocol_error_from_runtime, AgentProductApi};

pub(crate) trait AgentSettingsDetailsWorkflow: Send + Sync {
    fn check_for_updates(
        &self,
        _params: openaide_app_server_protocol::agent::AgentCheckForUpdatesParams,
    ) -> Result<openaide_app_server_protocol::agent::AgentCheckForUpdatesResult, ProtocolError>
    {
        Ok(openaide_app_server_protocol::agent::AgentCheckForUpdatesResult { started: false })
    }
    fn agent_settings_details(
        &self,
        params: AgentSettingsDetailsParams,
    ) -> Result<AgentSettingsDetailsResult, ProtocolError>;
}

impl AgentSettingsDetailsWorkflow for AgentProductApi {
    fn check_for_updates(
        &self,
        params: openaide_app_server_protocol::agent::AgentCheckForUpdatesParams,
    ) -> Result<openaide_app_server_protocol::agent::AgentCheckForUpdatesResult, ProtocolError>
    {
        let config = self
            .registry
            .require_acp_config(params.agent_id.as_str())
            .map_err(protocol_error_from_runtime)?;
        let runtime = config.managed_runtime().ok_or_else(|| {
            protocol_error_from_runtime(crate::protocol::errors::RuntimeError::InvalidParams(
                "Only managed Agents support updates.".into(),
            ))
        })?;
        let started = self
            .statuses
            .updater()
            .is_some_and(|owner| owner.check(runtime));
        Ok(openaide_app_server_protocol::agent::AgentCheckForUpdatesResult { started })
    }
    fn agent_settings_details(
        &self,
        _params: AgentSettingsDetailsParams,
    ) -> Result<AgentSettingsDetailsResult, ProtocolError> {
        let records = self
            .catalog_store
            .load_records()
            .map_err(protocol_error_from_runtime)?;
        Ok(AgentSettingsDetailsResult {
            generated_at: generated_at(),
            agents: details_from_catalog(&records, self)?,
        })
    }
}

fn details_from_catalog(
    records: &[AgentCatalogRecord],
    api: &AgentProductApi,
) -> Result<Vec<AgentSettingsDetail>, ProtocolError> {
    let mut overlays = HashMap::new();
    for record in records {
        if let Ok(id) = record.id() {
            overlays.insert(id, record);
        }
    }

    let mut details: Vec<_> = BUILT_IN_AGENT_METADATA
        .iter()
        .map(|metadata| built_in_detail(metadata, overlays.get(metadata.id).copied(), api))
        .collect::<Result<_, _>>()?;

    for record in records {
        if record.is_custom() {
            if let Some(detail) = custom_detail(record, api)? {
                details.push(detail);
            }
        }
    }
    Ok(details)
}

fn built_in_detail(
    metadata: &BuiltInAgentMetadata,
    overlay: Option<&AgentCatalogRecord>,
    api: &AgentProductApi,
) -> Result<AgentSettingsDetail, ProtocolError> {
    let enabled = overlay.map(AgentCatalogRecord::enabled).unwrap_or(true);
    Ok(AgentSettingsDetail {
        integration_update: api.statuses.integration(metadata.id),
        agent_id: AgentId::from(metadata.id.to_string()),
        label: metadata.label.to_string(),
        enabled,
        source_kind: AgentSettingsSourceKind::BuiltIn,
        icon: metadata.icon.to_string(),
        transport: AgentSettingsTransport::Stdio,
        status: status_for(metadata.id, enabled, api),
        setup_reason: setup_reason_for(metadata.id, enabled, api),
        launch_label: built_in_launch_label(metadata.id, api),
        command_line: None,
        env: Vec::new(),
        description: metadata.description.to_string(),
        capabilities: base_capabilities(),
        auth_methods: auth_methods_for(metadata.id, api),
        logout_supported: api.statuses.snapshot(metadata.id).logout_supported,
        logout_blocked_by_running_task: api
            .has_running_task(metadata.id)
            .map_err(protocol_error_from_runtime)?,
        running_task_count: api
            .running_task_count(metadata.id)
            .map_err(protocol_error_from_runtime)?,
        last_authentication_method_id: api
            .auth_provenance
            .method(metadata.id)
            .map_err(protocol_error_from_runtime)?,
        sign_in: api.statuses.snapshot(metadata.id).sign_in,
    })
}

/// What the App Server starts for a Built-in Agent, so Settings shows the real
/// command instead of naming a policy. The registry is read first because a
/// runtime may replace a built-in launch; a built-in that is turned off is not
/// in the registry and falls back to its product declaration.
fn built_in_launch_label(agent_id: &str, api: &AgentProductApi) -> String {
    let Some(config) = api
        .registry
        .require_acp_config(agent_id)
        .ok()
        .or_else(|| known_built_in_launch(agent_id))
    else {
        return String::new();
    };
    if config.managed_runtime().is_some() {
        // The pinned package is installed once per user and started with Node
        // from that installation; its path is not a command a user could reuse.
        // An embedded adapter's spec carries its fork commit as build metadata.
        let package = config.args.last().map(String::as_str).unwrap_or_default();
        return format!("{package}, installed by OpenAIDE");
    }
    command_line(&config.command, &config.args)
}

fn custom_detail(
    record: &AgentCatalogRecord,
    api: &AgentProductApi,
) -> Result<Option<AgentSettingsDetail>, ProtocolError> {
    let Ok(id) = record.id() else {
        return Ok(None);
    };
    let command_line = if record.command_line().trim().is_empty() {
        command_line(record.command(), record.args())
    } else {
        record.command_line().to_string()
    };
    Ok(Some(AgentSettingsDetail {
        integration_update: None,
        agent_id: AgentId::from(id.clone()),
        label: trimmed_or_id(record.label(), &id)
            .chars()
            .take(80)
            .collect(),
        enabled: record.enabled(),
        source_kind: AgentSettingsSourceKind::Custom,
        icon: custom_icon(record.icon()),
        transport: AgentSettingsTransport::Stdio,
        status: status_for(&id, record.enabled(), api),
        setup_reason: setup_reason_for(&id, record.enabled(), api),
        launch_label: record.command().to_string(),
        command_line: Some(command_line),
        env: env_rows(record),
        description: "Custom ACP stdio Agent".to_string(),
        capabilities: base_capabilities(),
        auth_methods: auth_methods_for(&id, api),
        logout_supported: api.statuses.snapshot(&id).logout_supported,
        logout_blocked_by_running_task: api
            .has_running_task(&id)
            .map_err(protocol_error_from_runtime)?,
        running_task_count: api
            .running_task_count(&id)
            .map_err(protocol_error_from_runtime)?,
        last_authentication_method_id: api
            .auth_provenance
            .method(&id)
            .map_err(protocol_error_from_runtime)?,
        sign_in: api.statuses.snapshot(&id).sign_in,
    }))
}

fn auth_methods_for(agent_id: &str, api: &AgentProductApi) -> Vec<AgentSettingsAuthMethod> {
    api.statuses
        .snapshot(agent_id)
        .auth_methods
        .into_iter()
        .map(|method| AgentSettingsAuthMethod {
            id: method.id,
            label: method.label,
            kind: method.kind,
            description: method.description,
            variables: method
                .variables
                .into_iter()
                .map(|variable| AgentSettingsAuthVariable {
                    name: variable.name,
                    label: variable.label,
                    secret: variable.secret,
                    optional: variable.optional,
                })
                .collect(),
            link: method.link,
            terminal_args: method.terminal_args,
            terminal_env: method.terminal_env.into_iter().collect(),
        })
        .collect()
}

fn status_for(agent_id: &str, enabled: bool, api: &AgentProductApi) -> AgentSettingsStatus {
    if !enabled {
        return AgentSettingsStatus::Disabled;
    }
    match api.statuses.snapshot(agent_id).status {
        AgentStatus::Disconnected => AgentSettingsStatus::Disconnected,
        AgentStatus::Installing => AgentSettingsStatus::Installing,
        AgentStatus::Launching => AgentSettingsStatus::Launching,
        AgentStatus::Connected => AgentSettingsStatus::Connected,
        AgentStatus::SetupRequired => AgentSettingsStatus::SetupRequired,
        AgentStatus::AuthRequired => AgentSettingsStatus::AuthRequired,
        AgentStatus::Authenticating => AgentSettingsStatus::Authenticating,
        AgentStatus::Unsupported => AgentSettingsStatus::Unsupported,
        AgentStatus::Failed => AgentSettingsStatus::Failed,
    }
}

fn setup_reason_for(
    agent_id: &str,
    enabled: bool,
    api: &AgentProductApi,
) -> Option<AgentSetupReason> {
    enabled
        .then(|| api.statuses.snapshot(agent_id).setup_reason)
        .flatten()
}

fn env_rows(record: &AgentCatalogRecord) -> Vec<AgentSettingsEnvRow> {
    let mut rows: Vec<_> = record
        .env()
        .iter()
        .map(|(name, value)| AgentSettingsEnvRow {
            name: name.clone(),
            value: Some(value.clone()),
            secret: false,
        })
        .collect();
    rows.sort_by(|left, right| left.name.cmp(&right.name));
    rows.extend(record.secret_env().iter().map(|name| AgentSettingsEnvRow {
        name: name.clone(),
        value: None,
        secret: true,
    }));
    rows
}

fn command_line(command: &str, args: &[String]) -> String {
    std::iter::once(command)
        .chain(args.iter().map(String::as_str))
        .map(shell_token)
        .collect::<Vec<_>>()
        .join(" ")
}

fn shell_token(value: &str) -> String {
    if value.chars().all(|item| {
        item.is_ascii_alphanumeric() || matches!(item, '_' | '-' | '.' | '/' | ':' | '@')
    }) {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn custom_icon(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        "bot".to_string()
    } else {
        value.chars().take(40).collect()
    }
}

fn trimmed_or_id<'a>(label: &'a str, id: &'a str) -> &'a str {
    let label = label.trim();
    if label.is_empty() {
        id
    } else {
        label
    }
}

fn base_capabilities() -> Vec<String> {
    vec![
        "ACP stdio".to_string(),
        "Configuration Options".to_string(),
        "Filesystem bridge".to_string(),
        "Terminal bridge".to_string(),
    ]
}

fn generated_at() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default();
    format!("unix:{millis}")
}

#[cfg(test)]
#[path = "settings_details_tests.rs"]
mod tests;
