use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::ids::{FileViewerHandleId, ProjectId, TaskId, WorktreeId};
use crate::task::ToolImagePreview;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileViewerOpenParams {
    /// Exactly one of `task_id` and `project_id` names the workspace that relative paths
    /// resolve against; `worktree_id` selects another worktree of the same repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub task_id: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project_id: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub worktree_id: Option<WorktreeId>,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileViewerOpenFromHandleParams {
    pub handle: FileViewerHandleId,
    pub href: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileViewerRefreshParams {
    pub handle: FileViewerHandleId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileViewerReleaseParams {
    pub handle: FileViewerHandleId,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileViewerReleaseResult {}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileViewerSnapshot {
    pub handle: FileViewerHandleId,
    pub display_path: String,
    pub basename: String,
    pub kind: FileViewerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<ToolImagePreview>,
    /// True for a bounded text prefix or a reduced-resolution/static image preview.
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<FileViewerError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_line: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum FileViewerKind {
    Markdown,
    Source,
    Image,
    /// Identified by signature only; the Frontend renders the bytes it obtains from its App Shell.
    Pdf,
    Binary,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum FileViewerError {
    NotFound,
    PermissionDenied,
    /// The path names a folder. Project files shows a folder inside the workspace in its tree;
    /// older clients show it as an unreadable file.
    Directory,
    /// Neither a regular file nor a folder, such as a socket or a device.
    NotAFile,
    Unsupported,
    Unreadable,
}
