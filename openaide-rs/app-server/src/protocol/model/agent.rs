use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigOptionsStatus {
    Ready,
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ConfigOptionsCatalog {
    pub agent_id: String,
    pub status: ConfigOptionsStatus,
    pub options: Vec<ConfigOption>,
}

impl ConfigOptionsCatalog {
    pub fn empty(agent_id: impl Into<String>) -> Self {
        Self {
            agent_id: agent_id.into(),
            status: ConfigOptionsStatus::Empty,
            options: Vec::new(),
        }
    }

    pub fn model_id(&self) -> Option<String> {
        self.options
            .iter()
            .find(|option| matches!(option.category, Some(ConfigOptionCategory::Model)))
            .and_then(|option| option.current_value.as_id().map(ToOwned::to_owned))
    }

    /// The input modalities the Agent lists for the selected model value, or `None` when the
    /// Agent lists none for it (or has no model option), which leaves the Agent-wide flags in force.
    pub fn selected_model_input_modalities(&self) -> Option<&[String]> {
        let option = self
            .options
            .iter()
            .find(|option| matches!(option.category, Some(ConfigOptionCategory::Model)))?;
        let selected = option.current_value.as_id()?;
        option
            .values
            .iter()
            .find(|value| value.id == selected)?
            .input_modalities
            .as_deref()
    }
}

/// The Task's audio input capability (ADR-0090): the Agent's ACP audio prompt capability,
/// narrowed by the selected model's input modalities when the Agent lists them. Send, steering,
/// queued delivery, and the Task snapshot all read this one decision, so the mic a client shows
/// and the validation a voice message meets cannot disagree.
pub fn task_accepts_audio_input(
    agent_accepts_audio: bool,
    catalog: Option<&ConfigOptionsCatalog>,
) -> bool {
    agent_accepts_audio
        && catalog
            .and_then(ConfigOptionsCatalog::selected_model_input_modalities)
            .is_none_or(|modalities| modalities.iter().any(|modality| modality == "audio"))
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigOptionCategory {
    Mode,
    Model,
    ThoughtLevel,
    Other,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigOptionKind {
    #[default]
    Select,
    Boolean,
}

/// A typed Agent-owned value. The discriminator prevents boolean values from
/// being confused with string IDs at storage and protocol boundaries.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConfigOptionCurrentValue {
    Id { value: String },
    Boolean { value: bool },
}

impl ConfigOptionCurrentValue {
    pub fn id(value: impl Into<String>) -> Self {
        Self::Id {
            value: value.into(),
        }
    }

    pub fn boolean(value: bool) -> Self {
        Self::Boolean { value }
    }

    pub fn as_id(&self) -> Option<&str> {
        match self {
            Self::Id { value } => Some(value),
            Self::Boolean { .. } => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Id { .. } => None,
            Self::Boolean { value } => Some(*value),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ConfigOption {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<ConfigOptionCategory>,
    /// Legacy catalogs predate boolean options, so an omitted kind is always select.
    #[serde(default)]
    pub kind: ConfigOptionKind,
    #[serde(deserialize_with = "deserialize_current_value")]
    pub current_value: ConfigOptionCurrentValue,
    pub values: Vec<ConfigOptionValue>,
}

fn deserialize_current_value<'de, D>(deserializer: D) -> Result<ConfigOptionCurrentValue, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    if let Some(value) = value.as_str() {
        return Ok(ConfigOptionCurrentValue::id(value));
    }
    serde_json::from_value(value).map_err(serde::de::Error::custom)
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ConfigOptionValue {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_label: Option<String>,
    /// What the model this value selects accepts as input (`text`, `image`, `audio`), from the
    /// value's `_meta.openaide.inputModalities`. Stays App Server-internal: it only narrows the
    /// Task's input capabilities. Catalogs stored before it load with `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_modalities: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct AgentCommandsCatalog {
    pub commands: Vec<AgentCommand>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AgentCommand {
    pub name: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_hint: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentProbeStatus {
    Ready,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AgentAuthMethodSummary {
    pub id: String,
    pub label: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub variables: Vec<AgentAuthVariableSummary>,
    pub link: Option<String>,
    pub terminal_args: Vec<String>,
    pub terminal_env: HashMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AgentAuthVariableSummary {
    pub name: String,
    pub label: Option<String>,
    pub secret: bool,
    pub optional: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AgentProbeResult {
    pub agent_id: String,
    pub status: AgentProbeStatus,
    pub protocol_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub implementation_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub implementation_version: Option<String>,
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub typed_capabilities: AgentProbeCapabilities,
    pub auth_methods: Vec<AgentAuthMethodSummary>,
    pub logout_supported: bool,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct AgentProbeCapabilities {
    pub resume_sessions: bool,
    pub delete_sessions: bool,
    pub fork_sessions: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAuthenticateStatus {
    Authenticated,
    AwaitingUser,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AgentAuthenticateResult {
    pub agent_id: String,
    pub method_id: String,
    pub status: AgentAuthenticateStatus,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AgentListedSession {
    pub session_id: String,
    pub cwd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_activity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AgentListSessionsResult {
    pub agent_id: String,
    pub sessions: Vec<AgentListedSession>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}
