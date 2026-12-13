use base64::Engine;
use openaide_app_server_protocol::attachment::AttachmentResourceId;
use openaide_app_server_protocol::ids::TaskId;

use super::MAX_UPLOADED_AUDIO_BYTES;
use crate::attachment_runtime::{AttachmentRuntime, AttachmentRuntimeError};

const WEBM: &[u8] = b"\x1a\x45\xdf\xa3\x9f\x42\x86\x81\x01 rest of a recording";

fn upload(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn each_recorded_container_is_accepted_and_typed_by_its_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = AttachmentRuntime::new();
    let task_id = TaskId::from("task-1");
    let containers: [(&[u8], &str); 7] = [
        (WEBM, "audio/webm"),
        (b"OggS\x00\x02 opus pages", "audio/ogg"),
        (b"\x00\x00\x00\x20ftypM4A \x00\x00\x02\x00", "audio/mp4"),
        (b"RIFF\x24\x08\x00\x00WAVEfmt ", "audio/wav"),
        (b"ID3\x04\x00\x00\x00\x00\x00\x00", "audio/mpeg"),
        // A bare MPEG-1 Layer III frame header at 128 kbit/s, 44.1 kHz.
        (b"\xff\xfb\x90\x64\x00\x00", "audio/mpeg"),
        // The name says MP3 and the client declared WAV; the bytes are WebM.
        (WEBM, "audio/webm"),
    ];

    for (index, (bytes, media_type)) in containers.into_iter().enumerate() {
        let path = upload(&dir, &format!("voice-{index}.mp3"), bytes);
        let created = runtime.create_uploaded_audio(&task_id, &path).unwrap();
        let resolved = runtime
            .resolve_for_send(&task_id, &[created.handle_id])
            .unwrap();

        assert_eq!(created.label, "Voice message");
        for attachment in [
            &resolved.chat_attachments()[0],
            &resolved.agent_attachments()[0],
        ] {
            let payload = attachment.payload.as_ref().unwrap();
            assert_eq!(attachment.kind, "audio", "{media_type}");
            assert_eq!(attachment.label, "Voice message");
            assert_eq!(payload["mimeType"], media_type);
            assert_eq!(payload["sizeBytes"], bytes.len());
            assert_eq!(
                payload["data"],
                base64::engine::general_purpose::STANDARD.encode(bytes)
            );
        }
        assert!(resolved.contains_audio());
    }
}

#[test]
fn empty_unrecognized_and_oversized_uploads_are_refused_with_a_classified_reason() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = AttachmentRuntime::new();
    let task_id = TaskId::from("task-1");
    let logs = crate::logging::capture_test_logs();
    let empty = upload(&dir, "empty.webm", b"");
    let text = upload(&dir, "notes.ogg", b"plain text, not a recording");
    // AAC in ADTS shares the MPEG sync bits but is not MP3.
    let adts = upload(&dir, "voice.aac", b"\xff\xf1\x50\x80\x02\x1f\xfc");
    let image = upload(&dir, "photo.webm", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
    let oversized = upload(&dir, "long.webm", WEBM);
    std::fs::File::options()
        .write(true)
        .open(&oversized)
        .unwrap()
        .set_len(MAX_UPLOADED_AUDIO_BYTES + 1)
        .unwrap();

    for path in [&empty, &text, &adts, &image] {
        assert_eq!(
            runtime.create_uploaded_audio(&task_id, path).unwrap_err(),
            AttachmentRuntimeError::UnsupportedAudio,
            "{}",
            path.display()
        );
    }
    assert_eq!(
        runtime
            .create_uploaded_audio(&task_id, &oversized)
            .unwrap_err(),
        AttachmentRuntimeError::TooLarge
    );
    // A rejected upload stays with the caller, which removes it with the failed request.
    assert!(text.exists() && oversized.exists());
    let reasons = logs
        .snapshot()
        .into_iter()
        .filter(|line| line["event"] == "attachment_uploaded_audio_rejected")
        .map(|line| line["fields"]["reason"].as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    for reason in ["empty", "unsupported_container", "too_large"] {
        assert!(reasons.iter().any(|logged| logged == reason), "{reasons:?}");
    }
}

#[test]
fn a_voice_message_file_lives_until_its_handle_is_released_or_sent() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = AttachmentRuntime::new();
    let task_id = TaskId::from("task-1");
    let released_path = upload(&dir, "released.webm", WEBM);
    let sent_path = upload(&dir, "sent.webm", WEBM);
    let expired_path = upload(&dir, "expired.webm", WEBM);
    let released = runtime
        .create_uploaded_audio(&task_id, &released_path)
        .unwrap();
    let sent = runtime.create_uploaded_audio(&task_id, &sent_path).unwrap();
    let expired = runtime
        .create_uploaded_audio(&task_id, &expired_path)
        .unwrap();

    runtime.release_resources(
        &task_id,
        &[AttachmentResourceId::Handle {
            id: released.handle_id,
        }],
    );
    let reservation = runtime
        .reserve_for_send(&task_id, std::slice::from_ref(&sent.handle_id))
        .unwrap();
    runtime.expire_all_for_test();
    runtime.prune_expired_at_for_test(std::time::Instant::now());
    // A reserved voice message keeps its file until Send commits; an expired one does not.
    assert!(sent_path.exists());
    assert!(!expired_path.exists());
    let committed = reservation.commit();

    assert!(!released_path.exists());
    assert!(!sent_path.exists());
    assert_eq!(committed.agent_attachments()[0].kind, "audio");
    assert_eq!(
        runtime
            .resolve_for_send(&task_id, &[expired.handle_id])
            .unwrap_err(),
        AttachmentRuntimeError::UnknownHandle
    );
}
