import { act, create, type ReactTestInstance } from "react-test-renderer";
import type { ComponentProps } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { TaskSnapshot } from "@openaide/app-shell-contracts";
import type { AgentOption } from "../state/composerOptions";
import { selectionWithAgent, selectionWithProject } from "../state/composerOptions";
import { appReducer, type AppAction } from "../state/appReducer";
import { createInitialState as createStoreInitialState, type AppState } from "../state/store";
import { Composer } from "./Composer";
import { NewTaskView as ProductionNewTaskView } from "./NewTaskView";
import type { TaskFileBrowserCallbacks } from "./appControllerCallbackTypes";

beforeEach(() => {
  (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

type TestNewTaskViewProps = Omit<
  ComponentProps<typeof ProductionNewTaskView>,
  "intents" | "onRemoveAttachment" | "state"
> & {
  dispatch: (action: AppAction) => unknown;
  onRemoveAttachment?: ComponentProps<typeof ProductionNewTaskView>["onRemoveAttachment"];
  state: AppState;
};

function NewTaskView({ dispatch, onRemoveAttachment, state, ...props }: TestNewTaskViewProps) {
  const preparedTaskId = state.snapshot?.task.has_messages === false
    ? state.snapshot.task.task_id
    : undefined;
  return (
    <ProductionNewTaskView
      {...props}
      intents={{
        changePrompt: (prompt) => dispatch({ type: "prompt", prompt }),
        reportAttachmentError: (message) => dispatch({
          type: "submit:error",
          message: message ?? "Images can be attached after the Task is open.",
        }),
        selectAgent: (agentId, agentLabel) => dispatch({ type: "newTask:agent", agentId, agentLabel }),
        selectIsolation: (isolation) => dispatch({ type: "newTask:isolation", isolation }),
        selectProject: (project) => dispatch({ type: "newTask:project", project }),
        selectWorkspace: (workspace) => dispatch({ type: "newTask:workspace", workspace }),
        selectWorktree: vi.fn(),
        refreshWorktrees: vi.fn(async () => {}),
        createWorktree: vi.fn(),
        recreateWorktree: vi.fn(),
        removeWorktree: vi.fn(),
        removalPreflight: vi.fn(),
        renameWorktree: vi.fn(),
        openFolder: vi.fn(),
        openTask: vi.fn(),
      }}
      onRemoveAttachment={onRemoveAttachment ?? vi.fn()}
      state={{
        newTask: state.newTask,
        preparedTaskInput: preparedTaskId ? state.taskInputs[preparedTaskId] : undefined,
        projects: state.projects,
        tasks: state.tasks,
        worktreeRepositories: state.worktreeRepositories,
        snapshot: state.snapshot,
        workspaceRootsLoaded: state.workspaceRootsLoaded,
      }}
    />
  );
}

function createInitialState() {
  const state = createStoreInitialState();
  state.newTask.selection = selectionWithAgent(state.newTask.selection, "codex", "Codex");
  return state;
}

describe("NewTaskView", () => {
  it("replaces the unavailable composer while preserving the New Task surface", () => {
    const state = createInitialState();
    state.workspaceRootsLoaded = true;
    const selectedProject = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [selectedProject];
    state.newTask.selection = selectionWithProject(state.newTask.selection, selectedProject);
    const tree = render(
      <NewTaskView
        agentRecoveryActions={{
          onOpenAgentSettings: vi.fn(),
          onOpenExternal: vi.fn(),
          onRetry: vi.fn(async () => false),
        }}
        agents={[{
          id: "codex",
          label: "Codex",
          description: "Code agent",
          icon: "openai",
          status: "setupRequired",
          setupReason: "nodeJsRequired",
        }]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(textContent(tree)).toContain("Codex needs Node.js");
    expect(tree.root.findAllByType(Composer)).toHaveLength(0);
    expect(tree.root.findByProps({ "aria-label": "New task" })).toBeDefined();
  });

  it("uses fixed VS Code workspace context without rendering project selection", () => {
    const state = createInitialState();
    state.workspaceRootsLoaded = true;
    state.newTask.selection = {
      ...state.newTask.selection,
      projectId: "project_1",
      workspaceLabel: "OpenAIDE",
      workspaceRoot: "/workspace/OpenAIDE",
    };
    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        projectContextMode="fixed"
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(textContent(tree)).not.toContain("Choose workspace");
    expect(tree.root.findAllByProps({ className: "new-task-context-anchor new-task-context-anchor-project " })).toHaveLength(0);
    expect(buttonWithText(tree, "Codex")).toBeDefined();
  });

  it("replaces New Task controls with an actionable folder setup state", () => {
    const state = createInitialState();
    state.workspaceRootsLoaded = true;
    const onOpenWorkspaceFolder = vi.fn();
    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onOpenWorkspaceFolder={onOpenWorkspaceFolder}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        projectContextMode="fixed"
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(textContent(tree)).toContain("Open a folder to start a task");
    expect(textContent(tree)).not.toContain("What are we working on?");
    expect(tree.root.findAllByType(Composer)).toHaveLength(0);

    act(() => buttonWithText(tree, "Open Folder").props.onClick());
    expect(onOpenWorkspaceFolder).toHaveBeenCalledOnce();
  });

  it("shows three available recent Projects, alphabetical others and unavailable folders last", () => {
    const state = createInitialState();
    const selected = { projectId: "b", label: "Bravo" };
    state.projects = [
      { projectId: "off", label: "Absent", available: false },
      selected,
      { projectId: "z", label: "Zulu" },
      { projectId: "a", label: "alpha" },
      { projectId: "d", label: "Delta" },
      { projectId: "c", label: "Charlie" },
    ];
    state.newTask.selection = selectionWithProject(state.newTask.selection, selected);
    state.newTask.nativeSessions.recentProjectIds = ["off", "z", "gone", "c", "d", "b"];
    const dispatch = vi.fn();
    const tree = render(
      <NewTaskView agents={[]} dispatch={dispatch} onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()} state={state} submitShortcut="mod_enter" />,
    );
    act(() => buttonWithText(tree, "Bravo").props.onClick());
    const choices = tree.root.findAllByType("button").filter((button) => button.props.role === "menuitemradio");
    expect(choices.map((button) => nodeText(button.findByType("strong"))))
      .toEqual(["Zulu", "Charlie", "Delta", "alpha", "Bravo", "Absent"]);
    expect(choices.filter((button) => button.props["aria-checked"])).toEqual([choices[4]]);
    act(() => choices[0]!.props.onClick());
    expect(dispatch).toHaveBeenCalledWith({ type: "newTask:project", project: state.projects[2] });
  });

  it("renders backend-provided project and agent choices in the context selectors", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    const agents: AgentOption[] = [
      { id: "codex", label: "Codex", description: "Code agent", icon: "openai", enabled: true },
      { id: "opencode", label: "OpenCode", description: "OpenCode agent", icon: "terminal", enabled: true },
    ];
    const tree = render(
      <NewTaskView
        agents={agents}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    const selectedAgentTrigger = buttonWithText(tree, "Codex");
    expect(selectedAgentTrigger.findAllByProps({ className: "agent-brand-icon openai-agent-icon" })).toHaveLength(1);

    act(() => buttonWithText(tree, "OpenAIDE").props.onClick());
    expect(menuLabels(tree)).toContain("OpenAIDE");

    act(() => buttonWithText(tree, "Codex").props.onClick());
    expect(menuLabels(tree)).toEqual(expect.arrayContaining(["Codex", "OpenCode"]));
  });

  it("shows the Claude mark for Claude Code in the Agent menu even with a stale catalog icon", () => {
    const state = createInitialState();
    const agents: AgentOption[] = [
      { id: "codex", label: "Codex", description: "Code agent", icon: "openai", enabled: true },
      { id: "claude-code", label: "Claude Code", description: "Claude agent", icon: "sparkles", enabled: true },
    ];
    const tree = render(
      <NewTaskView
        agents={agents}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    act(() => buttonWithText(tree, "Codex").props.onClick());
    expect(buttonWithText(tree, "Claude Code").findAllByProps({ className: "agent-brand-icon claude-agent-icon" })).toHaveLength(1);
  });

  it("omits Isolation when the selected Project does not support worktrees", () => {
    const state = createInitialState();
    const project = {
      projectId: "project_docs",
      label: "docs",
      workspaceRoot: "/workspace/docs",
    };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);

    const tree = render(
      <NewTaskView
        agents={[{ id: "codex", label: "Codex", description: "Code agent", enabled: true, icon: "openai" }]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(textContent(tree)).toContain("Work on docs using Codex");
    expect(textContent(tree)).not.toContain("No isolation");
    expect(textContent(tree)).not.toContain("with");
  });

  it("shows the selected Project worktrees after changing New Task Project context", () => {
    let state = createInitialState();
    const webProject = { projectId: "project_web", label: "Web", workspaceRoot: "/workspace/web" };
    const apiProject = {
      projectId: "project_api",
      label: "API",
      workspaceRoot: "/workspace/api",
      worktreeRepositoryId: "repository_api",
      projectWorktreeId: "worktree_api_root",
    };
    state.projects = [webProject, apiProject];
    state.newTask.selection = selectionWithProject(state.newTask.selection, webProject);
    state.worktreeRepositories.repository_api = {
      repositoryId: "repository_api" as never,
      revision: 1,
      bases: [],
      worktrees: [{
        worktreeId: "worktree_api_root" as never,
        name: "API",
        path: "/workspace/api",
        forgotten: false,
        ownership: "external",
        isMain: true,
        head: { kind: "branch", name: "main", commit: "8ea7d1c000000000" },
        availability: "available",
        projectIds: ["project_api" as never],
        linkedTaskCount: 0,
        runningTaskCount: 0,
      }, {
        worktreeId: "worktree_api_feature" as never,
        name: "API feature",
        path: "/workspace/api-feature",
        forgotten: false,
        ownership: "external",
        isMain: false,
        head: { kind: "branch", name: "feature/api", commit: "8ea7d1c000000000" },
        availability: "available",
        projectIds: [],
        linkedTaskCount: 0,
        runningTaskCount: 0,
      }],
    };
    const dispatch = vi.fn((action: AppAction) => {
      state = appReducer(state, action);
    });
    const view = () => (
      <NewTaskView
        agents={[]}
        dispatch={dispatch}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />
    );
    const tree = render(view());

    act(() => buttonWithText(tree, "Web").props.onClick());
    act(() => buttonWithText(tree, "API").props.onClick());
    act(() => tree.update(view()));
    act(() => buttonWithText(tree, "No isolation").props.onClick());

    expect(buttonWithText(tree, "API feature")).toBeDefined();
  });

  it("does not synthesize authoritative workspace choices from Task history", () => {
    const state = createInitialState();
    state.tasks = [{
      agent_id: "codex",
      agent_name: "Codex",
      created_at: "2026-05-22T00:00:00.000Z",
      isolation: "local",
      last_activity: "2026-05-22T00:00:00.000Z",
      message_history_version: 1,
      has_messages: true,
      project_id: "project_1",
      project_label: "OpenAIDE",
      status: "inactive",
      task_id: "task_1",
      task_version: 1,
      title: "Existing task",
      unread: false,
      pinned: false,
      updated_at: "2026-05-22T00:00:00.000Z",
      workspace_root: "",
    }];
    state.newTask.selection = {
      ...state.newTask.selection,
      projectId: "project_1",
      workspaceLabel: "OpenAIDE",
    };
    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    act(() => buttonWithText(tree, "OpenAIDE").props.onClick());
    expect(menuLabels(tree)).not.toContain("OpenAIDE");

    act(() => buttonWithText(tree, "Codex").props.onClick());
    expect(menuLabels(tree).length).toBeGreaterThan(0);
  });

  it("shows workspace loading instead of a final empty workspace selector before App Server state arrives", () => {
    const state = createInitialState();
    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        loadingProjects
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(buttonWithText(tree, "Loading workspaces…").props.disabled).toBe(true);
    expect(textContent(tree).match(/Loading workspaces/g)).toHaveLength(1);
    expect(textContent(tree)).not.toContain("Preparing task");
  });


  it("allows sending after a new workspace path is selected", () => {
    const state = createInitialState();
    state.workspaceRootsLoaded = true;
    state.newTask.selection = {
      ...state.newTask.selection,
      projectId: "project-fe42cc83da346a18",
      workspaceRoot: "/workspace/new-app",
      workspaceLabel: "new-app",
    };
    state.newTask.prompt = "Start in a new workspace";
    state.snapshot = taskSnapshot("task_1", false);
    const onSubmitTask = vi.fn();

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={onSubmitTask}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    const send = tree.root.findByProps({ "aria-label": "Send message" });
    expect(send.props.disabled).toBe(false);

    act(() => send.props.onClick());

    expect(onSubmitTask).toHaveBeenCalledWith({ prompt: "Start in a new workspace", context: [] });
  });

  it("focuses the prompt composer when the new-task surface opens", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(tree.root.findByType(Composer).props.autoFocus).toBe(true);
  });

  it("blocks submit while App Server project state is still loading", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    const onSubmitTask = vi.fn();
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.newTask.prompt = "Start too early";

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        loadingProjects
        onSelectConfigOption={vi.fn()}
        onSubmitTask={onSubmitTask}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    const send = tree.root.findByProps({ "aria-label": "Send message" });
    expect(buttonWithText(tree, "OpenAIDE").props.disabled).toBe(false);
    expect(send.props.disabled).toBe(true);

    act(() => send.props.onClick());

    expect(onSubmitTask).not.toHaveBeenCalled();
  });

  it("preserves the draft but blocks submit when the selected worktree disappears", () => {
    const state = createInitialState();
    const project = {
      projectId: "project_1",
      label: "OpenAIDE",
      workspaceRoot: "/workspace/OpenAIDE",
      available: true,
      worktreeRepositoryId: "repository_1",
      projectWorktreeId: "worktree_root",
    };
    state.projects = [project];
    state.newTask.selection = {
      ...selectionWithProject(state.newTask.selection, project),
      worktreeId: "worktree_removed",
      workspaceLabel: "Sidebar scrolling",
      workspaceRoot: "/workspace/OpenAIDE-sidebar",
      isolation: "git_worktree",
    };
    state.worktreeRepositories.repository_1 = {
      repositoryId: "repository_1" as never,
      revision: 2,
      bases: [],
      worktrees: [],
    };
    state.newTask.prompt = "Keep this draft";
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    const onSubmitTask = vi.fn();

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={onSubmitTask}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(textContent(tree)).toContain("Workspace unavailable");
    expect(textContent(tree)).not.toContain("Choose another workspace to keep this draft");
    expect(buttonWithText(tree, "Choose workspace")).toBeDefined();
    expect(editorHtml(tree)).toBe("Keep this draft");
    expect(tree.root.findByProps({ "aria-label": "Send message" }).props.disabled).toBe(true);
  });

  it("blocks a typed task while authoritative Agent preparation is loading", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    const onSubmitTask = vi.fn();
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = undefined;
    state.newTask.configOptionsLoading = true;
    state.newTask.prompt = "Start without waiting for optional model options";
    state.snapshot = {
      ...taskSnapshot("task_1", false),
      agent_config: { agent_id: "codex", options: [], status: "loading" },
      send_capability: { state: "loading" },
    };

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={onSubmitTask}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    const send = tree.root.findByProps({ "aria-label": "Send message" });
    expect(send.props.disabled).toBe(true);

    act(() => send.props.onClick());

    expect(onSubmitTask).not.toHaveBeenCalled();
  });

  it("reserves the Composer options slot while Agent options load", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptionsLoading = true;

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    const status = tree.root.findByProps({ className: "composer-options-status" });
    expect(statusLabel(status)).toBe("Connecting to Codex…");
    expect(status.parent?.props.className).toContain("composer-adaptive-options");
    expect(textContent(tree)).toContain("Connecting to Codex…");
    expect(textContent(tree)).not.toContain("Preparing task");
  });

  it("explains that options are waiting for the managed Codex integration", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptionsLoading = true;

    const tree = render(
      <NewTaskView
        agents={[{
          id: "codex",
          label: "Codex",
          description: "Code agent",
          icon: "openai",
          status: "installing",
        }]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    const status = tree.root.findByProps({ className: "composer-options-status" });
    expect(status.props["aria-busy"]).toBe(true);
    expect(statusLabel(status)).toBe("Installing the Codex integration…");
    expect(textContent(tree)).not.toContain("Loading options…");
  });

  it("keeps Agent option failure and Retry in the options slot", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    const retry = vi.fn(async () => true);
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = {
      agent_id: "codex",
      error: "Backend detail",
      options: [],
      status: "failed",
    };

    const tree = render(
      <NewTaskView
        agentRecoveryActions={{
          onOpenAgentSettings: vi.fn(),
          onOpenExternal: vi.fn(),
          onRetry: retry,
        }}
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    const status = tree.root.findByProps({ className: "composer-options-status error" });
    expect(statusLabel(status)).toBe("Couldn’t load options");
    expect(status.parent?.props.className).toContain("composer-adaptive-options");
    expect(textContent(tree)).not.toContain("Preparing task");
    act(() => status.findByType("button").props.onClick());
    expect(retry).toHaveBeenCalledWith("codex");
    expect(textContent(tree)).not.toContain("Backend detail");
  });

  it("keeps a failed task start beside Send and retries with the preserved draft", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    const onSubmitTask = vi.fn();
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.newTask.prompt = "Keep this draft";
    state.newTask.error = "Couldn’t start task";
    state.newTask.errorRetryable = true;

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onRetryPreparation={() => onSubmitTask({ context: [], prompt: state.newTask.prompt })}
        onSubmitTask={onSubmitTask}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    const status = tree.root.findByProps({ className: "composer-footer-status error" });
    expect(status.parent?.props.className).toBe("composer-footer");
    act(() => status.findByType("button").props.onClick());
    expect(onSubmitTask).toHaveBeenCalledWith({ context: [], prompt: "Keep this draft" });
    expect(editorHtml(tree)).toBe("Keep this draft");
  });

  it("does not turn a local attachment error into a task retry", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.newTask.error = "Unable to attach image";

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onRetryPreparation={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    const status = tree.root.findByProps({ className: "composer-footer-status error" });
    expect(status.findAllByType("button")).toHaveLength(0);
  });

  it("hides old Agent controls while a replacement Prepared Task connects", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = {
      agent_id: "codex",
      options: [{
        category: "model",
        kind: "select",
        current_value: { type: "id", value: "preserved-model" },
        id: "model",
        label: "Model",
        values: [{ id: "preserved-model", label: "Preserved model" }],
      }],
      status: "ready",
    };
    state.snapshot = {
      ...taskSnapshot("task_replacement", false),
      agent_config: { agent_id: "codex", options: [], status: "loading" },
      send_capability: { state: "loading" },
    };

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(composerControlLabels(tree)).not.toContain("Preserved model");
    expect(textContent(tree)).toContain("Connecting to Codex…");
  });

  it("preserves typed new-task text after the New Task is prepared", () => {
    let state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    const dispatch = vi.fn((action: AppAction) => {
      state = appReducer(state, action);
    });
    const onSubmitTask = vi.fn();
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.snapshot = taskSnapshot("task_1", false);

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={dispatch}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={onSubmitTask}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    act(() => tree.root.findByType(Composer).props.onChange("Fix the typing lag"));

    expect(dispatch).toHaveBeenCalledWith({ type: "prompt", prompt: "Fix the typing lag" });
    state.newTask.prompt = "Fix the typing lag";

    act(() => tree.update(
      <NewTaskView
        agents={[]}
        dispatch={dispatch}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={onSubmitTask}
        state={state}
        submitShortcut="mod_enter"
      />,
    ));

    act(() => tree.root.findByProps({ "aria-label": "Send message" }).props.onClick());

    expect(onSubmitTask).toHaveBeenCalledWith({ prompt: "Fix the typing lag", context: [] });
  });

  it("keeps file attachment actions disabled while project state is still loading", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        fileBrowser={fileBrowserCallbacks()}
        loadingProjects
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(tree.root.findByProps({ "aria-label": "Add context" }).props.disabled).toBe(true);
  });

  it("enables image upload without exposing workspace attachments when project context is ready", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.snapshot = taskSnapshot("task_1", false);

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        fileBrowser={fileBrowserCallbacks()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    act(() => tree.root.findByProps({ "aria-label": "Add context" }).props.onClick());

    expect(tree.root.findAllByType("strong").some((node) => node.children.join("") === "Workspace files")).toBe(false);
    expect(menuButtonByStrongLabel(tree, "Attach images").props.disabled).toBeFalsy();
    expect(tree.root.findByProps({ type: "file", accept: "image/*" }).props.disabled).toBeFalsy();
  });

  it("renders prepared Task image previews without a visible file name", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.snapshot = taskSnapshot("task_1", false);
    state.newTask.prompt = "Explain this";
    state.newTask.context = [{
        kind: "image",
        label: "pasted.png",
        local_id: "attachment_1",
        preview_url: "data:image/png;base64,AQID",
        payload: { data: "AQID", mimeType: "image/png" },
      }];

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(textContent(tree)).not.toContain("pasted.png");
    expect(tree.root.findByProps({ className: "composer-image-preview" }).props.src).toBe("data:image/png;base64,AQID");
    expect(editorHtml(tree)).toBe("Explain this");
  });

  it("renders prepared Task files beside Images with the same attachment tile vocabulary", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.snapshot = taskSnapshot("task_1", false);
    state.newTask.context = [{
      kind: "image",
      label: "diagram.png",
      local_id: "image-1",
      preview_url: "data:image/png;base64,AQID",
      payload: { data: "AQID", mimeType: "image/png" },
    }];
    state.taskInputs.task_1 = {
      prompt: "Inspect both",
      context: [{
        kind: "file",
        label: "notes.md",
        local_id: "file-1",
        app_server_handle_id: "attachment-handle-1" as never,
      }],
    };

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(textContent(tree)).toContain("notes.md");
    expect(tree.root.findAll((node) => node.props.className?.includes("composer-attachment-tile")))
      .toHaveLength(2);
    const composerHtml = JSON.stringify(tree.toJSON());
    expect(composerHtml.indexOf("notes.md")).toBeLessThan(composerHtml.indexOf("composer-editor"));
  });

  it("allows a prepared New Task to send a valid Image without text", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.newTask.context = [{
      kind: "image",
      label: "pasted.png",
      local_id: "attachment_1",
      preview_url: "data:image/png;base64,AQID",
      payload: { data: "AQID", mimeType: "image/png" },
    }];
    state.snapshot = { ...taskSnapshot("task_1", false), input_capabilities: { image: true } };

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(textContent(tree)).not.toContain("Add a message for this Agent.");
    expect(tree.root.findByProps({ "aria-label": "Send message" }).props.disabled).toBe(false);
  });

  it("allows a prepared New Task to send a file without Image capability", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.newTask.context = [{
      kind: "file",
      label: "model.bin",
      local_id: "file-1",
      app_server_handle_id: "attachment-handle-1" as never,
    }];
    state.snapshot = { ...taskSnapshot("task_1", false), input_capabilities: { image: false } };

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(textContent(tree)).not.toContain("does not accept images");
    expect(textContent(tree)).not.toContain("Attached context is not ready");
    expect(tree.root.findByProps({ "aria-label": "Send message" }).props.disabled).toBe(false);
  });

  it("keeps attachment sending disabled while authoritative capability is loading", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.newTask.context = [{
        kind: "image",
        label: "pasted.png",
        local_id: "attachment_1",
        preview_url: "data:image/png;base64,AQID",
        payload: { data: "AQID", mimeType: "image/png" },
      }];
    state.snapshot = {
      ...taskSnapshot("task_1", false),
      send_capability: { state: "loading" },
    };

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(textContent(tree)).not.toContain("Add a message for this Agent.");
    expect(tree.root.findByProps({ "aria-label": "Send message" }).props.disabled).toBe(true);
  });

  it("sends an attachment-only image when the prepared Task supports it", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.newTask.context = [{
      kind: "image",
      label: "pasted.png",
      local_id: "attachment_1",
      preview_url: "data:image/png;base64,AQID",
      payload: { data: "AQID", mimeType: "image/png" },
    }];
    state.snapshot = {
      ...taskSnapshot("task_1", false),
      send_capability: { state: "ready" },
      input_capabilities: { image: true },
    };
    const onSubmitTask = vi.fn();

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={onSubmitTask}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    const send = tree.root.findByProps({ "aria-label": "Send message" });
    expect(send.props.disabled).toBe(false);

    act(() => send.props.onClick());

    expect(onSubmitTask).toHaveBeenCalledWith({ prompt: "", context: state.newTask.context });
  });

  it("requests composer focus when a typed draft becomes sendable after project state loads", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.prompt = "Ready after options";
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        loadingProjects
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="enter"
      />,
    );
    const waitingFocusKey = tree.root.findByType(Composer).props.focusRequestKey;

    act(() => {
      state.snapshot = taskSnapshot("task_1", false);
      tree.update(
        <NewTaskView
          agents={[]}
          dispatch={vi.fn()}
          onSelectConfigOption={vi.fn()}
          onSubmitTask={vi.fn()}
          state={state}
          submitShortcut="enter"
        />,
      );
    });

    expect(waitingFocusKey).toBe("0:waiting");
    expect(tree.root.findByType(Composer).props.focusRequestKey).toBe("0:ready");
  });

  it("keeps submitted content in the disabled composer until Backend acceptance", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.newTask.prompt = "";
    state.newTask.context = [];
    state.newTask.pending = {
      prompt: "Do not erase this",
      context: [{
        kind: "file",
        label: "pasted.png",
        local_id: "attachment_1",
        app_server_handle_id: "attachment-handle-image" as never,
        preview_url: "data:image/png;base64,AQID",
      }],
    };
    state.newTask.submitting = true;

    const onCancelTask = vi.fn();
    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onCancelTask={onCancelTask}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(editorHtml(tree)).toBe("Do not erase this");
    expect(composerEditor(tree).props["aria-disabled"]).toBe(true);
    expect(composerEditor(tree).props["data-placeholder"]).toBe("Sending.");
    expect(tree.root.findAllByProps({ "aria-label": "Send message" })).toHaveLength(0);
    expect(tree.root.findAllByProps({ "aria-label": "Task status: Starting" })).toHaveLength(0);
    expect(tree.root.findAllByProps({ className: "new-task-starting-status" })).toHaveLength(0);
    expect(tree.root.findAllByProps({ className: "working-status-dots" })).toHaveLength(0);
    expect(tree.root.findByProps({ className: "composer-image-preview" }).props.src).toBe("data:image/png;base64,AQID");
    expect(tree.root.findAllByProps({ "aria-label": "Submitted message" })).toHaveLength(0);
    expect(tree.root.findByProps({ "aria-label": "Task starting" })).toBeTruthy();
    expect(tree.root.findByProps({ className: "composer-send-circle" }).props["data-mode"]).toBe("sending");
    expect(onCancelTask).not.toHaveBeenCalled();
    expect(textContent(tree)).toContain("What are we working on?");
    expect(tree.root.findAllByProps({ className: "new-task-context-controls" })).toHaveLength(1);
  });

  it("labels native-session adoption as opening a task", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.newTask.submitting = true;
    state.newTask.nativeSessions = {
      adoptingSessionId: "session_1",
      items: [],
      groups: [],
      loaded: true,
      loading: false,
    };

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(tree.root.findByProps({ "aria-label": "Opening task" })).toBeTruthy();
    expect(textContent(tree)).toContain("Opening task");
    expect(textContent(tree)).not.toContain("Starting task");
  });

  it("falls back to the new-task draft when an empty prepared Task has no local input yet", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.newTask.prompt = "Still typing";
    state.snapshot = taskSnapshot("task_1", false);

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(editorHtml(tree)).toBe("Still typing");
  });

  it("shows commands from the prepared empty Task when the user types slash", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = { agent_id: "codex", options: [], status: "ready" };
    state.snapshot = {
      ...taskSnapshot("task_1", false),
      agent_commands: {
        agent_id: "codex",
        commands: [{ name: "review", description: "Review changes." }],
        status: "ready",
      },
    };

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    act(() => composerEditor(tree).props.onInput({
      currentTarget: {
        innerText: "/",
        ownerDocument: { getSelection: () => null },
        textContent: "/",
        toggleAttribute: vi.fn(),
      },
    }));

    const picker = tree.root.findByProps({ role: "listbox", "aria-label": "Slash commands" });
    expect(nodeText(picker)).toContain("/review");
  });

  it("uses options from the prepared Task session", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = {
      agent_id: "codex",
      options: [
        {
          category: "mode",
          kind: "select", current_value: { type: "id", value: "agent" },
          id: "mode",
          label: "Mode",
          values: [{ id: "agent", label: "Agent" }],
        },
        {
          category: "model",
          kind: "select", current_value: { type: "id", value: "gpt-5.5" },
          id: "model",
          label: "Model",
          values: [{ id: "gpt-5.5", label: "GPT-5.5" }],
        },
        {
          category: "thought_level",
          kind: "select", current_value: { type: "id", value: "medium" },
          id: "reasoning_effort",
          label: "Reasoning",
          values: [{ id: "medium", label: "Medium" }],
        },
        {
          kind: "select", current_value: { type: "id", value: "off" },
          id: "fast-mode",
          label: "Fast mode",
          values: [{ id: "off", label: "Off" }],
        },
      ],
      status: "ready",
    };
    state.newTask.pending = {
      prompt: "Pending send",
      context: [],
      configOptions: state.newTask.configOptions,
    };
    state.newTask.configOptions = undefined;
    state.newTask.submitting = true;
    state.snapshot = {
      ...taskSnapshot("task_1", false),
      agent_config: {
        agent_id: "codex",
        options: [
          {
            kind: "select", current_value: { type: "id", value: "off" },
            id: "fast-mode",
            label: "fast-mode",
            values: [{ id: "off", label: "Off" }],
          },
          {
            category: "mode",
            kind: "select", current_value: { type: "id", value: "agent" },
            id: "mode",
            label: "mode",
            values: [{ id: "agent", label: "Agent" }],
          },
          {
            category: "thought_level",
            kind: "select", current_value: { type: "id", value: "medium" },
            id: "reasoning_effort",
            label: "reasoning_effort",
            values: [{ id: "medium", label: "Medium" }],
          },
          {
            category: "model",
            kind: "select", current_value: { type: "id", value: "gpt-5.5" },
            id: "model",
            label: "model",
            values: [{ id: "gpt-5.5", label: "GPT-5.5" }],
          },
        ],
        status: "ready",
      },
    };

    const tree = render(
      <NewTaskView
        agents={[]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    expect(composerControlLabels(tree)).toEqual([
      "Off",
      "Agent",
      "Medium",
      "GPT-5.5",
    ]);
  });

  it("dismisses context selector menus on Escape and before composer menu interactions", () => {
    const state = createInitialState();
    const project = { projectId: "project_1", label: "OpenAIDE" };
    state.projects = [project];
    state.newTask.selection = selectionWithProject(state.newTask.selection, project);
    state.newTask.configOptions = {
      agent_id: "codex",
      options: [{
        category: "model",
        kind: "select", current_value: { type: "id", value: "gpt-5.5" },
        id: "model",
        label: "Model",
        values: [{ id: "gpt-5.5", label: "GPT-5.5" }],
      }],
      status: "ready",
    };
    state.snapshot = {
      ...taskSnapshot("task_1", false),
      agent_config: state.newTask.configOptions,
    };
    const tree = render(
      <NewTaskView
        agents={[{ id: "codex", label: "Codex", description: "Code agent", icon: "openai", enabled: true }]}
        dispatch={vi.fn()}
        onSelectConfigOption={vi.fn()}
        onSubmitTask={vi.fn()}
        state={state}
        submitShortcut="mod_enter"
      />,
    );

    act(() => buttonWithText(tree, "Codex").props.onClick());
    expect(menuLabels(tree)).toContain("Codex");

    act(() => tree.root.findByProps({ "aria-label": "New task" }).props.onKeyDown({ key: "Escape" }));
    expect(menuLabels(tree)).not.toContain("Codex");

    act(() => buttonWithText(tree, "Codex").props.onClick());
    act(() => buttonWithText(tree, "Codex").props.onClick());
    act(() => buttonWithText(tree, "GPT-5.5").props.onClick());

    expect(menuLabels(tree)).not.toContain("Codex");
    // An option's menu is named after the option, not its value.
    expect(menuLabels(tree)).toContain("Model");
  });
});

