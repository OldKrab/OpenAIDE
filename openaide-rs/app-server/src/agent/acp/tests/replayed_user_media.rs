//! Replayed User media: a voice message (ADR-0090) or an image the user sent comes back on
//! `session/load` as a non-text User chunk and joins the User message it was sent with.

use serde_json::json;

use super::*;

fn user_chunk(content: ContentBlock, message_id: Option<&str>) -> SessionUpdate {
    let chunk = ContentChunk::new(content);
    SessionUpdate::UserMessageChunk(match message_id {
        Some(message_id) => chunk.message_id(message_id),
        None => chunk,
    })
}

fn user_attachments(message: &NormalizedMessage) -> (&str, Vec<(&str, &str, &serde_json::Value)>) {
    let NormalizedMessage::User {
        text, attachments, ..
    } = message
    else {
        panic!("expected a User message, got {message:?}");
    };
    (
        text,
        attachments
            .iter()
            .map(|attachment| {
                (
                    attachment.kind.as_str(),
                    attachment.label.as_str(),
                    attachment.payload.as_ref().unwrap(),
                )
            })
            .collect(),
    )
}

#[test]
fn a_replayed_voice_message_and_image_join_the_user_message_they_were_sent_with() {
    let messages = ReplayProjection::new("session-voice").project(vec![
        user_chunk(
            ContentBlock::Text(TextContent::new("Listen")),
            Some("user-1"),
        ),
        user_chunk(
            ContentBlock::Audio(AudioContent::new("dm9pY2U=", "audio/webm")),
            Some("user-1"),
        ),
        user_chunk(
            ContentBlock::Image(ImageContent::new("aW1hZ2U=", "image/png")),
            Some("user-1"),
        ),
        SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(TextContent::new(
            "Heard it",
        )))),
        // A voice message sent alone, by an Agent that does not number its messages.
        user_chunk(
            ContentBlock::Audio(AudioContent::new("b3RoZXI=", "audio/ogg")),
            None,
        ),
    ]);

    assert_eq!(messages.len(), 3, "{messages:?}");
    let (text, attachments) = user_attachments(&messages[0]);
    assert_eq!(text, "Listen");
    assert_eq!(
        attachments,
        [
            (
                "audio",
                "Voice message",
                &json!({ "data": "dm9pY2U=", "mimeType": "audio/webm" })
            ),
            (
                "image",
                "Image",
                &json!({ "data": "aW1hZ2U=", "mimeType": "image/png" })
            ),
        ]
    );
    let (text, attachments) = user_attachments(&messages[2]);
    assert_eq!(text, "");
    assert_eq!(
        attachments,
        [(
            "audio",
            "Voice message",
            &json!({ "data": "b3RoZXI=", "mimeType": "audio/ogg" })
        )]
    );
}

#[test]
fn replayed_user_media_with_unusable_data_is_dropped_and_logged() {
    let logs = crate::logging::capture_test_logs();
    let messages = ReplayProjection::new("session-bad-voice").project(vec![
        user_chunk(ContentBlock::Text(TextContent::new("Hi")), Some("user-1")),
        user_chunk(
            ContentBlock::Audio(AudioContent::new("not base64!", "audio/webm")),
            Some("user-1"),
        ),
        // The media type must name audio.
        user_chunk(
            ContentBlock::Audio(AudioContent::new("dm9pY2U=", "image/png")),
            Some("user-1"),
        ),
    ]);

    assert_eq!(messages.len(), 1);
    assert_eq!(user_attachments(&messages[0]), ("Hi", Vec::new()));
    let dropped = logs
        .snapshot()
        .into_iter()
        .filter(|line| {
            line["event"] == "acp_replayed_user_media_dropped"
                && line["fields"]["session_id"] == "session-bad-voice"
        })
        .map(|line| line["fields"]["kind"].clone())
        .collect::<Vec<_>>();
    assert_eq!(dropped, ["audio", "audio"], "each dropped chunk is logged");
}
