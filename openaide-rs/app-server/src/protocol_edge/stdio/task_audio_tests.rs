//! Voice message uploads and `task/audio` through the local HTTP app handler (ADR-0090).

use base64::Engine;
use serde_json::{json, Value};

use super::file_viewer_tests::{init_request, response, task_record};
use super::ProtocolEdgeStdioDispatcher;
use crate::protocol_edge::local_http::LocalHttpAppHandler;
use crate::storage::Store;
use crate::storage_runtime::StateRoot;

const RECORDING: &[u8] = b"\x1a\x45\xdf\xa3 a short voice message";

struct Fixture {
    _temp: tempfile::TempDir,
    handler: LocalHttpAppHandler,
    audio_id: String,
    other_audio_id: String,
}

/// Two Tasks, each with one stored recording, and an initialized client.
fn fixture() -> Fixture {
    let temp = tempfile::TempDir::new().unwrap();
    let workspace = temp.path().to_string_lossy().into_owned();
    // The store is closed again before the dispatcher opens the same state root.
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store
        .write_task(&task_record("task-voice", workspace.clone()))
        .unwrap();
    store
        .write_task(&task_record("task-other", workspace))
        .unwrap();
    drop(store);
    let tasks = temp.path().join("task-store-v1/tasks");
    let audio_id =
        crate::storage::chat_images::store(&tasks.join("task-voice"), RECORDING).unwrap();
    let other_audio_id =
        crate::storage::chat_images::store(&tasks.join("task-other"), b"OggS another one").unwrap();
    let dispatcher =
        ProtocolEdgeStdioDispatcher::new_for_test(StateRoot::resolve(temp.path()).unwrap());
    let (shutdown, _) = std::sync::mpsc::channel();
    let handler = LocalHttpAppHandler::new(
        dispatcher.shared_gateway(),
        "token",
        "server",
        "replacement",
        shutdown,
    );
    handler.handle(
        Some("Bearer token"),
        Some("audio-client"),
        &init_request("init", "client-audio"),
    );
    Fixture {
        _temp: temp,
        handler,
        audio_id,
        other_audio_id,
    }
}

fn request_audio(handler: &LocalHttpAppHandler, id: &str, audio_id: &str) -> Value {
    let reply = handler.handle(
        Some("Bearer token"),
        Some("audio-client"),
        &json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "task/audio",
            "params": { "taskId": "task-voice", "audioId": audio_id },
        })
        .to_string(),
    );
    response(&reply.body)[0].clone()
}

#[test]
fn a_stored_voice_message_is_returned_as_base64_with_its_lifecycle_logged() {
    let fixture = fixture();
    let logs = crate::logging::capture_test_logs();

    let reply = request_audio(&fixture.handler, "voice", &fixture.audio_id);

    let data = reply["result"]["result"]["data"]
        .as_str()
        .unwrap_or_else(|| panic!("{reply}"));
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(data)
            .unwrap(),
        RECORDING
    );
    let events: Vec<Value> = logs
        .snapshot()
        .into_iter()
        // The log capture is process-wide, so keep only this fixture's recording.
        .filter(|line| line["fields"]["audio_id"] == fixture.audio_id.as_str())
        .collect();
    let names: Vec<&str> = events
        .iter()
        .map(|line| line["event"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["task_audio_started", "task_audio_completed"]);
    let completed = &events[1]["fields"];
    assert_eq!(completed["outcome"], "completed");
    assert_eq!(completed["size_bytes"], RECORDING.len());
    assert!(completed["duration_ms"].is_u64());
}

#[test]
fn only_the_requested_tasks_own_recordings_are_returned() {
    let fixture = fixture();
    let logs = crate::logging::capture_test_logs();

    // Another Task's recording, an id that names nothing, and a path are all not found.
    for (id, audio_id) in [
        ("other-task", fixture.other_audio_id.as_str()),
        ("missing", &"c".repeat(64)),
        ("path", "../task-other/images/x"),
    ] {
        let reply = request_audio(&fixture.handler, id, audio_id);
        assert_eq!(reply["error"]["error"]["code"], "notFound", "{id}: {reply}");
        assert_eq!(
            reply["error"]["error"]["message"], "voice message not found",
            "{id}"
        );
    }
    let failed = logs
        .snapshot()
        .into_iter()
        .find(|line| {
            line["event"] == "task_audio_failed"
                && line["fields"]["audio_id"] == fixture.other_audio_id.as_str()
        })
        .expect("a refused read is logged");
    assert_eq!(failed["fields"]["error_kind"], "notFound");
    assert_eq!(failed["fields"]["outcome"], "failed");
    assert!(
        logs.snapshot()
            .iter()
            .all(|line| !line.to_string().contains("../task-other")),
        "a malformed id is not logged as given"
    );
}

#[test]
fn an_upload_marked_audio_becomes_a_voice_message_only_when_its_bytes_are_a_recording() {
    use crate::protocol_edge::local_http::file_upload::UploadKind;

    let fixture = fixture();
    let kind = UploadKind::from_header(Some("audio"));
    assert_eq!((kind, kind.name()), (UploadKind::Audio, "audio"));
    let upload = |name: &str, bytes: &[u8]| {
        let path = fixture._temp.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        let reply = fixture.handler.register_uploaded_file(
            &"client-audio".into(),
            "task-voice".to_string(),
            path.to_string_lossy().into_owned(),
            name.to_string(),
            kind,
        );
        (reply.status, response(&reply.body))
    };

    let (status, accepted) = upload("recording.webm", RECORDING);
    assert_eq!(status, 200, "{accepted}");
    assert_eq!(accepted["attachment"]["label"], "Voice message");
    assert!(accepted["attachment"]["handleId"].is_string());

    let (status, refused) = upload("notes.webm", b"plain text, not a recording");
    assert_eq!(status, 400, "{refused}");
    assert_eq!(refused["error"]["code"], "validationFailed");
    assert_eq!(
        refused["error"]["message"],
        "Voice messages must be WebM, Ogg, MP4, WAV, or MP3 audio"
    );
}
