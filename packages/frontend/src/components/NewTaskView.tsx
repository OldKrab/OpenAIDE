import { newTaskPreparationKey } from "../state/newTaskPreparationContext";
import { CircleAlert, FolderOpen, FolderPlus, FolderX, GitBranch, LoaderCircle, ShieldOff } from "lucide-react";
import { useState } from "react";
import type { AppPreferencesRecord, ConfigOptionCurrentValue } from "@openaide/app-shell-contracts";
import {
  agentOptions,
  moveAttachment,
  newTaskDraftAttachments,
  type AgentOption,
  type ComposerSelection,
  type ProjectOption,
} from "../state/composerOptions";
import { configOptionsMutable, configOptionsSettled, selectedModelLabel } from "../state/configOptionState";
import type { AppState, NewTaskState, TaskComposerInput } from "../state/store";
import { AgentIcon } from "./AgentIcon";
import { Composer } from "./Composer";
import { composerAttachmentReadiness, composerAvailability, composerCanSubmit } from "./composerAvailability";
import { MenuButton, Selector } from "./ComposerPrimitives";
import type { TaskFileBrowserCallbacks } from "./appControllerCallbackTypes";
import { NewTaskStartingView } from "./NewTaskStartingView";
import { newTaskStatusLabel } from "./taskSurfaceHelpers";
import { TaskWorkspacePicker } from "./TaskWorkspacePicker";
import { PopupMenu, PopupPanel } from "./Popup";
import { AgentRecoveryPanel, agentRecoveryKind, type AgentRecoveryActions } from "./AgentRecovery";
import { WorkspaceSetupPrompt } from "./WorkspaceSetupPrompt";

type NewTaskContextMenu = "project" | "workspace" | "agent";
export type ProjectContextMode = "fixed" | "selectable";

export type NewTaskViewState = {
  newTask: NewTaskState;
  taskIntent?: ReturnType<typeof import("./useTaskIntent").useTaskIntent>;
  preparedTaskInput?: TaskComposerInput;
  projects: AppState["projects"];
  tasks: AppState["tasks"];
  worktreeRepositories: AppState["worktreeRepositories"];
  snapshot?: AppState["snapshot"];
  workspaceRootsLoaded: boolean;
};

export type NewTaskViewIntents = {
  changePrompt: (prompt: string) => void;
  dismissError?: () => void;
  reportAttachmentError: (message?: string) => void;
  selectAgent: (agentId: string, agentLabel?: string) => void;
  selectIsolation: (isolation: ComposerSelection["isolation"]) => void;
  selectProject: (project: ProjectOption) => void;
  selectWorkspace: (workspace: { path: string; label: string; projectId: string }) => void;
  selectWorktree: (worktree: { worktreeId?: string; label: string; path: string }) => void;
  refreshWorktrees: (project: ProjectOption) => Promise<void>;
  createWorktree: (project: ProjectOption, draft: { name: string; base: import("@openaide/app-server-client").WorktreeBaseSelection; branch?: string }, onProgress?: (operation: import("@openaide/app-server-client").WorktreeOperationSnapshot) => void) => Promise<import("@openaide/app-server-client").WorktreeSummary>;
  recreateWorktree: (project: ProjectOption, worktreeId: string, draft: { base: import("@openaide/app-server-client").WorktreeBaseSelection; branch?: string }, onProgress?: (operation: import("@openaide/app-server-client").WorktreeOperationSnapshot) => void) => Promise<import("@openaide/app-server-client").WorktreeSummary>;
  removeWorktree: (repositoryId: string, worktreeId: string) => Promise<void>;
  removalPreflight: (repositoryId: string, worktreeId: string) => Promise<import("@openaide/app-server-client").WorktreeRemovalPreflight>;
  renameWorktree: (repositoryId: string, worktreeId: string, name: string) => Promise<void>;
  openFolder?: (repositoryId: string, worktreeId: string) => void;
  loadProjectTasks?: (projectId: string) => Promise<import("@openaide/app-shell-contracts").TaskSummary[]>;
  openTask: (taskId: string) => void;
};

