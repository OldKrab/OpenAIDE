use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use openaide_app_server_protocol::ids::FileBrowserRootId;

use crate::protocol::model::Attachment;

use super::path_validation::AllowedRoot;
use super::uploaded_image::UploadedMediaFile;
use super::{AttachmentOwner, AttachmentRuntimeError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreSendAttachmentHandle {
    pub(super) owner: AttachmentOwner,
    pub(super) label: String,
    pub(super) target: AttachmentTarget,
    pub(super) expires_at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AttachmentTarget {
    FileReference {
        path: PathBuf,
        allowed_root: AllowedRoot,
    },
    EmbeddedSnapshot {
        path: PathBuf,
        allowed_root: AllowedRoot,
    },
    PastedImage {
        mime_type: String,
        data: String,
        size_bytes: u64,
    },
    /// An Image whose bytes stay in the upload file until Send reads them.
    UploadedImage {
        file: Arc<UploadedMediaFile>,
        mime_type: &'static str,
        size_bytes: u64,
    },
    /// A voice message whose bytes stay in the upload file until Send reads them (ADR-0090).
    UploadedAudio {
        file: Arc<UploadedMediaFile>,
        mime_type: &'static str,
        size_bytes: u64,
    },
    /// Exact embedded content retained by Queue ownership and returned to Composer.
    QueuedSnapshot {
        chat_attachment: Box<Attachment>,
        agent_attachment: Box<Attachment>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EmbeddedAttachmentCandidateHandle {
    pub(super) owner: AttachmentOwner,
    pub(super) label: String,
    pub(super) path: PathBuf,
    pub(super) allowed_root: AllowedRoot,
    pub(super) size_bytes: Option<u64>,
    pub(super) expires_at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileBrowserEntryHandle {
    pub(super) owner: AttachmentOwner,
    pub(super) root_id: FileBrowserRootId,
    pub(super) label: String,
    pub(super) path: PathBuf,
    pub(super) allowed_root: AllowedRoot,
    pub(super) kind: openaide_app_server_protocol::attachment::FileBrowserEntryKind,
    pub(super) expires_at: Instant,
}

impl PreSendAttachmentHandle {
    /// The Chat and Agent forms Send commits for this handle.
    pub(super) fn send_projections(
        &self,
    ) -> Result<(Attachment, Attachment), AttachmentRuntimeError> {
        if let AttachmentTarget::UploadedImage {
            file,
            mime_type,
            size_bytes,
        }
        | AttachmentTarget::UploadedAudio {
            file,
            mime_type,
            size_bytes,
        } = &self.target
        {
            // Read once: both projections of an Image or voice message carry the same bytes.
            let attachment = file.read_attachment(&self.label, mime_type, *size_bytes)?;
            return Ok((attachment.clone(), attachment));
        }
        Ok((self.chat_attachment(), self.agent_attachment()?))
    }

    fn chat_attachment(&self) -> Attachment {
        if let AttachmentTarget::QueuedSnapshot {
            chat_attachment, ..
        } = &self.target
        {
            return chat_attachment.as_ref().clone();
        }
        if let AttachmentTarget::PastedImage {
            mime_type,
            data,
            size_bytes,
        } = &self.target
        {
            return Attachment {
                kind: self.kind_name().to_string(),
                label: self.label.clone(),
                path: None,
                payload: Some(serde_json::json!({
                    "data": data,
                    "mimeType": mime_type,
                    "sizeBytes": size_bytes,
                })),
            };
        }

        let path = match &self.target {
            AttachmentTarget::FileReference { path, .. }
            | AttachmentTarget::EmbeddedSnapshot { path, .. } => {
                Some(path.to_string_lossy().to_string())
            }
            AttachmentTarget::PastedImage { .. }
            | AttachmentTarget::UploadedImage { .. }
            | AttachmentTarget::UploadedAudio { .. }
            | AttachmentTarget::QueuedSnapshot { .. } => None,
        };
        Attachment {
            kind: self.kind_name().to_string(),
            label: self.label.clone(),
            path,
            payload: None,
        }
    }

    fn agent_attachment(&self) -> Result<Attachment, AttachmentRuntimeError> {
        match &self.target {
            AttachmentTarget::QueuedSnapshot {
                agent_attachment, ..
            } => Ok(agent_attachment.as_ref().clone()),
            AttachmentTarget::FileReference { path, allowed_root } => {
                allowed_root.validate_file(path)?;
                Ok(Attachment {
                    kind: self.kind_name().to_string(),
                    label: self.label.clone(),
                    path: Some(path.to_string_lossy().to_string()),
                    payload: None,
                })
            }
            AttachmentTarget::EmbeddedSnapshot { path, allowed_root } => {
                allowed_root.validate_file(path)?;
                let text = std::fs::read_to_string(path).map_err(|_| {
                    AttachmentRuntimeError::ReadFailed(
                        "Embedded attachment could not be read".to_string(),
                    )
                })?;
                if text.len() > super::embedded::EMBEDDED_TEXT_MAX_BYTES {
                    return Err(AttachmentRuntimeError::TooLarge);
                }
                Ok(Attachment {
                    kind: self.kind_name().to_string(),
                    label: self.label.clone(),
                    path: None,
                    payload: Some(serde_json::json!({
                        "text": text,
                        "mimeType": "text/plain",
                    })),
                })
            }
            AttachmentTarget::PastedImage {
                mime_type,
                data,
                size_bytes,
            } => Ok(Attachment {
                kind: self.kind_name().to_string(),
                label: self.label.clone(),
                path: None,
                payload: Some(serde_json::json!({
                    "data": data,
                    "mimeType": mime_type,
                    "sizeBytes": size_bytes,
                })),
            }),
            AttachmentTarget::UploadedImage {
                file,
                mime_type,
                size_bytes,
            }
            | AttachmentTarget::UploadedAudio {
                file,
                mime_type,
                size_bytes,
            } => file.read_attachment(&self.label, mime_type, *size_bytes),
        }
    }

    fn kind_name(&self) -> &'static str {
        match &self.target {
            AttachmentTarget::FileReference { .. } => "file_reference",
            AttachmentTarget::EmbeddedSnapshot { .. } => "embedded_snapshot",
            AttachmentTarget::PastedImage { .. } | AttachmentTarget::UploadedImage { .. } => {
                "image"
            }
            AttachmentTarget::UploadedAudio { .. } => super::VOICE_MESSAGE_KIND,
            AttachmentTarget::QueuedSnapshot { .. } => "embedded_snapshot",
        }
    }
}

const PASTED_IMAGE_MAX_BYTES: u64 = 5 * 1024 * 1024;

pub(super) fn validate_pasted_image(
    mime_type: &str,
    data: &str,
) -> Result<u64, AttachmentRuntimeError> {
    crate::media::validate_base64_image(mime_type, data, PASTED_IMAGE_MAX_BYTES as usize)
        .map(|size| size as u64)
        .map_err(|error| match error {
            crate::media::MediaDataError::Invalid => AttachmentRuntimeError::InvalidImage,
            crate::media::MediaDataError::TooLarge => AttachmentRuntimeError::TooLarge,
        })
}

pub(super) fn safe_image_label(label: String) -> String {
    let trimmed = label.trim();
    let last_segment = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed).trim();
    if last_segment.is_empty() {
        "Pasted image".to_string()
    } else {
        last_segment.chars().take(80).collect()
    }
}
