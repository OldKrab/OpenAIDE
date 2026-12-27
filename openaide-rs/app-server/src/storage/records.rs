use openaide_app_server_protocol::{ids::ClientInstanceId, snapshot::TaskPermissionPolicy};
use serde::{Deserialize, Serialize};

use crate::protocol::model::{
    AgentCommandsCatalog, AgentPlan, ChatMessage, ConfigOptionsCatalog, IsolationKind,
    TaskBackgroundWork, TaskContextUsage, TaskStatus, TaskSummary, TaskTurnUsage,
};
use crate::storage::composer_history::ComposerHistory;

#[path = "config_state.rs"]
mod config_state;
pub use config_state::{PendingTaskConfigChange, TaskConfigMutationState};
#[path = "native_session_sync.rs"]
mod native_session_sync;
pub use native_session_sync::TaskNativeSessionReloadRequirement;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "status")]
#[derive(Default)]
pub enum TaskPreparationRecord {
    Needed,
    Preparing,
    #[default]
    Ready,
    Blocked {
        reason: TaskPreparationBlockerRecord,
        message: String,
    },
    Failed {
        message: String,
        /// The empty Prepared Task can be replaced because its Agent-owned session vanished.
        #[serde(default)]
        native_session_missing: bool,
    },
}

/// Whether one Native Session catalog has been confirmed in this App Server epoch.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskNativeSessionCatalogFreshness {
    #[default]
    Fresh,
    /// An open request is reconnecting the Native Session in the background.
    Recovering,
    Stale,
}

/// Freshness of independently delivered Native Session catalogs.
///
/// ACP can return config options in `session/resume` and commands later as a session update. A
/// shared bit would falsely make commands live when only config options were confirmed.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
pub struct TaskNativeSessionDataFreshness {
    config: TaskNativeSessionCatalogFreshness,
    commands: TaskNativeSessionCatalogFreshness,
}

impl<'de> Deserialize<'de> for TaskNativeSessionDataFreshness {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum StoredFreshness {
            Split {
                #[serde(default)]
                config: TaskNativeSessionCatalogFreshness,
                #[serde(default)]
                commands: TaskNativeSessionCatalogFreshness,
            },
            Legacy(TaskNativeSessionCatalogFreshness),
        }

        match StoredFreshness::deserialize(deserializer)? {
            StoredFreshness::Split { config, commands } => Ok(Self { config, commands }),
            StoredFreshness::Legacy(state) => Ok(Self {
                config: state,
                commands: state,
            }),
        }
    }
}

impl TaskNativeSessionDataFreshness {
    pub fn is_fresh(&self) -> bool {
        self.config == TaskNativeSessionCatalogFreshness::Fresh
            && self.commands == TaskNativeSessionCatalogFreshness::Fresh
    }

    pub fn config(&self) -> TaskNativeSessionCatalogFreshness {
        self.config
    }

    pub fn commands(&self) -> TaskNativeSessionCatalogFreshness {
        self.commands
    }

    pub fn is_recovering(&self) -> bool {
        self.config == TaskNativeSessionCatalogFreshness::Recovering
            || self.commands == TaskNativeSessionCatalogFreshness::Recovering
    }

    pub fn is_fully_recovering(&self) -> bool {
        self.config == TaskNativeSessionCatalogFreshness::Recovering
            && self.commands == TaskNativeSessionCatalogFreshness::Recovering
    }

    pub fn is_stale(&self) -> bool {
        self.config == TaskNativeSessionCatalogFreshness::Stale
            && self.commands == TaskNativeSessionCatalogFreshness::Stale
    }

    fn mark_recovering(&mut self) -> bool {
        if self.is_fully_recovering() {
            return false;
        }
        self.config = TaskNativeSessionCatalogFreshness::Recovering;
        self.commands = TaskNativeSessionCatalogFreshness::Recovering;
        true
    }

    fn mark_stale(&mut self) -> bool {
        if self.is_stale() {
            return false;
        }
        self.config = TaskNativeSessionCatalogFreshness::Stale;
        self.commands = TaskNativeSessionCatalogFreshness::Stale;
        true
    }