export function NewTaskView({
  intents,
  state,
  onSelectConfigOption,
  onCancelTask,
  onOrderAttachments,
  onRemoveAttachment,
  onSubmitTask,
  agents,
  agentRecoveryActions,
  loadingProjects = false,
  onOpenWorkspaceFolder,
  onAddProject,
  onCheckProject,
  onLoadComposerHistory,
  onManageWorktrees,
  onRemoveProject,
  onRetryPreparation,
  onResolveConfigPreferences,
  submitShortcut,
  fileBrowser,
  focusRequestKey,
  projectContextMode = "selectable",
}: {
  state: NewTaskViewState;
  intents: NewTaskViewIntents;
  fileBrowser?: TaskFileBrowserCallbacks;
  projectContextMode?: ProjectContextMode;
  focusRequestKey?: number;
  loadingProjects?: boolean;
  onOpenWorkspaceFolder?: () => void;
  onAddProject?: () => void;
  onCheckProject?: (projectId: string) => Promise<void>;
  onLoadComposerHistory?: () => Promise<string[]>;
  onManageWorktrees?: (projectId: string) => void;
  onRemoveProject?: (projectId: string) => void;
  onRetryPreparation?: () => void;
  onResolveConfigPreferences?: (action: "retry" | "useCurrentSettings") => Promise<void>;
  onSelectConfigOption: (configId: string, value: ConfigOptionCurrentValue) => void;
  onCancelTask?: () => void;
  onOrderAttachments?: (order: string[]) => void;
  onRemoveAttachment: (attachmentId: string) => void;
  onSubmitTask: (draft: { prompt: string; context: AppState["newTask"]["context"] }) => void;
  agents?: AgentOption[];
  agentRecoveryActions?: AgentRecoveryActions;
  submitShortcut: AppPreferencesRecord["composer_submit_shortcut"];
}) {
  const [openContextMenu, setOpenContextMenu] = useState<NewTaskContextMenu | undefined>();
  const [checkingProject, setCheckingProject] = useState(false);
  if (onOpenWorkspaceFolder) {
    return (
      <section className="task-surface new-task-surface" aria-label="New task">
        <div className="new-task-center">
          <WorkspaceSetupPrompt onOpenFolder={onOpenWorkspaceFolder} />
        </div>
      </section>
    );
  }
  const agentChoices = agents?.length ? agents : agentOptions;
  const selectedAgent = agentChoices.find((agent) => agent.id === state.newTask.selection.agentId);
  const recoveryKind = agentRecoveryKind(selectedAgent, state.snapshot?.preparation);
  const projectChoices = state.projects;
  const selectedProject = projectChoices.find((project) => project.projectId === state.newTask.selection.projectId);
  const isolationAvailable = selectedProject?.worktreeRepositoryId !== undefined;
  const selectedRepository = selectedProject?.worktreeRepositoryId
    ? state.worktreeRepositories[selectedProject.worktreeRepositoryId]
    : undefined;
  const selectedWorktree = selectedRepository?.worktrees.find((worktree) => worktree.worktreeId === state.newTask.selection.worktreeId);
  const worktreeSelected = Boolean(state.newTask.selection.worktreeId);
  const worktreeLoading = worktreeSelected && !selectedRepository;
  const worktreeUnavailable = Boolean(worktreeSelected && selectedRepository
    && (!selectedWorktree || selectedWorktree.availability === "unavailable"));
  const taskWorkspaceLabel = worktreeSelected
    ? selectedWorktree?.name ?? state.newTask.selection.workspaceLabel ?? "Workspace unavailable"
    : "No isolation";
  const preparedTaskId = state.snapshot && !state.snapshot.task.has_messages ? state.snapshot.task.task_id : undefined;
  const intent = state.taskIntent;
  const suspended = state.snapshot?.preparation?.kind === "preparing" && state.snapshot.preparation.suspended;
  const draftKey = newTaskPreparationKey(state);
  const cold = intent && !intent.requested && (!preparedTaskId || suspended);
  const preparedConfigOptions = preparedTaskId ? state.snapshot?.agent_config : undefined;
  // Only the currently leased session can supply displayed controls.
  const currentConfigOptions = preparedConfigOptions ?? {
    agent_id: state.newTask.selection.agentId,
    options: [],
    status: state.newTask.configOptionsError || state.newTask.configOptions?.status === "failed" ? "failed" as const : "loading" as const,
    error: state.newTask.configOptionsError ?? (state.newTask.configOptions?.status === "failed" ? state.newTask.configOptions.error : undefined),
  };
  const configOptionsLoading = !configOptionsSettled(currentConfigOptions)
    && currentConfigOptions.status !== "failed";
  const composerConfigOptionsError = currentConfigOptions?.status === "failed"
    ? currentConfigOptions.error
    : preparedTaskId ? undefined : state.newTask.configOptionsError;
  const composerConfigOptions = currentConfigOptions && (
    currentConfigOptions.options.length > 0 || currentConfigOptions.status !== "ready"
  ) ? currentConfigOptions : configOptionsLoading
    ? {
        agent_id: state.newTask.selection.agentId,
        options: [],
        status: "loading" as const,
      }
    : composerConfigOptionsError
      ? {
          agent_id: state.newTask.selection.agentId,
          error: composerConfigOptionsError,
          options: [],
          status: "failed" as const,
        }
      : undefined;
  const preparedTaskAttachments = state.preparedTaskInput?.context ?? [];
  const composerAttachments = state.newTask.submitting
    ? state.newTask.pending?.context ?? []
    : newTaskDraftAttachments(state.newTask, preparedTaskAttachments);
  const externalPrompt = state.newTask.submitting
    ? state.newTask.pending?.prompt ?? ""
    : state.newTask.prompt;
  const composerPrompt = externalPrompt;
  const needsProject = !state.newTask.selection.projectId;
  const fixedProjectContext = projectContextMode === "fixed";
  const openingNativeSession = state.newTask.nativeSessions.adoptingSessionId !== undefined;
  const projectSelectorLabel = selectedProject?.label
    ?? (state.newTask.selection.projectId ? state.newTask.selection.workspaceLabel : loadingProjects ? "Loading workspaces…" : "Choose workspace");
  const needsWorkspace = state.workspaceRootsLoaded && state.projects.length === 0 && state.newTask.selection.workspaceRoot.trim().length === 0;
  const projectUnavailable = selectedProject?.available === false;
  const waitStatus = newTaskStatusLabel({
    openingNativeSession,
    submitting: state.newTask.submitting,
  });
  // Keep local drafting available while capability discovery is pending; block only
  // when the selected prepared Task explicitly reports that Images are unsupported.
  const imageAttachmentsAllowed = suspended || state.snapshot?.input_capabilities?.image !== false;
  // Unknown until a prepared Task reports it: the mic waits for true, and a draft voice
  // message blocks Send only once the prepared Task reports false.
  const voiceMessagesAllowed = suspended ? undefined : state.snapshot?.input_capabilities?.audio;
  const baseAvailability = composerAvailability({
    allowEditingWhileSendBlocked: true,
    ...composerAttachmentReadiness(composerAttachments, {
      imagesAllowed: imageAttachmentsAllowed,
      modelLabel: selectedModelLabel(composerConfigOptions),
      voiceAllowed: voiceMessagesAllowed !== false,
    }),
    connectionStatus: loadingProjects ? "connecting" : "ready",
    contextPlaceholder: projectUnavailable
      ? "Project folder unavailable."
      : worktreeUnavailable
        ? "Workspace unavailable. Choose another workspace."
        : worktreeLoading ? "Loading workspace." : waitStatus ?? "Preparing task.",
    contextReady: !needsProject && !needsWorkspace && !projectUnavailable && !worktreeUnavailable
      && !worktreeLoading && !loadingProjects && !composerConfigOptionsError,
    readyPlaceholder: "Describe the task.",
    sendCapability: preparedTaskId ? state.snapshot?.send_capability : undefined,
    submitPendingLabel: "Task starting",
    submitting: state.newTask.submitting,
  });
  const contextOwnsBlocker = loadingProjects || !state.workspaceRootsLoaded || needsProject || needsWorkspace
    || projectUnavailable || worktreeUnavailable || worktreeLoading
    || configOptionsLoading || composerConfigOptionsError !== undefined;
  // Context and option blockers already render beside the control that resolves
  // them. Keep Send disabled without repeating a generic preparation label.
  const availability = contextOwnsBlocker
    ? { ...baseAvailability, submissionBlockedMessage: undefined, ...(cold ? { placeholder: "Describe the task." } : {}) }
    : baseAvailability;
  const canSubmit = composerCanSubmit(availability, composerPrompt, composerAttachments.length);
  const composerFocusKey = `${focusRequestKey ?? 0}:${canSubmit ? "ready" : "waiting"}`;
  const composerFileBrowser = needsProject || needsWorkspace || projectUnavailable
    || worktreeUnavailable || worktreeLoading || loadingProjects ? undefined : fileBrowser;

  if (!fixedProjectContext && !loadingProjects && projectChoices.length === 0 && onAddProject) {
    return (
      <section className="task-surface new-task-surface" aria-label="New task">
        <div className="no-project-state">
          <span className="no-project-state-icon"><FolderPlus size={20} /></span>
          <h1>No Projects</h1>
          <p>Add a Project folder to start a Task.</p>
          <button onClick={onAddProject} type="button"><FolderPlus size={14} />Add project</button>
        </div>
      </section>
    );
  }

  const submit = (prompt: string) => {
    if (!canSubmit) return;
    onSubmitTask({ prompt, context: composerAttachments });
  };
  const selectContextAndClose = (select: () => void) => {
    select();
    setOpenContextMenu(undefined);
  };
  const composer = (
    <Composer
      attachments={composerAttachments}
      autoFocus
      availability={availability}
      configLocked={configOptionsLoading || !configOptionsMutable(currentConfigOptions)}
      configOptions={cold ? undefined : composerConfigOptions}
      onRequestOptions={cold ? intent?.request : undefined}
      onBusyChange={intent?.setBusy}
      preparationKey={intent?.ready && !needsProject && !needsWorkspace && !projectUnavailable && !worktreeUnavailable
        && !worktreeLoading && !loadingProjects && !state.newTask.error && !composerConfigOptionsError
        && (!preparedTaskId || state.snapshot?.preparation?.kind === "preparing")
        ? draftKey
        : undefined}
      draftKey={draftKey}
      preparationFailed={Boolean(intent && (!intent.ready || recoveryKind || composerConfigOptionsError || state.newTask.error))}
      onResolveConfigPreferences={onResolveConfigPreferences}
      commandCatalog={preparedTaskId ? state.snapshot?.agent_commands : undefined}
      error={state.newTask.error}
      fileBrowser={composerFileBrowser}
      imageAttachmentsAllowed={imageAttachmentsAllowed}
      voiceMessagesAllowed={voiceMessagesAllowed}
      historyScopeKey={state.newTask.selection.projectId
        ? `project:${state.newTask.selection.projectId}`
        : undefined}
      loadComposerHistory={onLoadComposerHistory}
      focusRequestKey={composerFocusKey}
      onCancel={state.newTask.submitting ? onCancelTask : undefined}
      onChange={(value) => {
        intent?.request();
        intents.changePrompt(value);
      }}
      onDismissError={state.newTask.error ? intents.dismissError : undefined}
      onUnsupportedImageAttachment={intents.reportAttachmentError}
      onMoveAttachment={onOrderAttachments ? (attachmentId, targetIndex) => {
        const reordered = moveAttachment(composerAttachments, attachmentId, targetIndex);
        if (reordered !== composerAttachments) onOrderAttachments(reordered.map((attachment) => attachment.local_id));
      } : undefined}
      onRemoveAttachment={onRemoveAttachment}
      onSelectAgent={(agentId) => {
        intents.selectAgent(agentId, agentChoices.find((agent) => agent.id === agentId)?.label);
      }}
      onSelectConfigOption={onSelectConfigOption}
      onRetryConfigOptions={composerConfigOptionsError && selectedAgent && agentRecoveryActions
        ? () => { void agentRecoveryActions.onRetry(selectedAgent.id); }
        : undefined}
      onRetryError={state.newTask.error && state.newTask.errorRetryable ? onRetryPreparation
        : state.newTask.error && !preparedTaskId && intent?.requested ? () => {
          intents.dismissError?.();
          intent.retry();
        } : undefined}
      onSelectIsolation={intents.selectIsolation}
      onSubmit={submit}
      prompt={composerPrompt}
      selection={state.newTask.selection}
      agents={agentChoices}
      submitShortcut={submitShortcut}
      showAgentSelector={false}
      showIsolationSelector={false}
    />
  );

  if (state.newTask.submitting && openingNativeSession) {
    return (
      <NewTaskStartingView
        agentIcon={agentChoices.find((agent) => agent.id === state.newTask.selection.agentId)?.icon}
        agentId={state.newTask.selection.agentId}
        agentName={state.newTask.selection.agentLabel}
        composer={composer}
        openingNativeSession={openingNativeSession}
        workspaceRoot={state.newTask.selection.workspaceRoot}
      />
    );
  }

  return (
    <section
      className="task-surface new-task-surface"
      aria-label="New task"
      data-composer-drop-scope
      onKeyDown={(event) => {
        if (event.key === "Escape") setOpenContextMenu(undefined);
      }}
    >
      <div className="new-task-center">
        <h1>What are we working on?</h1>
        <div className="new-task-context-controls" data-layout={fixedProjectContext ? "fixed" : "sentence"} aria-label="Task start context">
          {!fixedProjectContext ? <span className="new-task-context-word word-work-on">Work on</span> : null}
          {!fixedProjectContext ? <div className={`new-task-context-anchor new-task-context-anchor-project ${openContextMenu === "project" ? "context-menu-open" : ""}`}>
            <PopupPanel
              className="composer-popover new-task-context-menu new-task-project-menu"
              label="Workspace"
              onOpenChange={(nextOpen) => setOpenContextMenu(nextOpen ? "project" : undefined)}
              open={openContextMenu === "project"}
              placement="bottom"
              trigger={(popupTrigger) => (
                <Selector
                  disabled={state.newTask.submitting || (loadingProjects && !selectedProject)}
                  icon={selectedProject?.available === false ? <FolderX size={12} /> : <FolderOpen size={12} />}
                  label={projectSelectorLabel}
                  locked={false}
                  menuOpen={openContextMenu === "project"}
                  popupTrigger={popupTrigger}
                />
              )}
            >
                <div className="new-task-project-menu-toolbar" role="none">
                  <strong>Projects</strong>
                  {onAddProject ? <button onClick={() => { setOpenContextMenu(undefined); onAddProject(); }} type="button"><FolderPlus size={13} />Add</button> : null}
                </div>
                {projectChoices.map((project) => (
                  <MenuButton
                    active={state.newTask.selection.projectId === project.projectId}
                    description={project.available === false
                      ? `Folder unavailable · ${project.workspaceRoot ?? "Path unavailable"}`
                      : project.workspaceRoot}
                    icon={project.available === false ? <FolderX size={13} /> : <FolderOpen size={13} />}
                    key={project.projectId}
                    label={project.label}
                    onClick={() => selectContextAndClose(() => {
                      intents.selectProject(project);
                    })}
                  />
                ))}
            </PopupPanel>
          </div> : null}
          {selectedProject && isolationAvailable ? <div className="new-task-context-phrase">
            {!fixedProjectContext ? <span className="new-task-context-word word-with">with</span> : null}
            <div className={`new-task-context-anchor new-task-context-anchor-workspace ${openContextMenu === "workspace" ? "context-menu-open" : ""}`}>
              <PopupPanel
                className="task-workspace-popup"
                label="Task workspace"
                onOpenChange={(nextOpen) => setOpenContextMenu(nextOpen ? "workspace" : undefined)}
                open={openContextMenu === "workspace"}
                placement="bottom"
                trigger={(popupTrigger) => (
                  <Selector
                    disabled={state.newTask.submitting}
                    icon={state.newTask.selection.worktreeId ? <GitBranch size={12} /> : <ShieldOff size={12} />}
                    label={taskWorkspaceLabel}
                    locked={false}
                    menuOpen={openContextMenu === "workspace"}
                    popupTrigger={popupTrigger}
                  />
                )}
              >
                <TaskWorkspacePicker
                  intents={intents}
                  onClose={() => setOpenContextMenu(undefined)}
                  onManageWorktrees={onManageWorktrees}
                  project={selectedProject}
                  repository={selectedRepository}
                  selectedWorktreeId={state.newTask.selection.worktreeId}
                  tasks={state.tasks}
                />
              </PopupPanel>
            </div>
          </div> : null}
          {!fixedProjectContext ? <span className="new-task-context-word word-using">using</span> : null}
          <div className={`new-task-context-anchor new-task-context-anchor-agent ${openContextMenu === "agent" ? "context-menu-open" : ""}`}>
            <PopupMenu
              className="composer-popover new-task-context-menu"
              label="Agent"
              onOpenChange={(nextOpen) => setOpenContextMenu(nextOpen ? "agent" : undefined)}
              open={openContextMenu === "agent"}
              placement="bottom"
              trigger={(popupTrigger) => (
                <Selector
                  disabled={state.newTask.submitting}
                  icon={(
                    <AgentIcon
                      agentId={selectedAgent?.id ?? state.newTask.selection.agentId}
                      agentName={selectedAgent?.label ?? state.newTask.selection.agentLabel}
                      icon={selectedAgent?.icon}
                      size={12}
                    />
                  )}
                  label={state.newTask.selection.agentLabel}
                  locked={false}
                  menuOpen={openContextMenu === "agent"}
                  popupTrigger={popupTrigger}
                />
              )}
            >
                {agentChoices.filter((agent) => agent.enabled !== false).map((agent) => (
                  <MenuButton
                    active={state.newTask.selection.agentId === agent.id}
                    description={agent.description}
                    icon={<AgentIcon agentId={agent.id} agentName={agent.label} icon={agent.icon} size={13} />}
                    key={agent.id}
                    label={agent.label}
                    onClick={() =>
                      selectContextAndClose(() => {
                        intents.selectAgent(agent.id, agent.label);
                      })
                    }
                  />
                ))}
            </PopupMenu>
          </div>
          {fixedProjectContext && !state.workspaceRootsLoaded ? (
            <span className="new-task-context-progress" role="status">
              <LoaderCircle aria-hidden="true" size={13} /> Loading workspace…
            </span>
          ) : null}
        </div>
        {worktreeUnavailable ? (
          <div className="new-task-context-status" role="status">
            <CircleAlert aria-hidden="true" size={14} />
            <strong>Workspace unavailable</strong>
            <button onClick={() => setOpenContextMenu("workspace")} type="button">Choose workspace</button>
          </div>
        ) : null}
        {projectUnavailable && selectedProject ? <div className="project-unavailable-notice" role="status">
          <FolderX size={17} />
          <span><strong>Project folder unavailable</strong><small>{selectedProject.workspaceRoot}</small></span>
          <span className="project-unavailable-actions">
            {onCheckProject ? <button disabled={checkingProject} onClick={async () => {
              setCheckingProject(true);
              try { await onCheckProject(selectedProject.projectId); }
              finally { setCheckingProject(false); }
            }} type="button">{checkingProject ? "Checking…" : "Check again"}</button> : null}
            {onRemoveProject ? <button onClick={() => onRemoveProject(selectedProject.projectId)} type="button">Remove Project…</button> : null}
          </span>
        </div> : null}
        {recoveryKind && selectedAgent && agentRecoveryActions ? (
          <AgentRecoveryPanel
            actions={agentRecoveryActions}
            agent={selectedAgent}
            kind={recoveryKind}
            returnToNewTask
          />
        ) : null}
        {!recoveryKind || !selectedAgent || !agentRecoveryActions || intent ? composer : null}
        {!recoveryKind && waitStatus && !state.newTask.submitting ? (
          <div className="inline-status" role="status" aria-live="polite">
            <span className="working-status-dots" aria-hidden="true">
              <span />
              <span />
              <span />
            </span>
            <span>{waitStatus}</span>
          </div>
        ) : null}
        {fixedProjectContext && state.workspaceRootsLoaded && (needsProject || needsWorkspace) ? (
          <p className="inline-hint">Open a folder in VS Code to start a task.</p>
        ) : null}
        {!fixedProjectContext && needsWorkspace ? <p className="inline-hint">Enter a workspace path to start a task.</p> : null}
      </div>
    </section>
  );
}
