//! A `chat.log` Task stays readable to an older App Server (ADR-0078).
//!
//! `old_reader` is a frozen copy of the reader the release before ADR-0086
//! shipped (`split::DurableTaskFile`, `load_task`, `exists`,
//! `snapshot_schema_version`, and the snapshot part of `newer_chat::detect`).
//! It must not follow changes to this release: it stands in for the App
//! Server that opens the same state root after a downgrade.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tempfile::TempDir;

use super::frame::{FaultInjector, FaultPoint, JournalKind};
use super::store::TaskJournalStore;
use super::{generation_layout, TaskWrite};
use crate::protocol::model::{AgentMessagePart, AgentMessageRole, ChatMessage, NormalizedMessage};
use crate::storage::records::StoredMessage;

const TASK_ID: &str = "task_compat";

/// Frozen copy of the older release's `task.json` reader.
mod old_reader {
    use std::fs;
    use std::path::Path;

    use serde::{Deserialize, Serialize};

    use crate::storage::records::TaskRecord;

    const TASK_SCHEMA_VERSION: u16 = 1;
    /// The newest Chat schema that release reads.
    pub(super) const CHAT_SCHEMA_VERSION: u16 = 3;

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub(super) struct DurableTaskFile {
        pub(super) schema_version: u16,
        pub(super) storage_sequence: u64,
        pub(super) chat_sequence: u64,
        pub(super) chat_snapshot: String,
        pub(super) chat_journal: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub(super) chat_journal_bytes: Option<u64>,
        pub(super) task: TaskRecord,
    }

    pub(super) fn load_task(task_dir: &Path) -> Option<DurableTaskFile> {
        let bytes = fs::read(task_dir.join("task.json")).ok()?;
        let file: DurableTaskFile = serde_json::from_slice(&bytes).ok()?;
        (file.schema_version == TASK_SCHEMA_VERSION).then_some(file)
    }

    pub(super) fn exists(task_dir: &Path) -> bool {
        matches!(load_task(task_dir), Some(file) if task_dir.join(&file.chat_snapshot).is_file())
    }

    fn snapshot_schema_version(path: &Path) -> Option<u16> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct SnapshotVersion {
            schema_version: u16,
        }
        let bytes = fs::read(path).ok()?;
        serde_json::from_slice::<SnapshotVersion>(&bytes)
            .ok()
            .map(|snapshot| snapshot.schema_version)
    }

    /// The older release sets the Chat aside when this reports a version.
    pub(super) fn newer_snapshot(task_dir: &Path) -> Option<u16> {
        let file = load_task(task_dir)?;
        snapshot_schema_version(&task_dir.join(&file.chat_snapshot))
            .filter(|version| *version > CHAT_SCHEMA_VERSION)
    }
}

fn task_dir(root: &Path) -> PathBuf {
    root.join("task-store-v1/tasks").join(TASK_ID)
}

fn open(root: &Path) -> TaskJournalStore {
    TaskJournalStore::open(root.to_path_buf()).unwrap().0
}

fn text_of(message: &StoredMessage) -> String {
    match &message.chat.message {
        NormalizedMessage::AgentMessage { parts, .. } => parts
            .iter()
            .map(|part| match part {
                AgentMessagePart::Text { text } => text.as_str(),
                _ => "",
            })
            .collect(),
        _ => panic!("unexpected message"),
    }
}

fn append(store: &TaskJournalStore, text: &str) {
    store
        .submit(TaskWrite::stream_append_text(
            TASK_ID,
            "agent_message",
            text,
            "2026-07-20T00:03:00Z",
        ))
        .unwrap()
        .wait()
        .unwrap();
}

/// A Task this release created, with streamed text in `chat.log`.
fn created_task(root: &Path) -> PathBuf {
    let store = open(root);
    let mut projection = super::store::tests::task_projection(TASK_ID);
    projection.messages.push(StoredMessage {
        sequence: 1,
        chat: ChatMessage {
            cursor: "1".to_string(),
            identity: "agent_message".to_string(),
            message_type: "agent_message".to_string(),
            message_id: "agent_message".to_string(),
            message: NormalizedMessage::AgentMessage {
                phase: None,
                id: "agent_message".to_string(),
                role: AgentMessageRole::Agent,
                parts: vec![AgentMessagePart::Text {
                    text: "set aside".to_string(),
                }],
                created_at: "2026-07-20T00:00:00Z".to_string(),
            },
            timing: Default::default(),
        },
    });
    projection.message_meta.message_count = 1;
    projection.message_meta.version = 1;
    store
        .submit(TaskWrite::barrier_create(projection))
        .unwrap()
        .wait()
        .unwrap();
    store.shutdown().unwrap();
    task_dir(root)
}

