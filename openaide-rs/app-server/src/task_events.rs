use std::sync::mpsc;

use openaide_app_server_protocol::events::TaskChanges;
use openaide_app_server_protocol::ids::{ClientInstanceId, MessageId, TaskId};
use openaide_app_server_protocol::snapshot::ChatItem;

use crate::dispatcher::Dispatcher;
use crate::navigation::{NavigationChange, TaskRow};
use openaide_app_server_protocol::task::ToolDetailSnapshot;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommittedChatChange {
    Append { item: ChatItem },
    Upsert { item: ChatItem },
    AppendText { message_id: MessageId, text: String },
    Replace,
}

/// The Chat a published change belongs to.
pub(crate) enum ChatTarget {
    /// The Task's own Chat; its notification carries the Task revision.
    Main { task_revision: u64 },
    /// A Subagent's Chat, with its plan when the frame changed it.
    Subagent {
        subagent_id: String,
        current_plan: Option<Option<openaide_app_server_protocol::snapshot::AgentPlanSnapshot>>,
    },
}

impl CommittedChatChange {
    /// The protocol change a subscriber receives for this committed change. A replacement has
    /// none: the Task's is published whole by its synchronous commit, and a Subagent's Chat is
    /// never replaced.
    pub fn into_protocol(self) -> Option<openaide_app_server_protocol::events::TaskChatChange> {
        use openaide_app_server_protocol::events::TaskChatChange;
        match self {
            Self::Append { item } => Some(TaskChatChange::Append { item }),
            Self::Upsert { item } => Some(TaskChatChange::Upsert { item }),
            Self::AppendText { message_id, text } => {
                Some(TaskChatChange::AppendText { message_id, text })
            }
            Self::Replace => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolDetailUpdate {
    pub artifact_id: String,
    pub details: ToolDetailSnapshot,
    pub terminal_appends: Vec<crate::storage::task_journal::TerminalOutputAppend>,
}

/// The complete focused publication produced by one durable Task transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommittedTaskChange {
    /// Exact values captured by the durable transaction, never re-read during publication.
    pub changes: TaskChanges,
    pub tool_details: Vec<ToolDetailUpdate>,
    /// What Navigation must show of the Task from now on, when this commit changed that.
    pub navigation: Option<Box<TaskRow>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskUpdateKind {
    Changed(Box<CommittedTaskChange>),
    HistorySync(openaide_app_server_protocol::snapshot::TaskHistorySyncSnapshot),
    ToolDetailChanged {
        artifact_id: String,
        deltas: Vec<openaide_app_server_protocol::events::ToolDetailDelta>,
    },
    SubagentCatalogChanged {
        catalog: openaide_app_server_protocol::snapshot::SubagentCatalogSnapshot,
    },
    /// One committed Subagent History frame; `TaskUpdate::revision` is its Chat version.
    SubagentHistoryChanged {
        subagent_id: openaide_app_server_protocol::ids::SubagentId,
        chat: Vec<openaide_app_server_protocol::events::TaskChatChange>,
        current_plan: Option<Option<openaide_app_server_protocol::snapshot::AgentPlanSnapshot>>,
    },
}

impl TaskUpdateKind {
    /// Stable metadata-only name for diagnostics.
    pub fn diagnostic_name(&self) -> &'static str {
        match self {
            Self::Changed(_) => "changed",
            Self::HistorySync(_) => "history_sync",
            Self::ToolDetailChanged { .. } => "tool_detail_changed",
            Self::SubagentCatalogChanged { .. } => "subagent_catalog_changed",
            Self::SubagentHistoryChanged { .. } => "subagent_history_changed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskUpdate {
    pub task_id: String,
    pub revision: u64,
    pub kind: TaskUpdateKind,
}

/// How a Task commit says what it did. Saving code calls it right after the disk write, still
/// under the Task lock, so two commits are announced in the order they were made.
#[derive(Clone, Default)]
pub struct TaskUpdateNotifier {
    sink: Sink,
}

#[derive(Clone, Default)]
enum Sink {
    #[default]
    Disabled,
    Dispatcher(Dispatcher),
    /// The legacy stdio Runtime, which has no clients to dispatch to, and tests that inspect
    /// what a commit announced.
    Channel(mpsc::Sender<TaskUpdate>),
}

pub type TaskUpdateReceiver = mpsc::Receiver<TaskUpdate>;

impl TaskUpdateNotifier {
    pub fn disabled() -> Self {
        Self::default()
    }

    pub fn channel() -> (Self, TaskUpdateReceiver) {
        let (sender, receiver) = mpsc::channel();
        let sink = Sink::Channel(sender);
        (Self { sink }, receiver)
    }

    pub(crate) fn to_dispatcher(dispatcher: Dispatcher) -> Self {
        let sink = Sink::Dispatcher(dispatcher);
        Self { sink }
    }

    /// The dispatcher commits are announced to. Without one, a detached dispatcher nobody is
    /// connected to.
    pub(crate) fn dispatcher(&self) -> Dispatcher {
        match &self.sink {
            Sink::Dispatcher(dispatcher) => dispatcher.clone(),
            Sink::Disabled | Sink::Channel(_) => Dispatcher::new(),
        }
    }

    /// Capture the destination once, before the new attention event is persisted and published.
    pub(crate) fn notification_client(&self, task_id: &str, event_id: &str) -> Option<String> {
        match &self.sink {
            Sink::Dispatcher(dispatcher) => dispatcher.notification_client(
                &TaskId::from(task_id),
                event_id,
                crate::client_lifecycle::AppServerTime::now(),
            ),
            _ => None,
        }
    }

    pub(crate) fn task_changed(&self, task_id: &str, revision: u64, change: CommittedTaskChange) {
        self.publish(TaskUpdate {
            task_id: task_id.to_string(),
            revision,
            kind: TaskUpdateKind::Changed(Box::new(change)),
        });
    }

    /// A client opened a Task, before the open marks it read (see `Dispatcher::task_opened`).
    pub(crate) fn task_opened(&self, client: &ClientInstanceId, task_id: &TaskId) {
        if let Sink::Dispatcher(dispatcher) = &self.sink {
            dispatcher.task_opened(client, task_id);
        }
    }

    /// The Task's files are gone, after its tombstone was already announced as a commit.
    pub(crate) fn task_purged(&self, task_id: &str) {
        if let Sink::Dispatcher(dispatcher) = &self.sink {
            let task_id = TaskId::from(task_id.to_string());
            dispatcher.navigation_changed(NavigationChange::TaskPurged(task_id));
        }
    }

    /// Task history was reset: none of these Tasks exists any more.
    pub(crate) fn task_history_reset(&self, removed: Vec<(TaskId, u64)>) {
        for (task_id, revision) in removed {
            self.task_changed(
                task_id.as_str(),
                revision,
                CommittedTaskChange {
                    changes: TaskChanges {
                        removed: true,
                        ..Default::default()
                    },
                    tool_details: Vec::new(),
                    navigation: None,
                },
            );
        }
        if let Sink::Dispatcher(dispatcher) = &self.sink {
            dispatcher.navigation_changed(NavigationChange::TasksCleared);
        }
    }

    /// Publishes the Chat changes one committed frame made, to the subscribers of the Chat they
    /// belong to: the Task's, or a Subagent's. Both Chats share this one path, so a change is
    /// addressed, versioned and ordered the same way for either.
    pub(crate) fn streamed_chat_changed(
        &self,
        task_id: &str,
        target: ChatTarget,
        chat_version: Option<u64>,
        chat: Vec<openaide_app_server_protocol::events::TaskChatChange>,
    ) {
        match target {
            ChatTarget::Main { task_revision } => self.task_changed(
                task_id,
                task_revision,
                CommittedTaskChange {
                    changes: TaskChanges {
                        chat,
                        chat_version,
                        ..Default::default()
                    },
                    tool_details: Vec::new(),
                    navigation: None,
                },
            ),
            ChatTarget::Subagent {
                subagent_id,
                current_plan,
            } => self.publish(TaskUpdate {
                task_id: task_id.to_string(),
                revision: chat_version.unwrap_or_default(),
                kind: TaskUpdateKind::SubagentHistoryChanged {
                    subagent_id: subagent_id.into(),
                    chat,
                    current_plan,
                },
            }),
        }
    }

    pub(crate) fn history_sync_updated(
        &self,
        task_id: &str,
        revision: u64,
        history_sync: openaide_app_server_protocol::snapshot::TaskHistorySyncSnapshot,
    ) {
        self.publish(TaskUpdate {
            task_id: task_id.to_string(),
            revision,
            kind: TaskUpdateKind::HistorySync(history_sync),
        });
    }

    /// Publishes what one artifact commit changed in a Tool detail: its replaced structured
    /// details (a Subagent's Tool, whose commit no synchronous publisher owns) and the terminal
    /// output appended after them, as one notification at the artifact sequence.
    pub(crate) fn tool_detail_changed(
        &self,
        task_id: &str,
        artifact_id: String,
        artifact_sequence: u64,
        replaced: Option<ToolDetailSnapshot>,
        appends: Vec<crate::storage::task_journal::TerminalOutputAppend>,
    ) {
        use openaide_app_server_protocol::events::ToolDetailDelta;
        let deltas = replaced
            .map(|details| ToolDetailDelta::ReplaceDetails {
                details: Box::new(details),
            })
            .into_iter()
            .chain(
                appends
                    .into_iter()
                    .map(|append| ToolDetailDelta::AppendTerminal {
                        terminal_id: append.terminal_id,
                        data: append.data,
                    }),
            )
            .collect::<Vec<_>>();
        if deltas.is_empty() {
            return;
        }
        self.publish(TaskUpdate {
            task_id: task_id.to_string(),
            revision: artifact_sequence,
            kind: TaskUpdateKind::ToolDetailChanged {
                artifact_id,
                deltas,
            },
        });
    }

    pub(crate) fn subagent_catalog_changed(
        &self,
        catalog: openaide_app_server_protocol::snapshot::SubagentCatalogSnapshot,
    ) {
        self.publish(TaskUpdate {
            task_id: catalog.task_id.as_str().to_string(),
            revision: catalog.revision,
            kind: TaskUpdateKind::SubagentCatalogChanged { catalog },
        });
    }

    fn publish(&self, update: TaskUpdate) {
        match &self.sink {
            Sink::Disabled => {}
            Sink::Dispatcher(dispatcher) => dispatcher.task_updated(update),
            Sink::Channel(sender) => {
                let _ = sender.send(update);
            }
        }
    }
}
