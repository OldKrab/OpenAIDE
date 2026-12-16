import type { Dispatch } from "react";
import type {
  AgentListedSession,
  AppPreferencesRecord,
  CustomAgentCreateParams,
  CustomAgentMetadataUpdateParams,
  CustomAgentReplaceParams,
  ConfigOptionCurrentValue,
  ElicitationResponse,
  SkillSettingsDetails,
  SettingsTabId,
} from "@openaide/app-shell-contracts";
import type { AppAction, SnapshotIntent } from "../state/appReducer";
import type { AgentDisableOutcome } from "../intents/agentSettingsIntents";
import type { AgentOption, ComposerAttachment } from "../state/composerOptions";
import type { AppState } from "../state/store";
import type { ToolDetailUnavailableEvent } from "./toolDetailTelemetry";
import type {
  AttachmentListDirectoryResult,
  ClientInstanceId,
  FileBrowserEntryId,
  FileBrowserRoot,
  FileBrowserRootId,
  AppServerSession,
  McpServerDefinition,
  TaskSnapshot as ProtocolTaskSnapshot,
  TaskId,
  SubagentId,
  TaskSearchFilesResult,
  ToolImagePreview,
  WorkspaceBrowserRoot,
  WorkspaceListDirectoryResult,
} from "@openaide/app-server-client";
import type { McpServerSaveInput } from "../intents/mcpSettingsIntents";
import type { RemoteDeviceIntents } from "../intents/remoteDeviceIntents";
import type { ComposerAttachmentResourceOwner } from "../services/attachmentResources";
import type { NewTaskController, NewTaskLease } from "./newTaskController";
import type { ChatImageLoader } from "./StoredChatImage";
import type { AsyncOperationOwner } from "../state/asyncOperationOwner";

export type AppControllerCallbacks = {
  navigation: NavigationCallbacks;
  newTask: NewTaskCallbacks;
  settings: SettingsCallbacks;
  task: TaskCallbacks;
};

export type NavigationCallbacks = {
  deleteSession: import("../intents/sessionDeletionIntent").DeleteSessionAction;
  archiveNativeSession: (session: AgentListedSession) => void;
  archiveTask: (taskId: string) => void;
  archiveOlderTasks: (
    cutoff: import("@openaide/app-server-client").TaskArchiveOlderCutoff,
    preview: boolean,
  ) => Promise<import("@openaide/app-server-client").TaskArchiveOlderResult>;
  forkNativeSession: (session: AgentListedSession) => void;
  forkTask: (taskId: string) => void;
  changeSearch: (query: string) => void;
  refreshNavigation: () => void;
  /** Sets a Project's Navigation history limit, or clears it with `undefined`. */
  setProjectHistoryLimit: (projectId: string, historyLimit: number | undefined) => void;
  searchNavigation: (text: string) => Promise<import("@openaide/app-server-client").TaskNavigationSearchResult>;
  openNativeSession: (session: AgentListedSession) => void;
  openNewTask: (projectId?: string, restore?: boolean) => void;
  openSettings: (agentId?: string, returnToNewTask?: boolean, projectId?: string, settingsTab?: SettingsTabId, settingsIntent?: import("@openaide/app-shell-contracts").SettingsIntent) => void;
  openTask: (taskId: string, restore?: boolean) => void;
  retryAgent: (agentId: string) => Promise<boolean>;
  restoreNativeSession: (session: AgentListedSession) => void;
  setNativeSessionPinned: (session: AgentListedSession, pinned: boolean) => Promise<void>;
  setNativeSessionTitle: (session: AgentListedSession, title: string) => Promise<void>;
  setTaskPinned: (taskId: string, pinned: boolean) => Promise<void>;
  setTaskTitle: (
    taskId: string,
    title: { kind: "user"; value: string } | { kind: "automatic" },
  ) => Promise<void>;
  restoreTask: (taskId: string) => void;
  toggleArchived: () => void;
};

