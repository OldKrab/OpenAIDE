use crate::storage::records::{
    TaskAttentionEvent, TaskLifecycle, TaskNativeSessionDataFreshness, TaskPreparationRecord,
    TaskTitle,
};
use serde::{Deserialize, Serialize};

use super::{AgentCommandsCatalog, ConfigOptionCurrentValue, ConfigOptionsCatalog, MessagePage};

/// Current normalized ACP Agent Plan. Every incoming snapshot replaces this list in order.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct AgentPlan {
    pub entries: Vec<AgentPlanEntry>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct AgentPlanEntry {
    pub content: String,
    pub priority: AgentPlanPriority,
    pub status: AgentPlanStatus,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentPlanPriority {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentPlanStatus {
    Pending,
    InProgress,
    Completed,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Starting,
    Active,
    Stopping,
    Inactive,
    Failed,
    Completed,
    Waiting,
}

/// Agent-reported Background Work of the active turn. The Task stays `Active`
/// for every workflow rule; only its client-visible status differs.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct TaskBackgroundWork {
    /// Only this work keeps the answered turn open: the Agent is not producing
    /// output. Defaulted so a record written before the command list still loads.
    #[serde(default)]
    pub held: bool,
    /// Commands still running or paused, in the order the Agent started them.
    /// Empty while a finished command's follow-up cycle is still awaited.
    #[serde(default)]
    pub commands: Vec<TaskBackgroundCommand>,
}

/// One live background command. Its text is Agent-authored content.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct TaskBackgroundCommand {
    pub command_id: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind_label: Option<String>,
    /// App Server time of the first report.
    pub started_at: String,
    pub paused: bool,
    pub can_stop: bool,
    /// The last user stop of this command did not succeed; a retry clears it.
    #[serde(default)]
    pub stop_failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

/// How a background command ended, recorded on the Tool row that started it.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundCommandOutcome {
    Completed,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IsolationKind {
    Local,
    GitWorktree,
    Docker,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TaskSummary {
    pub task_id: String,
    pub title: Option<TaskTitle>,
    pub status: TaskStatus,
    pub task_version: u64,
    pub message_history_version: u64,
    pub unread: bool,
    pub pinned: bool,
    pub attention: Option<TaskAttentionEvent>,
    pub created_at: String,
    pub updated_at: String,
    pub last_activity: String,
    pub agent_id: String,
    pub agent_name: String,
    pub isolation: IsolationKind,
    pub workspace_root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_work: Option<TaskBackgroundWork>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TaskSnapshot {
    pub task: TaskSummary,
    pub permission_policy: openaide_app_server_protocol::snapshot::TaskPermissionPolicy,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_turn_started_at: Option<String>,
    pub lifecycle: TaskLifecycle,
    pub chat: MessagePage,
    pub message_queue: crate::storage::records::TaskMessageQueueRecord,
    pub settings_summary: SettingsSummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_options_catalog: Option<ConfigOptionsCatalog>,
    pub native_session_data_freshness: TaskNativeSessionDataFreshness,
    /// Durable possible-external-change hint, projected as `historySync.reloadAvailable`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_session_reload_requirement:
        Option<crate::storage::records::TaskNativeSessionReloadRequirement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_config_change: Option<PendingTaskConfigChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_preferences:
        Option<openaide_app_server_protocol::snapshot::AgentConfigPreferencesSnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_commands_catalog: Option<AgentCommandsCatalog>,
    pub preparation: TaskPreparationRecord,
    pub supports_image_input: bool,
    pub supports_audio_input: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_usage: Option<TaskContextUsage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_plan: Option<AgentPlan>,
    pub revision: u64,
}

/// Agent-reported usage for the live Native Session bound to this Task.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct TaskContextUsage {
    pub used_tokens: u64,
    pub capacity_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<TaskUsageCost>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_turn: Option<TaskTurnUsage>,
}

/// Currency amount is stored as text so protocol state remains exact and Eq-safe.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct TaskUsageCost {
    pub amount: String,
    pub currency: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct TaskTurnUsage {
    pub total_tokens: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_read_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_write_tokens: Option<u64>,
}

/// Process-neutral projection of an in-flight config mutation.
/// Server sequencing remains private to the durable Task record.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PendingTaskConfigChange {
    pub client_mutation_id: String,
    pub config_id: String,
    pub requested_value: ConfigOptionCurrentValue,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SettingsSummary {
    pub agent_id: String,
    pub isolation: IsolationKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
}
