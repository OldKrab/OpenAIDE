import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { CircleAlert, ListTodo } from "lucide-react";
import type {
  AppPreferencesRecord,
  ConfigOptionCurrentValue,
  ConfigOptionsCatalog,
  ElicitationResponse,
  TaskSnapshot,
  TaskSummary,
} from "@openaide/app-shell-contracts";
import type { AppServerSession, SubagentId, ToolImagePreview } from "@openaide/app-server-client";
import type {
  AppState,
  TaskChatScrollState,
  TaskComposerInput,
  TaskLiveTextPresentation,
} from "../state/store";
import { Composer } from "./Composer";
import { composerAttachmentReadiness, composerAvailability, composerCanSubmit } from "./composerAvailability";
import { TaskHeader } from "./TaskHeader";
import type { DesktopWindowCapability } from "../services/frontendShell";
import { scrollTopAfterPrependedContent } from "./TaskViewModel";
import {
  subagentChatStatus,
  taskBackgroundWork,
  taskTurnOpen,
  taskWorkingStatusLabel,
  workspaceLabel,
} from "./taskSurfaceHelpers";
import type { TaskFileBrowserCallbacks } from "./appControllerCallbackTypes";
import {
  permissionResponseForMessage,
  questionResponseForMessage,
  userMessageNavigationPreview,
} from "./taskChatPresentation";
import { useTaskChatScroll } from "./useTaskChatScroll";
import { configOptionsMutable, selectedModelLabel } from "../state/configOptionState";
import type { BackendConnectionState } from "./appControllerBackendLifecycle";
import type { AgentOption } from "../state/composerOptions";
import { AgentRecoveryPanel, taskAgentRecovery, type AgentRecoveryActions } from "./AgentRecovery";
import type { AgentIconLookup } from "./AgentIcon";
import { useReturnToMainHistory } from "./useReturnToMainHistory";
import { useHistoryUpdatedNotice } from "./useHistoryUpdatedNotice";
import { useTaskHistoryView, type OpenSubagentChat } from "./useTaskHistoryView";
import { chatKey } from "../state/store";
import { ToolDetailTelemetryProvider, type ToolDetailUnavailableEvent } from "./toolDetailTelemetry";
import { AgentFileOpenContext } from "./agentFileOpen";
import { FileReferenceResolverContext, fileReferenceResolverFor } from "./fileReferenceResolver";
import { ProjectFilesButton } from "./ProjectFilesButton";
import { TerminalButton } from "./terminals/TerminalButton";
import { ProjectFilesPanel } from "./ProjectFilesPanel";
import { recentToolPaths } from "./projectFilesModel";
import { useFileSearchShortcuts } from "./useFileSearchShortcuts";
import { useTaskProjectFiles } from "./useTaskProjectFiles";
import { ComposerWithContextUsage } from "./ContextUsageIndicator";
import { keepTextEntryFocusOnBlankTap } from "./mobileComposerBehavior";
import { AgentPlanView } from "./AgentPlan";
import { usePlanDrawerAnnouncement } from "./usePlanDrawerAnnouncement";
import { TaskMessageQueueView } from "./TaskMessageQueue";
import { buildTaskChatTimelineRows, TaskChatTimeline } from "./TaskChatTimeline";
import { useChatFoldTransition } from "./chatFoldTransition";
import { useChatMessageReveal } from "./useChatMessageReveal";
import { useCurrentCallback } from "./useCurrentCallback";
import { installTaskQueueOverlayClearance } from "./taskQueueOverlayClearance";
import { TaskSessionReloadNotice } from "./TaskSessionReloadNotice";
import { currentFrontendShell } from "../services/frontendShell";
import { useSubagentSessions } from "./useSubagentSessions";
import { SubagentInspectionBar } from "./SubagentInspectionBar";
import { SubagentNavigator } from "./SubagentNavigator";

export {
  scrollTopAfterPrependedContent,
} from "./TaskViewModel";
export {
  permissionResponseForMessage,
  questionResponseForMessage,
} from "./taskChatPresentation";
export { chatRowKey, formatElapsedDuration } from "./TaskChatTimeline";
export { TaskLoadingView } from "./TaskLoadingView";


export type TaskViewIntents = {
  changePrompt: (prompt: string) => void;
  dismissError?: () => void;
  refreshWorkspace: () => Promise<void>;
  recordScroll: (scrollState: TaskChatScrollState) => void;
  reportAttachmentError: (message?: string) => void;
};