const editorDomByTree = new WeakMap<object, HTMLElement>();

function render(element: React.ReactElement) {
  const editorDom = mockEditorDom();
  let tree: ReturnType<typeof create> | undefined;
  act(() => {
    tree = create(element, {
      createNodeMock: (node) =>
        (node.props as { className?: string }).className === "composer-editor" ? editorDom : null,
    });
  });
  editorDomByTree.set(tree!, editorDom);
  return tree!;
}

function mockEditorDom() {
  let html = "";
  const editor = {
    focus: vi.fn(),
    innerText: "",
    ownerDocument: {
      activeElement: undefined,
      getSelection: () => null,
    },
    textContent: "",
  };
  Object.defineProperty(editor, "innerHTML", {
    get: () => html,
    set: (value: string) => {
      html = value;
      const text = value.replace(/<br>/g, "\n").replace(/<[^>]+>/g, "");
      editor.innerText = text;
      editor.textContent = text;
    },
  });
  return editor as unknown as HTMLElement;
}

function buttonWithText(tree: ReturnType<typeof render>, text: string) {
  const button = tree.root.findAllByType("button").find((node) =>
    nodeText(node).includes(text),
  );
  if (!button) throw new Error(`Button not found: ${text}`);
  return button;
}

function nodeText(node: ReturnType<typeof render>["root"]): string {
  return node.children.map((child) => {
    if (typeof child === "string") return child;
    if (typeof child === "object" && child !== null && "children" in child) return nodeText(child as typeof node);
    return "";
  }).join(" ");
}

