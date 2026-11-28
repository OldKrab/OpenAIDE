//! Reads a Subagent History stored by the earlier Chat-stream engine (ADR-0076
//! as first written): a small head naming a snapshot and a journal generation.
//! Nothing here writes that format; the worker migrates such a stream into a
//! `chat.log` on its first write access and removes these files.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{AgentMessagePart, AgentPlan, NormalizedMessage};
use crate::storage::records::{MessageMeta, StoredMessage};
use crate::storage::task_journal::frame::{self, FramedRecord, ReplayedFrames};

pub(super) const STREAM_HEAD_FILE: &str = "stream.json";
pub(super) const SNAPSHOT_PREFIX: &str = "chat.snapshot";
pub(super) const JOURNAL_PREFIX: &str = "chat.journal";
/// An App Server that does not know a newer stream schema rejects it unread.
const STREAM_SCHEMA_VERSION: u16 = 1;

/// One Subagent's Chat; each committed change advances `revision` by one.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LegacyStream {
    pub(super) revision: u64,
    pub(super) messages: Vec<StoredMessage>,
    pub(super) message_meta: MessageMeta,
    pub(super) current_plan: Option<AgentPlan>,
}

/// One journaled change. Message changes carry the history timestamp they
/// set, so replay rebuilds the same metadata.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub(super) enum StreamOperation {
    AppendText {
        identity: String,
        text: String,
        local_history_updated_at: String,
    },
    UpsertMessage {
        message: Box<StoredMessage>,
        local_history_updated_at: String,
    },
    /// Replaces the current plan; `None` clears it.
    SetPlan { plan: Option<AgentPlan> },
}

impl StreamOperation {
    fn apply(self, chat: &mut LegacyStream) -> Result<(), RuntimeError> {
        match self {
            Self::AppendText {
                identity,
                text,
                local_history_updated_at,
            } => {
                append_text(chat, &identity, text)?;
                set_history_meta(chat, local_history_updated_at);
            }
            Self::UpsertMessage {
                message,
                local_history_updated_at,
            } => {
                match chat
                    .messages
                    .iter_mut()
                    .find(|stored| stored.chat.identity == message.chat.identity)
                {
                    Some(stored) => *stored = *message,
                    None => chat.messages.push(*message),
                }
                set_history_meta(chat, local_history_updated_at);
            }
            Self::SetPlan { plan } => chat.current_plan = plan,
        }
        chat.revision = chat.revision.saturating_add(1);
        Ok(())
    }
}

fn append_text(chat: &mut LegacyStream, identity: &str, text: String) -> Result<(), RuntimeError> {
    let parts = chat
        .messages
        .iter_mut()
        .find(|stored| stored.chat.identity == identity)
        .and_then(|stored| match &mut stored.chat.message {
            NormalizedMessage::AgentMessage { parts, .. } => Some(parts),
            _ => None,
        })
        .ok_or_else(|| {
            RuntimeError::Storage("Subagent text append has no Agent message".to_string())
        })?;
    if let Some(AgentMessagePart::Text { text: last }) = parts.last_mut() {
        last.push_str(&text);
    } else {
        parts.push(AgentMessagePart::Text { text });
    }
    Ok(())
}

fn set_history_meta(chat: &mut LegacyStream, local_history_updated_at: String) {
    let meta = &mut chat.message_meta;
    meta.version = meta.version.saturating_add(1);
    meta.message_count = chat.messages.len() as u64;
    meta.local_history_updated_at = local_history_updated_at;
    meta.first_cursor = chat
        .messages
        .first()
        .map(|stored| stored.chat.cursor.clone());
    meta.last_cursor = chat
        .messages
        .last()
        .map(|stored| stored.chat.cursor.clone());
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StreamHead {
    schema_version: u16,
    snapshot: String,
    journal: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotFile<C> {
    schema_version: u16,
    #[serde(flatten)]
    chat: C,
}

#[derive(Serialize, Deserialize)]
struct StreamFrame {
    format_version: u16,
    schema_version: u16,
    sequence: u64,
    /// The history revision after the frame; each operation is one revision.
    revision: u64,
    operations: Vec<StreamOperation>,
}

impl FramedRecord for StreamFrame {
    fn decode(payload: &[u8]) -> Result<Self, RuntimeError> {
        #[derive(Deserialize)]
        struct Envelope {
            schema_version: u16,
        }
        let envelope: Envelope = serde_json::from_slice(payload)?;
        validate_schema(envelope.schema_version)?;
        Ok(serde_json::from_slice(payload)?)
    }

    fn format_version(&self) -> u16 {
        self.format_version
    }

    fn sequence(&self) -> u64 {
        self.sequence
    }
}

pub(super) fn exists(dir: &Path) -> bool {
    dir.join(STREAM_HEAD_FILE).is_file()
}

/// Loads the generation the head names, read-only: a journal whose creation a
/// crash interrupted holds no committed frame and is ignored.
pub(super) fn load(dir: &Path) -> Result<LegacyStream, RuntimeError> {
    let head: StreamHead = serde_json::from_slice(&fs::read(dir.join(STREAM_HEAD_FILE))?)?;
    validate_schema(head.schema_version)?;
    let snapshot_bytes = fs::read(dir.join(&head.snapshot))?;
    let snapshot: SnapshotFile<serde_json::Value> = serde_json::from_slice(&snapshot_bytes)?;
    validate_schema(snapshot.schema_version)?;
    let mut chat: LegacyStream = serde_json::from_value(snapshot.chat)?;
    let journal_path = dir.join(&head.journal);
    let has_frames = match fs::metadata(&journal_path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
        Ok(metadata) => metadata.len() >= frame::FILE_HEADER_LEN as u64,
    };
    if has_frames {
        let replayed: ReplayedFrames<StreamFrame> = frame::replay(&journal_path)?;
        for frame in replayed.frames {
            for operation in frame.operations {
                operation.apply(&mut chat)?;
            }
            if chat.revision != frame.revision {
                return Err(RuntimeError::Storage(
                    "Subagent stream revision is inconsistent".to_string(),
                ));
            }
        }
    }
    Ok(chat)
}

fn validate_schema(version: u16) -> Result<(), RuntimeError> {
    if version == STREAM_SCHEMA_VERSION {
        Ok(())
    } else {
        Err(RuntimeError::Storage(
            "Unsupported Subagent stream schema".to_string(),
        ))
    }
}
