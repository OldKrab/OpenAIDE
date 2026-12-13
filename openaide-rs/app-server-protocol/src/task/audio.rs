//! Loading the voice recordings a Task's Chat names (ADR-0090).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::ids::TaskId;

/// Loads one stored voice recording of a Task by the id a Chat reference names.
/// The recordings share the Task's content-addressed media store with its images
/// (ADR-0075), so an id is the SHA-256 of the bytes and never changes meaning.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TaskAudioParams {
    pub task_id: TaskId,
    pub audio_id: String,
}

/// The recording's bytes as base64. The reference that named it carries its media
/// type, and an id always names the same bytes, so a client may cache it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TaskAudioResult {
    pub data: String,
}
