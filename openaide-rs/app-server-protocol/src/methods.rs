use crate::file_references::{FileReferencesParams, FileReferencesResult};
use crate::project_files::{ProjectFilesParams, ProjectFilesResult};
use crate::task::{
    TaskQueueResumeParams, TaskQueueResumeResult, TaskStopBackgroundCommandParams,
    TaskStopBackgroundCommandResult, TaskStopSubagentParams, TaskStopSubagentResult,
};
use serde::{Deserialize, Serialize};

use crate::agent::{
    AgentAuthenticateParams, AgentAuthenticateResult, AgentCancelAuthenticateParams,
    AgentCancelAuthenticateResult, AgentCreateCustomParams, AgentCreateCustomResult,
    AgentDeleteCustomParams, AgentDeleteCustomResult, AgentListSessionsParams,
    AgentListSessionsResult, AgentLogoutParams, AgentLogoutResult, AgentProbeParams,
    AgentProbeResult, AgentRefreshAccountLimitsParams, AgentRefreshAccountLimitsResult,
    AgentReplaceCustomParams, AgentReplaceCustomResult, AgentSetEnabledParams,
    AgentSetEnabledResult, AgentSettingsDetailsParams, AgentSettingsDetailsResult,
    AgentUpdateCustomMetadataParams, AgentUpdateCustomMetadataResult,
};
use crate::attachment::{
    AttachmentConfirmEmbeddedParams, AttachmentConfirmEmbeddedResult,
    AttachmentCreateEmbeddedCandidateParams, AttachmentCreateEmbeddedCandidateResult,
    AttachmentCreateFileReferenceParams, AttachmentCreateFileReferenceResult,
    AttachmentCreateLocalFileReferencesParams, AttachmentCreateLocalFileReferencesResult,
    AttachmentCreatePastedImageParams, AttachmentCreatePastedImageResult,
    AttachmentListDirectoryParams, AttachmentListDirectoryResult, AttachmentListRootsParams,
    AttachmentListRootsResult, AttachmentRefreshHandlesParams, AttachmentRefreshHandlesResult,
    AttachmentReleaseParams, AttachmentReleaseResult, AttachmentRevealParams,
    AttachmentRevealResult, AttachmentRevealSentParams, AttachmentRevealSentResult,
    AttachmentTransferParams, AttachmentTransferResult,
};
use crate::client::{
    ClientCapabilitiesChangedParams, ClientCapabilitiesChangedResult, ClientDetachParams,
    ClientDetachResult, ClientHeartbeatParams, ClientHeartbeatResult, ClientProbeParams,
    ClientProbeResult, ClientReplacementImpactParams, ClientReplacementImpactResult,
    InitializeParams, InitializeResult, UpdateShutdownAbortParams, UpdateShutdownAbortResult,
    UpdateShutdownCommitParams, UpdateShutdownCommitResult, UpdateShutdownPrepareParams,
    UpdateShutdownPrepareResult,
};
use crate::envelopes::{ClientRequestEnvelope, RequestMeta, ResponseEnvelope, ResponseMeta};
use crate::file_viewer::{
    FileViewerOpenFromHandleParams, FileViewerOpenParams, FileViewerRefreshParams,
    FileViewerReleaseParams, FileViewerReleaseResult, FileViewerSnapshot,
};
use crate::project::{
    ProjectAddParams, ProjectAddResult, ProjectRefreshParams, ProjectRefreshResult,
    ProjectRemoveParams, ProjectRemoveResult, ProjectRenameParams, ProjectRenameResult,
};
use crate::server_requests::{
    PendingRequestResolveParams, PendingRequestResolveResult, ShellResolveFileRevealParams,
    ShellResolveFileRevealResult,
};
use crate::settings::{
    AppPreferencesParams, AppPreferencesResult, AppPreferencesUpdateParams, McpCreateServerParams,
    McpDeleteServerParams, McpGetServerDetailsParams, McpGetServerDetailsResult, McpMutationResult,
    McpSetServerEnabledParams, McpUpdateServerParams, NewTaskDefaultsUpdateParams,
    ResetTaskHistoryParams, ResetTaskHistoryResult, RuntimeSettingsParams, RuntimeSettingsResult,
    RuntimeSettingsUpdateParams, SettingsMcpServersParams, SettingsMcpServersResult,
    SettingsSkillDetailsParams, SettingsSkillDetailsResult, SettingsSkillsParams,
    SettingsSkillsResult,
};
use crate::snapshot::NewTaskDefaultsSnapshot;
use crate::state::{
    StateSubscribeParams, StateSubscribeResult, StateUnsubscribeParams, StateUnsubscribeResult,
};
use crate::task::{
    ComposerHistoryParams, ComposerHistoryResult, NativeSessionArchiveParams,
    NativeSessionArchiveResult, NativeSessionDeleteParams, NativeSessionDeleteResult,
    NativeSessionForkParams, NativeSessionForkResult, NativeSessionRestoreParams,
    NativeSessionRestoreResult, NativeSessionSetPinnedParams, NativeSessionSetPinnedResult,
    NativeSessionSetTitleParams, NativeSessionSetTitleResult, TaskAcquireInWorktreeParams,
    TaskAcquireInWorktreeResult, TaskAcquireParams, TaskAcquireResult,
    TaskAdoptNativeSessionParams, TaskAdoptNativeSessionResult, TaskArchiveOlderParams,
    TaskArchiveOlderResult, TaskArchiveParams, TaskArchiveResult, TaskAudioParams, TaskAudioResult,
    TaskCancelParams, TaskCancelResult, TaskChatPageParams, TaskChatPageResult,
    TaskClosePlanParams, TaskClosePlanResult, TaskImageParams, TaskImageResult, TaskListParams,
    TaskListResult, TaskMarkReadParams, TaskMarkReadResult, TaskNavigationRefreshParams,
    TaskNavigationRefreshResult, TaskNavigationSearchParams, TaskNavigationSearchResult,
    TaskOpenParams, TaskOpenResult, TaskQueueAppendParams, TaskQueueAppendResult,
    TaskQueueMoveParams, TaskQueueMoveResult, TaskQueueRemoveParams, TaskQueueRemoveResult,
    TaskQueueTakeParams, TaskQueueTakeResult, TaskReleaseParams, TaskReleaseResult,
    TaskReloadNativeSessionParams, TaskReloadNativeSessionResult,
    TaskResolveConfigPreferencesParams, TaskResolveConfigPreferencesResult, TaskRestoreParams,
    TaskRestoreResult, TaskSearchFilesParams, TaskSearchFilesResult, TaskSendParams,
    TaskSendResult, TaskSetConfigOptionParams, TaskSetConfigOptionResult,
    TaskSetPermissionPolicyParams, TaskSetPermissionPolicyResult, TaskSetPinnedParams,
    TaskSetPinnedResult, TaskSetTitleParams, TaskSetTitleResult, TaskToolImagePreviewParams,
    TaskToolImagePreviewResult,
};
use crate::workspace::{
    WorkspaceCreateDirectoryParams, WorkspaceListDirectoryParams, WorkspaceListDirectoryResult,
    WorkspaceListRootsParams, WorkspaceListRootsResult,
};
use crate::worktree::{
    WorktreeCreateParams, WorktreeCreateResult, WorktreeLinkedTasksParams,
    WorktreeLinkedTasksResult, WorktreeRecreateParams, WorktreeRecreateResult,
    WorktreeRefreshParams, WorktreeRefreshResult, WorktreeRemovalPreflightParams,
    WorktreeRemovalPreflightResult, WorktreeRemoveParams, WorktreeRemoveResult,
    WorktreeRenameParams, WorktreeRenameResult, WorktreeResolveFolderParams,
    WorktreeResolveFolderResult,
};