    pub fn mark_config_fresh(&mut self) {
        self.config = TaskNativeSessionCatalogFreshness::Fresh;
    }

    pub fn mark_commands_fresh(&mut self) {
        self.commands = TaskNativeSessionCatalogFreshness::Fresh;
    }
}

/// Stable task-level preparation failures that can be resolved by the user.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskPreparationBlockerRecord {
    AuthRequired,
    SetupRequired,
    NodeJsRequired,
}

/// Separates ordinary Task history from a private Prepared Task.
///
/// A New Task is visible only to its optional lessee until the first user message is accepted.
/// `owner_client_instance_id` is accepted as a migration alias for records written before #17;
/// startup disposes of unleased records left by older versions.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TaskLifecycle {
    #[serde(alias = "new")]
    Prepared {
        #[serde(
            default,
            alias = "owner_client_instance_id",
            skip_serializing_if = "Option::is_none"
        )]
        lease: Option<ClientInstanceId>,
    },
    #[serde(alias = "visible")]
    Open,
    Archived,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskTitleSource {
    Prompt,
    Agent,
    User,
}

/// A durable Task title with its owner. Construction enforces the stored title invariant.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TaskTitle {
    value: String,
    source: TaskTitleSource,
}

/// One durable title state: an optional Agent/Prompt title plus an optional user override.
///
/// Agent metadata keeps advancing the hidden automatic value while a user override is
/// visible, so resetting never depends on a live Native Session or a fresh Agent event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskTitleState {
    Automatic {
        title: Option<TaskTitle>,
    },
    UserOverride {
        title: TaskTitle,
        automatic: Option<TaskTitle>,
    },
}

impl Default for TaskTitleState {
    fn default() -> Self {
        Self::Automatic { title: None }
    }
}

impl PartialEq<Option<TaskTitle>> for TaskTitleState {
    fn eq(&self, other: &Option<TaskTitle>) -> bool {
        self.effective() == other.as_ref()
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "ownership", rename_all = "snake_case")]
enum StoredTaskTitleState {
    Automatic {
        title: Option<TaskTitle>,
    },
    UserOverride {
        title: TaskTitle,
        automatic: Option<TaskTitle>,
    },
}

impl Serialize for TaskTitleState {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            Self::Automatic { title } => StoredTaskTitleState::Automatic {
                title: title.clone(),
            },
            Self::UserOverride { title, automatic } => StoredTaskTitleState::UserOverride {
                title: title.clone(),
                automatic: automatic.clone(),
            },
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for TaskTitleState {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        if value.is_null() {
            return Ok(Self::default());
        }
        let state = if value.get("ownership").is_some() {
            match serde_json::from_value::<StoredTaskTitleState>(value)
                .map_err(serde::de::Error::custom)?
            {
                StoredTaskTitleState::Automatic { title } => Self::Automatic { title },
                StoredTaskTitleState::UserOverride { title, automatic } => {
                    Self::UserOverride { title, automatic }
                }
            }
        } else {
            // Records written before user-reset support stored only the visible title.
            let title =
                serde_json::from_value::<TaskTitle>(value).map_err(serde::de::Error::custom)?;
            if title.source() == TaskTitleSource::User {
                Self::UserOverride {
                    title,
                    automatic: None,
                }
            } else {
                Self::Automatic { title: Some(title) }
            }
        };
        state.validate().map_err(serde::de::Error::custom)?;
        Ok(state)
    }
}

impl TaskTitleState {
    pub fn from_title(title: Option<TaskTitle>) -> Self {
        match title {
            Some(title) if title.source() == TaskTitleSource::User => Self::UserOverride {
                title,
                automatic: None,
            },
            title => Self::Automatic { title },
        }
    }

    pub fn effective(&self) -> Option<&TaskTitle> {
        match self {
            Self::Automatic { title } => title.as_ref(),
            Self::UserOverride { title, .. } => Some(title),
        }
    }

    pub fn as_ref(&self) -> Option<&TaskTitle> {
        self.effective()
    }

    pub fn is_empty(&self) -> bool {
        self.effective().is_none()
    }

    pub fn has_user_override(&self) -> bool {
        matches!(self, Self::UserOverride { .. })
    }

