use crate::file_references::*;
use crate::project_files::*;
use crate::snapshot::{
    AgentConfigPreferencesSnapshot, AgentConfigPreferencesState, AgentMessagePhase,
};
use crate::task::{
    ConfigPreferencesResolution, TaskResolveConfigPreferencesParams,
    TaskResolveConfigPreferencesResult,
};
use ts_rs::{Config, Dummy, TS};

use crate::agent::{
    AgentActiveWorkConfirmation, AgentAuthenticateParams, AgentAuthenticateResult,
    AgentAuthenticateStatus, AgentCancelAuthenticateParams, AgentCancelAuthenticateResult,
    AgentCheckForUpdatesParams, AgentCheckForUpdatesResult, AgentCreateCustomParams,
    AgentCreateCustomResult, AgentDeleteCustomParams, AgentDeleteCustomResult,
    AgentListSessionsParams, AgentListSessionsResult, AgentListedSession, AgentLogoutParams,
    AgentLogoutResult, AgentProbeParams, AgentProbeResult, AgentRefreshAccountLimitsParams,
    AgentRefreshAccountLimitsResult, AgentReplaceCustomCleanup, AgentReplaceCustomConfirmation,
    AgentReplaceCustomHistoryPolicy, AgentReplaceCustomParams, AgentReplaceCustomResult,
    AgentSetEnabledParams, AgentSetEnabledResult, AgentSettingsAuthMethod,
    AgentSettingsAuthVariable, AgentSettingsDetail, AgentSettingsDetailsParams,
    AgentSettingsDetailsResult, AgentSettingsEnvRow, AgentSettingsSourceKind, AgentSettingsStatus,
    AgentSettingsTransport, AgentUpdateCustomMetadataParams, AgentUpdateCustomMetadataResult,
};
use crate::attachment::{
    AttachmentCandidateError, AttachmentCandidateErrorCode, AttachmentConfirmEmbeddedParams,
    AttachmentConfirmEmbeddedResult, AttachmentCreateEmbeddedCandidateParams,
    AttachmentCreateEmbeddedCandidateResult, AttachmentCreateFileReferenceParams,
    AttachmentCreateFileReferenceResult, AttachmentCreateLocalFileReferencesParams,
    AttachmentCreateLocalFileReferencesResult, AttachmentCreatePastedImageParams,
    AttachmentCreatePastedImageResult, AttachmentListDirectoryParams,
    AttachmentListDirectoryResult, AttachmentListRootsParams, AttachmentListRootsResult,
    AttachmentRefreshHandlesParams, AttachmentRefreshHandlesResult, AttachmentReleaseOutcome,
    AttachmentReleaseParams, AttachmentReleaseResult, AttachmentReleaseStatus,
    AttachmentResourceId, AttachmentRevealParams, AttachmentRevealResult,
    AttachmentRevealSentParams, AttachmentRevealSentResult, AttachmentTransferOutcome,
    AttachmentTransferParams, AttachmentTransferResult, AttachmentTransferStatus,
    EmbeddedAttachmentCandidate, FileBrowserDirectory, FileBrowserEntry, FileBrowserEntryKind,
    FileBrowserRoot, PreSendAttachment,
};
use crate::client::{
    AttachedClientSummary, ClientCapabilities, ClientCapabilitiesChangedParams,
    ClientCapabilitiesChangedResult, ClientDetachParams, ClientDetachResult, ClientHeartbeatParams,
    ClientHeartbeatResult, ClientProbeLifecycle, ClientProbeParams, ClientProbeResult,
    ClientProtocolCapability, ClientReplacementImpactParams, ClientReplacementImpactResult,
    ClientRole, ClientSecretKeysChangedParams, ClientUserActivityParams, ClientWorkspaceRoot,
    InitializeParams, InitializeResult, RequestedSurface, SettingsSection, ShellCapability,
    ShellDescriptor, ShellKind, UpdateShutdownAbortParams, UpdateShutdownAbortResult,
    UpdateShutdownBlockedReason, UpdateShutdownCommitParams, UpdateShutdownCommitResult,
    UpdateShutdownPrepareParams, UpdateShutdownPrepareResult,
};
use crate::devices::{
    DeviceCollectionSnapshot, DevicesCancelInviteParams, DevicesCancelInviteResult,
    DevicesCreateInviteParams, DevicesCreateInviteResult, DevicesRelayAddPersonParams,
    DevicesRelayAddPersonResult, DevicesRelayPeopleParams, DevicesRelayPeopleResult,
    DevicesRelayRevokePersonParams, DevicesRelayRevokePersonResult, DevicesRemoveParams,
    DevicesRemoveResult, DevicesSetRelayParams, DevicesSetRelayResult, OwnRelayAccess,
    OwnRelaySnapshot, RelayPerson, RemoteAccessState, RemoteDeviceConnection, RemoteDevicePath,
    RemoteDeviceSummary,
};
use crate::diagnostics::{
    ActiveTaskDiagnosticsResult, ClientDiagnosticEvent, ClientDiagnosticEventsParams,
    ClientDiagnosticEventsResult, ClientDiagnosticValue, DiagnosticsRedaction,
    RuntimeDiagnosticsParams, RuntimeDiagnosticsResult, RuntimeDiagnosticsStatus,
    SupportArtifactAvailability, SupportExportCreateParams, SupportExportCreateResult,
    SupportExportListParams, SupportExportListResult, SupportExportSession,
    SupportExportSessionSelection, SupportExportTrace, TaskDiagnosticsResult,
};
use crate::envelopes::{
    ClientRequestEnvelope, ErrorEnvelope, RequestMeta, ResponseEnvelope, ResponseMeta,
    ServerRequestEnvelope,
};
use crate::errors::{ErrorTarget, ProtocolError, ProtocolErrorCode};
use crate::events::{
    AppServerEvent, AppServerEventPayload, TaskChanges, TaskChatChange, ToolDetailDelta,
};
use crate::file_viewer::{
    FileViewerError, FileViewerKind, FileViewerOpenFromHandleParams, FileViewerOpenParams,
    FileViewerRefreshParams, FileViewerReleaseParams, FileViewerReleaseResult, FileViewerSnapshot,
};
use crate::ids::{
    AgentConfigOptionId, AgentId, AttachmentCandidateId, AttachmentHandleId, AttachmentId,
    ClientInstanceId, ClientMutationId, ClientRequestId, FileBrowserEntryId, FileBrowserRootId,
    FileViewerHandleId, MessageId, ProjectId, QueuedMessageId, RequestId, ServerId, StateRootId,
    SubagentId, TaskId, TaskListCursor, TurnId, WorktreeId, WorktreeOperationId,
    WorktreeRepositoryId,
};
use crate::navigation::{
    NavigationDiscovery, NavigationFrame, NavigationGroupFrame, NavigationHistoryLimit,
    NavigationRow, NavigationRowRef, NavigationSubscribeResult, NavigationUnsubscribeParams,
    NavigationUnsubscribeResult, NavigationUpdateResult, NavigationViewParams,
};
use crate::project::{
    ProjectAddParams, ProjectAddResult, ProjectRefreshParams, ProjectRefreshResult,
    ProjectRemoveParams, ProjectRemoveResult, ProjectRenameParams, ProjectRenameResult,
};
use crate::server_requests::{
    PendingRequestResolution, PendingRequestResolveParams, PendingRequestResolveResult,
    PermissionRequestOption, PermissionRequestOptionKind, PermissionRequestParams,
    PermissionToolCallRef, QuestionField, QuestionOption, QuestionRequestParams,
    QuestionRequestResponse, QuestionStringFormat, QuestionValue, SecretReadParams,
    SecretReadResponse, ShellAuthTerminalParams, ShellAuthTerminalResponse,
    ShellNotificationAction, ShellNotificationLevel, ShellOpenExternalParams,
    ShellOpenExternalResponse, ShellResolveFileRevealParams, ShellResolveFileRevealResult,
    ShellRevealFileParams, ShellRevealFileResponse, ShellShowNotificationParams,
    ShellShowNotificationResponse,
};
use crate::settings::{
    AppPreferences, AppPreferencesParams, AppPreferencesPatch, AppPreferencesResult,
    AppPreferencesUpdateParams, ComposerSubmitShortcut, McpCreateServerParams,
    McpDeleteServerParams, McpGetServerDetailsParams, McpGetServerDetailsResult, McpMutationResult,
    McpServerConfiguration, McpServerDefinition, McpServerScope, McpSetServerEnabledParams,
    McpUpdateServerParams, NewTaskDefaultsUpdateParams, ResetTaskHistoryParams,
    ResetTaskHistoryResult, RuntimeAcpTraceSettings, RuntimeAcpTraceSettingsPatch,
    RuntimeDeveloperSettings, RuntimeDeveloperSettingsPatch, RuntimeSettingsParams,
    RuntimeSettingsResult, RuntimeSettingsUpdateParams, SettingsMcpServerRecord,
    SettingsMcpServerStatus, SettingsMcpServerTransport, SettingsMcpServersParams,
    SettingsMcpServersResult, SettingsProjectionAvailability, SettingsProjectionNotice,
    SettingsProjectionNoticeSeverity, SettingsScope, SettingsSkillDetailsParams,
    SettingsSkillDetailsResult, SettingsSkillDocument, SettingsSkillDocumentField,
    SettingsSkillRecord, SettingsSkillStatus, SettingsSkillsParams, SettingsSkillsResult,
};
use crate::snapshot::{
    ActivityStatus, ActivityStepSnapshot, AgentAccountLimitStatus, AgentAccountLimitWindow,
    AgentAccountLimitWindowKind, AgentAccountLimits, AgentCapabilities, AgentCollectionSnapshot,
    AgentConfigOptionCurrentValue, AgentConfigOptionKind, AgentConfigOptionSnapshot,
    AgentConfigOptionValueSnapshot, AgentIntegrationUpdate, AgentPlanEntrySnapshot,
    AgentPlanPrioritySnapshot, AgentPlanSnapshot, AgentPlanStatusSnapshot, AgentSetupReason,
    AgentSignInFlow, AgentSignInPhase, AgentSlashCommandInputSnapshot, AgentSlashCommandSnapshot,
    AgentStatus, AgentSummary, AttachmentKind, AttachmentSnapshot, BackgroundCommandOutcome,
    BackgroundCommandSnapshot, ChatItem, ChatItemStatus, ChatItemTiming, ChatRole, ChatSnapshot,
    ClientSnapshot, ClientSnapshotScope, CompactionStatusSnapshot, ImageDimensions,
    LiveSessionDataState, MessagePart, NativeSessionReference, NativeSessionSummary,
    NewTaskDefaultsSnapshot, PendingAgentConfigChange, PendingRequestKind, PendingRequestScope,
    PendingRequestSnapshot, ProjectCollectionSnapshot, ProjectSummary, ProtocolVersion,
    QuestionMessageAction, QuestionMessageState, QueuedMessageAttachmentSnapshot,
    QueuedMessageSnapshot, RecoveryAction, RecoverySnapshot, ServerCapabilities, ServerSnapshot,
    SettingsSnapshot, StateRootSnapshot, SubagentActivitySnapshot, SubagentCapabilitiesSnapshot,
    SubagentCatalogEntrySnapshot, SubagentCatalogSnapshot, SubagentDetailSnapshot,
    SubagentHistoryAvailability, SubagentHistorySnapshot, SubagentOverviewSnapshot, SubagentStatus,
    TaskAgentCommandsSnapshot, TaskAgentConfigSnapshot, TaskAttentionEvent, TaskAttentionReason,
    TaskContextUsage, TaskHistorySyncSnapshot, TaskInputCapabilities, TaskLifecycle,
    TaskMessageQueuePauseSnapshot, TaskMessageQueueSnapshot, TaskNavigationEntry,
    TaskPermissionPolicy, TaskPreparationAction, TaskPreparationSnapshot, TaskPreparationStep,
    TaskPreparationStepKind, TaskPreparationStepStatus, TaskSendBlocker, TaskSendBlockerKind,
    TaskSendCapabilitySnapshot, TaskSendCapabilityState, TaskSetupBlocker, TaskSetupBlockerKind,
    TaskSnapshot, TaskStatus, TaskSummary, TaskTitle, TaskTitleSource, TaskTurnUsage,
    TaskUsageCost, TimeSpanSnapshot, ToolPermissionDecisionSnapshot, ToolPermissionOutcomeSnapshot,
    ToolPresentationActionSnapshot, ToolPresentationSnapshot, ToolSearchTargetSnapshot,
};
use crate::state::{
    ChatSync, StateSubscribeParams, StateSubscribeResult, StateUnsubscribeParams,
    StateUnsubscribeResult, SubscriptionScope, SubscriptionSnapshot, TerminalOutputAppend,
    ToolTerminalSync,
};
use crate::support::{SupportRecoverStuckSessionsParams, SupportRecoverStuckSessionsResult};
use crate::task::{
    ActivityToolContent, ActivityToolField, ActivityToolInput, ActivityToolLocation,
    ActivityToolOutput, ActivityToolValue, ComposerHistoryEntry, ComposerHistoryParams,
    ComposerHistoryResult, ComposerHistoryScope, ComposerImage, ComposerMessage,
    NativeSessionArchiveParams, NativeSessionArchiveResult, NativeSessionDeleteConfirmation,
    NativeSessionDeleteParams, NativeSessionDeleteResult, NativeSessionDeleteTarget,
    NativeSessionForkParams, NativeSessionForkResult, NativeSessionForkSource,
    NativeSessionRestoreParams, NativeSessionRestoreResult, NativeSessionSetPinnedParams,
    NativeSessionSetPinnedResult, NativeSessionSetTitleParams, NativeSessionSetTitleResult,
    SearchSnippet, TakenQueuedMessage, TaskAcquireInWorktreeParams, TaskAcquireInWorktreeResult,
    TaskAcquireParams, TaskAcquireResult, TaskAdoptNativeSessionParams,
    TaskAdoptNativeSessionResult, TaskArchiveOlderCutoff, TaskArchiveOlderParams,
    TaskArchiveOlderProtectedNativeSession, TaskArchiveOlderProtectedReason,
    TaskArchiveOlderProtectedTask, TaskArchiveOlderResult, TaskArchiveParams, TaskArchiveResult,
    TaskAttentionWaitParams, TaskAttentionWaitResult, TaskAudioParams, TaskAudioResult,
    TaskCancelParams, TaskCancelResult, TaskChatPageParams, TaskChatPageResult,
    TaskClosePlanParams, TaskClosePlanResult, TaskImageParams, TaskImageResult, TaskImageVariant,
    TaskLifecycleChanged, TaskListLifecycle, TaskListParams, TaskListResult, TaskMarkReadParams,
    TaskMarkReadResult, TaskNavigationRefreshParams, TaskNavigationRefreshResult,
    TaskNavigationSearchHit, TaskNavigationSearchParams, TaskNavigationSearchResult,
    TaskNavigationSection, TaskOpenParams, TaskOpenResult, TaskQueueAppendParams,
    TaskQueueAppendResult, TaskQueueMoveParams, TaskQueueMoveResult, TaskQueueRemoveParams,
    TaskQueueRemoveResult, TaskQueueSendSelection, TaskQueueTakeParams, TaskQueueTakeResult,
    TaskReleaseParams, TaskReleaseResult, TaskReloadNativeSessionParams,
    TaskReloadNativeSessionResult, TaskRestoreParams, TaskRestoreResult, TaskSearchFilesParams,
    TaskSearchFilesResult, TaskSendParams, TaskSendResult, TaskSetConfigOptionParams,
    TaskSetConfigOptionResult, TaskSetPermissionPolicyParams, TaskSetPermissionPolicyResult,
    TaskSetPinnedParams, TaskSetPinnedResult, TaskSetTitleParams, TaskSetTitleResult,
    TaskStopBackgroundCommandParams, TaskStopBackgroundCommandResult, TaskStopSubagentParams,
    TaskStopSubagentResult, TaskTitleSelection, TaskToolImagePreviewParams,
    TaskToolImagePreviewResult, TaskVisitIntent, TaskVisitParams, TaskVisitResult,
    TerminalOutputSnapshot, ToolDetailSnapshot, ToolImagePreview, WorkspaceFileSearchState,
};
use crate::terminals::{
    TerminalAttach, TerminalCollectionSnapshot, TerminalStatus, TerminalSummary, TerminalTarget,
    TerminalsAttachParams, TerminalsAttachResult, TerminalsCloseParams, TerminalsCloseResult,
    TerminalsOpenParams, TerminalsOpenResult,
};
use crate::workspace::{
    WorkspaceBrowserDirectory, WorkspaceBrowserEntry, WorkspaceBrowserRoot,
    WorkspaceCreateDirectoryParams, WorkspaceListDirectoryParams, WorkspaceListDirectoryResult,
    WorkspaceListRootsParams, WorkspaceListRootsResult,
};
use crate::worktree::{
    WorktreeAvailability, WorktreeBaseSelection, WorktreeBaseSnapshot, WorktreeCreateParams,
    WorktreeCreateResult, WorktreeHead, WorktreeLinkedTasksParams, WorktreeLinkedTasksResult,
    WorktreeOperationKind, WorktreeOperationSnapshot, WorktreeOperationState, WorktreeOwnership,
    WorktreeRecreateParams, WorktreeRecreateResult, WorktreeRefreshParams, WorktreeRefreshResult,
    WorktreeRemovalBlocker, WorktreeRemovalPreflight, WorktreeRemovalPreflightParams,
    WorktreeRemovalPreflightResult, WorktreeRemovalStatus, WorktreeRemoveParams,
    WorktreeRemoveResult, WorktreeRenameParams, WorktreeRenameResult, WorktreeRepositorySnapshot,
    WorktreeResolveFolderParams, WorktreeResolveFolderResult, WorktreeSummary,
};