/// What the older release decides about the Task directory.
fn assert_older_release_rebuilds(task_dir: &Path) {
    let file = old_reader::load_task(task_dir).expect("the older release parses task.json");
    assert!(old_reader::exists(task_dir));
    assert_eq!(
        old_reader::newer_snapshot(task_dir),
        Some(4),
        "the older release sees a newer Chat and sets it aside"
    );
    assert_eq!(file.task.task_id, TASK_ID);
}

#[test]
fn an_older_release_reads_a_created_converted_appended_and_compacted_task_as_a_newer_chat() {
    let root = TempDir::new().unwrap();
    let dir = created_task(root.path());
    assert_older_release_rebuilds(&dir);
    let file = old_reader::load_task(&dir).unwrap();
    assert_eq!(file.chat_sequence, 0, "the last committed chat.log frame");

    // Appends and a compaction leave the shape alone.
    let store = open(root.path());
    append(&store, " more");
    store
        .submit(TaskWrite::compaction_barrier(TASK_ID))
        .unwrap()
        .wait()
        .unwrap();
    store.shutdown().unwrap();
    assert_older_release_rebuilds(&dir);
    assert_eq!(old_reader::load_task(&dir).unwrap().chat_sequence, 1);

    // A converted generation Task ends up the same way.
    let store = open(root.path());
    store.load(TASK_ID).unwrap();
    store.shutdown().unwrap();
    generation_layout::test_support::downgrade(&dir);
    assert!(old_reader::load_task(&dir).unwrap().chat_snapshot != "chat.snapshot.chat-log");
    let store = open(root.path());
    assert_eq!(
        text_of(&store.load(TASK_ID).unwrap().messages[0]),
        "set aside more"
    );
    store.shutdown().unwrap();
    assert_older_release_rebuilds(&dir);
}

#[test]
fn a_metadata_only_rewrite_by_the_older_release_keeps_the_chat() {
    let root = TempDir::new().unwrap();
    let dir = created_task(root.path());
    // The older release rewrites task.json through its struct, which drops
    // every field it does not know.
    let mut file = old_reader::load_task(&dir).unwrap();
    file.task.pinned = true;
    fs::write(dir.join("task.json"), serde_json::to_vec(&file).unwrap()).unwrap();

    let store = open(root.path());
    let loaded = store.load(TASK_ID).unwrap();
    assert!(loaded.task.pinned);
    assert_eq!(
        loaded.messages.iter().map(text_of).collect::<Vec<_>>(),
        ["set aside"]
    );
    assert!(
        !dir.join("set-aside").exists() && dir.join("chat.log").is_file(),
        "still a chat.log Task"
    );
    store.shutdown().unwrap();
}

/// What the older release leaves after it sets the Chat aside: its marker
/// moved away, a fresh generation published, and `chat.log` orphaned.
fn older_release_sets_chat_aside(dir: &Path) {
    let generation = "chat.snapshot.0b1c2d";
    let mut file = old_reader::load_task(dir).unwrap();
    fs::create_dir_all(dir.join("set-aside")).unwrap();
    fs::rename(
        dir.join("chat.snapshot.chat-log"),
        dir.join("set-aside/chat.snapshot.chat-log"),
    )
    .unwrap();
    fs::write(
        dir.join(generation),
        serde_json::to_vec(&json!({
            "schemaVersion": 3,
            "messages": [],
            "messageMeta": {
                "task_id": TASK_ID, "version": 9, "message_count": 0,
                "local_history_updated_at": "2026-07-20T00:00:00Z",
                "first_cursor": null, "last_cursor": null
            },
            "artifactHeads": {}
        }))
        .unwrap(),
    )
    .unwrap();
    file.chat_sequence = 0;
    file.chat_snapshot = generation.to_string();
    file.chat_journal = "chat.journal.0b1c2d".to_string();
    fs::write(dir.join("task.json"), serde_json::to_vec(&file).unwrap()).unwrap();
}