    pub fn set_prompt_title(&mut self, title: Option<TaskTitle>) -> bool {
        if !self.is_empty() || title.is_none() {
            return false;
        }
        let next = Self::Automatic { title };
        if *self == next {
            return false;
        }
        *self = next;
        true
    }

    pub fn set_agent_title(&mut self, value: &str) -> bool {
        let Some(next) = TaskTitle::new(value, TaskTitleSource::Agent) else {
            return false;
        };
        self.replace_automatic(Some(next))
    }

    pub fn clear_agent_title(&mut self) -> bool {
        self.replace_automatic(None)
    }

    pub fn set_user_title(&mut self, value: impl Into<String>) -> bool {
        let Some(title) = TaskTitle::new(value, TaskTitleSource::User) else {
            return false;
        };
        let automatic = match self {
            Self::Automatic { title } => title.clone(),
            Self::UserOverride { automatic, .. } => automatic.clone(),
        };
        let next = Self::UserOverride { title, automatic };
        if *self == next {
            return false;
        }
        *self = next;
        true
    }

    pub fn reset_to_automatic(&mut self) -> bool {
        let Self::UserOverride { automatic, .. } = self else {
            return false;
        };
        *self = Self::Automatic {
            title: automatic.clone(),
        };
        true
    }

    fn replace_automatic(&mut self, next: Option<TaskTitle>) -> bool {
        let current = match self {
            Self::Automatic { title } => title,
            Self::UserOverride { automatic, .. } => automatic,
        };
        if *current == next {
            return false;
        }
        *current = next;
        true
    }

    fn validate(&self) -> Result<(), &'static str> {
        let (user, automatic) = match self {
            Self::Automatic { title } => (None, title.as_ref()),
            Self::UserOverride { title, automatic } => (Some(title), automatic.as_ref()),
        };
        if user.is_some_and(|title| title.source() != TaskTitleSource::User) {
            return Err("Task user title must have user ownership");
        }
        if automatic.is_some_and(|title| title.source() == TaskTitleSource::User) {
            return Err("Task automatic title cannot have user ownership");
        }
        Ok(())
    }
}

impl TaskTitle {
    pub fn new(value: impl Into<String>, source: TaskTitleSource) -> Option<Self> {
        let value = value.into().trim().to_string();
        (!value.is_empty()).then_some(Self { value, source })
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn source(&self) -> TaskTitleSource {
        self.source
    }
}

impl<'de> Deserialize<'de> for TaskTitle {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct SerializedTaskTitle {
            value: String,
            source: TaskTitleSource,
        }

        let title = SerializedTaskTitle::deserialize(deserializer)?;
        Self::new(title.value, title.source)
            .ok_or_else(|| serde::de::Error::custom("Task title must be non-empty"))
    }
}

impl TaskLifecycle {
    pub fn is_open(&self) -> bool {
        matches!(self, Self::Open)
    }

    pub fn is_archived(&self) -> bool {
        matches!(self, Self::Archived)
    }

    pub fn is_listed(&self) -> bool {
        matches!(self, Self::Open | Self::Archived)
    }
}

/// The latest product-level reason a Task needs user attention.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskAttentionReason {
    Finished,
    NeedsPermission,
    NeedsAnswer,
    Stopped,
    Failed,
}

/// Durable identity lets App Shells deduplicate an attention event across reconnects.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct TaskAttentionEvent {
    /// Only this client may alert. Absent when nobody was active at the event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification_client_id: Option<String>,
    pub event_id: String,
    pub reason: TaskAttentionReason,
    pub occurred_at: String,
}

impl TaskAttentionEvent {
    pub fn new(
        event_id: impl Into<String>,
        reason: TaskAttentionReason,
        occurred_at: impl Into<String>,
    ) -> Self {
        Self {
            notification_client_id: None,
            event_id: event_id.into(),
            reason,
            occurred_at: occurred_at.into(),
        }
    }
}

/// Durable user-authored work waiting outside Chat until delivery begins.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct QueuedMessageRecord {
    pub queued_message_id: String,
    /// Automatic delivery remains FIFO and cannot consume this item before this UTC time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_before: Option<String>,
    pub text: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chat_attachments: Vec<crate::protocol::model::Attachment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agent_attachments: Vec<crate::protocol::model::Attachment>,
}

