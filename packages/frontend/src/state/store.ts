import type { ConnectionProblem } from "../services/connectionProblem";
import type {
  AgentListedSession,
  AgentSettingsRecord,
  ChatMessage,
  ConfigOptionsCatalog,
  McpServerSettingsRecord,
  RuntimeSettingsResult,
  SettingsProjectionAvailability,
  SettingsTabId,
  SkillSettingsRecord,
  AgentPlan,
  TaskSnapshot,
  TaskSummary,
  ActivityToolDetails,
} from "@openaide/app-shell-contracts";
import type { ChatWindow } from "./chatPageMerge";
import {
  defaultSelection,
  type ComposerAttachment,
  type ComposerSelection,
  type ProjectOption,
  type WorkspaceRoot,
} from "./composerOptions";
import type { DeviceCollectionSnapshot, MessageId, TerminalCollectionSnapshot, WorktreeRepositorySnapshot } from "@openaide/app-server-client";

export type PendingComposerSend = {
  prompt: string;
  context: ComposerAttachment[];
  state: "sending";
};

/** One row of a Navigation group: App Server's window and order, exactly as sent. */
export type NavigationRowState =
  | { kind: "task"; task: TaskSummary; live: boolean }
  | { kind: "session"; session: AgentListedSession; live: boolean };

/** One Project's rows in a Navigation view, in the server's order, with the server's counts. */
export type NavigationGroupState = {
  projectId: string;
  label: string;
  rows: NavigationRowState[];
  /** Rows the Project has in this section after the membership filters. */
  total: number;
  /** Rows the server's window leaves out. */
  hidden: number;
  /** The Project's Agent sessions have not been read yet. */
  undiscovered: boolean;
  discovery: "settled" | "loading" | "failed";
};

export type NativeSessionsState = {
  items: AgentListedSession[];
  /** The view's groups in the server's order; the Sidebar renders these without sorting. */
  groups: NavigationGroupState[];
  /** New Task picker order for Projects with user Sends, independent of Sidebar order. */
  recentProjectIds?: string[];
  loading: boolean;
  loaded: boolean;
  nextCursor?: string;
  error?: string;
  adoptionError?: {
    sessionId: string;
    kind?: "conflict" | "notFound";
    message: string;
    recoverable?: boolean;
  };
  recoveryKind?: "nodeJsRequired" | "authRequired" | "setupRequired" | "launchFailed";
  recoveryAgentId?: string;
  recoveryAgentLabel?: string;
  adoptingSessionId?: string;
};

export type NativeSessionMutationState = {
  action: "archive" | "restore" | "fork";
  state: "pending" | "created" | "failed" | "unknown";
  error?: string;
};

export function nativeSessionMutationKey(agentId: string, sessionId: string) {
  return `${agentId}\u0000${sessionId}`;
}

export function taskForkMutationKey(taskId: string) {
  return `task:${taskId}`;
}

export type NewTaskState = {
  prompt: string;
  question: string;
  submitting: boolean;
  context: ComposerAttachment[];
  /**
   * Row order chosen by the user. The New Task draft spans this state and the
   * Prepared Task's input, so the order lives beside them instead of in either list.
   */
  contextOrder?: string[];
  pending?: {
    prompt: string;
    context: ComposerAttachment[];
    configOptions?: ConfigOptionsCatalog;
  };
  selection: ComposerSelection;
  /** Allows authoritative initialization to replace only the shell's automatic workspace seed. */
  workspaceRootsSeededProject?: boolean;
  configOptions?: ConfigOptionsCatalog;
  configOptionsLoading?: boolean;
  configOptionsError?: string;
  nativeSessions: NativeSessionsState;
  error?: string;
  /** True only when the error followed an accepted first-send attempt. */
  errorRetryable?: boolean;
};

