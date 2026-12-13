import { NewTaskView } from "./NewTaskView";
import { ProjectFilesPage } from "./ProjectFilesPage";
import { TaskLoadingView, TaskView } from "./TaskView";
import { ChatImageProvider } from "./StoredChatImage";
import { ChatAudioProvider } from "./ChatVoiceMessage";
import { taskTurnOpen } from "./taskSurfaceHelpers";
import type { AppController } from "./appController";
import { openRecoveryUrl, reloadRecoveryShell } from "../services/hostBridge";
import type { AgentRecoveryActions } from "./AgentRecovery";
import type { AgentIconLookup } from "./AgentIcon";
import type { DesktopWindowCapability } from "../services/frontendShell";

export function primaryTaskSurfaceModel(controller: AppController) {
  const { activeTask, bootstrap, view } = controller;
  const { primaryTask } = view;
  const snapshotTaskInput = primaryTask.taskInput;
  // Chat belongs to one Task identity. A leftover replica from reconnect or
  // navigation must not paint another Task's history onto the current route.
  const routedSnapshot = bootstrap.surface === "task"
    && bootstrap.taskId
    && primaryTask.snapshot?.task.task_id === bootstrap.taskId
    ? primaryTask.snapshot
    : undefined;
  const adoptedEmptyTaskHasDraft = Boolean(routedSnapshot) && hasVisibleTaskDraft(snapshotTaskInput);
  // Task preparation can publish an active New Task while the route remains
  // /new-task. Only an explicit Task route may promote that snapshot to TaskView.
  const activeNoMessageTask = taskTurnOpen(routedSnapshot?.task.status);
  const renderableTaskSnapshot = routedSnapshot
    && (
      routedSnapshot.task.has_messages === true
      || adoptedEmptyTaskHasDraft
      || activeNoMessageTask
    )
    ? routedSnapshot
    : undefined;
  const startupConfigOptions = renderableTaskSnapshot?.task.has_messages === false && snapshotTaskInput?.pending
    ? primaryTask.newTask.newTask.pending?.configOptions
    : undefined;
  const openingNativeSession = bootstrap.surface === "nativeSession";
  const renderableTaskArchived = Boolean(
    view.navigation.showArchived
      && renderableTaskSnapshot
      && activeTask?.task_id === renderableTaskSnapshot.task.task_id,
  );
  const adoptionError = primaryTask.newTask.newTask.nativeSessions.adoptionError;
  const routedNativeSessionId = bootstrap.surface === "nativeSession" ? bootstrap.nativeSessionId : undefined;
  const nativeRouteError = adoptionError && adoptionError.sessionId === routedNativeSessionId
    ? adoptionError.message
    : undefined;
  const nativeRouteRetryable = adoptionError?.sessionId === routedNativeSessionId
    && adoptionError?.recoverable === true;
  const routedTaskOpenError = bootstrap.taskId
    && primaryTask.taskOpenError?.taskId === bootstrap.taskId
    ? primaryTask.taskOpenError
    : undefined;
  const taskLoadingError = openingNativeSession ? nativeRouteError : routedTaskOpenError?.message;
  const taskLoadingErrorKind = openingNativeSession
    ? nativeRouteError ? adoptionError?.kind ?? "failed" as const : undefined
    : routedTaskOpenError?.kind;
  return {
    openingNativeSession,
    renderableTaskArchived,
    renderableTaskSnapshot,
    startupConfigOptions,
    taskLoadingError,
    taskLoadingErrorKind,
    nativeRouteRetryable,
  };
}

function hasVisibleTaskDraft(input: AppController["view"]["primaryTask"]["taskInput"]) {
  return Boolean(
    input
    && (
      input.pending !== undefined
      || input.prompt.length !== 0
      || input.context.length !== 0
      || input.error !== undefined
    )
  );
}

type AppPrimaryTaskSurfaceProps = {
  /** Agent icon by Agent id, including Agents that left the runtime catalog (disabled). */
  agentIcons?: AgentIconLookup;
  controller: AppController;
  desktopWindow?: DesktopWindowCapability;
  focusRequestKey: number;
  headerActionsTarget?: HTMLElement | null;
  /** The phone bar's "More" row, for Task controls that do not stay in the bar. */
  headerOverflowTarget?: HTMLElement | null;
  model: ReturnType<typeof primaryTaskSurfaceModel>;
  projects?: AppController["view"]["navigation"]["projects"];
  onPlanDrawerOpenChange?: (open: boolean) => void;
  onAddProject?: () => void;
  onCheckProject?: (projectId: string) => Promise<void>;
  onRemoveProject?: (projectId: string) => void;
  planDrawerOpen?: boolean;
  /** The Project whose files cover the primary surface, and how to leave that page. */
  projectFilesPage?: { projectId: string; onClose: () => void };
  workspaceRecovery?: {
    manageWorktrees: (projectId: string) => void;
    openProjectSettings: () => void;
    reconnectProject: (projectId: string) => void;
  };
};