mod names;

pub use names::*;

pub trait ProtocolMethod {
    const METHOD: &'static str;

    type Params: Serialize + for<'de> Deserialize<'de>;
    type Result: Serialize + for<'de> Deserialize<'de>;

    fn request(params: Self::Params, meta: RequestMeta) -> ClientRequestEnvelope<Self::Params>
    where
        Self: Sized,
    {
        ClientRequestEnvelope::new(Self::METHOD, params, meta)
    }

    fn response(result: Self::Result, meta: ResponseMeta) -> ResponseEnvelope<Self::Result>
    where
        Self: Sized,
    {
        ResponseEnvelope::new(result, meta)
    }
}

macro_rules! protocol_method {
    ($name:ident, $method:expr, $params:ty, $result:ty) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct $name;

        impl ProtocolMethod for $name {
            const METHOD: &'static str = $method;

            type Params = $params;
            type Result = $result;
        }
    };
}

// Declared after the macro so the modules can use it.
mod devices;
mod diagnostics;
mod navigation;
mod task_attention;
mod terminals;

pub use devices::*;
pub use diagnostics::*;
pub use navigation::*;
pub use task_attention::*;
pub use terminals::*;

protocol_method!(
    ClientProbe,
    CLIENT_PROBE,
    ClientProbeParams,
    ClientProbeResult
);
protocol_method!(
    ClientInitialize,
    CLIENT_INITIALIZE,
    InitializeParams,
    InitializeResult
);
protocol_method!(
    ClientCapabilitiesChanged,
    CLIENT_CAPABILITIES_CHANGED,
    ClientCapabilitiesChangedParams,
    ClientCapabilitiesChangedResult
);
protocol_method!(
    ClientHeartbeat,
    CLIENT_HEARTBEAT,
    ClientHeartbeatParams,
    ClientHeartbeatResult
);
protocol_method!(
    ClientDetach,
    CLIENT_DETACH,
    ClientDetachParams,
    ClientDetachResult
);
protocol_method!(
    ClientUpdateShutdownPrepare,
    CLIENT_UPDATE_SHUTDOWN_PREPARE,
    UpdateShutdownPrepareParams,
    UpdateShutdownPrepareResult
);
protocol_method!(
    ClientUpdateShutdownCommit,
    CLIENT_UPDATE_SHUTDOWN_COMMIT,
    UpdateShutdownCommitParams,
    UpdateShutdownCommitResult
);
protocol_method!(
    ClientUpdateShutdownAbort,
    CLIENT_UPDATE_SHUTDOWN_ABORT,
    UpdateShutdownAbortParams,
    UpdateShutdownAbortResult
);
protocol_method!(
    ClientReplacementImpact,
    CLIENT_REPLACEMENT_IMPACT,
    ClientReplacementImpactParams,
    ClientReplacementImpactResult
);
protocol_method!(
    PendingRequestResolve,
    PENDING_REQUEST_RESOLVE,
    PendingRequestResolveParams,
    PendingRequestResolveResult
);
protocol_method!(
    StateSubscribe,
    STATE_SUBSCRIBE,
    StateSubscribeParams,
    StateSubscribeResult
);
protocol_method!(
    StateUnsubscribe,
    STATE_UNSUBSCRIBE,
    StateUnsubscribeParams,
    StateUnsubscribeResult
);
protocol_method!(AgentProbe, AGENT_PROBE, AgentProbeParams, AgentProbeResult);
protocol_method!(
    AgentAuthenticate,
    AGENT_AUTHENTICATE,
    AgentAuthenticateParams,
    AgentAuthenticateResult
);
protocol_method!(
    AgentCancelAuthenticate,
    AGENT_CANCEL_AUTHENTICATE,
    AgentCancelAuthenticateParams,
    AgentCancelAuthenticateResult
);
protocol_method!(
    AgentLogout,
    AGENT_LOGOUT,
    AgentLogoutParams,
    AgentLogoutResult
);
protocol_method!(
    AgentRefreshAccountLimits,
    AGENT_REFRESH_ACCOUNT_LIMITS,
    AgentRefreshAccountLimitsParams,
    AgentRefreshAccountLimitsResult
);
protocol_method!(
    AgentListSessions,
    AGENT_LIST_SESSIONS,
    AgentListSessionsParams,
    AgentListSessionsResult
);
protocol_method!(
    AgentCreateCustom,
    AGENT_CREATE_CUSTOM,
    AgentCreateCustomParams,
    AgentCreateCustomResult
);
protocol_method!(
    AgentUpdateCustomMetadata,
    AGENT_UPDATE_CUSTOM_METADATA,
    AgentUpdateCustomMetadataParams,
    AgentUpdateCustomMetadataResult
);
protocol_method!(
    AgentReplaceCustom,
    AGENT_REPLACE_CUSTOM,
    AgentReplaceCustomParams,
    AgentReplaceCustomResult
);
protocol_method!(
    AgentDeleteCustom,
    AGENT_DELETE_CUSTOM,
    AgentDeleteCustomParams,
    AgentDeleteCustomResult
);
protocol_method!(
    AgentSetEnabled,
    AGENT_SET_ENABLED,
    AgentSetEnabledParams,
    AgentSetEnabledResult
);
protocol_method!(
    SettingsGetAgentDetails,
    SETTINGS_GET_AGENT_DETAILS,
    AgentSettingsDetailsParams,
    AgentSettingsDetailsResult
);
protocol_method!(
    SettingsGetMcpServers,
    SETTINGS_GET_MCP_SERVERS,
    SettingsMcpServersParams,
    SettingsMcpServersResult
);
protocol_method!(
    McpGetServerDetails,
    MCP_GET_SERVER_DETAILS,
    McpGetServerDetailsParams,
    McpGetServerDetailsResult
);
protocol_method!(
    McpCreateServer,
    MCP_CREATE_SERVER,
    McpCreateServerParams,
    McpMutationResult
);
protocol_method!(
    McpUpdateServer,
    MCP_UPDATE_SERVER,
    McpUpdateServerParams,
    McpMutationResult
);
protocol_method!(
    McpDeleteServer,
    MCP_DELETE_SERVER,
    McpDeleteServerParams,
    McpMutationResult
);
protocol_method!(
    McpSetServerEnabled,
    MCP_SET_SERVER_ENABLED,
    McpSetServerEnabledParams,
    McpMutationResult
);
protocol_method!(
    SettingsGetSkills,
    SETTINGS_GET_SKILLS,
    SettingsSkillsParams,
    SettingsSkillsResult
);
protocol_method!(
    SettingsGetSkillDetails,
    SETTINGS_GET_SKILL_DETAILS,
    SettingsSkillDetailsParams,
    SettingsSkillDetailsResult
);
protocol_method!(
    SettingsGetPreferences,
    SETTINGS_GET_PREFERENCES,
    AppPreferencesParams,
    AppPreferencesResult
);
protocol_method!(
    SettingsUpdatePreferences,
    SETTINGS_UPDATE_PREFERENCES,
    AppPreferencesUpdateParams,
    AppPreferencesResult
);
protocol_method!(
    SettingsUpdateNewTaskDefaults,
    SETTINGS_UPDATE_NEW_TASK_DEFAULTS,
    NewTaskDefaultsUpdateParams,
    NewTaskDefaultsSnapshot
);
protocol_method!(
    SettingsGetRuntime,
    SETTINGS_GET_RUNTIME,
    RuntimeSettingsParams,
    RuntimeSettingsResult
);
protocol_method!(
    SettingsUpdateRuntime,
    SETTINGS_UPDATE_RUNTIME,
    RuntimeSettingsUpdateParams,
    RuntimeSettingsResult
);
protocol_method!(
    SettingsResetTaskHistory,
    SETTINGS_RESET_TASK_HISTORY,
    ResetTaskHistoryParams,
    ResetTaskHistoryResult
);
protocol_method!(
    WorkspaceListRoots,
    WORKSPACE_LIST_ROOTS,
    WorkspaceListRootsParams,
    WorkspaceListRootsResult
);
protocol_method!(
    WorkspaceListDirectory,
    WORKSPACE_LIST_DIRECTORY,
    WorkspaceListDirectoryParams,
    WorkspaceListDirectoryResult
);
protocol_method!(
    WorkspaceCreateDirectory,
    WORKSPACE_CREATE_DIRECTORY,
    WorkspaceCreateDirectoryParams,
    WorkspaceListDirectoryResult
);
protocol_method!(ProjectAdd, PROJECT_ADD, ProjectAddParams, ProjectAddResult);
protocol_method!(
    ProjectRename,
    PROJECT_RENAME,
    ProjectRenameParams,
    ProjectRenameResult
);
protocol_method!(
    ProjectRemove,
    PROJECT_REMOVE,
    ProjectRemoveParams,
    ProjectRemoveResult
);
protocol_method!(
    ProjectRefresh,
    PROJECT_REFRESH,
    ProjectRefreshParams,
    ProjectRefreshResult
);
protocol_method!(
    WorktreeRefresh,
    WORKTREE_REFRESH,
    WorktreeRefreshParams,
    WorktreeRefreshResult
);
protocol_method!(
    WorktreeCreate,
    WORKTREE_CREATE,
    WorktreeCreateParams,
    WorktreeCreateResult
);
protocol_method!(
    WorktreeRecreate,
    WORKTREE_RECREATE,
    WorktreeRecreateParams,
    WorktreeRecreateResult
);
protocol_method!(
    WorktreeRemovalPreflight,
    WORKTREE_REMOVAL_PREFLIGHT,
    WorktreeRemovalPreflightParams,
    WorktreeRemovalPreflightResult
);
protocol_method!(
    WorktreeRemove,
    WORKTREE_REMOVE,
    WorktreeRemoveParams,
    WorktreeRemoveResult
);
protocol_method!(
    WorktreeRename,
    WORKTREE_RENAME,
    WorktreeRenameParams,
    WorktreeRenameResult
);
protocol_method!(
    WorktreeResolveFolder,
    WORKTREE_RESOLVE_FOLDER,
    WorktreeResolveFolderParams,
    WorktreeResolveFolderResult
);
protocol_method!(
    WorktreeLinkedTasks,
    WORKTREE_LINKED_TASKS,
    WorktreeLinkedTasksParams,
    WorktreeLinkedTasksResult
);
protocol_method!(
    AttachmentListRoots,
    ATTACHMENT_LIST_ROOTS,
    AttachmentListRootsParams,
    AttachmentListRootsResult
);
protocol_method!(
    AttachmentListDirectory,
    ATTACHMENT_LIST_DIRECTORY,
    AttachmentListDirectoryParams,
    AttachmentListDirectoryResult
);
protocol_method!(
    AttachmentCreateFileReference,
    ATTACHMENT_CREATE_FILE_REFERENCE,
    AttachmentCreateFileReferenceParams,
    AttachmentCreateFileReferenceResult
);
protocol_method!(
    AttachmentCreateLocalFileReferences,
    ATTACHMENT_CREATE_LOCAL_FILE_REFERENCES,
    AttachmentCreateLocalFileReferencesParams,
    AttachmentCreateLocalFileReferencesResult
);
protocol_method!(
    AttachmentCreatePastedImage,
    ATTACHMENT_CREATE_PASTED_IMAGE,
    AttachmentCreatePastedImageParams,
    AttachmentCreatePastedImageResult
);
protocol_method!(
    AttachmentCreateEmbeddedCandidate,
    ATTACHMENT_CREATE_EMBEDDED_CANDIDATE,
    AttachmentCreateEmbeddedCandidateParams,
    AttachmentCreateEmbeddedCandidateResult
);
protocol_method!(
    AttachmentConfirmEmbedded,
    ATTACHMENT_CONFIRM_EMBEDDED,
    AttachmentConfirmEmbeddedParams,
    AttachmentConfirmEmbeddedResult
);
protocol_method!(
    AttachmentRefreshHandles,
    ATTACHMENT_REFRESH_HANDLES,
    AttachmentRefreshHandlesParams,
    AttachmentRefreshHandlesResult
);
protocol_method!(
    AttachmentRelease,
    ATTACHMENT_RELEASE,
    AttachmentReleaseParams,
    AttachmentReleaseResult
);
protocol_method!(
    AttachmentTransfer,
    ATTACHMENT_TRANSFER,
    AttachmentTransferParams,
    AttachmentTransferResult
);
protocol_method!(
    AttachmentReveal,
    ATTACHMENT_REVEAL,
    AttachmentRevealParams,
    AttachmentRevealResult
);
protocol_method!(
    AttachmentRevealSent,
    ATTACHMENT_REVEAL_SENT,
    AttachmentRevealSentParams,
    AttachmentRevealSentResult
);
protocol_method!(
    ShellResolveFileReveal,
    SHELL_RESOLVE_FILE_REVEAL,
    ShellResolveFileRevealParams,
    ShellResolveFileRevealResult
);
protocol_method!(
    TaskAcquire,
    TASK_ACQUIRE,
    TaskAcquireParams,
    TaskAcquireResult
);
protocol_method!(
    TaskAcquireInWorktree,
    TASK_ACQUIRE_IN_WORKTREE,
    TaskAcquireInWorktreeParams,
    TaskAcquireInWorktreeResult
);
protocol_method!(
    TaskSearchFiles,
    TASK_SEARCH_FILES,
    TaskSearchFilesParams,
    TaskSearchFilesResult
);
protocol_method!(
    TaskNavigationRefresh,
    TASK_NAVIGATION_REFRESH,
    TaskNavigationRefreshParams,
    TaskNavigationRefreshResult
);
protocol_method!(
    TaskNavigationSearch,
    TASK_NAVIGATION_SEARCH,
    TaskNavigationSearchParams,
    TaskNavigationSearchResult
);
protocol_method!(
    NativeSessionArchive,
    NATIVE_SESSION_ARCHIVE,
    NativeSessionArchiveParams,
    NativeSessionArchiveResult
);
protocol_method!(
    NativeSessionSetTitle,
    NATIVE_SESSION_SET_TITLE,
    NativeSessionSetTitleParams,
    NativeSessionSetTitleResult
);
protocol_method!(
    NativeSessionSetPinned,
    NATIVE_SESSION_SET_PINNED,
    NativeSessionSetPinnedParams,
    NativeSessionSetPinnedResult
);
protocol_method!(
    NativeSessionRestore,
    NATIVE_SESSION_RESTORE,
    NativeSessionRestoreParams,
    NativeSessionRestoreResult
);
protocol_method!(
    NativeSessionFork,
    NATIVE_SESSION_FORK,
    NativeSessionForkParams,
    NativeSessionForkResult
);
protocol_method!(
    TaskAdoptNativeSession,
    TASK_ADOPT_NATIVE_SESSION,
    TaskAdoptNativeSessionParams,
    TaskAdoptNativeSessionResult
);
protocol_method!(TaskSend, TASK_SEND, TaskSendParams, TaskSendResult);
protocol_method!(
    TaskQueueAppend,
    TASK_QUEUE_APPEND,
    TaskQueueAppendParams,
    TaskQueueAppendResult
);
protocol_method!(
    TaskQueueRemove,
    TASK_QUEUE_REMOVE,
    TaskQueueRemoveParams,
    TaskQueueRemoveResult
);
protocol_method!(
    TaskQueueTake,
    TASK_QUEUE_TAKE,
    TaskQueueTakeParams,
    TaskQueueTakeResult
);
protocol_method!(
    TaskQueueMove,
    TASK_QUEUE_MOVE,
    TaskQueueMoveParams,
    TaskQueueMoveResult
);
protocol_method!(
    TaskQueueResume,
    TASK_QUEUE_RESUME,
    TaskQueueResumeParams,
    TaskQueueResumeResult
);
protocol_method!(
    TaskResolveConfigPreferences,
    TASK_RESOLVE_CONFIG_PREFERENCES,
    TaskResolveConfigPreferencesParams,
    TaskResolveConfigPreferencesResult
);
protocol_method!(
    TaskSetConfigOption,
    TASK_SET_CONFIG_OPTION,
    TaskSetConfigOptionParams,
    TaskSetConfigOptionResult
);
protocol_method!(
    TaskSetPermissionPolicy,
    TASK_SET_PERMISSION_POLICY,
    TaskSetPermissionPolicyParams,
    TaskSetPermissionPolicyResult
);
protocol_method!(
    TaskSetTitle,
    TASK_SET_TITLE,
    TaskSetTitleParams,
    TaskSetTitleResult
);
protocol_method!(
    TaskSetPinned,
    TASK_SET_PINNED,
    TaskSetPinnedParams,
    TaskSetPinnedResult
);
protocol_method!(
    TaskToolImagePreview,
    TASK_TOOL_IMAGE_PREVIEW,
    TaskToolImagePreviewParams,
    TaskToolImagePreviewResult
);
protocol_method!(TaskImage, TASK_IMAGE, TaskImageParams, TaskImageResult);
protocol_method!(TaskAudio, TASK_AUDIO, TaskAudioParams, TaskAudioResult);
protocol_method!(
    FileViewerOpen,
    FILE_VIEWER_OPEN,
    FileViewerOpenParams,
    FileViewerSnapshot
);
protocol_method!(
    FileViewerOpenFromHandle,
    FILE_VIEWER_OPEN_FROM_HANDLE,
    FileViewerOpenFromHandleParams,
    FileViewerSnapshot
);
protocol_method!(
    FileViewerRefresh,
    FILE_VIEWER_REFRESH,
    FileViewerRefreshParams,
    FileViewerSnapshot
);
protocol_method!(
    FileViewerRelease,
    FILE_VIEWER_RELEASE,
    FileViewerReleaseParams,
    FileViewerReleaseResult
);
protocol_method!(TaskCancel, TASK_CANCEL, TaskCancelParams, TaskCancelResult);
protocol_method!(
    TaskStopBackgroundCommand,
    TASK_STOP_BACKGROUND_COMMAND,
    TaskStopBackgroundCommandParams,
    TaskStopBackgroundCommandResult
);
protocol_method!(
    TaskStopSubagent,
    TASK_STOP_SUBAGENT,
    TaskStopSubagentParams,
    TaskStopSubagentResult
);
protocol_method!(
    TaskClosePlan,
    TASK_CLOSE_PLAN,
    TaskClosePlanParams,
    TaskClosePlanResult
);
protocol_method!(TaskOpen, TASK_OPEN, TaskOpenParams, TaskOpenResult);
protocol_method!(
    TaskReloadNativeSession,
    TASK_RELOAD_NATIVE_SESSION,
    TaskReloadNativeSessionParams,
    TaskReloadNativeSessionResult
);
protocol_method!(
    TaskMarkRead,
    TASK_MARK_READ,
    TaskMarkReadParams,
    TaskMarkReadResult
);
protocol_method!(
    TaskChatPage,
    TASK_CHAT_PAGE,
    TaskChatPageParams,
    TaskChatPageResult
);
protocol_method!(
    TaskComposerHistory,
    TASK_COMPOSER_HISTORY,
    ComposerHistoryParams,
    ComposerHistoryResult
);
protocol_method!(TaskList, TASK_LIST, TaskListParams, TaskListResult);
protocol_method!(
    TaskRelease,
    TASK_RELEASE,
    TaskReleaseParams,
    TaskReleaseResult
);
protocol_method!(
    TaskArchive,
    TASK_ARCHIVE,
    TaskArchiveParams,
    TaskArchiveResult
);
protocol_method!(
    TaskArchiveOlder,
    TASK_ARCHIVE_OLDER,
    TaskArchiveOlderParams,
    TaskArchiveOlderResult
);
protocol_method!(
    TaskRestore,
    TASK_RESTORE,
    TaskRestoreParams,
    TaskRestoreResult
);

#[cfg(test)]
mod tests;

protocol_method!(
    FileViewerListDirectory,
    FILE_VIEWER_LIST_DIRECTORY,
    ProjectFilesParams,
    ProjectFilesResult
);
protocol_method!(
    FileViewerSearch,
    FILE_VIEWER_SEARCH,
    ProjectFilesParams,
    ProjectFilesResult
);
protocol_method!(
    FileViewerExistingFiles,
    FILE_VIEWER_EXISTING_FILES,
    ProjectFilesParams,
    ProjectFilesResult
);
protocol_method!(
    FileViewerResolveReferences,
    FILE_VIEWER_RESOLVE_REFERENCES,
    FileReferencesParams,
    FileReferencesResult
);
protocol_method!(
    FileViewerChanges,
    FILE_VIEWER_CHANGES,
    ProjectFilesParams,
    ProjectFilesResult
);
protocol_method!(
    FileViewerDiff,
    FILE_VIEWER_DIFF,
    ProjectFilesParams,
    ProjectFilesResult
);

protocol_method!(
    NativeSessionDelete,
    NATIVE_SESSION_DELETE,
    NativeSessionDeleteParams,
    NativeSessionDeleteResult
);