/// One revisioned ordering boundary for every mutation of a Task's queue.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct TaskMessageQueueRecord {
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause: Option<TaskMessageQueuePauseRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<QueuedMessageRecord>,
}

impl TaskMessageQueueRecord {
    fn is_initial(&self) -> bool {
        self.revision == 0 && self.pause.is_none() && self.items.is_empty()
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskMessageQueuePauseRecord {
    Restarted,
    UnsuccessfulTurn,
    AttachmentUnavailable,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskRecord {
    pub task_id: String,
    pub title: TaskTitleState,
    pub status: TaskStatus,
    pub task_version: u64,
    pub message_history_version: u64,
    pub unread: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention: Option<TaskAttentionEvent>,
    pub created_at: String,
    pub updated_at: String,
    pub last_activity: String,
    /// User-owned Task policy. Missing values from older records preserve the safe default.
    #[serde(
        default,
        skip_serializing_if = "TaskPermissionPolicy::is_ask_every_time"
    )]
    pub permission_policy: TaskPermissionPolicy,
    /// Last accepted Send, including file-only messages. Agent activity and replay never update it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_user_send_at: Option<String>,
    /// Bounded accepted text recall kept separate from replaceable Native Session Chat.
    #[serde(default, skip_serializing_if = "ComposerHistory::is_empty")]
    pub composer_history: ComposerHistory,
    /// Durable queued work remains separate from accepted Chat.
    #[serde(default, skip_serializing_if = "TaskMessageQueueRecord::is_initial")]
    pub message_queue: TaskMessageQueueRecord,
    pub agent_id: String,
    pub agent_name: String,
    pub isolation: IsolationKind,
    pub workspace_root: String,
    /// Stable Project identity root; differs from `workspace_root` for Worktree Tasks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<String>,
    /// Durable Task Workspace identity. Legacy Project-root Tasks omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_id: Option<String>,
    pub lifecycle: TaskLifecycle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_turn_id: Option<String>,
    /// Durable wall-clock origin for active-turn elapsed-time presentation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_turn_started_at: Option<String>,
    /// Set while the active turn is held open only by Agent-reported Background
    /// Work. It ends with the turn and never changes a workflow decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_work: Option<TaskBackgroundWork>,
    #[serde(default)]
    pub tombstoned: bool,
    #[serde(default)]
    pub revision: u64,
    /// Catalog of the live bound session only. Never persist it or restore legacy
    /// catalogs as current controls; saved user preferences have a separate owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_options_catalog: Option<ConfigOptionsCatalog>,
    #[serde(
        default,
        skip_serializing_if = "TaskNativeSessionDataFreshness::is_fresh"
    )]
    pub native_session_data_freshness: TaskNativeSessionDataFreshness,
    /// A persisted possible-external-change hint awaiting an authoritative load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_session_reload_requirement: Option<TaskNativeSessionReloadRequirement>,
    /// Last time the App Server itself operated on the bound Native Session outside a
    /// history write. Listed Agent activity near it is the Agent's own bookkeeping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_session_own_activity_at: Option<String>,
    #[serde(default, skip_serializing_if = "TaskConfigMutationState::is_empty")]
    pub config_mutation: TaskConfigMutationState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_commands_catalog: Option<AgentCommandsCatalog>,
    /// Latest usage for the bound live Native Session. Process recovery clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_usage: Option<TaskContextUsage>,
    /// Durable Agent Plan replacement snapshot. Unlike session catalogs, this survives restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_plan: Option<AgentPlan>,
    /// Correlates repeated completed snapshots to one durable Chat row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_plan_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_turn_usage: Option<TaskTurnUsage>,
    pub model_id: Option<String>,
    /// Native Session prompt capabilities captured during preparation.
    #[serde(default)]
    pub supports_image_input: bool,
    /// The Agent's ACP audio prompt capability; [`TaskRecord::accepts_audio_input`] narrows
    /// it to the selected model.
    #[serde(default)]
    pub supports_audio_input: bool,
    #[serde(default, skip_serializing_if = "is_default_preparation")]
    pub preparation: TaskPreparationRecord,
}

