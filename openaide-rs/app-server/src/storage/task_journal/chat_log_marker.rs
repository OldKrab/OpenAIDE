//! The marker that keeps a `chat.log` Task readable to an older App Server
//! (ADR-0078).
//!
//! `task.json` of a `chat.log` Task keeps the shape older releases wrote:
//! `chatSnapshot` and `chatJournal` name the files below instead of a Chat
//! generation, and `chatSequence` is the last committed `chat.log` frame. An
//! older App Server parses that file, finds a snapshot of a schema it does not
//! know, detects a newer Chat, sets it aside and rebuilds it from the Native
//! Session. The marker is the snapshot it finds.
//!
//! The marker name, not a schema version or an extra field, tells the layouts
//! apart: an older App Server that rewrites `task.json` for a metadata-only
//! change drops fields it does not know but keeps these names.
//!
//! The marker must be durable before any `task.json` names it. Its name starts
//! with `chat.snapshot` so an older App Server's set-aside moves it away with
//! the Chat it replaces; hydration recreates it afterwards.

use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::protocol::errors::RuntimeError;
use crate::storage::atomic;

/// `chatSnapshot` of a `chat.log` Task. Never a generation name.
pub(super) const SNAPSHOT_NAME: &str = "chat.snapshot.chat-log";
/// `chatJournal` of a `chat.log` Task. The file never exists.
pub(super) const JOURNAL_NAME: &str = "chat.journal.chat-log";
/// One above the newest Chat schema an older App Server reads (3 on the
/// release that introduced the marker), so that it reports the Chat as newer.
/// A marker above this value was written by a newer App Server.
pub(super) const SCHEMA_VERSION: u16 = 4;

/// Reads the marker's schema version.
fn schema_version(task_dir: &Path) -> Option<u16> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Marker {
        schema_version: u16,
    }
    let path = task_dir.join(SNAPSHOT_NAME);
    if !path.is_file() {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice::<Marker>(&bytes)
        .ok()
        .map(|marker| marker.schema_version)
}

pub(super) fn newer_version(task_dir: &Path) -> Option<u16> {
    schema_version(task_dir).filter(|version| *version > SCHEMA_VERSION)
}

/// Durably writes the marker, replacing any earlier one.
pub(super) fn write(task_dir: &Path) -> Result<(), RuntimeError> {
    atomic::write_bytes(
        &task_dir.join(SNAPSHOT_NAME),
        format!("{{\"schemaVersion\":{SCHEMA_VERSION}}}").as_bytes(),
    )
}

/// Recreates a missing or unreadable marker (an older App Server's set-aside
/// moved it away). A newer App Server's marker stays.
pub(super) fn restore_if_missing(task_dir: &Path, task_id: &str) -> Result<(), RuntimeError> {
    if schema_version(task_dir).is_some() {
        return Ok(());
    }
    write(task_dir)?;
    crate::logging::info(
        "chat_log_marker_restored",
        serde_json::json!({
            "operation": "chat_log_marker_restore",
            "task_id": task_id,
            "outcome": "restored",
        }),
    );
    Ok(())
}
