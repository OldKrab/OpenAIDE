//! Serves one stored Chat image or voice message of a Task by id (ADR-0075, ADR-0090).

use openaide_app_server_protocol::errors::{ProtocolError, ProtocolErrorCode};
use openaide_app_server_protocol::ids::{ClientInstanceId, TaskId};

use crate::storage::Store;

/// Checks Task access exactly like Tool image previews, then reads only from
/// that Task's media store, so an id from another Task is not found (`None`).
/// The store validates the id as a SHA-256 before it names a path.
pub(super) fn load(
    store: &Store,
    client_instance_id: &ClientInstanceId,
    task_id: &TaskId,
    media_id: &str,
) -> Result<Option<Vec<u8>>, ProtocolError> {
    let task = store
        .read_task(task_id.as_str())
        .map_err(super::task_snapshot_error)?;
    crate::tasks::access::require_client_task_access(&task, client_instance_id)
        .map_err(super::task_snapshot_error)?;
    store
        .read_chat_image(task_id.as_str(), media_id)
        .map_err(super::task_snapshot_error)
}

pub(super) fn not_found() -> ProtocolError {
    ProtocolError {
        code: ProtocolErrorCode::NotFound,
        message: "image not found".to_string(),
        recoverable: false,
        target: None,
    }
}

pub(super) fn audio_not_found() -> ProtocolError {
    ProtocolError {
        code: ProtocolErrorCode::NotFound,
        message: "voice message not found".to_string(),
        recoverable: false,
        target: None,
    }
}