#[test]
fn a_stale_chat_log_never_returns_after_the_older_release_set_the_chat_aside() {
    let root = TempDir::new().unwrap();
    let dir = created_task(root.path());
    older_release_sets_chat_aside(&dir);
    assert!(dir.join("chat.log").is_file(), "the orphan stays");

    let store = open(root.path());
    // Startup lists the Task without reading the orphan or converting.
    assert_eq!(store.list_task_records().len(), 1);
    assert!(!dir.join("chat.snapshot.chat-log").exists());
    let loaded = store.load(TASK_ID).unwrap();
    assert!(loaded.messages.is_empty(), "the stale messages stay gone");
    store.shutdown().unwrap();
    assert_older_release_rebuilds(&dir);

    let store = open(root.path());
    assert!(store.load(TASK_ID).unwrap().messages.is_empty());
    store.shutdown().unwrap();
}

#[test]
fn a_crash_before_task_json_names_the_converted_log_leaves_the_generation_authoritative() {
    let root = TempDir::new().unwrap();
    let dir = created_task(root.path());
    older_release_sets_chat_aside(&dir);

    // The log and the marker are durable; task.json is not replaced.
    let faults = FaultInjector::armed(JournalKind::Task, FaultPoint::FileSync);
    assert!(generation_layout::migrate(&dir, &faults).is_err());
    assert!(!faults.pending(), "the fault point was reached");
    assert!(dir.join("chat.snapshot.chat-log").is_file());
    let file = old_reader::load_task(&dir).unwrap();
    assert_eq!(file.chat_snapshot, "chat.snapshot.0b1c2d");

    let store = open(root.path());
    assert!(
        store.load(TASK_ID).unwrap().messages.is_empty(),
        "the half-written log is not authoritative"
    );
    store.shutdown().unwrap();
    assert_older_release_rebuilds(&dir);
}

#[test]
fn a_missing_marker_is_recreated_when_the_task_hydrates() {
    let root = TempDir::new().unwrap();
    let dir = created_task(root.path());
    fs::remove_file(dir.join("chat.snapshot.chat-log")).unwrap();

    let store = open(root.path());
    assert_eq!(store.load(TASK_ID).unwrap().messages.len(), 1);
    store.shutdown().unwrap();
    assert_older_release_rebuilds(&dir);
}

#[test]
fn a_marker_from_a_newer_release_sets_the_chat_aside() {
    let root = TempDir::new().unwrap();
    let dir = created_task(root.path());
    fs::write(
        dir.join("chat.snapshot.chat-log"),
        br#"{"schemaVersion":5}"#,
    )
    .unwrap();

    let store = open(root.path());
    assert!(store.load(TASK_ID).unwrap().messages.is_empty());
    assert!(dir.join("set-aside/chat.log").is_file());
    let marker: Value =
        serde_json::from_slice(&fs::read(dir.join("chat.snapshot.chat-log")).unwrap()).unwrap();
    assert_eq!(
        marker["schemaVersion"], 4,
        "the rebuilt Chat is this release's"
    );
    store.shutdown().unwrap();
}

#[test]
fn a_set_aside_leaves_the_marker_of_the_live_chat_in_place() {
    let root = TempDir::new().unwrap();
    let dir = created_task(root.path());
    let mut value: Value =
        serde_json::from_slice(&fs::read(dir.join("task.json")).unwrap()).unwrap();
    value["task"]["pinned"] = json!(true);
    fs::write(dir.join("task.json"), serde_json::to_vec(&value).unwrap()).unwrap();
    // A newer Subagent catalog forces a set-aside of a readable chat.log.
    fs::create_dir_all(dir.join("subagents")).unwrap();
    fs::write(
        dir.join("subagents/catalog.json"),
        br#"{"schemaVersion":99,"entries":[]}"#,
    )
    .unwrap();

    let store = open(root.path());
    store.load(TASK_ID).unwrap();
    store.shutdown().unwrap();
    assert!(dir.join("chat.snapshot.chat-log").is_file());
    assert!(!dir.join("set-aside/chat.snapshot.chat-log").exists());
    assert_older_release_rebuilds(&dir);
}
