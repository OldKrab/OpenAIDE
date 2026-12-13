use std::time::Instant;

use base64::Engine;
use openaide_app_server_protocol::errors::ProtocolError;
use openaide_app_server_protocol::ids::TaskId;
use openaide_app_server_protocol::task::{TaskAudioParams, TaskAudioResult};
use serde_json::Value;

use crate::protocol_edge::off_lock::{Request, Step};
use crate::protocol_edge::responses;

use super::RpcGateway;

/// A `task/audio` request whose access check and file read are done. Encoding runs after the
/// protocol lock is released, like a `task/image` preview; this job cannot fail.
struct PreparedTaskAudio {
    task_id: TaskId,
    audio_id: String,
    bytes: Vec<u8>,
    started_at: Instant,
}

impl PreparedTaskAudio {
    fn run(self) -> TaskAudioResult {
        let data = base64::engine::general_purpose::STANDARD.encode(&self.bytes);
        crate::logging::info(
            "task_audio_completed",
            serde_json::json!({
                "operation": "task/audio",
                "task_id": self.task_id,
                "audio_id": self.audio_id,
                "outcome": "completed",
                "size_bytes": self.bytes.len(),
                "duration_ms": self.started_at.elapsed().as_millis(),
            }),
        );
        TaskAudioResult { data }
    }
}

impl RpcGateway {
    /// Returns one stored voice message of a Task as base64 (ADR-0090). Access is checked and
    /// the stored bytes are read under the protocol lock with the `task/image` rules: only that
    /// Task's media store, and only an id that is a lowercase SHA-256.
    pub(in crate::protocol_edge) fn handle_task_audio(
        &self,
        request: Request,
        params: Value,
    ) -> Step {
        match self.prepare_task_audio(&request, params) {
            Ok(prepared) => Step::Outside(self.outside_prepared(
                request,
                move |_| Ok(prepared.run()),
                |_, _, _| (),
            )),
            Err(error) => Step::Done(request.reply::<()>(Err(error))),
        }
    }

    /// A failure other than unreadable params is already logged.
    fn prepare_task_audio(
        &self,
        request: &Request,
        params: Value,
    ) -> Result<PreparedTaskAudio, ProtocolError> {
        let params: TaskAudioParams =
            serde_json::from_value(params).map_err(responses::invalid_params)?;
        let started_at = Instant::now();
        // The id is client input: only a well-formed media id is logged as itself.
        let logged_id = if crate::storage::chat_images::is_image_id(&params.audio_id) {
            params.audio_id.as_str()
        } else {
            "malformed"
        };
        crate::logging::info(
            "task_audio_started",
            serde_json::json!({
                "operation": "task/audio",
                "task_id": params.task_id,
                "audio_id": logged_id,
                "attempt": 1,
            }),
        );
        let client = self
            .client_hub
            .context_for_connection(&request.connection_id)
            .expect("routing requires an initialized client for voice messages");
        match self.task_snapshots.chat_audio_for_client(
            &client.client_instance_id,
            &params.task_id,
            &params.audio_id,
        ) {
            Ok(bytes) => Ok(PreparedTaskAudio {
                task_id: params.task_id,
                audio_id: params.audio_id,
                bytes,
                started_at,
            }),
            Err(error) => {
                let error_kind = serde_json::to_value(error.code)
                    .ok()
                    .and_then(|code| code.as_str().map(ToString::to_string));
                crate::logging::warn(
                    "task_audio_failed",
                    serde_json::json!({
                        "operation": "task/audio",
                        "task_id": params.task_id,
                        "audio_id": logged_id,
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
