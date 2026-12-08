//! `fileViewer/resolveReferences`: which files or folders the paths Chat finds in Agent text
//! name, so Chat links only references that open something.
//!
//! A reference is checked as written first: an absolute path, a `~/` path under the App
//! Server's home folder, or a path from the top of the Task Workspace. When that names
//! nothing, App Server lists the Task Workspace once per request (Git and `.ignore` rules
//! respected, at most 20,000 entries or 2 seconds) and matches every file or folder whose
//! path ends with the reference, so `Composer.tsx` finds
//! `packages/frontend/src/components/Composer.tsx`. A reference ending in `/` names a folder
//! only. Folders match only inside the Task Workspace, because the File Viewer reveals folders
//! in its tree and cannot show one outside it.
use crate::ids::TaskId;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileReferencesParams {
    /// The Task whose Task Workspace relative references resolve against.
    pub task_id: TaskId,
    /// Paths as the Agent wrote them, without a line suffix. App Server answers the first 100.
    pub references: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileReferencesResult {
    /// One answer for each answered reference, in request order.
    pub references: Vec<FileReferenceResolution>,
    /// True when references beyond the first 100 went unanswered, or the Task Workspace
    /// listing stopped at its entry or time limit, so a reference may have more matches.
    pub truncated: bool,
    /// Classified code only: unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileReferenceResolution {
    /// The reference exactly as sent.
    pub reference: String,
    /// What the reference names, best first: the most recently modified, then the shorter
    /// path, then alphabetical. At most 20; empty when nothing matches.
    pub matches: Vec<FileReferenceMatch>,
    /// How many files and folders match in all, including those beyond `matches`.
    pub total: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileReferenceMatch {
    /// The path to open: relative to the Task Workspace for a match found inside it, or the
    /// absolute path (with `~` expanded) for an absolute or home reference.
    pub path: String,
    pub directory: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub modified_at_ms: Option<u64>,
}
