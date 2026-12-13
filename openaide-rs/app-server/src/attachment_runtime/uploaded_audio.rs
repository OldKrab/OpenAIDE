//! Voice messages that arrive through the upload route (ADR-0090).
//!
//! The container is read from the first bytes only; the client's file name and declared type
//! are never trusted. The accepted file is owned like an uploaded Image until Send reads it into
//! one inline `audio` attachment, so Chat storage, Queue capture, and Agent delivery share the
//! Image path. Unlike an Image, a recording has a size limit: a ten-minute recording at the
//! requested bitrate is about 2.4 MB, so 25 MiB only refuses files that are not recordings.

use std::path::PathBuf;
use std::sync::Arc;

use super::uploaded_image::{read_signature, AcceptedUploadedMedia, UploadedMediaFile};
use super::AttachmentRuntimeError;

/// The largest voice message the upload route accepts.
pub(crate) const MAX_UPLOADED_AUDIO_BYTES: u64 = 25 * 1024 * 1024;

/// Accepts an upload as a voice message when its bytes start with a WebM/Matroska, Ogg,
/// MP4/M4A, WAV, or MP3 signature and it is not empty or over [`MAX_UPLOADED_AUDIO_BYTES`].
///
/// On rejection the caller still owns the file and removes it with the failed upload.
pub(crate) fn accept_uploaded_audio(
    path: impl Into<PathBuf>,
) -> Result<AcceptedUploadedMedia, AttachmentRuntimeError> {
    let path = path.into();
    let size_bytes = std::fs::metadata(&path)
        .map_err(|error| AttachmentRuntimeError::ReadFailed(error.to_string()))?
        .len();
    let rejected = |reason: &str, error: AttachmentRuntimeError| {
        crate::logging::warn(
            "attachment_uploaded_audio_rejected",
            serde_json::json!({ "reason": reason, "size_bytes": size_bytes }),
        );
        error
    };
    if size_bytes == 0 {
        return Err(rejected("empty", AttachmentRuntimeError::UnsupportedAudio));
    }
    if size_bytes > MAX_UPLOADED_AUDIO_BYTES {
        return Err(rejected("too_large", AttachmentRuntimeError::TooLarge));
    }
    let Some(mime_type) = audio_mime_type(&read_signature(&path)?) else {
        return Err(rejected(
            "unsupported_container",
            AttachmentRuntimeError::UnsupportedAudio,
        ));
    };
    Ok(AcceptedUploadedMedia {
        file: Arc::new(UploadedMediaFile::new(path, super::VOICE_MESSAGE_KIND)),
        mime_type,
        size_bytes,
    })
}

/// The media type of a supported audio container, from its leading bytes.
pub(crate) fn audio_mime_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        // EBML header: WebM and Matroska. Browsers record WebM; Agents accept it as such.
        return Some("audio/webm");
    }
    if bytes.starts_with(b"OggS") {
        return Some("audio/ogg");
    }
    if bytes.get(4..8) == Some(b"ftyp") {
        return Some("audio/mp4");
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        return Some("audio/wav");
    }
    if bytes.starts_with(b"ID3") || is_mpeg_audio_frame(bytes) {
        return Some("audio/mpeg");
    }
    None
}

/// An MPEG audio frame header: an 11-bit sync, then a version, layer, bitrate, and sample rate
/// that are not reserved. The layer check also refuses AAC ADTS, which shares the sync bits.
fn is_mpeg_audio_frame(bytes: &[u8]) -> bool {
    let [first, second, third, ..] = bytes else {
        return false;
    };
    let version = (second >> 3) & 0b11;
    let layer = (second >> 1) & 0b11;
    let bitrate = third >> 4;
    let sample_rate = (third >> 2) & 0b11;
    *first == 0xFF
        && second & 0xE0 == 0xE0
        && version != 0b01
        && layer != 0b00
        && bitrate != 0b1111
        && sample_rate != 0b11
}

#[cfg(test)]
#[path = "uploaded_audio_tests.rs"]
mod tests;