impl<'de> Deserialize<'de> for TaskRecord {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        /// Read-only compatibility shape for records written before Archive became lifecycle.
        #[derive(Deserialize)]
        struct StoredTaskRecord {
            task_id: String,
            #[serde(default)]
            title: TaskTitleState,
            status: TaskStatus,
            task_version: u64,
            message_history_version: u64,
            unread: bool,
            #[serde(default)]
            pinned: bool,
            #[serde(default)]
            attention: Option<TaskAttentionEvent>,
            created_at: String,
            updated_at: String,
            last_activity: String,
            #[serde(default)]
            permission_policy: TaskPermissionPolicy,
            #[serde(default)]
            last_user_send_at: Option<String>,
            #[serde(default)]
            composer_history: ComposerHistory,
            #[serde(default)]
            message_queue: TaskMessageQueueRecord,
            agent_id: String,
            agent_name: String,
            isolation: IsolationKind,
            workspace_root: String,
            #[serde(default)]
            project_root: Option<String>,
            #[serde(default)]
            worktree_id: Option<String>,
            lifecycle: TaskLifecycle,
            #[serde(default)]
            agent_session_id: Option<String>,
            #[serde(default)]
            active_turn_id: Option<String>,
            #[serde(default)]
            active_turn_started_at: Option<String>,
            #[serde(default)]
            background_work: Option<TaskBackgroundWork>,
            #[serde(default)]
            archived: bool,
            #[serde(default)]
            tombstoned: bool,
            #[serde(default)]
            revision: u64,
            #[serde(default)]
            config_options_catalog: Option<ConfigOptionsCatalog>,
            #[serde(default)]
            native_session_data_freshness: TaskNativeSessionDataFreshness,
            #[serde(default)]
            native_session_reload_requirement: Option<TaskNativeSessionReloadRequirement>,
            #[serde(default)]
            native_session_own_activity_at: Option<String>,
            #[serde(default)]
            config_mutation: TaskConfigMutationState,
            #[serde(default)]
            agent_commands_catalog: Option<AgentCommandsCatalog>,
            #[serde(default)]
            context_usage: Option<TaskContextUsage>,
            #[serde(default)]
            current_plan: Option<AgentPlan>,
            #[serde(default)]
            completed_plan_message_id: Option<String>,
            #[serde(default)]
            last_turn_usage: Option<TaskTurnUsage>,
            model_id: Option<String>,
            #[serde(default)]
            supports_image_input: bool,
            #[serde(default)]
            supports_audio_input: bool,
            #[serde(default)]
            preparation: TaskPreparationRecord,
        }

        let stored = StoredTaskRecord::deserialize(deserializer)?;
        let lifecycle = if stored.archived && matches!(stored.lifecycle, TaskLifecycle::Open) {
            TaskLifecycle::Archived
        } else {
            stored.lifecycle
        };
        Ok(Self {
            task_id: stored.task_id,
            title: stored.title,
            status: stored.status,
            task_version: stored.task_version,
            message_history_version: stored.message_history_version,
            unread: stored.unread,
            pinned: stored.pinned,
            attention: stored.attention,
            created_at: stored.created_at,
            updated_at: stored.updated_at,
            last_activity: stored.last_activity,
            permission_policy: stored.permission_policy,
            last_user_send_at: stored.last_user_send_at,
            composer_history: stored.composer_history,
            message_queue: stored.message_queue,
            agent_id: stored.agent_id,
            agent_name: stored.agent_name,
            isolation: stored.isolation,
            workspace_root: stored.workspace_root,
            project_root: stored.project_root,
            worktree_id: stored.worktree_id,
            lifecycle,
            agent_session_id: stored.agent_session_id,
            active_turn_id: stored.active_turn_id,
            active_turn_started_at: stored.active_turn_started_at,
            background_work: stored.background_work,
            tombstoned: stored.tombstoned,
            revision: stored.revision,
            config_options_catalog: stored.config_options_catalog,
            native_session_data_freshness: stored.native_session_data_freshness,
            native_session_reload_requirement: stored.native_session_reload_requirement,
            native_session_own_activity_at: stored.native_session_own_activity_at,
            config_mutation: stored.config_mutation,
            agent_commands_catalog: stored.agent_commands_catalog,
            context_usage: stored.context_usage,
            current_plan: stored.current_plan,
            completed_plan_message_id: stored.completed_plan_message_id,
            last_turn_usage: stored.last_turn_usage,
            model_id: stored.model_id,
            supports_image_input: stored.supports_image_input,
            supports_audio_input: stored.supports_audio_input,
            preparation: stored.preparation,
        })
    }
}