export function AppPrimaryTaskSurface({
  agentIcons,
  controller,
  desktopWindow,
  focusRequestKey,
  headerActionsTarget,
  headerOverflowTarget,
  model,
  projects,
  onPlanDrawerOpenChange,
  onAddProject,
  onCheckProject,
  onRemoveProject,
  planDrawerOpen,
  projectFilesPage,
  workspaceRecovery,
}: AppPrimaryTaskSurfaceProps) {
  const {
    activeTask,
    agents,
    backendReady,
    bootstrap,
    callbacks,
    intents,
    preferences,
    taskMutationReady,
    view,
  } = controller;
  const { primaryTask } = view;
  const {
    openingNativeSession,
    renderableTaskArchived,
    renderableTaskSnapshot,
    startupConfigOptions,
    taskLoadingError,
    taskLoadingErrorKind,
    nativeRouteRetryable,
  } = model;
  const usesProjectNavigation = bootstrap.surface !== "invalid" && bootstrap.shell.navigationMode === "project";
  const canSelectNewTaskProject = usesProjectNavigation
    || (bootstrap.surface !== "invalid" && (bootstrap.projectIds?.length ?? 0) > 1);
  const retryTaskOpen = !openingNativeSession
    && (taskLoadingError || controller.backendConnectionState.status === "unavailable")
    ? controller.retryTaskOpen
    : undefined;
  const retryNativeSessionOpen = openingNativeSession && nativeRouteRetryable
    ? controller.retryNativeSessionOpen
    : undefined;
  const recoveryActions = createAgentRecoveryActions(controller);

  const browsedProject = projectFilesPage
    ? view.navigation.projects.find((project) => project.projectId === projectFilesPage.projectId)
    : undefined;
  if (projectFilesPage && browsedProject && callbacks.task.fileViewer) {
    return (
      <ProjectFilesPage
        connection={callbacks.task.fileViewer}
        onAsk={(prompt) => {
          // Leaves the routed page forward, so Back returns to it rather than racing a close.
          callbacks.navigation.openNewTask(browsedProject.projectId);
          intents.newTask.changePrompt(prompt);
        }}
        onClose={projectFilesPage.onClose}
        project={browsedProject}
        refreshWorktrees={browsedProject.worktreeRepositoryId ? () => intents.newTask.refreshWorktrees(browsedProject) : undefined}
        repository={browsedProject.worktreeRepositoryId
          ? primaryTask.newTask.worktreeRepositories[browsedProject.worktreeRepositoryId]
          : undefined}
      />
    );
  }

  if (renderableTaskSnapshot && !openingNativeSession) {
    const taskProject = view.navigation.projects.find(
      (project) => project.projectId === renderableTaskSnapshot.task.project_id,
    );
    return (
      <ChatImageProvider loadImage={callbacks.task.loadChatImage} taskId={renderableTaskSnapshot.task.task_id}>
        <ChatAudioProvider loadAudio={callbacks.task.loadChatAudio} taskId={renderableTaskSnapshot.task.task_id}>
          <TaskView
            activeTask={activeTask}
            agentIcons={agentIcons}
            agents={agents}
            agentRecoveryActions={recoveryActions}
            archived={renderableTaskArchived}
            backendConnectionState={controller.backendConnectionState}
            subagentConnection={controller.backendConnection}
            chatPageState={primaryTask.chatPageState}
            chatPages={primaryTask.chatPages}
            liveTextPresentations={primaryTask.liveTextPresentations}
            subagentChats={primaryTask.subagentChats}
            desktopWindow={desktopWindow}
            backendReady={backendReady}
            taskMutationReady={taskMutationReady}
            fileBrowser={callbacks.task.fileBrowser}
            fileViewer={callbacks.task.fileViewer}
            headerActionsTarget={headerActionsTarget}
            headerOverflowTarget={headerOverflowTarget}
            projectFiles={{
              project: taskProject,
              repository: taskProject?.worktreeRepositoryId
                ? primaryTask.newTask.worktreeRepositories[taskProject.worktreeRepositoryId]
                : undefined,
            }}
            intents={intents.task}
            onCancel={renderableTaskSnapshot.task.has_messages || taskTurnOpen(renderableTaskSnapshot.task.status)
              ? callbacks.task.cancel
              : callbacks.newTask.cancel}
            onClosePlan={callbacks.task.closePlan}
            onStopBackgroundCommand={callbacks.task.stopBackgroundCommand}
            onStopSubagent={callbacks.task.stopSubagent}
            onAddToQueue={callbacks.task.addToQueue}
            onLoadChatPage={callbacks.task.loadChatPage}
            onLoadComposerHistory={callbacks.task.loadComposerHistory}
            onLoadToolImagePreview={callbacks.task.loadToolImagePreview}
            onManageWorktrees={workspaceRecovery?.manageWorktrees}
            onOpenProjectSettings={workspaceRecovery?.openProjectSettings}
            onToolDetailUnavailable={callbacks.task.reportToolDetailUnavailable}
            onSubscribeSubagentChat={callbacks.task.subscribeSubagentChat}
            onSubscribeToolDetail={callbacks.task.subscribeToolDetail}
            onPermissionRespond={callbacks.task.respondToPermission}
            onPermissionPolicyChange={callbacks.task.setPermissionPolicy}
            onQuestionRespond={callbacks.task.respondToQuestion}
            onReconnectProject={workspaceRecovery?.reconnectProject}
            onRetryConnection={retryTaskOpen}
            onRetryConfigOptions={controller.retryTaskOpen}
            onRevealAttachment={callbacks.task.revealAttachment}
            onMoveAttachment={callbacks.task.moveAttachment}
            onRemoveAttachment={callbacks.task.removeAttachment}
            onRemoveQueueMessage={callbacks.task.removeQueueMessage}
            onReloadNativeSession={callbacks.task.reloadNativeSession}
            onTakeQueueMessage={callbacks.task.takeQueueMessage}
            onMoveQueueMessage={callbacks.task.moveQueueMessage}
            onPlanDrawerOpenChange={onPlanDrawerOpenChange}
            onSendQueueMessageNow={callbacks.task.sendQueueMessageNow}
            onResumeQueue={callbacks.task.resumeQueue}
            onRestoreTask={callbacks.navigation.restoreTask}
            onSelectConfigOption={callbacks.task.selectConfigOption}
            onSendPrompt={callbacks.task.sendPrompt}
            permissionResponses={primaryTask.permissionResponses}
            planDrawerOpen={planDrawerOpen}
            liveTextPresentation={primaryTask.liveTextPresentation}
            questionResponses={primaryTask.questionResponses}
            savedScrollState={primaryTask.savedScrollState}
            snapshot={renderableTaskSnapshot}
            startupConfigOptions={startupConfigOptions}
            submitShortcut={preferences.composer_submit_shortcut}
            taskInput={primaryTask.taskInput ?? { prompt: "", context: [] }}
            toolDetails={primaryTask.toolDetails}
            showWorkspaceContext={usesProjectNavigation && bootstrap.shell.kind !== "desktop"}
          />
        </ChatAudioProvider>
      </ChatImageProvider>
    );
  }

  if (bootstrap.taskId || openingNativeSession) {
    return (
      <TaskLoadingView
        error={taskLoadingError}
        errorKind={taskLoadingErrorKind}
        label={openingNativeSession ? "Opening session" : undefined}
        onRetry={retryNativeSessionOpen ?? retryTaskOpen}
      />
    );
  }

  return (
    <NewTaskView
      agents={agents}
      agentRecoveryActions={recoveryActions}
      fileBrowser={callbacks.newTask.fileBrowser}
      focusRequestKey={focusRequestKey}
      intents={intents.newTask}
      loadingProjects={!backendReady}
      onCancelTask={callbacks.newTask.cancel}
      onAddProject={onAddProject}
      onCheckProject={onCheckProject}
      onLoadComposerHistory={callbacks.newTask.loadComposerHistory}
      onManageWorktrees={workspaceRecovery?.manageWorktrees}
      onOpenWorkspaceFolder={controller.workspaceSetup?.openFolder}
      onOrderAttachments={callbacks.newTask.orderAttachments}
      onRemoveAttachment={callbacks.newTask.removeAttachment}
      onRemoveProject={onRemoveProject}
      onRetryPreparation={() => callbacks.newTask.submit()}
      onResolveConfigPreferences={callbacks.newTask.resolveConfigPreferences}
      onSelectConfigOption={callbacks.newTask.selectConfigOption}
      onSubmitTask={callbacks.newTask.submit}
      projectContextMode={canSelectNewTaskProject ? "selectable" : "fixed"}
      state={projects ? { ...primaryTask.newTask, projects } : primaryTask.newTask}
      submitShortcut={preferences.composer_submit_shortcut}
    />
  );
}

/** Creates recovery actions shared by Task and Settings surfaces. */
export function createAgentRecoveryActions(controller: AppController): AgentRecoveryActions {
  const { callbacks, view } = controller;
  return {
    onOpenAgentSettings: (agentId, returnToNewTask) => callbacks.navigation.openSettings(
      agentId,
      returnToNewTask,
      view.primaryTask.newTask.newTask.selection.projectId,
    ),
    onOpenExternal: openRecoveryUrl,
    onReload: reloadRecoveryShell,
    onRetry: callbacks.navigation.retryAgent,
  };
}