export type TaskComposerInput = {
  prompt: string;
  context: ComposerAttachment[];
  /** Changes only when task/send accepts this Task's exact pending attempt. */
  acceptedUserMessageId?: MessageId;
  /** Changes only when task/queueAppend accepts this Task's exact pending attempt. */
  acceptedQueueRevision?: number;
  error?: string;
  configError?: {
    mutationId: string;
    message: string;
    catalogKey?: string;
  };
  pending?: PendingComposerSend;
  queueTake?: {
    item: import("@openaide/app-shell-contracts").QueuedMessage;
    index: number;
  } & ({ stage: "pending" } | {
    stage: "collapsing";
    /** Queue extraction already transferred these resources into the local draft. */
    context: ComposerAttachment[];
  });
  /** Refocuses Composer after one queued item becomes the ordinary draft. */
  acceptedQueueTakeId?: string;
};

/** A message row and its top relative to the Chat viewport, in pixels. */
export type TaskChatReadingAnchor = {
  key: string;
  viewportOffset: number;
};

export type TaskChatScrollState = {
  ownership: "following" | "reading";
  /**
   * The reader's first visible message. Restore prefers it: a rebuilt Chat
   * holds estimated row heights, so `scrollTop` alone can land on another
   * message. `scrollTop` remains the fallback when that row is gone.
   */
  readingAnchor?: TaskChatReadingAnchor;
  scrollTop: number;
};

export type LiveTextPresentationSignal = {
  messageId: string;
  eventToken: string;
};

export type TaskLiveTextPresentation = {
  agent?: LiveTextPresentationSignal;
  thought?: LiveTextPresentationSignal;
};

export type ChatPageState = {
  olderItems: ChatMessage[];
  hasBefore: boolean;
  startCursor?: string;
  /** Monotonic identity of the latest earlier-page request for this Task. */
  requestGeneration?: number;
  pending?: boolean;
  error?: string;
};

/**
 * Where a Chat's presentation state is keyed: the Task id for its Main Agent Chat, and the
 * Task id with the Subagent id for a Subagent's Chat. One key shape lets paging and live-text
 * state serve both Chats.
 */
export function chatKey(taskId: string, subagentId?: string) {
  return subagentId ? `${taskId}\u0000${subagentId}` : taskId;
}

/**
 * A Subagent's Chat as the App Server last sent it. Absent until the first baseline; the
 * Frontend only keeps it while the Subagent is open (ADR-0043), so closing drops it.
 */
export type SubagentChatState = {
  /** The live tail; older rows loaded by paging are in `chatPages` under the same key. */
  window?: ChatWindow;
  availability?: "available" | "waitingForActivity" | "unavailable";
  plan?: AgentPlan;
  /** Why the subscription's baseline failed; cleared by the next baseline. */
  error?: string;
};

export type SettingsState = {
  activeTab: SettingsTabId;
  availableTabs?: SettingsTabId[];
  loading: boolean;
  runtimeSettings?: RuntimeSettingsResult;
  agentDetails?: AgentSettingsRecord[];
  agentDetailsGeneratedAt?: string;
  /** Trusted Remote Devices and remote-access state, replicated from the Devices subscription. */
  devices?: DeviceCollectionSnapshot;
  mcpServers?: McpServerSettingsRecord[];
  mcpServersAvailability?: SettingsProjectionAvailability;
  mcpServersGeneratedAt?: string;
  mcpServersLoading?: boolean;
  mcpServersError?: string;
  skills?: SkillSettingsRecord[];
  skillsAvailability?: SettingsProjectionAvailability;
  skillsGeneratedAt?: string;
  skillsLoading?: boolean;
  skillsError?: string;
  error?: string;
  /** The section whose action failed, read only with `error`. Failures that concern all of Settings have none. */
  errorTab?: SettingsTabId;
  savedAgentId?: string;
  deletedAgentId?: string;
};

export type ToolDetailState = {
  loading: boolean;
  details?: ActivityToolDetails;
  error?: string;
};

export function toolDetailCacheKey(taskId: string, artifactId: string) {
  return `${taskId}\u0000${artifactId}`;
}