impl TaskRecord {
    /// Whether a voice message may be sent to this Task now (ADR-0090).
    pub(crate) fn accepts_audio_input(&self) -> bool {
        crate::protocol::model::task_accepts_audio_input(
            self.supports_audio_input,
            self.config_options_catalog.as_ref(),
        )
    }

    pub(crate) fn mark_native_session_data_recovering(&mut self) -> bool {
        self.native_session_data_freshness.mark_recovering()
    }

    pub(crate) fn mark_native_session_data_stale(&mut self) -> bool {
        self.native_session_data_freshness.mark_stale()
    }

    /// Starts a new App Server epoch without treating its last Agent catalogs as live.
    ///
    /// Option catalogs, initialization progress, usage, and in-flight mutations are
    /// process-local. A resumed session supplies fresh options before controls appear.
    pub(crate) fn clear_process_local_agent_state(&mut self) -> bool {
        let became_stale = (self.config_options_catalog.is_some()
            || self.agent_commands_catalog.is_some())
            && !self.native_session_data_freshness.is_stale();
        let had_catalog = self.config_options_catalog.take().is_some();
        let had_preferences = self.config_mutation.preferences.take().is_some();
        let had_pending_mutation = self.config_mutation.pending.take().is_some();
        let had_context_usage = self.context_usage.take().is_some();
        let had_turn_usage = self.last_turn_usage.take().is_some();
        if became_stale {
            self.mark_native_session_data_stale();
        }
        became_stale
            || had_catalog
            || had_preferences
            || had_pending_mutation
            || had_context_usage
            || had_turn_usage
    }

    /// Updates the automatic title without replacing a visible user override.
    pub fn set_agent_title(&mut self, value: &str) -> bool {
        self.title.set_agent_title(value)
    }

    /// Clears the automatic title without replacing a visible user override.
    pub fn clear_agent_title(&mut self) -> bool {
        self.title.clear_agent_title()
    }

    pub fn summary(&self) -> TaskSummary {
        TaskSummary {
            task_id: self.task_id.clone(),
            title: self.title.effective().cloned(),
            status: self.status,
            task_version: self.task_version,
            message_history_version: self.message_history_version,
            unread: self.unread,
            pinned: self.pinned,
            attention: self.attention.clone(),
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
            last_activity: self.last_activity.clone(),
            agent_id: self.agent_id.clone(),
            agent_name: self.agent_name.clone(),
            isolation: self.isolation,
            workspace_root: self.workspace_root.clone(),
            project_root: self.project_root.clone(),
            worktree_id: self.worktree_id.clone(),
            background_work: self.live_background_work().cloned(),
        }
    }

    /// Background Work of a turn that is running normally. A permission wait or
    /// a Stop in the same turn takes precedence over showing it.
    pub(crate) fn live_background_work(&self) -> Option<&TaskBackgroundWork> {
        (self.status == TaskStatus::Active && self.active_turn_id.is_some())
            .then_some(self.background_work.as_ref())
            .flatten()
    }

    /// Whether Background Work is the only thing keeping this Task's turn open.
    pub(crate) fn background_only(&self) -> bool {
        self.live_background_work().is_some_and(|work| work.held)
    }
}

fn is_default_preparation(preparation: &TaskPreparationRecord) -> bool {
    matches!(preparation, TaskPreparationRecord::Ready)
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StoredMessage {
    pub sequence: u64,
    pub chat: ChatMessage,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct MessageMeta {
    pub task_id: String,
    pub version: u64,
    pub message_count: u64,
    pub local_history_updated_at: String,
    pub first_cursor: Option<String>,
    pub last_cursor: Option<String>,
}
