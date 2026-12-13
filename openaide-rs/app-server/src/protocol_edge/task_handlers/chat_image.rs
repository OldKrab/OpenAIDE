use std::time::Instant;

use base64::Engine;
use openaide_app_server_protocol::errors::ProtocolError;
use openaide_app_server_protocol::ids::TaskId;
use openaide_app_server_protocol::task::{TaskImageParams, TaskImageResult, TaskImageVariant};
use serde_json::Value;

use crate::chat_image_previews::{ChatImagePreviews, ChatPreview};
use crate::protocol_edge::off_lock::{Request, Step};
use crate::protocol_edge::responses;

use super::RpcGateway;

/// A `task/image` request whose access check and file read are done. Making a
/// preview runs after the protocol lock is released (ADR-0084); this job owns no
/// gateway reference and cannot fail, because the original is always a valid answer.
struct PreparedTaskImage {
    task_id: TaskId,
    image_id: String,
    variant: TaskImageVariant,
    bytes: Vec<u8>,
    previews: ChatImagePreviews,
    started_at: Instant,
}

impl PreparedTaskImage {
    fn run(self) -> TaskImageResult {
        let source_bytes = self.bytes.len();
        let outcome = match self.variant {
            TaskImageVariant::Original => None,
            TaskImageVariant::Preview => Some(self.previews.preview(&self.image_id, &self.bytes)),
        };
        let (sent, media_type) = match outcome.as_ref().map(|outcome| &outcome.preview) {
            Some(ChatPreview::Reduced { media_type, bytes }) => {
                (&bytes[..], Some((*media_type).to_string()))
            }
            Some(ChatPreview::Original) | None => (&self.bytes[..], None),
        };
        let size_bytes = sent.len();
        let data = base64::engine::general_purpose::STANDARD.encode(sent);
        crate::logging::info(
            "task_image_served",
            serde_json::json!({
                "operation": "task/image",
                "task_id": self.task_id,
                "image_id": self.image_id,
                "variant": self.variant,
                "outcome": "completed",
                "source_bytes": source_bytes,
                "size_bytes": size_bytes,
                "reduced": media_type.is_some(),
                "media_type": media_type,
                "cache_hit": outcome.as_ref().map(|outcome| outcome.cache_hit),
                "gate_wait_ms": outcome.as_ref().map(|outcome| outcome.gate_wait_ms),
                "fallback_reason": outcome.as_ref().and_then(|outcome| outcome.fallback_reason),
                "duration_ms": self.started_at.elapsed().as_millis(),
            }),
        );
        TaskImageResult { data, media_type }
    }
}

impl RpcGateway {
    /// Returns one stored Chat image of a Task as base64, as stored or as a preview
    /// (ADR-0075, ADR-0084). Access is checked and the stored bytes are read under the protocol
    /// lock, and the preview is made without it.
    pub(in crate::protocol_edge) fn handle_task_image(
        &self,
        request: Request,
        params: Value,
    ) -> Step {
        match self.prepare_task_image(&request, params) {
            Ok(prepared) => Step::Outside(self.outside_prepared(
                request,
                move |_| Ok(prepared.run()),
                |_, _, _| (),
            )),
            Err(error) => Step::Done(request.reply::<()>(Err(error))),
        }
    }

    /// A failure other than unreadable params is already logged.
    fn prepare_task_image(
        &self,
        request: &Request,
        params: Value,
    ) -> Result<PreparedTaskImage, ProtocolError> {
        let params: TaskImageParams =
            serde_json::from_value(params).map_err(responses::invalid_params)?;
        let started_at = Instant::now();
        let variant = params.variant.unwrap_or(TaskImageVariant::Original);
        // The id is client input: only a well-formed media id is logged as itself.
        let logged_id = if crate::storage::chat_images::is_image_id(&params.image_id) {
            params.image_id.clone()
        } else {
            "malformed".to_string()
        };
        crate::logging::info(
            "task_image_started",
            serde_json::json!({
                "operation": "task/image",
                "task_id": params.task_id,
                "image_id": logged_id,
                "variant": variant,
                "attempt": 1,
            }),
        );
        let client = self
            .client_hub
            .context_for_connection(&request.connection_id)
            .expect("routing requires an initialized client for Chat images");
        match self.task_snapshots.chat_image_for_client(
            &client.client_instance_id,
            &params.task_id,
            &params.image_id,
        ) {
            Ok(bytes) => Ok(PreparedTaskImage {
                task_id: params.task_id,
                image_id: params.image_id,
                variant,
                bytes,
                previews: self.chat_image_previews.clone(),
                started_at,
            }),
            Err(error) => {
                let error_kind = serde_json::to_value(error.code)
                    .ok()
                    .and_then(|code| code.as_str().map(ToString::to_string));
                crate::logging::warn(
                    "task_image_failed",
                    serde_json::json!({
                        "operation": "task/image",
                        "task_id": params.task_id,
                        "image_id": logged_id,
                        "variant": variant,
                        "outcome": "failed",
                        "duration_ms": started_at.elapsed().as_millis(),
                        "error_kind": error_kind,
                    }),
                );
                Err(error)
            }
        }
    }
}
