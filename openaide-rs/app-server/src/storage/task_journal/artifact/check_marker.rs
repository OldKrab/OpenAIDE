//! A per-Task marker of the committed artifact heads the last complete compaction check
//! covered. It lets a new process skip reading a Task's artifacts when none was written after
//! that check, instead of replaying every file the Task ever produced.
//!
//! The marker is only a hint. It is written without a sync after the heads it describes are
//! durable, so after a crash it is missing, torn, or older than the heads, and each of those
//! fails to match and costs one full check. It never names heads the journal lacks.

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::protocol::errors::RuntimeError;
use crate::storage::id::validate_task_id;

const MARKER_FILE: &str = "artifact-check.sha256";
const MARKER_VERSION: &str = "v1";

/// Why the marker cannot narrow a Task's next check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::storage::task_journal) enum Mismatch {
    /// No check finished since this marker existed: a new Task or an older App Server.
    Missing,
    /// An artifact was written or dropped after the last check, before a restart.
    Changed,
    /// The marker was torn by a crash or comes from an unknown format.
    Invalid,
    Unreadable,
}

impl Mismatch {
    pub(in crate::storage::task_journal) fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "no_marker",
            Self::Changed => "changed_since_marker",
            Self::Invalid => "invalid_marker",
            Self::Unreadable => "unreadable_marker",
        }
    }
}

/// Matches the marker against the Task's committed heads.
pub(in crate::storage::task_journal) fn compare(
    tasks_root: &Path,
    task_id: &str,
    committed_heads: &HashMap<String, u64>,
) -> Result<(), Mismatch> {
    let path = marker_path(tasks_root, task_id).map_err(|_| Mismatch::Unreadable)?;
    let contents = match fs::read(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == ErrorKind::NotFound => return Err(Mismatch::Missing),
        Err(error) => {
            crate::logging::warn(
                "task_artifact_check_marker_read_failed",
                serde_json::json!({
                    "task_id": task_id,
                    "error_kind": format!("{:?}", error.kind()),
                }),
            );
            return Err(Mismatch::Unreadable);
        }
    };
    if contents != marker_contents(committed_heads) {
        return Err(if is_well_formed(&contents) {
            Mismatch::Changed
        } else {
            Mismatch::Invalid
        });
    }
    Ok(())
}

/// Records that a check covered every artifact at `committed_heads`. A failed write only
/// makes the next process read the Task's artifacts again, so it is logged, not returned.
pub(in crate::storage::task_journal) fn record(
    tasks_root: &Path,
    task_id: &str,
    committed_heads: &HashMap<String, u64>,
) {
    let error_kind = match marker_path(tasks_root, task_id) {
        Ok(path) => match fs::write(path, marker_contents(committed_heads)) {
            Ok(()) => return,
            Err(error) => format!("{:?}", error.kind()),
        },
        Err(_) => "invalid_task_id".to_string(),
    };
    crate::logging::warn(
        "task_artifact_check_marker_write_failed",
        serde_json::json!({ "task_id": task_id, "error_kind": error_kind }),
    );
}

fn marker_path(tasks_root: &Path, task_id: &str) -> Result<PathBuf, RuntimeError> {
    validate_task_id(task_id)?;
    Ok(tasks_root.join(task_id).join(MARKER_FILE))
}

/// `v1 <sha256 of the heads sorted by artifact id>\n`. Heads only grow, and compaction keeps
/// an artifact's frame sequence, so the digest changes exactly when an artifact is written.
fn marker_contents(committed_heads: &HashMap<String, u64>) -> Vec<u8> {
    let mut heads = committed_heads.iter().collect::<Vec<_>>();
    heads.sort_unstable_by(|left, right| left.0.cmp(right.0));
    let mut digest = Sha256::new();
    for (artifact_id, head) in heads {
        // Artifact ids are ASCII alphanumerics, `_`, and `-`, so NUL separates them.
        digest.update(artifact_id.as_bytes());
        digest.update([0]);
        digest.update(head.to_le_bytes());
    }
    let hex = digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("{MARKER_VERSION} {hex}\n").into_bytes()
}

fn is_well_formed(contents: &[u8]) -> bool {
    contents
        .strip_prefix(MARKER_VERSION.as_bytes())
        .and_then(|rest| rest.strip_prefix(b" "))
        .and_then(|rest| rest.strip_suffix(b"\n"))
        .is_some_and(|digest| digest.len() == 64 && digest.iter().all(u8::is_ascii_hexdigit))
}