export type TaskOpenError = {
  taskId: string;
  kind: "conflict" | "notFound" | "failed";
  message: string;
};

export type AppState = {
  appServerError?: string;
  /** Why `appServerError` happened, when the failure was classified; see connectionProblem.ts. */
  appServerProblem?: ConnectionProblem;
  appServerReplicaEpoch: number;
  appServerStateRootId?: string;
  tasks: TaskSummary[];
  taskLists: {
    open?: TaskSummary[];
    archived?: TaskSummary[];
  };
  archivedNativeSessions: NativeSessionsState;
  nativeSessionMutations: Record<string, NativeSessionMutationState>;
  /**
   * History limits the user changed per Project ("Show more" raises one, collapsing sets 0).
   * Ephemeral presentation: App Server applies them to the Navigation view and reports the rows.
   */
  navigationHistoryLimits: Record<string, number>;
  taskListError?: string;
  activeTaskId?: string;
  snapshot?: TaskSnapshot;
  taskSnapshots: Record<string, TaskSnapshot>;
  taskSnapshotReplicaEpochs: Record<string, number>;
  taskChatScrollStates: Record<string, TaskChatScrollState>;
  taskLiveTextPresentation: Record<string, TaskLiveTextPresentation>;
  taskOpenError?: TaskOpenError;
  permissionResponses: Record<string, { responding: boolean; error?: string }>;
  questionResponses: Record<string, { responding: boolean; error?: string }>;
  searchQuery: string;
  showArchived: boolean;
  projects: ProjectOption[];
  worktreeRepositories: Record<string, WorktreeRepositorySnapshot>;
  /** The App Server process's Terminals (ADR-0071); absent until its baseline arrives. */
  terminals?: TerminalCollectionSnapshot;
  workspaceRoots: WorkspaceRoot[];
  workspaceRootsLoaded: boolean;
  taskInputs: Record<string, TaskComposerInput>;
  /** Earlier-page state by `chatKey`: Task id for the Main Agent Chat, Task and Subagent for a Subagent's. */
  chatPages: Record<string, ChatPageState>;
  /** Open Subagent Chats by `chatKey`. */
  subagentChats: Record<string, SubagentChatState>;
  toolDetails: Record<string, ToolDetailState>;
  settings: SettingsState;
  newTask: NewTaskState;
};

export const welcomeQuestions = [
  "What should the agent do?",
  "What needs to change?",
  "What should be fixed?",
  "What should be checked?",
  "Where should the agent start?",
];

export function createInitialState(): AppState {
  return {
    appServerReplicaEpoch: 0,
    tasks: [],
    taskLists: {},
    archivedNativeSessions: {
      items: [],
      groups: [],
      loading: false,
      loaded: false,
    },
    nativeSessionMutations: {},
    navigationHistoryLimits: {},
    taskSnapshots: {},
    taskSnapshotReplicaEpochs: {},
    taskChatScrollStates: {},
    taskLiveTextPresentation: {},
    permissionResponses: {},
    questionResponses: {},
    searchQuery: "",
    showArchived: false,
    projects: [],
    worktreeRepositories: {},
    workspaceRoots: [],
    workspaceRootsLoaded: false,
    taskInputs: {},
    chatPages: {},
    subagentChats: {},
    toolDetails: {},
    settings: {
      activeTab: "general",
      loading: false,
    },
    newTask: {
      prompt: "",
      question: pickQuestion(),
      submitting: false,
      context: [],
      selection: defaultSelection(),
      nativeSessions: {
        items: [],
        groups: [],
        loading: false,
        loaded: false,
      },
    },
  };
}

export function pickQuestion(previous?: string) {
  let next = welcomeQuestions[Math.floor(Math.random() * welcomeQuestions.length)];
  if (welcomeQuestions.length > 1) {
    while (next === previous) {
      next = welcomeQuestions[Math.floor(Math.random() * welcomeQuestions.length)];
    }
  }
  return next;
}