function menuLabels(tree: ReturnType<typeof render>) {
  return tree.root
    .findAllByType("strong")
    .map((node) => node.children.join(""));
}

function composerControlLabels(tree: ReturnType<typeof render>) {
  return tree.root.findByType(Composer)
    .findAll((node) => typeof node.props.className === "string"
      && node.props.className.split(" ").includes("composer-pill"))
    .map((control) => nodeText(control).replace(/\s+/g, " ").trim())
    .filter(Boolean);
}

function textContent(tree: ReturnType<typeof render>) {
  return tree.root.findAll((node) => typeof node.type === "string")
    .flatMap((node) => node.children)
    .filter((child): child is string => typeof child === "string")
    .join(" ");
}

function statusLabel(status: ReactTestInstance) {
  return status.findByProps({ className: "composer-options-status-label" }).children.join("");
}

function composerEditor(tree: ReturnType<typeof render>) {
  return tree.root.findByProps({ className: "composer-editor" });
}

function editorHtml(tree: ReturnType<typeof render>) {
  return editorDomByTree.get(tree)?.innerHTML ?? "";
}

function menuButtonByStrongLabel(tree: ReturnType<typeof render>, label: string) {
  const button = tree.root.findAllByType("button").find((node) =>
    node.findAllByType("strong").some((strong) => strong.children.join("") === label),
  );
  if (!button) throw new Error(`Menu button not found: ${label}`);
  return button;
}