export function TaskView({
  activeTask,
  agentIcons,
  agents,
  agentRecoveryActions,
  archived = false,
  backendConnectionState,
  subagentConnection,
  backendReady,
  taskMutationReady = backendReady,
  chatPageState,
  chatPages,
  desktopWindow,
  intents,
  onCancel,
  onStopBackgroundCommand,
  onStopSubagent,
  onClosePlan,
  onAddToQueue,
  fileBrowser,
  fileViewer: fileViewerConnection,
  headerActionsTarget,
  headerOverflowTarget,
  projectFiles,
  onLoadChatPage,
  onLoadComposerHistory,
  onLoadToolImagePreview,
  onManageWorktrees,
  onOpenProjectSettings,
  onSubscribeSubagentChat,
  onToolDetailUnavailable,
  onSubscribeToolDetail,
  onPermissionRespond,
  onQuestionRespond,
  onReconnectProject,
  onRetryConnection,
  onRetryConfigOptions,
  onRevealAttachment,
  onMoveAttachment,
  onRemoveAttachment,
  onRemoveQueueMessage,
  onReloadNativeSession,
  onTakeQueueMessage,
  onMoveQueueMessage,
  onPlanDrawerOpenChange,
  onSendQueueMessageNow,
  onResumeQueue,
  onRestoreTask,
  onSendPrompt,
  onPermissionPolicyChange,
  onSelectConfigOption,
  permissionResponses,
  planDrawerOpen = false,
  liveTextPresentation,
  liveTextPresentations,
  questionResponses = {},
  subagentChats,
  startupConfigOptions,
  snapshot,
  savedScrollState,
  taskInput,
  toolDetails,
  submitShortcut,
  showWorkspaceContext = true,
}: {
  activeTask?: TaskSummary;
  /** Agent icon by Agent id, including Agents that left the runtime catalog (disabled). */
  agentIcons?: AgentIconLookup;
  agents?: AgentOption[];
  agentRecoveryActions?: AgentRecoveryActions;
  archived?: boolean;
  backendConnectionState?: BackendConnectionState;
  subagentConnection?: Pick<AppServerSession, "request" | "subscribeState">;
  backendReady: boolean;
  taskMutationReady?: boolean;
  chatPageState: AppState["chatPages"][string] | undefined;
  /** Earlier-page state by `chatKey`; holds the open Subagent's alongside the Task's. */
  chatPages?: AppState["chatPages"];
  desktopWindow?: DesktopWindowCapability;
  intents: TaskViewIntents;
  onCancel: () => void;
  onStopBackgroundCommand?: (commandId: string) => void;
  onStopSubagent?: (subagentId: SubagentId) => Promise<boolean>;
  onClosePlan?: () => Promise<void>;
  onAddToQueue?: (notBefore?: string) => void;
  fileBrowser?: TaskFileBrowserCallbacks;
  fileViewer?: Pick<AppServerSession, "request" | "supports">;
  headerActionsTarget?: HTMLElement | null;
  /** Where the less frequent header controls go; the bar itself when absent. */
  headerOverflowTarget?: HTMLElement | null;
  /** The Task's Project and its worktrees, from which the selectable workspaces are listed. */
  projectFiles?: Pick<Parameters<typeof useTaskProjectFiles>[0], "project" | "repository">;
  onLoadChatPage: (beforeCursor: string, subagentId?: string) => number | undefined;
  onLoadComposerHistory?: () => Promise<string[]>;
  onLoadToolImagePreview?: (artifactId: string) => Promise<ToolImagePreview | undefined>;
  onManageWorktrees?: (projectId: string) => void;
  onOpenProjectSettings?: () => void;
  /** Keeps a Subagent's Chat in the app store while it is open; returns the stop function. */
  onSubscribeSubagentChat?: (subagentId: string) => () => void;
  onToolDetailUnavailable?: (event: ToolDetailUnavailableEvent) => void;
  onSubscribeToolDetail: (artifactId: string) => () => void;
  onPermissionRespond: (
    requestId: string,
    optionId: string,
  ) => void;
  onQuestionRespond?: (requestId: string, response: ElicitationResponse) => void;
  onReconnectProject?: (projectId: string) => void;
  onRetryConnection?: () => void;
  onRetryConfigOptions?: () => void;
  onRevealAttachment: (attachmentId: string) => Promise<void> | void;
  onMoveAttachment?: (attachmentId: string, targetIndex: number) => void;
  onRemoveAttachment: (attachmentId: string) => void;
  onRemoveQueueMessage?: (queuedMessageId: string) => void;
  onReloadNativeSession?: () => Promise<void>;
  onTakeQueueMessage?: (queuedMessageId: string) => void;
  onMoveQueueMessage?: (queuedMessageId: string, targetIndex: number) => void | Promise<void>;
  onPlanDrawerOpenChange?: (open: boolean) => void;
  onSendQueueMessageNow?: (queuedMessageId: string) => void;
  onResumeQueue?: () => Promise<void>;
  onRestoreTask?: (taskId: string) => void;
  onSendPrompt: (prompt?: string) => void;
  onPermissionPolicyChange?: (policy: import("@openaide/app-shell-contracts").TaskPermissionPolicy) => Promise<void>;
  onSelectConfigOption: (configId: string, value: ConfigOptionCurrentValue) => void;
  permissionResponses: AppState["permissionResponses"];
  planDrawerOpen?: boolean;
  liveTextPresentation?: TaskLiveTextPresentation;
  /** Live-text signals by `chatKey`; holds the open Subagent's alongside the Task's. */
  liveTextPresentations?: AppState["taskLiveTextPresentation"];
  questionResponses?: AppState["questionResponses"];
  /** Open Subagent Chats by `chatKey`. */
  subagentChats?: AppState["subagentChats"];
  startupConfigOptions?: ConfigOptionsCatalog;
  snapshot: TaskSnapshot;
  savedScrollState?: TaskChatScrollState;
  taskInput: TaskComposerInput;
  toolDetails: AppState["toolDetails"];
  submitShortcut: AppPreferencesRecord["composer_submit_shortcut"];
  showWorkspaceContext?: boolean;
}) {
  const overflowTarget = headerOverflowTarget ?? headerActionsTarget;
  const quoteRequestSequence = useRef(0);
  const [quoteRequest, setQuoteRequest] = useState<{ id: number; taskId: string; text: string }>();
  const fileViewerEnabled = currentFrontendShell()?.fileViewer === true && fileViewerConnection !== undefined;
  const fileReferences = fileViewerEnabled && fileViewerConnection
    ? fileReferenceResolverFor(fileViewerConnection, snapshot.task.task_id)
    : undefined;
  const queueOverlayRef = useCallback((node: HTMLDivElement | null) => (
    node ? installTaskQueueOverlayClearance(node) : undefined
  ), []);
  const inputPending = taskInput.pending?.state === "sending";
  const recovery = taskAgentRecovery(
    snapshot.task.agent_id,
    activeTask?.agent_name ?? snapshot.task.agent_name,
    agents,
    snapshot.preparation,
  );
  const taskAgent = agents?.find((agent) => agent.id === snapshot.task.agent_id);
  const activeAgentIcon = agentIcons?.[snapshot.task.agent_id] ?? taskAgent?.icon;
  const subscribeSubagentChat = useCurrentCallback(onSubscribeSubagentChat ?? noSubagentChatSubscription);
  const subagents = useSubagentSessions({
    connection: subagentConnection,
    enabled: backendReady,
    subscribeChat: subscribeSubagentChat,
    taskId: snapshot.task.task_id,
  });
  const openSubagentKey = subagents.selectedSubagentId
    ? chatKey(snapshot.task.task_id, subagents.selectedSubagentId)
    : undefined;
  const openSubagentChat = openSubagentKey ? subagentChats?.[openSubagentKey] : undefined;
  const openSubagentPage = openSubagentKey ? chatPages?.[openSubagentKey] : undefined;
  const openSubagent = useMemo<OpenSubagentChat | undefined>(
    () => openSubagentKey ? { chat: openSubagentChat, page: openSubagentPage } : undefined,
    [openSubagentChat, openSubagentKey, openSubagentPage],
  );
  // An Agent with no subagent history has nothing to navigate, so the header shows the Agent
  // identity (its configured icon) instead of an empty navigator.
  const subagentEntries = subagents.catalog?.entries ?? [];
  const runningSubagentCount = subagentEntries.filter(({ status }) => status === "running").length;
  useReturnToMainHistory(subagents.selectedSubagentId, subagents.selectSubagent);
  const { chat, visiblePlan } = useTaskHistoryView({ chatPageState, snapshot, subagent: openSubagent });
  const chatItems = useMemo(() => [
    ...chat.items,
    ...snapshot.active_requests,
  ], [chat.items, snapshot.active_requests]);
  const turnBusy = taskTurnOpen(snapshot.task.status);
  const queueAvailable = turnBusy
    || snapshot.task.status === "waiting"
    || snapshot.task.status === "stopping";
  const workspaceAvailable = snapshot.task.workspace_available !== false;
  const imageAttachmentsAllowed = snapshot.input_capabilities?.image === true;
  const voiceMessagesAllowed = snapshot.input_capabilities?.audio === true;
  const taskConfigOptions = startupConfigOptions ?? snapshot.agent_config;
  const baseAvailability = composerAvailability({
    allowEditingWhileSendBlocked: true,
    archived,
    ...composerAttachmentReadiness(taskInput.context, {
      imagesAllowed: imageAttachmentsAllowed,
      modelLabel: selectedModelLabel(taskConfigOptions),
      voiceAllowed: voiceMessagesAllowed,
    }),
    blockedPlaceholder: snapshot.task.status === "waiting"
      ? "Draft follow-up while input is pending."
      : turnBusy ? "Send a follow-up" : undefined,
    connectionStatus: backendReady ? "ready" : backendConnectionState?.status ?? "connecting",
    contextReady: workspaceAvailable,
    contextPlaceholder: "Task workspace is unavailable. Restore it before sending.",
    readyPlaceholder: "Send follow-up",
    sendCapability: snapshot.history_sync.state === "reloadAvailable"
      ? { state: "blocked", blockers: [{ message: "Reload the Native Session before sending." }] }
      : snapshot.send_capability,
    submitPendingLabel: "Sending message",
    submitting: inputPending,
  });
  const availability = taskInput.queueTake
    ? {
        ...baseAvailability,
        canEdit: false,
        submissionAllowed: false,
        submissionBlockedMessage: "Moving queued message to Composer.",
        placeholder: "Moving queued message to Composer.",
      }
    : baseAvailability;
  const quoteAvailable = availability.canEdit && !archived && !recovery;
  const requestQuote = useCallback((text: string) => {
    if (!quoteAvailable) return;
    subagents.selectSubagent(undefined);
    quoteRequestSequence.current += 1;
    setQuoteRequest({
      id: quoteRequestSequence.current,
      taskId: snapshot.task.task_id,
      text,
    });
  }, [quoteAvailable, snapshot.task.task_id, subagents.selectSubagent]);
  // Composer unmounts under Subagent inspection, so a retained request would be inserted again.
  const clearQuoteRequest = useCallback(() => setQuoteRequest(undefined), []);
  const recentPaths = useMemo(() => (fileViewerEnabled ? recentToolPaths(chatItems) : []), [chatItems, fileViewerEnabled]);
  const files = useTaskProjectFiles({
    canComment: quoteAvailable,
    changePrompt: intents.changePrompt,
    connection: fileViewerConnection,
    enabled: fileViewerEnabled,
    onBeforeComment: () => subagents.selectSubagent(undefined),
    project: projectFiles?.project,
    prompt: taskInput.prompt,
    recentPaths,
    refreshWorktrees: snapshot.task.project_id ? intents.refreshWorkspace : undefined,
    repository: projectFiles?.repository,
    task: snapshot.task,
    turnOpen: turnBusy,
  });
  useFileSearchShortcuts(fileViewerEnabled, files.openSearch);
  const canSubmit = composerCanSubmit(availability, taskInput.prompt, taskInput.context.length);
  const queue = useMemo(() => {
    const current = snapshot.message_queue ?? { revision: 0, items: [] };
    const take = taskInput.queueTake;
    if (!take || current.items.some((item) => item.queued_message_id === take.item.queued_message_id)) {
      return current;
    }
    const items = [...current.items];
    items.splice(Math.min(take.index, items.length), 0, take.item);
    return { ...current, items };
  }, [snapshot.message_queue, taskInput.queueTake]);
  const composerEmpty = taskInput.prompt.length === 0 && taskInput.context.length === 0;
  const completedPlanSteps = visiblePlan?.entries.filter((entry) => entry.status === "completed").length ?? 0;
  const [reloadPending, setReloadPending] = useState(false);
  const [reloadError, setReloadError] = useState<string>();
  const showCurrentHistoryUpdated = useHistoryUpdatedNotice(snapshot);
  useEffect(() => {
    if (snapshot.history_sync.state !== "reloadAvailable") {
      setReloadPending(false);
      setReloadError(undefined);
    }
  }, [snapshot.history_sync.state]);
  usePlanDrawerAnnouncement(visiblePlan, snapshot.task.task_id, onPlanDrawerOpenChange);
  // The footer describes the Chat on screen: the Task's own, or the open Subagent's, which has
  // its own status and working time (the catalog entry) rather than borrowing the Task's.
  const chatStatus = subagents.selected ? subagentChatStatus(subagents.selected.status) : snapshot.task.status;
  const subagentLoading = subagents.selected !== undefined
    && openSubagentChat?.window === undefined
    && openSubagentChat?.error === undefined;
  const timelineStatusLabel = subagents.selected
    ? subagentLoading
      ? "Loading subagent history"
      : openSubagentChat?.availability === "waitingForActivity"
        ? "Waiting for subagent activity"
        : openSubagentChat?.error !== undefined
          ? undefined
          : taskWorkingStatusLabel(chatItems, chatStatus, false)
    : taskWorkingStatusLabel(
      chatItems,
      snapshot.task.status,
      inputPending,
      snapshot.history_sync.state === "updated" && !showCurrentHistoryUpdated
        ? { state: "idle", generation: snapshot.history_sync.generation }
        : snapshot.history_sync,
    );
  const timelineStatusKind = subagents.selected
    ? "progress"
    : showCurrentHistoryUpdated && snapshot.history_sync.state === "updated"
      ? "notice"
      : snapshot.task.status === "waiting"
        ? "blocked"
        : "progress";
  const workingStartedAt = subagents.selected ? subagents.selected.runningSince ?? undefined : snapshot.active_turn_started_at;
  const backgroundWork = taskBackgroundWork(snapshot, Boolean(subagents.selected) || archived);
  const showBackgroundWork = backgroundWork.shown;
  const builtTimelineRows = useMemo(
    () => buildTaskChatTimelineRows({
      archived,
      chat,
      items: chatItems,
      showBackgroundWork,
      timelineStatusLabel,
    }),
    [archived, chat, chatItems, showBackgroundWork, timelineStatusLabel],
  );
  const scrollTaskId = subagents.selected
    ? `${snapshot.task.task_id}:${subagents.selected.subagentId}`
    : snapshot.task.task_id;
  // Rows a final answer folds stay for one exit, so the Chat closes them instead of dropping them.
  const timelineRows = useChatFoldTransition(builtTimelineRows, scrollTaskId);
  const timelineRowKeys = useMemo(() => timelineRows.map((row) => row.key), [timelineRows]);
  const userMessageAnchors = useMemo(() => (
    subagents.selected
      ? []
      : timelineRows.flatMap((row, rowIndex) => (
          row.kind === "message" && row.message.message.kind === "user"
            ? [{
                key: row.key,
                rowIndex,
                text: userMessageNavigationPreview(
                  row.message.message.text,
                  row.message.message.attachments,
                ),
              }]
            : []
        ))
  ), [subagents.selected, timelineRows]);
  const taskSelection = {
    agentId: snapshot.task.agent_id,
    agentLabel: activeTask?.agent_name ?? snapshot.task.agent_name,
    isolation: snapshot.settings_summary.isolation,
    workspaceRoot: snapshot.task.workspace_root,
    workspaceLabel: workspaceLabel(snapshot.task.workspace_root),
  };
  const loadChatPage = useCurrentCallback(onLoadChatPage);
  const openSubagentId = subagents.selectedSubagentId;
  // One earlier-page path for both Chats; a Subagent's differs only by the id it names.
  const loadEarlierChat = useCallback(
    (beforeCursor: string) => (
      openSubagentId ? loadChatPage(beforeCursor, openSubagentId) : loadChatPage(beforeCursor)
    ),
    [loadChatPage, openSubagentId],
  );
  const chatScroll = useTaskChatScroll({
    beforeCursor: chat.beforeCursor,
    hasEarlier: chat.hasBefore,
    historySyncState: subagents.selected ? "idle" : snapshot.history_sync.state === "reloadAvailable"
      ? "idle"
      : snapshot.history_sync.state,
    itemKeys: timelineRowKeys,
    latestMessageKey: chatItems.at(-1)?.message_id,
    onLoadEarlier: loadEarlierChat,
    onScrollState: subagents.selected ? discardSubagentScroll : intents.recordScroll,
    pendingPrepend: chat.pending,
    savedScrollState: subagents.selected ? undefined : savedScrollState,
    taskId: scrollTaskId,
    userMessageAnchors,
  });
  const scrollToRevealedRow = useCallback((index: number) => {
    chatScroll.virtualizer.scrollToIndex(index, { align: "center" });
  }, [chatScroll.virtualizer]);
  // A search hit's message is revealed in the Task's own Chat, never in a Subagent's.
  const revealedMessageId = useChatMessageReveal({
    beforeCursor: chat.beforeCursor,
    hasEarlier: chat.hasBefore,
    loadEarlier: chatScroll.loadEarlier,
    pauseFollowing: chatScroll.pauseFollowing,
    pending: chat.pending,
    rows: timelineRows,
    scrollToIndex: scrollToRevealedRow,
    taskId: scrollTaskId,
  });
  const loadToolImagePreview = useCurrentCallback(onLoadToolImagePreview ?? unavailableToolImagePreview);
  const subscribeToolDetail = useCurrentCallback(onSubscribeToolDetail);
  const respondToPermission = useCurrentCallback(onPermissionRespond);
  const respondToQuestion = useCurrentCallback((requestId: string, response: ElicitationResponse) => {
    onQuestionRespond?.(requestId, response);
  });
  const restoreTask = useCurrentCallback((taskId: string) => {
    onRestoreTask?.(taskId);
  });
  const canReloadNativeSession = snapshot.history_sync.state === "reloadAvailable"
    && snapshot.task.status === "inactive"
    && !archived
    && backendReady
    && backendConnectionState?.status !== "unavailable"
    && onReloadNativeSession !== undefined;

  const reloadNativeSession = async () => {
    if (!canReloadNativeSession || reloadPending || !onReloadNativeSession) return;
    setReloadPending(true);
    setReloadError(undefined);
    try {
      await onReloadNativeSession();
    } catch {
      // Transport and Agent errors may contain sensitive details; the notice is a
      // recovery surface, so it stays concise and lets the user retry explicitly.
      setReloadError("Unable to reload Task. Try again.");
    } finally {
      setReloadPending(false);
    }
  };

  const submit = (prompt: string) => {
    if (!canSubmit) return;
    chatScroll.jumpToLatest();
    onSendPrompt(prompt);
  };

  const taskSurface = (
    <section
      aria-label="Task chat"
      className="task-surface task-work-stack"
      data-composer-drop-scope
      data-desktop-window={desktopWindow?.platform}
      data-file-viewer={files.opened ? (files.open ? "open" : "collapsed") : undefined}
      data-file-viewer-maximized={files.open && files.maximized ? true : undefined}
      ref={files.stackRef}
      style={files.opened ? { "--task-panel-ratio": files.splitRatio } as CSSProperties : undefined}
    >
      <div className="task-work-stack-header">
        <TaskHeader
          agentNavigation={subagentEntries.length > 0 ? (
            <SubagentNavigator
              agentIcon={activeAgentIcon}
              agentId={snapshot.task.agent_id}
              agentName={activeTask?.agent_name ?? snapshot.task.agent_name}
              entries={subagentEntries}
              onSelect={subagents.selectSubagent}
              selectedId={subagents.selectedSubagentId}
              target={overflowTarget}
              unseen={subagents.unseen}
            />
          ) : undefined}
          agentId={snapshot.task.agent_id}
          agentIcon={activeAgentIcon}
          agentName={activeTask?.agent_name ?? snapshot.task.agent_name}
          desktopWindow={desktopWindow}
          status={snapshot.task.status}
          title={activeTask?.title ?? snapshot.task.title}
          permissionPolicy={snapshot.permission_policy}
          onPermissionPolicyChange={onPermissionPolicyChange}
          permissionPolicyDisabled={archived || !taskMutationReady}
          permissionPolicyDisabledReason={archived
            ? "Archived Tasks are read-only."
            : !taskMutationReady
              ? "Permission handling is unavailable until this Task is connected."
              : undefined}
          workspaceRoot={snapshot.task.workspace_root}
          worktreeName={snapshot.task.worktree_name}
          gitRef={snapshot.task.git_ref}
          showWorkspaceContext={showWorkspaceContext}
        />
        <div className="task-work-stack-header-actions">
          {visiblePlan ? (
            <button
              aria-expanded={planDrawerOpen}
              aria-label={planDrawerOpen ? "Hide Plan" : "Open Plan"}
              className="task-plan-drawer-trigger"
              onClick={() => onPlanDrawerOpenChange?.(!planDrawerOpen)}
              type="button"
            >
              <ListTodo aria-hidden="true" size={14} />
              <span>Plan</span>
              <small>{completedPlanSteps}/{visiblePlan.entries.length}</small>
            </button>
          ) : null}
          <TerminalButton
            projectId={snapshot.task.project_id}
            target={overflowTarget}
            taskId={snapshot.task.task_id}
            workspaceRoot={snapshot.task.workspace_root}
          />
          {files.available && <ProjectFilesButton count={files.count} {...files.totals} open={files.open} onToggle={() => files.show(!files.open)} target={headerActionsTarget} />}
        </div>
      </div>
      <div className="task-workbench" data-file-viewer={files.open ? "open" : undefined}>
        <div className="chat-column task-conversation" onMouseDown={keepTextEntryFocusOnBlankTap}>
        {visiblePlan ? (
          <aside aria-label="Current plan" className="task-plan-column">
            <AgentPlanView
              defaultOpen
              key={`column:${snapshot.task.task_id}`}
              onDismiss={onClosePlan}
              plan={visiblePlan}
              taskId={`${snapshot.task.task_id}:column`}
              taskStatus={chatStatus}
            />
          </aside>
        ) : null}
        <ToolDetailTelemetryProvider
          onUnavailable={onToolDetailUnavailable}
          scope={subagents.selected ? "subagent" : "main"}
        >
        <TaskChatTimeline
          archived={archived}
          canRestoreTask={onRestoreTask !== undefined}
          chat={chat}
          chatScroll={chatScroll}
          revealedMessageId={revealedMessageId}
          headerActionsTarget={overflowTarget}
          commandCatalog={snapshot.agent_commands}
          items={chatItems}
          liveTextPresentation={openSubagentKey ? liveTextPresentations?.[openSubagentKey] : liveTextPresentation}
          onLoadChatPage={loadEarlierChat}
          onLoadToolImagePreview={loadToolImagePreview}
          onOpenSubagent={subagents.selectSubagent}
          onPermissionRespond={respondToPermission}
          onQuestionRespond={respondToQuestion}
          onQuote={quoteAvailable ? requestQuote : undefined}
          onRestoreTask={restoreTask}
          onSubscribeToolDetail={subscribeToolDetail}
          permissionResponses={permissionResponses}
          questionResponses={questionResponses}
          rows={timelineRows}
          taskId={snapshot.task.task_id}
          taskStatus={chatStatus}
          toolDetails={toolDetails}
          timelineStatusKind={timelineStatusKind}
          timelineStatusLabel={timelineStatusLabel}
          workingStartedAt={workingStartedAt}
          backgroundCommands={backgroundWork.commands}
          runningSubagentCount={runningSubagentCount}
          onStopBackgroundCommand={backendReady ? onStopBackgroundCommand : undefined}
          onRetryChat={openSubagentChat?.error !== undefined ? subagents.retryChat : undefined}
        />
        </ToolDetailTelemetryProvider>
        {backendConnectionState?.status === "unavailable" ? (
          <div className="task-connection-notice" role="status" aria-live="polite">
            <span>Unable to refresh task.</span>
            <small>{backendConnectionState.message}</small>
            {backendConnectionState.status === "unavailable" && onRetryConnection ? (
              <button type="button" onClick={onRetryConnection}>Retry</button>
            ) : null}
          </div>
        ) : null}
        {backendConnectionState?.status === "ready" && backendConnectionState.unresponsive ? (
          // The session is still open and retrying; this only explains why nothing is arriving.
          <div className="task-connection-notice" role="status" aria-live="polite">
            <span>Reconnecting…</span>
            <small>OpenAIDE is not answering. Work continues there and appears here once it is reachable.</small>
          </div>
        ) : null}
        {canReloadNativeSession ? (
          <TaskSessionReloadNotice
            error={reloadError}
            onReload={reloadNativeSession}
            pending={reloadPending}
          />
        ) : null}
        {!workspaceAvailable ? <div className="task-workspace-unavailable" role="status">
          <CircleAlert size={15} />
          <span><strong>Task workspace unavailable</strong><small>History is still available. Restore the folder before sending.</small></span>
          <div className="task-workspace-recovery-actions">
            {snapshot.task.worktree_id ? <>
              <button onClick={() => void intents.refreshWorkspace()} type="button">Refresh</button>
              {onManageWorktrees && snapshot.task.project_id ? <button onClick={() => onManageWorktrees(snapshot.task.project_id!)} type="button">Manage worktrees</button> : null}
            </> : <>
              {onOpenProjectSettings ? <button onClick={onOpenProjectSettings} type="button">Project settings</button> : null}
              {onReconnectProject && snapshot.task.project_id ? <button onClick={() => onReconnectProject(snapshot.task.project_id!)} type="button">Reconnect folder</button> : null}
            </>}
          </div>
        </div> : null}
        {onRemoveQueueMessage && queue.items.length > 0 ? (
          <section aria-label="Queued messages" className="task-queue-anchor">
            <div className="task-queue-floating" ref={queueOverlayRef}>
              <TaskMessageQueueView
                editDisabled={!composerEmpty || Boolean(taskInput.queueTake)}
                extractingQueuedMessageId={taskInput.queueTake?.item.queued_message_id}
                extractionStage={taskInput.queueTake?.stage}
                queue={queue}
                onExpanded={chatScroll.pauseFollowing}
                onRemove={onRemoveQueueMessage}
                onTake={onTakeQueueMessage}
                onMove={onMoveQueueMessage}
                onSendNow={onSendQueueMessageNow}
                onResume={onResumeQueue}
              />
            </div>
          </section>
        ) : null}
        {subagents.selected ? (
          <SubagentInspectionBar
            onReturn={() => subagents.selectSubagent(undefined)}
            onStop={backendReady ? onStopSubagent : undefined}
            selected={subagents.selected}
          />
        ) : recovery && agentRecoveryActions ? <AgentRecoveryPanel
          actions={agentRecoveryActions}
          agent={recovery.agent}
          kind={recovery.kind}
        /> : (
          <ComposerWithContextUsage
            accountLimits={taskAgent?.accountLimits}
            agentLabel={taskAgent?.label}
            configOptions={taskConfigOptions}
            usage={snapshot.context_usage}
          >
            <Composer
              agentLocked
              agents={agents}
              attachments={taskInput.context}
              autoFocus
              availability={availability}
              configLocked={!backendReady || !configOptionsMutable(taskConfigOptions)}
              configOptions={taskConfigOptions}
              commandCatalog={snapshot.agent_commands}
              error={taskInput.error ?? taskInput.configError?.message ?? taskConfigOptions?.error}
              optionError={taskInput.configError?.message}
              fileBrowser={fileBrowser}
              imageAttachmentsAllowed={imageAttachmentsAllowed}
              voiceMessagesAllowed={voiceMessagesAllowed}
              historyScopeKey={`task:${snapshot.task.task_id}`}
              loadComposerHistory={onLoadComposerHistory}
              focusRequestKey={`${snapshot.task.task_id}:${taskInput.acceptedQueueTakeId ?? ""}`}
              onCancel={
                backendReady && (turnBusy || inputPending)
                  ? onCancel
                  : undefined
              }
              cancelLabel={backgroundWork.cancelLabel}
              onAddToQueue={!archived && queueAvailable && onAddToQueue ? () => onAddToQueue() : undefined}
              onSchedule={!archived && backendReady ? onAddToQueue : undefined}
              onChange={intents.changePrompt}
              onDismissError={taskInput.error ? intents.dismissError : undefined}
              onUnsupportedImageAttachment={intents.reportAttachmentError}
              onRevealAttachment={onRevealAttachment}
              onMoveAttachment={onMoveAttachment}
              onRemoveAttachment={onRemoveAttachment}
              onRetryConfigOptions={onRetryConfigOptions}
              onSelectConfigOption={onSelectConfigOption}
              onQuoteRequestHandled={clearQuoteRequest}
              onSubmit={submit}
              prompt={taskInput.prompt}
              quoteRequest={quoteRequest?.taskId === snapshot.task.task_id ? quoteRequest : undefined}
              selection={taskSelection}
              submitShortcut={submitShortcut}
              submissionSettlementKey={taskInput.acceptedUserMessageId ?? taskInput.acceptedQueueRevision}
              showAgentSelector={false}
              showIsolationSelector={false}
            />
          </ComposerWithContextUsage>
        )}
        </div>
      </div>
      {files.opened && files.panel && fileViewerConnection ? (
        <ProjectFilesPanel
          agentName={activeTask?.agent_name ?? snapshot.task.agent_name}
          collapsed={!files.open}
          connection={fileViewerConnection}
          key={snapshot.task.task_id}
          variant="task"
          {...files.panel}
        />
      ) : null}

      {visiblePlan ? (
        <>
          <div
            aria-hidden="true"
            className="task-plan-drawer-backdrop"
            onClick={() => onPlanDrawerOpenChange?.(false)}
          />
          <aside
            aria-hidden={!planDrawerOpen}
            aria-label="Current plan"
            className="task-plan-drawer"
            data-open={planDrawerOpen}
            inert={planDrawerOpen ? undefined : true}
          >
            <AgentPlanView
              collapsible={false}
              key={`drawer:${snapshot.task.task_id}`}
              onDismiss={onClosePlan}
              onHide={() => onPlanDrawerOpenChange?.(false)}
              plan={visiblePlan}
              taskId={`${snapshot.task.task_id}:drawer`}
              taskStatus={chatStatus}
            />
          </aside>
        </>
      ) : null}
    </section>
  );

  if (!fileViewerEnabled) return taskSurface;
  return (
    <AgentFileOpenContext.Provider value={files.openFile}>
      <FileReferenceResolverContext.Provider value={fileReferences}>{taskSurface}</FileReferenceResolverContext.Provider>
    </AgentFileOpenContext.Provider>
  );
}

/**
 * The saved Chat position belongs to the Main Agent history. A Subagent history shares the same
 * viewport, so recording its position would replace the place the reader returns to.
 */
function discardSubagentScroll() {}

function noSubagentChatSubscription() {
  return () => undefined;
}

async function unavailableToolImagePreview() {
  return undefined;
}