export type SettingsCallbacks = {
  authenticateAgent: (agentId: string, methodId: string, values?: Record<string, string>) => Promise<boolean>;
  cancelAgentAuthentication: (agentId: string) => Promise<void>;
  checkAgentUpdates?: (agentId: string) => Promise<void>;
  logoutAgent: (agentId: string) => Promise<boolean>;
  createCustomAgent: (payload: CustomAgentCreateParams) => void;
  deleteCustomAgent: (agentId: string) => void;
  deleteMcpServer: (server: McpServerDefinition) => void;
  devices: RemoteDeviceIntents;
  dismissError?: () => void;
  /** Recovery-surface disable; its banner renders the confirmation for interrupting running work. */
  disableRecoveredAgent: (
    agentId: string,
    acceptedActiveWorkInterruption?: boolean,
  ) => Promise<AgentDisableOutcome>;
  getMcpServerDetails: (id: string) => Promise<McpServerDefinition>;
  getSkillDetails: (id: string) => Promise<SkillSettingsDetails>;
  replaceCustomAgent: (payload: CustomAgentReplaceParams) => void;
  refreshSettings: () => void;
  saveMcpServer: (input: McpServerSaveInput) => void;
  resetTaskHistory: () => Promise<void>;
  selectSettingsTab: (tab: SettingsTabId) => void;
  setAcpTrace: (enabled: boolean) => void;
  setAgentEnabled: (
    agentId: string,
    enabled: boolean,
    acceptedActiveWorkInterruption?: boolean,
  ) => Promise<AgentDisableOutcome>;
  setMcpServerEnabled: (id: string, enabled: boolean) => void;
  setComposerSubmitShortcut: (shortcut: AppPreferencesRecord["composer_submit_shortcut"]) => void;
  updateCustomAgentMetadata: (
    payload: CustomAgentMetadataUpdateParams,
    acceptedActiveWorkInterruption?: boolean,
  ) => Promise<AgentDisableOutcome>;
};

export type NewTaskCallbacks = {
  resolveConfigPreferences?: (action: "retry" | "useCurrentSettings") => Promise<void>;
  cancel: () => void;
  fileBrowser?: TaskFileBrowserCallbacks;
  loadComposerHistory?: () => Promise<string[]>;
  /** Records the complete row order of the merged New Task draft. */
  orderAttachments: (order: string[]) => void;
  removeAttachment: (attachmentId: string) => void;
  selectConfigOption: (configId: string, value: ConfigOptionCurrentValue) => void;
  submit: (draft?: NewTaskDraftInput) => void;
  workspaceBrowser?: WorkspaceBrowserCallbacks;
};

export type NewTaskDraftInput = {
  prompt: string;
  context: ComposerAttachment[];
};

export type TaskCallbacks = {
  addToQueue: (notBefore?: string) => void;
  resumeQueue?: () => Promise<void>;
  cancel: () => void;
  stopBackgroundCommand?: (commandId: string) => void;
  /** Resolves whether App Server accepted the stop request. */
  stopSubagent?: (subagentId: SubagentId) => Promise<boolean>;
  closePlan?: () => Promise<void>;
  fileBrowser?: TaskFileBrowserCallbacks;
  /** Starts one earlier-page request, for a Subagent's Chat when `subagentId` is given, and returns its viewport/reducer generation. */
  loadChatPage: (beforeCursor: string, subagentId?: string) => number | undefined;
  /**
   * Keeps one Subagent's Chat current in the app store until the Subagent is closed; the
   * returned function stops it and drops the Chat's state.
   */
  subscribeSubagentChat: (subagentId: string) => () => void;
  /** Logs that an expanded Tool step had neither an artifact nor inline output to show. */
  reportToolDetailUnavailable: (event: ToolDetailUnavailableEvent) => void;
  loadComposerHistory?: () => Promise<string[]>;
  /** Keeps full Tool details current until the disclosure closes or unmounts. */
  subscribeToolDetail: (artifactId: string) => () => void;
  /** Lazily loads a validated workspace image without exposing a caller-selected path. */
  loadToolImagePreview: (artifactId: string) => Promise<ToolImagePreview | undefined>;
  /** Reads one copy of a stored Chat image of a Task (ADR-0084); rejects when it cannot be loaded. */
  loadChatImage: ChatImageLoader;
  /** Reads and decodes one stored voice message of a Task (ADR-0090); rejects when it cannot be loaded. */
  loadChatAudio?: import("./ChatVoiceMessage").ChatAudioLoader;
  revealAttachment: (attachmentId: string) => Promise<void>;
  moveAttachment: (attachmentId: string, targetIndex: number) => void;
  removeAttachment: (attachmentId: string) => void;
  removeQueueMessage: (queuedMessageId: string) => Promise<void>;
  reloadNativeSession?: () => Promise<void>;
  takeQueueMessage: (queuedMessageId: string) => Promise<void>;
  moveQueueMessage: (queuedMessageId: string, targetIndex: number) => Promise<void>;
  sendQueueMessageNow: (queuedMessageId: string) => Promise<void>;
  respondToPermission: (
    requestId: string,
    optionId: string,
  ) => void;
  respondToQuestion: (requestId: string, response: ElicitationResponse) => void;
  sendPrompt: (prompt?: string) => void;
  setPermissionPolicy: (policy: import("@openaide/app-shell-contracts").TaskPermissionPolicy) => Promise<void>;
  selectConfigOption: (configId: string, value: ConfigOptionCurrentValue) => void;
  /** Same attached App Server session as other Task intents. */
  fileViewer?: Pick<AppServerSession, "request" | "supports">;
};