function menuButtonsByStrongLabel(tree: ReturnType<typeof render>, label: string) {
  return tree.root.findAllByType("button").filter((node) =>
    node.findAllByType("strong").some((strong) => strong.children.join("") === label),
  );
}

function fileBrowserCallbacks(): TaskFileBrowserCallbacks {
  return {
    ownerKey: "new-task-files:test",
    attachEmbedded: vi.fn(async () => undefined),
    attachFileReference: vi.fn(async () => undefined),
    attachImage: vi.fn(async () => undefined),
    searchFiles: vi.fn(async () => ({ taskId: "task-1" as never, state: "ready" as const, paths: [] })),
    listDirectory: vi.fn(async () => ({ directory: { label: "Workspace", rootId: "root-1" as never }, entries: [] })),
    listRoots: vi.fn(async () => [{ label: "Workspace", rootId: "root-1" as never }]),
  };
}

function taskSnapshot(taskId: string, hasMessages: boolean): TaskSnapshot {
  return {
    lifecycle: hasMessages ? "open" : "prepared",
    permission_policy: "ask_every_time",
    task: {
      task_id: taskId,
      title: "New task",
      status: "inactive",
      task_version: 1,
      message_history_version: 1,
      has_messages: hasMessages,
      unread: false,
      pinned: false,
      created_at: "2026-05-22T00:00:00.000Z",
      updated_at: "2026-05-22T00:00:00.000Z",
      last_activity: "2026-05-22T00:00:00.000Z",
      agent_id: "codex",
      agent_name: "Codex",
      isolation: "local",
      workspace_root: "/workspace",
      project_id: "project_1",
      project_label: "OpenAIDE",
    },
    chat: {
      task_id: taskId,
      items: [],
      has_before: false,
      has_messages: hasMessages,
      total_count: 0,
      version: 1,
    },
    history_sync: { state: "idle", generation: 0 },
    active_requests: [],
    settings_summary: {
      agent_id: "codex",
      isolation: "local",
    },
    send_capability: { state: "ready" },
    revision: 1,
  };
}