pub(super) fn push_protocol_declarations(output: &mut String, config: &Config) {
    push_decl::<AgentConfigOptionId>(output, config);
    push_decl::<AgentId>(output, config);
    push_decl::<AttachmentCandidateId>(output, config);
    push_decl::<AttachmentHandleId>(output, config);
    push_decl::<AttachmentId>(output, config);
    push_decl::<ClientInstanceId>(output, config);
    push_decl::<ClientMutationId>(output, config);
    push_decl::<ClientRequestId>(output, config);
    push_decl::<FileBrowserEntryId>(output, config);
    push_decl::<FileBrowserRootId>(output, config);
    push_decl::<FileViewerHandleId>(output, config);
    push_decl::<MessageId>(output, config);
    push_decl::<ProjectId>(output, config);
    push_decl::<QueuedMessageId>(output, config);
    push_decl::<RequestId>(output, config);
    push_decl::<ServerId>(output, config);
    push_decl::<StateRootId>(output, config);
    push_decl::<SubagentId>(output, config);
    push_decl::<TaskId>(output, config);
    push_decl::<TaskListCursor>(output, config);
    push_decl::<TurnId>(output, config);
    push_decl::<WorktreeId>(output, config);
    push_decl::<WorktreeOperationId>(output, config);
    push_decl::<WorktreeRepositoryId>(output, config);

    push_decl::<ClientRequestEnvelope<Dummy>>(output, config);
    push_decl::<ResponseEnvelope<Dummy>>(output, config);
    push_decl::<ErrorEnvelope>(output, config);
    push_decl::<ServerRequestEnvelope<Dummy>>(output, config);
    push_decl::<RequestMeta>(output, config);
    push_decl::<ResponseMeta>(output, config);
    push_decl::<ProtocolError>(output, config);
    push_decl::<ProtocolErrorCode>(output, config);
    push_decl::<ErrorTarget>(output, config);

    push_decl::<ClientProbeParams>(output, config);
    push_decl::<ClientProbeResult>(output, config);
    push_decl::<ClientHeartbeatParams>(output, config);
    push_decl::<ClientHeartbeatResult>(output, config);
    push_decl::<ClientDetachParams>(output, config);
    push_decl::<ClientDetachResult>(output, config);
    push_decl::<UpdateShutdownPrepareParams>(output, config);
    push_decl::<UpdateShutdownPrepareResult>(output, config);
    push_decl::<UpdateShutdownBlockedReason>(output, config);
    push_decl::<UpdateShutdownCommitParams>(output, config);
    push_decl::<UpdateShutdownCommitResult>(output, config);
    push_decl::<UpdateShutdownAbortParams>(output, config);
    push_decl::<UpdateShutdownAbortResult>(output, config);
    push_decl::<ClientUserActivityParams>(output, config);
    push_decl::<ClientSecretKeysChangedParams>(output, config);
    push_decl::<ClientReplacementImpactParams>(output, config);
    push_decl::<ClientReplacementImpactResult>(output, config);
    push_decl::<AttachedClientSummary>(output, config);
    push_decl::<ClientProbeLifecycle>(output, config);
    push_decl::<InitializeParams>(output, config);
    push_decl::<ClientRole>(output, config);
    push_decl::<InitializeResult>(output, config);
    push_decl::<ClientCapabilitiesChangedParams>(output, config);
    push_decl::<ClientCapabilitiesChangedResult>(output, config);
    push_decl::<ClientWorkspaceRoot>(output, config);
    push_decl::<ShellDescriptor>(output, config);
    push_decl::<ShellKind>(output, config);
    push_decl::<RequestedSurface>(output, config);
    push_decl::<SettingsSection>(output, config);
    push_decl::<ClientCapabilities>(output, config);
    push_decl::<ClientProtocolCapability>(output, config);
    push_decl::<ShellCapability>(output, config);

    push_decl::<StateSubscribeParams>(output, config);
    push_decl::<StateSubscribeResult>(output, config);
    push_decl::<ChatSync>(output, config);
    push_decl::<ToolTerminalSync>(output, config);
    push_decl::<TerminalOutputAppend>(output, config);
    push_decl::<StateUnsubscribeParams>(output, config);
    push_decl::<StateUnsubscribeResult>(output, config);
    push_decl::<SubscriptionScope>(output, config);
    push_decl::<SubscriptionSnapshot>(output, config);
    push_decl::<SubagentOverviewSnapshot>(output, config);
    push_decl::<SubagentStatus>(output, config);
    push_decl::<SubagentCapabilitiesSnapshot>(output, config);
    push_decl::<SubagentDetailSnapshot>(output, config);
    push_decl::<SubagentCatalogEntrySnapshot>(output, config);
    push_decl::<SubagentCatalogSnapshot>(output, config);
    push_decl::<SubagentHistoryAvailability>(output, config);
    push_decl::<SubagentHistorySnapshot>(output, config);

    push_decl::<RuntimeDiagnosticsParams>(output, config);
    push_decl::<RuntimeDiagnosticsResult>(output, config);
    push_decl::<ClientDiagnosticValue>(output, config);
    push_decl::<ClientDiagnosticEvent>(output, config);
    push_decl::<ClientDiagnosticEventsParams>(output, config);
    push_decl::<ClientDiagnosticEventsResult>(output, config);
    push_decl::<RuntimeDiagnosticsStatus>(output, config);
    push_decl::<TaskDiagnosticsResult>(output, config);
    push_decl::<ActiveTaskDiagnosticsResult>(output, config);
    push_decl::<DiagnosticsRedaction>(output, config);
    push_decl::<SupportExportListParams>(output, config);
    push_decl::<SupportArtifactAvailability>(output, config);
    push_decl::<SupportExportSession>(output, config);
    push_decl::<SupportExportTrace>(output, config);
    push_decl::<SupportExportListResult>(output, config);
    push_decl::<SupportExportSessionSelection>(output, config);
    push_decl::<SupportExportCreateParams>(output, config);
    push_decl::<SupportExportCreateResult>(output, config);

    push_decl::<AgentProbeParams>(output, config);
    push_decl::<AgentProbeResult>(output, config);
    push_decl::<AgentAuthenticateParams>(output, config);
    push_decl::<AgentAuthenticateResult>(output, config);
    push_decl::<AgentAuthenticateStatus>(output, config);
    push_decl::<AgentCancelAuthenticateParams>(output, config);
    push_decl::<AgentCancelAuthenticateResult>(output, config);
    push_decl::<AgentLogoutParams>(output, config);
    push_decl::<AgentLogoutResult>(output, config);
    push_decl::<AgentCheckForUpdatesParams>(output, config);
    push_decl::<AgentRefreshAccountLimitsParams>(output, config);
    push_decl::<AgentCheckForUpdatesResult>(output, config);
    push_decl::<AgentRefreshAccountLimitsResult>(output, config);
    push_decl::<AgentListSessionsParams>(output, config);
    push_decl::<AgentListSessionsResult>(output, config);
    push_decl::<AgentListedSession>(output, config);
    push_decl::<AgentCreateCustomParams>(output, config);
    push_decl::<AgentCreateCustomResult>(output, config);
    push_decl::<AgentUpdateCustomMetadataParams>(output, config);
    push_decl::<AgentUpdateCustomMetadataResult>(output, config);
    push_decl::<AgentReplaceCustomParams>(output, config);
    push_decl::<AgentReplaceCustomConfirmation>(output, config);
    push_decl::<AgentReplaceCustomCleanup>(output, config);
    push_decl::<AgentReplaceCustomHistoryPolicy>(output, config);
    push_decl::<AgentReplaceCustomResult>(output, config);
    push_decl::<AgentDeleteCustomParams>(output, config);
    push_decl::<AgentDeleteCustomResult>(output, config);
    push_decl::<AgentSetEnabledParams>(output, config);
    push_decl::<AgentActiveWorkConfirmation>(output, config);
    push_decl::<AgentSetEnabledResult>(output, config);
    push_decl::<AgentSettingsDetailsParams>(output, config);
    push_decl::<AgentSettingsDetailsResult>(output, config);
    push_decl::<AgentSettingsDetail>(output, config);
    push_decl::<AgentSettingsSourceKind>(output, config);
    push_decl::<AgentSettingsTransport>(output, config);
    push_decl::<AgentSettingsStatus>(output, config);
    push_decl::<AgentSettingsEnvRow>(output, config);
    push_decl::<AgentSettingsAuthMethod>(output, config);
    push_decl::<AgentSettingsAuthVariable>(output, config);
    push_decl::<SettingsMcpServersParams>(output, config);
    push_decl::<SettingsMcpServersResult>(output, config);
    push_decl::<McpGetServerDetailsParams>(output, config);
    push_decl::<McpGetServerDetailsResult>(output, config);
    push_decl::<McpCreateServerParams>(output, config);
    push_decl::<McpUpdateServerParams>(output, config);
    push_decl::<McpDeleteServerParams>(output, config);
    push_decl::<McpSetServerEnabledParams>(output, config);
    push_decl::<McpMutationResult>(output, config);
    push_decl::<McpServerDefinition>(output, config);
    push_decl::<McpServerScope>(output, config);
    push_decl::<McpServerConfiguration>(output, config);
    push_decl::<SettingsProjectionAvailability>(output, config);
    push_decl::<SettingsMcpServerRecord>(output, config);
    push_decl::<SettingsMcpServerTransport>(output, config);
    push_decl::<SettingsMcpServerStatus>(output, config);
    push_decl::<SettingsSkillsParams>(output, config);
    push_decl::<SettingsSkillsResult>(output, config);
    push_decl::<SettingsSkillDetailsParams>(output, config);
    push_decl::<SettingsSkillDetailsResult>(output, config);
    push_decl::<SettingsSkillDocument>(output, config);
    push_decl::<SettingsSkillDocumentField>(output, config);
    push_decl::<SettingsSkillRecord>(output, config);
    push_decl::<SettingsSkillStatus>(output, config);
    push_decl::<SettingsProjectionNotice>(output, config);
    push_decl::<SettingsProjectionNoticeSeverity>(output, config);
    push_decl::<SettingsScope>(output, config);
    push_decl::<AppPreferencesParams>(output, config);
    push_decl::<AppPreferencesUpdateParams>(output, config);
    push_decl::<NewTaskDefaultsUpdateParams>(output, config);
    push_decl::<AppPreferencesPatch>(output, config);
    push_decl::<AppPreferencesResult>(output, config);
    push_decl::<AppPreferences>(output, config);
    push_decl::<ComposerSubmitShortcut>(output, config);
    push_decl::<RuntimeSettingsParams>(output, config);
    push_decl::<RuntimeSettingsUpdateParams>(output, config);
    push_decl::<RuntimeDeveloperSettingsPatch>(output, config);
    push_decl::<RuntimeAcpTraceSettingsPatch>(output, config);
    push_decl::<RuntimeSettingsResult>(output, config);
    push_decl::<ResetTaskHistoryParams>(output, config);
    push_decl::<ResetTaskHistoryResult>(output, config);
    push_decl::<DeviceCollectionSnapshot>(output, config);
    push_decl::<RemoteAccessState>(output, config);
    push_decl::<RemoteDeviceSummary>(output, config);
    push_decl::<RemoteDeviceConnection>(output, config);
    push_decl::<RemoteDevicePath>(output, config);
    push_decl::<DevicesCreateInviteParams>(output, config);
    push_decl::<DevicesCreateInviteResult>(output, config);
    push_decl::<DevicesCancelInviteParams>(output, config);
    push_decl::<DevicesCancelInviteResult>(output, config);
    push_decl::<DevicesRemoveParams>(output, config);
    push_decl::<DevicesSetRelayParams>(output, config);
    push_decl::<DevicesSetRelayResult>(output, config);
    push_decl::<OwnRelaySnapshot>(output, config);
    push_decl::<OwnRelayAccess>(output, config);
    push_decl::<RelayPerson>(output, config);
    push_decl::<DevicesRelayPeopleParams>(output, config);
    push_decl::<DevicesRelayPeopleResult>(output, config);
    push_decl::<DevicesRelayAddPersonParams>(output, config);
    push_decl::<DevicesRelayAddPersonResult>(output, config);
    push_decl::<DevicesRelayRevokePersonParams>(output, config);
    push_decl::<DevicesRelayRevokePersonResult>(output, config);
    push_decl::<DevicesRemoveResult>(output, config);
    push_decl::<TaskAttentionWaitParams>(output, config);
    push_decl::<TaskAttentionWaitResult>(output, config);
    push_decl::<TerminalTarget>(output, config);
    push_decl::<TerminalStatus>(output, config);
    push_decl::<TerminalSummary>(output, config);
    push_decl::<TerminalCollectionSnapshot>(output, config);
    push_decl::<TerminalAttach>(output, config);
    push_decl::<TerminalsOpenParams>(output, config);
    push_decl::<TerminalsOpenResult>(output, config);
    push_decl::<TerminalsAttachParams>(output, config);
    push_decl::<TerminalsAttachResult>(output, config);
    push_decl::<TerminalsCloseParams>(output, config);
    push_decl::<TerminalsCloseResult>(output, config);
    push_decl::<RuntimeDeveloperSettings>(output, config);
    push_decl::<RuntimeAcpTraceSettings>(output, config);

    push_decl::<WorkspaceListRootsParams>(output, config);
    push_decl::<WorkspaceListRootsResult>(output, config);
    push_decl::<WorkspaceBrowserRoot>(output, config);
    push_decl::<WorkspaceListDirectoryParams>(output, config);
    push_decl::<WorkspaceListDirectoryResult>(output, config);
    push_decl::<WorkspaceCreateDirectoryParams>(output, config);
    push_decl::<ProjectAddParams>(output, config);
    push_decl::<ProjectAddResult>(output, config);
    push_decl::<ProjectRenameParams>(output, config);
    push_decl::<ProjectRenameResult>(output, config);
    push_decl::<ProjectRemoveParams>(output, config);
    push_decl::<ProjectRemoveResult>(output, config);
    push_decl::<ProjectRefreshParams>(output, config);
    push_decl::<ProjectRefreshResult>(output, config);
    push_decl::<WorkspaceBrowserDirectory>(output, config);
    push_decl::<WorkspaceBrowserEntry>(output, config);
    push_decl::<WorktreeRepositorySnapshot>(output, config);
    push_decl::<WorktreeSummary>(output, config);
    push_decl::<WorktreeOwnership>(output, config);
    push_decl::<WorktreeAvailability>(output, config);
    push_decl::<WorktreeHead>(output, config);
    push_decl::<WorktreeBaseSnapshot>(output, config);
    push_decl::<WorktreeBaseSelection>(output, config);
    push_decl::<WorktreeOperationKind>(output, config);
    push_decl::<WorktreeOperationState>(output, config);
    push_decl::<WorktreeOperationSnapshot>(output, config);
    push_decl::<WorktreeRefreshParams>(output, config);
    push_decl::<WorktreeRefreshResult>(output, config);
    push_decl::<WorktreeCreateParams>(output, config);
    push_decl::<WorktreeCreateResult>(output, config);
    push_decl::<WorktreeRecreateParams>(output, config);
    push_decl::<WorktreeRecreateResult>(output, config);
    push_decl::<WorktreeRemovalPreflightParams>(output, config);
    push_decl::<WorktreeRemovalPreflightResult>(output, config);
    push_decl::<WorktreeRemovalPreflight>(output, config);
    push_decl::<WorktreeRemovalStatus>(output, config);
    push_decl::<WorktreeRemovalBlocker>(output, config);
    push_decl::<WorktreeRemoveParams>(output, config);
    push_decl::<WorktreeRemoveResult>(output, config);
    push_decl::<WorktreeRenameParams>(output, config);
    push_decl::<WorktreeRenameResult>(output, config);
    push_decl::<WorktreeResolveFolderParams>(output, config);
    push_decl::<WorktreeResolveFolderResult>(output, config);
    push_decl::<WorktreeLinkedTasksParams>(output, config);
    push_decl::<WorktreeLinkedTasksResult>(output, config);

    push_decl::<AttachmentListRootsParams>(output, config);
    push_decl::<AttachmentListRootsResult>(output, config);
    push_decl::<FileBrowserRoot>(output, config);
    push_decl::<AttachmentListDirectoryParams>(output, config);
    push_decl::<AttachmentListDirectoryResult>(output, config);
    push_decl::<FileBrowserDirectory>(output, config);
    push_decl::<FileBrowserEntry>(output, config);
    push_decl::<FileBrowserEntryKind>(output, config);
    push_decl::<AttachmentCreateFileReferenceParams>(output, config);
    push_decl::<AttachmentCreateFileReferenceResult>(output, config);
    push_decl::<AttachmentCreateLocalFileReferencesParams>(output, config);
    push_decl::<AttachmentCreateLocalFileReferencesResult>(output, config);
    push_decl::<AttachmentCreatePastedImageParams>(output, config);
    push_decl::<AttachmentCreatePastedImageResult>(output, config);
    push_decl::<AttachmentCreateEmbeddedCandidateParams>(output, config);
    push_decl::<AttachmentCreateEmbeddedCandidateResult>(output, config);
    push_decl::<AttachmentConfirmEmbeddedParams>(output, config);
    push_decl::<AttachmentConfirmEmbeddedResult>(output, config);
    push_decl::<AttachmentRefreshHandlesParams>(output, config);
    push_decl::<AttachmentRefreshHandlesResult>(output, config);
    push_decl::<AttachmentResourceId>(output, config);
    push_decl::<AttachmentReleaseStatus>(output, config);
    push_decl::<AttachmentReleaseOutcome>(output, config);
    push_decl::<AttachmentReleaseParams>(output, config);
    push_decl::<AttachmentReleaseResult>(output, config);
    push_decl::<AttachmentTransferStatus>(output, config);
    push_decl::<AttachmentTransferOutcome>(output, config);
    push_decl::<AttachmentTransferParams>(output, config);
    push_decl::<AttachmentTransferResult>(output, config);
    push_decl::<AttachmentRevealParams>(output, config);
    push_decl::<AttachmentRevealResult>(output, config);
    push_decl::<AttachmentRevealSentParams>(output, config);
    push_decl::<AttachmentRevealSentResult>(output, config);
    push_decl::<PreSendAttachment>(output, config);
    push_decl::<EmbeddedAttachmentCandidate>(output, config);
    push_decl::<AttachmentCandidateError>(output, config);
    push_decl::<AttachmentCandidateErrorCode>(output, config);

    push_decl::<PermissionRequestParams>(output, config);
    push_decl::<PendingRequestResolveParams>(output, config);
    push_decl::<PendingRequestResolution>(output, config);
    push_decl::<PendingRequestResolveResult>(output, config);
    push_decl::<PermissionToolCallRef>(output, config);
    push_decl::<PermissionRequestOption>(output, config);
    push_decl::<PermissionRequestOptionKind>(output, config);
    push_decl::<QuestionRequestParams>(output, config);
    push_decl::<QuestionField>(output, config);
    push_decl::<QuestionStringFormat>(output, config);
    push_decl::<QuestionOption>(output, config);
    push_decl::<QuestionRequestResponse>(output, config);
    push_decl::<QuestionValue>(output, config);
    push_decl::<SecretReadParams>(output, config);
    push_decl::<SecretReadResponse>(output, config);
    push_decl::<ShellAuthTerminalParams>(output, config);
    push_decl::<ShellAuthTerminalResponse>(output, config);
    push_decl::<ShellOpenExternalParams>(output, config);
    push_decl::<ShellOpenExternalResponse>(output, config);
    push_decl::<ShellShowNotificationParams>(output, config);
    push_decl::<ShellNotificationLevel>(output, config);
    push_decl::<ShellNotificationAction>(output, config);
    push_decl::<ShellShowNotificationResponse>(output, config);
    push_decl::<ShellRevealFileParams>(output, config);
    push_decl::<ShellRevealFileResponse>(output, config);
    push_decl::<ShellResolveFileRevealParams>(output, config);
    push_decl::<ShellResolveFileRevealResult>(output, config);

    push_decl::<TaskAcquireParams>(output, config);
    push_decl::<TaskAcquireResult>(output, config);
    push_decl::<TaskAcquireInWorktreeParams>(output, config);
    push_decl::<TaskAcquireInWorktreeResult>(output, config);
    push_decl::<TaskSearchFilesParams>(output, config);
    push_decl::<TaskSearchFilesResult>(output, config);
    push_decl::<WorkspaceFileSearchState>(output, config);
    push_decl::<TaskAdoptNativeSessionParams>(output, config);
    push_decl::<TaskAdoptNativeSessionResult>(output, config);
    push_decl::<TaskSendParams>(output, config);
    push_decl::<TaskQueueSendSelection>(output, config);
    push_decl::<ComposerMessage>(output, config);
    push_decl::<ComposerImage>(output, config);
    push_decl::<TaskSendResult>(output, config);
    push_decl::<TaskQueueAppendParams>(output, config);
    push_decl::<TaskQueueAppendResult>(output, config);
    push_decl::<TaskQueueRemoveParams>(output, config);
    push_decl::<TaskQueueRemoveResult>(output, config);
    push_decl::<TaskQueueTakeParams>(output, config);
    push_decl::<TaskQueueTakeResult>(output, config);
    push_decl::<TakenQueuedMessage>(output, config);
    push_decl::<crate::task::TaskQueueResumeParams>(output, config);
    push_decl::<crate::task::TaskQueueResumeResult>(output, config);
    push_decl::<TaskQueueMoveParams>(output, config);
    push_decl::<TaskQueueMoveResult>(output, config);
    push_decl::<TaskResolveConfigPreferencesParams>(output, config);
    push_decl::<TaskResolveConfigPreferencesResult>(output, config);
    push_decl::<ConfigPreferencesResolution>(output, config);
    push_decl::<AgentConfigPreferencesSnapshot>(output, config);
    push_decl::<AgentConfigPreferencesState>(output, config);
    push_decl::<TaskSetConfigOptionParams>(output, config);
    push_decl::<TaskSetConfigOptionResult>(output, config);
    push_decl::<TaskSetPermissionPolicyParams>(output, config);
    push_decl::<TaskSetPermissionPolicyResult>(output, config);
    push_decl::<TaskSetTitleParams>(output, config);
    push_decl::<TaskTitleSelection>(output, config);
    push_decl::<TaskSetTitleResult>(output, config);
    push_decl::<TaskSetPinnedParams>(output, config);
    push_decl::<TaskSetPinnedResult>(output, config);
    push_decl::<TaskClosePlanParams>(output, config);
    push_decl::<TaskClosePlanResult>(output, config);
    push_decl::<TaskToolImagePreviewParams>(output, config);
    push_decl::<TaskToolImagePreviewResult>(output, config);
    push_decl::<TaskAudioParams>(output, config);
    push_decl::<TaskAudioResult>(output, config);
    push_decl::<TaskImageParams>(output, config);
    push_decl::<TaskImageResult>(output, config);
    push_decl::<TaskImageVariant>(output, config);
    push_decl::<ProjectFilesParams>(output, config);
    push_decl::<ProjectFilesResult>(output, config);
    push_decl::<ProjectChangeBase>(output, config);
    push_decl::<ProjectFileEntry>(output, config);
    push_decl::<ProjectFileDiff>(output, config);
    push_decl::<ProjectDiffHunk>(output, config);
    push_decl::<ProjectDiffLine>(output, config);
    push_decl::<FileReferencesParams>(output, config);
    push_decl::<FileReferencesResult>(output, config);
    push_decl::<FileReferenceResolution>(output, config);
    push_decl::<FileReferenceMatch>(output, config);
    push_decl::<FileViewerOpenParams>(output, config);
    push_decl::<FileViewerOpenFromHandleParams>(output, config);
    push_decl::<FileViewerRefreshParams>(output, config);
    push_decl::<FileViewerReleaseParams>(output, config);
    push_decl::<FileViewerReleaseResult>(output, config);
    push_decl::<FileViewerSnapshot>(output, config);
    push_decl::<FileViewerKind>(output, config);
    push_decl::<FileViewerError>(output, config);
    push_decl::<ToolImagePreview>(output, config);
    push_decl::<TaskCancelParams>(output, config);
    push_decl::<TaskCancelResult>(output, config);
    push_decl::<TaskStopBackgroundCommandParams>(output, config);
    push_decl::<TaskStopBackgroundCommandResult>(output, config);
    push_decl::<TaskStopSubagentParams>(output, config);
    push_decl::<TaskStopSubagentResult>(output, config);
    push_decl::<TaskChatPageParams>(output, config);
    push_decl::<TaskChatPageResult>(output, config);
    push_decl::<ComposerHistoryScope>(output, config);
    push_decl::<ComposerHistoryParams>(output, config);
    push_decl::<ComposerHistoryEntry>(output, config);
    push_decl::<ComposerHistoryResult>(output, config);
    push_decl::<ToolDetailSnapshot>(output, config);
    push_decl::<TerminalOutputSnapshot>(output, config);
    push_decl::<ActivityToolLocation>(output, config);
    push_decl::<ActivityToolContent>(output, config);
    push_decl::<ActivityToolInput>(output, config);
    push_decl::<ActivityToolOutput>(output, config);
    push_decl::<ActivityToolField>(output, config);
    push_decl::<ActivityToolValue>(output, config);
    push_decl::<TaskOpenParams>(output, config);
    push_decl::<TaskOpenResult>(output, config);
    push_decl::<TaskReloadNativeSessionParams>(output, config);
    push_decl::<TaskReloadNativeSessionResult>(output, config);
    push_decl::<TaskVisitIntent>(output, config);
    push_decl::<TaskVisitParams>(output, config);
    push_decl::<TaskVisitResult>(output, config);
    push_decl::<TaskMarkReadParams>(output, config);
    push_decl::<TaskMarkReadResult>(output, config);
    push_decl::<TaskListParams>(output, config);
    push_decl::<TaskListResult>(output, config);
    push_decl::<TaskListLifecycle>(output, config);
    push_decl::<TaskNavigationSection>(output, config);
    push_decl::<TaskNavigationRefreshParams>(output, config);
    push_decl::<TaskNavigationRefreshResult>(output, config);
    push_decl::<TaskNavigationSearchParams>(output, config);
    push_decl::<TaskNavigationSearchResult>(output, config);
    push_decl::<TaskNavigationSearchHit>(output, config);
    push_decl::<SearchSnippet>(output, config);
    push_decl::<NativeSessionArchiveParams>(output, config);
    push_decl::<NativeSessionArchiveResult>(output, config);
    push_decl::<NativeSessionSetTitleParams>(output, config);
    push_decl::<NativeSessionSetTitleResult>(output, config);
    push_decl::<NativeSessionSetPinnedParams>(output, config);
    push_decl::<NativeSessionSetPinnedResult>(output, config);
    push_decl::<NativeSessionRestoreParams>(output, config);
    push_decl::<NativeSessionRestoreResult>(output, config);
    push_decl::<NativeSessionDeleteTarget>(output, config);
    push_decl::<NativeSessionDeleteConfirmation>(output, config);
    push_decl::<NativeSessionDeleteParams>(output, config);
    push_decl::<NativeSessionDeleteResult>(output, config);
    push_decl::<NativeSessionForkSource>(output, config);
    push_decl::<NativeSessionForkParams>(output, config);
    push_decl::<NativeSessionForkResult>(output, config);
    push_decl::<TaskReleaseParams>(output, config);
    push_decl::<TaskReleaseResult>(output, config);
    push_decl::<TaskArchiveParams>(output, config);
    push_decl::<TaskArchiveResult>(output, config);
    push_decl::<TaskArchiveOlderParams>(output, config);
    push_decl::<TaskArchiveOlderCutoff>(output, config);
    push_decl::<TaskArchiveOlderProtectedNativeSession>(output, config);
    push_decl::<TaskArchiveOlderProtectedReason>(output, config);
    push_decl::<TaskArchiveOlderProtectedTask>(output, config);
    push_decl::<TaskArchiveOlderResult>(output, config);
    push_decl::<TaskRestoreParams>(output, config);
    push_decl::<TaskRestoreResult>(output, config);
    push_decl::<TaskLifecycleChanged>(output, config);
    push_decl::<SupportRecoverStuckSessionsParams>(output, config);
    push_decl::<SupportRecoverStuckSessionsResult>(output, config);

    push_decl::<AppServerEvent>(output, config);
    push_decl::<AppServerEventPayload>(output, config);
    push_decl::<ToolDetailDelta>(output, config);
    push_decl::<TaskChanges>(output, config);
    push_decl::<TaskChatChange>(output, config);

    push_decl::<ClientSnapshot>(output, config);
    push_decl::<crate::global_state::GlobalState>(output, config);
    push_decl::<crate::global_state::GlobalStateChanges>(output, config);
    push_decl::<crate::global_state::SyncNotification>(output, config);
    push_decl::<ServerSnapshot>(output, config);
    push_decl::<ProtocolVersion>(output, config);
    push_decl::<ServerCapabilities>(output, config);
    push_decl::<StateRootSnapshot>(output, config);
    push_decl::<ClientSnapshotScope>(output, config);
    push_decl::<NewTaskDefaultsSnapshot>(output, config);
    push_decl::<ProjectCollectionSnapshot>(output, config);
    push_decl::<ProjectSummary>(output, config);
    push_decl::<AgentCollectionSnapshot>(output, config);
    push_decl::<AgentSummary>(output, config);
    push_decl::<AgentStatus>(output, config);
    push_decl::<AgentSetupReason>(output, config);
    push_decl::<AgentSignInFlow>(output, config);
    push_decl::<AgentSignInPhase>(output, config);
    push_decl::<AgentCapabilities>(output, config);
    push_decl::<AgentIntegrationUpdate>(output, config);
    push_decl::<AgentAccountLimits>(output, config);
    push_decl::<AgentAccountLimitWindow>(output, config);
    push_decl::<AgentAccountLimitWindowKind>(output, config);
    push_decl::<AgentAccountLimitStatus>(output, config);
    for_navigation_decls(output, config);
    push_decl::<TaskNavigationEntry>(output, config);
    push_decl::<NativeSessionSummary>(output, config);
    push_decl::<NativeSessionReference>(output, config);
    push_decl::<TaskSummary>(output, config);
    push_decl::<TaskAttentionEvent>(output, config);
    push_decl::<TaskAttentionReason>(output, config);
    push_decl::<TaskTitle>(output, config);
    push_decl::<TaskTitleSource>(output, config);
    push_decl::<TaskStatus>(output, config);
    push_decl::<TaskLifecycle>(output, config);
    push_decl::<TaskPermissionPolicy>(output, config);
    push_decl::<BackgroundCommandSnapshot>(output, config);
    push_decl::<TaskSnapshot>(output, config);
    push_decl::<TaskMessageQueueSnapshot>(output, config);
    push_decl::<TaskMessageQueuePauseSnapshot>(output, config);
    push_decl::<QueuedMessageSnapshot>(output, config);
    push_decl::<QueuedMessageAttachmentSnapshot>(output, config);
    push_decl::<AgentPlanSnapshot>(output, config);
    push_decl::<AgentPlanEntrySnapshot>(output, config);
    push_decl::<AgentPlanPrioritySnapshot>(output, config);
    push_decl::<AgentPlanStatusSnapshot>(output, config);
    push_decl::<TaskInputCapabilities>(output, config);
    push_decl::<TaskContextUsage>(output, config);
    push_decl::<TaskUsageCost>(output, config);
    push_decl::<TaskTurnUsage>(output, config);
    push_decl::<TaskHistorySyncSnapshot>(output, config);
    push_decl::<TaskPreparationSnapshot>(output, config);
    push_decl::<TaskPreparationStep>(output, config);
    push_decl::<TaskPreparationStepKind>(output, config);
    push_decl::<TaskPreparationStepStatus>(output, config);
    push_decl::<TaskSetupBlocker>(output, config);
    push_decl::<TaskSetupBlockerKind>(output, config);
    push_decl::<TaskPreparationAction>(output, config);
    push_decl::<TaskAgentConfigSnapshot>(output, config);
    push_decl::<AgentConfigOptionSnapshot>(output, config);
    push_decl::<AgentConfigOptionKind>(output, config);
    push_decl::<AgentConfigOptionCurrentValue>(output, config);
    push_decl::<AgentConfigOptionValueSnapshot>(output, config);
    push_decl::<PendingAgentConfigChange>(output, config);
    push_decl::<TaskAgentCommandsSnapshot>(output, config);
    push_decl::<AgentSlashCommandSnapshot>(output, config);
    push_decl::<AgentSlashCommandInputSnapshot>(output, config);
    push_decl::<LiveSessionDataState>(output, config);
    push_decl::<TaskSendCapabilitySnapshot>(output, config);
    push_decl::<TaskSendCapabilityState>(output, config);
    push_decl::<TaskSendBlocker>(output, config);
    push_decl::<TaskSendBlockerKind>(output, config);
    push_decl::<ChatSnapshot>(output, config);
    push_decl::<AgentMessagePhase>(output, config);
    push_decl::<ChatItem>(output, config);
    push_decl::<ChatRole>(output, config);
    push_decl::<ChatItemStatus>(output, config);
    push_decl::<ChatItemTiming>(output, config);
    push_decl::<TimeSpanSnapshot>(output, config);
    push_decl::<CompactionStatusSnapshot>(output, config);
    push_decl::<MessagePart>(output, config);
    push_decl::<QuestionMessageState>(output, config);
    push_decl::<QuestionMessageAction>(output, config);
    push_decl::<ActivityStatus>(output, config);
    push_decl::<BackgroundCommandOutcome>(output, config);
    push_decl::<ActivityStepSnapshot>(output, config);
    push_decl::<SubagentActivitySnapshot>(output, config);
    push_decl::<ToolPresentationSnapshot>(output, config);
    push_decl::<ToolPresentationActionSnapshot>(output, config);
    push_decl::<ToolSearchTargetSnapshot>(output, config);
    push_decl::<ToolPermissionOutcomeSnapshot>(output, config);
    push_decl::<ToolPermissionDecisionSnapshot>(output, config);
    push_decl::<AttachmentSnapshot>(output, config);
    push_decl::<AttachmentKind>(output, config);
    push_decl::<ImageDimensions>(output, config);
    push_decl::<RecoverySnapshot>(output, config);
    push_decl::<RecoveryAction>(output, config);
    push_decl::<SettingsSnapshot>(output, config);
    push_decl::<PendingRequestSnapshot>(output, config);
    push_decl::<PendingRequestScope>(output, config);
    push_decl::<PendingRequestKind>(output, config);
}

fn push_decl<T: TS + 'static>(output: &mut String, config: &Config) {
    output.push_str("export ");
    output.push_str(&T::decl(config));
    output.push_str("\n\n");
}

fn for_navigation_decls(output: &mut String, config: &Config) {
    push_decl::<NavigationRowRef>(output, config);
    push_decl::<NavigationHistoryLimit>(output, config);
    push_decl::<NavigationViewParams>(output, config);
    push_decl::<NavigationSubscribeResult>(output, config);
    push_decl::<NavigationUpdateResult>(output, config);
    push_decl::<NavigationUnsubscribeParams>(output, config);
    push_decl::<NavigationUnsubscribeResult>(output, config);
    push_decl::<NavigationDiscovery>(output, config);
    push_decl::<NavigationRow>(output, config);
    push_decl::<NavigationGroupFrame>(output, config);
    push_decl::<NavigationFrame>(output, config);
}