export type TaskFileBrowserCallbacks = {
  /** Logical Task/composer owner; callback objects may refresh while this stays stable. */
  ownerKey: string;
  attachEmbedded: (entryId: FileBrowserEntryId) => Promise<void>;
  attachFileReference: (entryId: FileBrowserEntryId) => Promise<void>;
  attachImage: (file: File, draft?: NewTaskDraftInput) => Promise<void>;
  attachmentMode?: "webUpload" | "nativePicker";
  /** Offers Take photo beside Attach images; see FrontendShell.photoCapture. */
  photoCapture?: true;
  attachFiles?: (
    files: File[],
    options: {
      onProgress: (progress: { loaded: number; total: number }) => void;
      signal: AbortSignal;
      maxFiles: number;
      /** `image` uploads Composer Images and `audio` a voice message (`webUpload` only); a native picker ignores it. */
      kind?: import("../services/fileUploadHttp").FileUploadKind;
      /** The recording an `audio` upload carries, so its draft row plays it (ADR-0090). */
      voice?: import("../state/voiceMessages").VoiceRecordingSummary;
    },
  ) => Promise<void>;
  /**
   * Records one metadata-only Composer lifecycle event, such as a voice recording, in the
   * App Shell's telemetry and the App Server log, keyed by the owning Task.
   */
  recordComposerEvent?: (event: string, fields: import("../intents/clientDiagnosticsIntents").ClientDiagnosticFields) => void;
  listDirectory: (rootId: FileBrowserRootId, directoryId?: FileBrowserEntryId) => Promise<AttachmentListDirectoryResult>;
  listRoots: () => Promise<FileBrowserRoot[]>;
  /** Searches the current Task Workspace and returns protocol-relative paths. */
  searchFiles: (query: string) => Promise<TaskSearchFilesResult>;
};

export type WorkspaceBrowserCallbacks = {
  /** Logical navigation owner for async listing settlement. */
  ownerKey: string;
  listDirectory: (path: string) => Promise<WorkspaceListDirectoryResult>;
  listRoots: () => Promise<WorkspaceBrowserRoot[]>;
  /** Creates one empty folder inside `parentPath` and resolves with its listing. */
  createDirectory?: (parentPath: string, name: string) => Promise<WorkspaceListDirectoryResult>;
};

export type SnapshotRequestIdFactory = (taskId?: string, intent?: SnapshotIntent) => number;

export type PendingNewTaskPreparationResult = {
  taskId: TaskId;
  task: ProtocolTaskSnapshot;
};

export type NewTaskStartAttempt = {
  cancelled: boolean;
  draft: NewTaskDraftInput;
  newTaskLease?: NewTaskLease;
  /** Defers cancellation until task/send has an authoritative outcome. */
  sendInFlight?: boolean;
  taskId?: TaskId;
};

export type AppCallbacksDependencies = {
  acceptTaskOpen?: (taskId: string, requestId: number | undefined, intent: SnapshotIntent) => boolean;
  attachmentResources?: ComposerAttachmentResourceOwner;
  backendConnection?: Partial<Pick<
    AppServerSession,
    "request" | "subscribeState" | "supports"
  >>;
  asyncOperations: AsyncOperationOwner;
  clientInstanceId: ClientInstanceId | string;
  createSnapshotRequestId: SnapshotRequestIdFactory;
  dispatch: Dispatch<AppAction>;
  newTaskStartAttempt: { current: NewTaskStartAttempt | undefined };
  pendingPreparedNewTask: (key: string) => Promise<PendingNewTaskPreparationResult> | undefined;
  newTaskController?: NewTaskController;
  setAgents?: (agents: AgentOption[]) => void;
  setPreferences: (preferences: AppPreferencesRecord) => void;
  state: AppState;
};
