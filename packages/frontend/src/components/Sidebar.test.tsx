import { act, create } from "react-test-renderer";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentListedSession, TaskSummary } from "@openaide/app-shell-contracts";
import type { TaskArchiveOlderCutoff, TaskArchiveOlderResult } from "@openaide/app-server-client";
import type { NativeSessionsState } from "../state/store";
import { navigationGroup, navigationState, sessionRow, taskRow } from "./navigationTestFixtures";
import { Sidebar } from "./Sidebar";
import { SidebarNativeSessionRow } from "./SidebarNativeSessionRow";
import { SidebarProjectTaskGroup } from "./SidebarProjectTaskGroup";
import { SidebarTaskRow } from "./SidebarTaskRow";
import { SidebarTaskPreviewProvider } from "./SidebarTaskPreview";

beforeEach(() => {
  (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

describe("SidebarTaskRow", () => {
  it("previews and confirms Project cleanup in the originating Task menu", async () => {
    const cutoff = task({ task_id: "task_cutoff", title: "Cutoff task" });
    const cutoffReference = {
      kind: "task",
      taskId: "task_cutoff",
    } as TaskArchiveOlderCutoff;
    const preview = archiveOlderResult(cutoffReference, ["older_1", "older_2"]);
    const completed = {
      ...preview,
      archivedTaskIds: preview.eligibleTaskIds,
    };
    const onArchiveOlderTasks = vi.fn()
      .mockResolvedValueOnce(preview)
      .mockResolvedValueOnce(completed);
    const tree = render(
      <SidebarTaskRow
        onArchiveOlderTasks={onArchiveOlderTasks}
        onArchiveTask={vi.fn()}
        onOpenTask={vi.fn()}
        onRestoreTask={vi.fn()}
        showArchived={false}
        task={cutoff}
      />,
    );

    act(() => tree.root.findByProps({ "aria-label": "Task actions for Cutoff task" }).props.onClick());
    await act(async () => buttonWithText(tree, "Archive older tasks…").props.onClick());

    expect(onArchiveOlderTasks).toHaveBeenCalledWith(cutoffReference, true);
    expect(elementTexts(tree, "strong")).toContain("Archive 2 older tasks?");
    expect(elementTexts(tree, "p")).toContain("Only tasks before “Cutoff task” in this project will move to Archive.");

    await act(async () => tree.root.findByProps({ className: "archive-older-confirm" }).props.onClick());

    expect(onArchiveOlderTasks).toHaveBeenLastCalledWith(cutoffReference, false);
    expect(elementTexts(tree, "strong")).toContain("2 tasks archived");
  });

  it("offers session fork only when the Task Agent advertises support", () => {
    const onForkTask = vi.fn();
    const source = task({ task_id: "task_1", title: "Source task" });
    const tree = render(
      <SidebarTaskRow
        canFork
        onArchiveTask={vi.fn()}
        onForkTask={onForkTask}
        onOpenTask={vi.fn()}
        onRestoreTask={vi.fn()}
        showArchived={false}
        task={source}
      />,
    );

    act(() => tree.root.findByProps({ "aria-label": "Task actions for Source task" }).props.onClick());
    act(() => buttonWithText(tree, "Fork session").props.onClick());

    expect(onForkTask).toHaveBeenCalledWith("task_1");
  });

  it("shows the row-local state for an uncertain Task fork", () => {
    const tree = render(
      <SidebarTaskRow
        forkMutation={{ action: "fork", state: "unknown", error: "Fork may have been created." }}
        onArchiveTask={vi.fn()}
        onOpenTask={vi.fn()}
        onRestoreTask={vi.fn()}
        showArchived={false}
        task={task()}
      />,
    );

    expect(tree.root.findByProps({ "aria-label": "Check sessions" }).props.title)
      .toBe("Fork may have been created.");
  });

  it("uses the agent icon as the stable leading marker", () => {
    const tree = render(
      <SidebarTaskRow
        onArchiveTask={vi.fn()}
        onOpenTask={vi.fn()}
        onRestoreTask={vi.fn()}
        showArchived={false}
        task={task({ agent_id: "opencode", agent_name: "OpenCode" })}
      />,
    );

    expect(tree.root.findByProps({ className: "task-agent-icon" }).props["aria-label"]).toBe("Agent: OpenCode");
  });

  it("uses a worktree marker without adding a second task line", () => {
    const tree = render(
      <SidebarTaskRow
        onArchiveTask={vi.fn()}
        onOpenTask={vi.fn()}
        onRestoreTask={vi.fn()}
        showArchived={false}
        task={task({
          worktree_id: "worktree_1",
          worktree_name: "Sidebar scrolling",
          git_ref: "fix/sidebar-scroll",
        })}
      />,
    );

    expect(tree.root.findByProps({ className: "task-agent-icon" }).props["aria-label"])
      .toBe("Agent: Codex");
    expect(tree.root.findByProps({ className: "task-worktree-marker" }).props["aria-label"])
      .toBe("Worktree: Sidebar scrolling");
    expect(tree.root.findAllByProps({ className: "task-title" })).toHaveLength(1);
    expect(tree.root.findAllByProps({ className: "task-subtitle" })).toHaveLength(0);
  });

  it("renders live, waiting, failed, unread, and age states in one trailing slot", () => {
    const renderState = (status: TaskSummary["status"], unread = false) => render(
      <SidebarTaskRow
        onArchiveTask={vi.fn()}
        onOpenTask={vi.fn()}
        onRestoreTask={vi.fn()}
        showArchived={false}
        task={task({ status, task_id: `task_${status}_${unread}`, unread })}
      />,
    );

    const active = renderState("active", true);
    expect(active.root.findByProps({ "aria-label": "In progress" })).toBeDefined();
    expect(active.root.findAllByProps({ className: "task-state-unread-badge" })).toHaveLength(0);
    expect(active.root.findAllByProps({ className: "task-meta-age" })).toHaveLength(0);

    const background = renderState("background");
    expect(background.root.findByProps({ "aria-label": "Background" })).toBeDefined();
    expect(background.root.findAllByProps({ className: "task-state-spinner" })).toHaveLength(0);
    const backgroundUnread = renderState("background", true);
    expect(backgroundUnread.root.findByProps({ "aria-label": "Background, unread" })).toBeDefined();
    expect(backgroundUnread.root.findAllByProps({ className: "task-state-unread-badge" })).toHaveLength(1);

    const waiting = renderState("waiting");
    expect(waiting.root.findByProps({ "aria-label": "Waiting" })).toBeDefined();
    const waitingUnread = renderState("waiting", true);
    expect(waitingUnread.root.findByProps({ "aria-label": "Waiting, unread" })).toBeDefined();
    expect(waitingUnread.root.findAllByProps({ className: "task-state-unread-badge" })).toHaveLength(1);

    const failedUnread = renderState("failed", true);
    expect(failedUnread.root.findByProps({ "aria-label": "Failed, unread" })).toBeDefined();
    expect(failedUnread.root.findAllByProps({ className: "task-state-error" })).toHaveLength(1);

    const unread = renderState("inactive", true);
    expect(unread.root.findByProps({ "aria-label": "Unread" })).toBeDefined();
    expect(unread.root.findAllByProps({ className: "task-state-unread-dot" })).toHaveLength(1);

    const read = renderState("completed");
    expect(read.root.findAllByProps({ className: "task-meta-age" })).toHaveLength(1);
  });

  it("opens selected tasks and exposes Archive beside the Task details action", () => {
    const onOpenTask = vi.fn();
    const onArchiveTask = vi.fn();
    const tree = render(
      <SidebarTaskRow
        activeTaskId="task_1"
        onArchiveTask={onArchiveTask}
        onOpenTask={onOpenTask}
        onRestoreTask={vi.fn()}
        showArchived={false}
        task={task({ task_id: "task_1", unread: true })}
      />,
    );

    const buttons = tree.root.findAllByType("button");
    expect(tree.root.findByProps({ role: "listitem" }).props.className).toBe("task-row task-product-row selected");
    expect(tree.root.findByProps({ "aria-label": "Unread" })).toBeDefined();

    act(() => buttons[0].props.onClick());
    act(() => tree.root.findByProps({ "aria-label": "Task actions for Task" }).props.onClick());
    const menuItems = tree.root.findAllByProps({ role: "menuitem" });
    expect(menuItems).toHaveLength(2);
    expect(menuItems[0].props.className).toBe("task-row-details-action");
    expect(menuItems[1].children).toContain("Archive task");
    act(() => menuItems[1].props.onClick());

    expect(onOpenTask).toHaveBeenCalledWith("task_1");
    expect(onArchiveTask).toHaveBeenCalledWith("task_1");
  });

  it("shows the complete desktop preview content through the Task details action", () => {
    const tree = render(
      <SidebarTaskRow
        onArchiveTask={vi.fn()}
        onOpenTask={vi.fn()}
        onRestoreTask={vi.fn()}
        showArchived={false}
        task={task({
          status: "failed",
          title: "Popup work",
          project_label: "OpenAIDE",
          worktree_id: "worktree_1",
          worktree_name: "Sidebar scrolling",
          git_ref: "fix/sidebar-scroll",
        })}
      />,
    );

    act(() => tree.root.findByProps({ "aria-label": "Task actions for Popup work" }).props.onClick());
    act(() => tree.root.findByProps({ className: "task-row-details-action" }).props.onClick());

    const details = tree.root.findByProps({ className: "task-row-details" });
    const text = details.findAllByType("strong").map((item) => item.children.join(""));
    expect(text).toEqual(["Popup work", "OpenAIDE", "Sidebar scrolling"]);
    expect(details.findByProps({ className: "task-preview-state" }).children).toContain("Failed");
    expect(details.findByType("em").children).toContain("fix/sidebar-scroll");
  });

  it("cancels an inline rename on the platform Back action, as Escape does", () => {
    // The row registers Back on `window`; this file runs without a DOM, so a bare event target stands in.
    const host = new EventTarget();
    vi.stubGlobal("window", host);
    try {
      const onSetTaskTitle = vi.fn();
      const tree = render(
        <SidebarTaskRow
          onArchiveTask={vi.fn()}
          onOpenTask={vi.fn()}
          onRestoreTask={vi.fn()}
          onSetTaskTitle={onSetTaskTitle}
          showArchived={false}
          task={task({ task_id: "task_rename", title: "Agent title", title_source: "user" })}
        />,
      );
      act(() => tree.root.findByProps({ "aria-label": "Task actions for Agent title" }).props.onClick());
      act(() => tree.root.findAllByProps({ role: "menuitem" })
        .find((item) => item.children.includes("Rename task"))!.props.onClick());
      act(() => tree.root.findByProps({ "aria-label": "Rename Agent title" }).props.onChange({ target: { value: "Draft" } }));

      const back = new Event("openaide:back", { cancelable: true });
      act(() => { host.dispatchEvent(back); });

      expect(back.defaultPrevented).toBe(true);
      expect(tree.root.findAllByProps({ className: "task-rename-form" })).toHaveLength(0);
      expect(onSetTaskTitle).not.toHaveBeenCalled();
      act(() => tree.unmount());
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("renames and resets a user-owned Task title from the row menu", async () => {
    const onSetTaskTitle = vi.fn().mockResolvedValue(undefined);
    const tree = render(
      <SidebarTaskRow
        onArchiveTask={vi.fn()}
        onOpenTask={vi.fn()}
        onRestoreTask={vi.fn()}
        onSetTaskTitle={onSetTaskTitle}
        showArchived={false}
        task={task({ task_id: "task_rename", title: "Agent title", title_source: "user" })}
      />,
    );

    act(() => tree.root.findByProps({ "aria-label": "Task actions for Agent title" }).props.onClick());
    act(() => tree.root.findAllByProps({ role: "menuitem" })
      .find((item) => item.children.includes("Rename task"))!.props.onClick());
    const input = tree.root.findByProps({ "aria-label": "Rename Agent title" });
    act(() => input.props.onChange({ target: { value: "My title" } }));
    await act(async () => {
      tree.root.findByProps({ className: "task-rename-form" }).props.onSubmit({
        preventDefault: vi.fn(),
      });
    });

    expect(onSetTaskTitle).toHaveBeenCalledWith("task_rename", {
      kind: "user",
      value: "My title",
    });

    act(() => tree.root.findByProps({ "aria-label": "Task actions for Agent title" }).props.onClick());
    await act(async () => {
      tree.root.findAllByProps({ role: "menuitem" })
        .find((item) => item.children.includes("Reset to Agent title"))!.props.onClick();
    });
    expect(onSetTaskTitle).toHaveBeenLastCalledWith("task_rename", { kind: "automatic" });
  });

  it("shows confirmed pin state and keeps Unpin visibly pending until confirmation", async () => {
    let confirmMutation: (() => void) | undefined;
    const onSetTaskPinned = vi.fn(() => new Promise<void>((resolve) => {
      confirmMutation = resolve;
    }));
    const tree = render(
      <SidebarTaskRow
        onArchiveTask={vi.fn()}
        onOpenTask={vi.fn()}
        onRestoreTask={vi.fn()}
        onSetTaskPinned={onSetTaskPinned}
        showArchived={false}
        task={task({ task_id: "task_pinned", pinned: true, title: "Pinned task" })}
      />,
    );

    expect(tree.root.findByProps({ "aria-label": "Pinned" })).toBeDefined();
    act(() => tree.root.findByProps({ "aria-label": "Task actions for Pinned task" }).props.onClick());
    act(() => tree.root.findAllByProps({ role: "menuitem" })
      .find((item) => item.children.includes("Unpin task"))!.props.onClick());

    expect(onSetTaskPinned).toHaveBeenCalledWith("task_pinned", false);
    expect(tree.root.findByProps({ "aria-label": "Unpinning task" })).toBeDefined();
    expect(tree.root.findByProps({ "aria-label": "Pinned" })).toBeDefined();

    await act(async () => confirmMutation?.());
    expect(tree.root.findAllByProps({ "aria-label": "Unpinning task" })).toHaveLength(0);
  });

  it("shows a transient row notice when a pin mutation fails", async () => {
    vi.useFakeTimers();
    try {
      const tree = render(
        <SidebarTaskRow
          onArchiveTask={vi.fn()}
          onOpenTask={vi.fn()}
          onRestoreTask={vi.fn()}
          onSetTaskPinned={vi.fn().mockRejectedValue(new Error("Unable to save pin"))}
          showArchived={false}
          task={task({ task_id: "task_unpinned", title: "Unpinned task" })}
        />,
      );

      act(() => tree.root.findByProps({ "aria-label": "Task actions for Unpinned task" }).props.onClick());
      await act(async () => {
        tree.root.findAllByProps({ role: "menuitem" })
          .find((item) => item.children.includes("Pin task"))!.props.onClick();
      });
      expect(tree.root.findByProps({ role: "alert" }).children.join("")).toBe("Unable to save pin");

      act(() => {
        vi.advanceTimersByTime(5_000);
      });
      expect(tree.root.findAllByProps({ role: "alert" })).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("dismisses the task actions menu on outside click and Escape", () => {
    const listeners = new Map<string, EventListener>();
    const fakeDocument = {
      addEventListener: vi.fn((type: string, listener: EventListener) => listeners.set(type, listener)),
      removeEventListener: vi.fn((type: string, listener: EventListener) => {
        if (listeners.get(type) === listener) listeners.delete(type);
      }),
    };
    vi.stubGlobal("document", fakeDocument);
    try {
      const tree = render(
        <SidebarTaskRow
          onArchiveTask={vi.fn()}
          onOpenTask={vi.fn()}
          onRestoreTask={vi.fn()}
          showArchived={false}
          task={task({ task_id: "task_dismiss", title: "Dismiss menu" })}
        />,
      );
      const trigger = tree.root.findByProps({ "aria-label": "Task actions for Dismiss menu" });

      act(() => trigger.props.onClick());
      expect(tree.root.findAllByProps({ role: "menu" })).toHaveLength(1);
      act(() => listeners.get("pointerdown")?.({ target: {} } as unknown as Event));
      expect(tree.root.findAllByProps({ role: "menu" })).toHaveLength(0);

      act(() => trigger.props.onClick());
      expect(tree.root.findAllByProps({ role: "menu" })).toHaveLength(1);
      act(() => listeners.get("keydown")?.({ key: "Escape", preventDefault: vi.fn() } as unknown as Event));
      expect(tree.root.findAllByProps({ role: "menu" })).toHaveLength(0);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("keeps the task preview dismissed while the actions menu is open", () => {
    vi.useFakeTimers();
    vi.stubGlobal("window", {
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      innerHeight: 800,
      innerWidth: 1200,
      matchMedia: () => ({ matches: false }),
    });
    vi.stubGlobal("document", {
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });
    const rowNode = {
      getBoundingClientRect: () => ({
        bottom: 72,
        height: 32,
        left: 8,
        right: 296,
        top: 40,
        width: 288,
        x: 8,
        y: 40,
      }),
    } as HTMLElement;
    try {
      const tree = render(
        <SidebarTaskPreviewProvider>
          <SidebarTaskRow
            onArchiveTask={vi.fn()}
            onOpenTask={vi.fn()}
            onRestoreTask={vi.fn()}
            showArchived={false}
            task={task({ task_id: "task_popup", title: "Popup task" })}
          />
        </SidebarTaskPreviewProvider>,
        {
          createNodeMock: (element) => (
            (element.props as { className?: string }).className?.startsWith("task-row task-product-row")
              ? rowNode
              : null
          ),
        },
      );
      const row = tree.root.findByProps({ role: "listitem" });

      act(() => row.props.onPointerMove());
      act(() => tree.root.findByProps({ "aria-label": "Task actions for Popup task" }).props.onClick());
      act(() => {
        vi.advanceTimersByTime(1_000);
      });

      expect(tree.root.findAllByProps({ role: "menu" })).toHaveLength(1);
      expect(tree.root.findAllByProps({ role: "dialog" })).toHaveLength(0);
    } finally {
      vi.useRealTimers();
      vi.unstubAllGlobals();
    }
  });

  it("does not open the task preview when the actions button receives focus", () => {
    vi.stubGlobal("window", {
      matchMedia: () => ({ matches: false }),
    });
    vi.stubGlobal("document", {
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });
    const rowNode = {} as HTMLElement;
    try {
      const tree = render(
        <SidebarTaskPreviewProvider>
          <SidebarTaskRow
            onArchiveTask={vi.fn()}
            onOpenTask={vi.fn()}
            onRestoreTask={vi.fn()}
            showArchived={false}
            task={task({ task_id: "task_focus", title: "Focus task" })}
          />
        </SidebarTaskPreviewProvider>,
        {
          createNodeMock: (element) => (
            (element.props as { className?: string }).className?.startsWith("task-row task-product-row")
              ? rowNode
              : null
          ),
        },
      );
      const actions = tree.root.findByProps({ "aria-label": "Task actions for Focus task" });

      act(() => actions.props.onFocus?.());

      expect(tree.root.findAllByProps({ role: "dialog" })).toHaveLength(0);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("opens a pointer preview only after the pointer actually moves over the row", () => {
    vi.useFakeTimers();
    vi.stubGlobal("window", {
      matchMedia: () => ({ matches: false }),
    });
    vi.stubGlobal("document", {
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });
    const rowNode = {} as HTMLElement;
    try {
      const tree = render(
        <SidebarTaskPreviewProvider>
          <SidebarTaskRow
            onArchiveTask={vi.fn()}
            onOpenTask={vi.fn()}
            onRestoreTask={vi.fn()}
            showArchived={false}
            task={task({ task_id: "task_move", title: "Move task" })}
          />
        </SidebarTaskPreviewProvider>,
        {
          createNodeMock: (element) => (
            (element.props as { className?: string }).className?.startsWith("task-row task-product-row")
              ? rowNode
              : null
          ),
        },
      );
      const row = tree.root.findByProps({ role: "listitem" });

      act(() => {
        vi.advanceTimersByTime(1_000);
      });
      expect(tree.root.findAllByProps({ role: "dialog" })).toHaveLength(0);

      act(() => row.props.onPointerMove());
      act(() => {
        vi.advanceTimersByTime(1_000);
      });
      expect(tree.root.findAllByProps({ role: "dialog" })).toHaveLength(1);
    } finally {
      vi.useRealTimers();
      vi.unstubAllGlobals();
    }
  });

  it("restores archived tasks through the archive action", () => {
    const onRestoreTask = vi.fn();
    const tree = render(
      <SidebarTaskRow
        onArchiveTask={vi.fn()}
        onOpenTask={vi.fn()}
        onRestoreTask={onRestoreTask}
        showArchived={true}
        task={task({ task_id: "task_2", title: "Archived task" })}
      />,
    );

    act(() => tree.root.findByProps({ "aria-label": "Task actions for Archived task" }).props.onClick());
    act(() => tree.root.findAllByProps({ role: "menuitem" })[1].props.onClick());

    expect(onRestoreTask).toHaveBeenCalledWith("task_2");
  });

  it("renders Agent titles without rewriting numeric suffixes", () => {
    const tree = render(
      <SidebarTaskRow
        onArchiveTask={vi.fn()}
        onOpenTask={vi.fn()}
        onRestoreTask={vi.fn()}
        showArchived={false}
        task={task({ title: "QA reload recovery 1782881988" })}
      />,
    );

    expect(tree.root.findByProps({ className: "task-title" }).children.join(""))
      .toBe("QA reload recovery 1782881988");
    expect(tree.root.findByProps({ className: "task-title" }).props.title).toBeUndefined();
    expect(tree.root.findByProps({ className: "task-meta-age" }).props.title).toBe(
      "Last activity: 2026-05-22T00:00:00.000Z",
    );
    expect(tree.root.findAllByProps({ className: "task-meta-reference" })).toHaveLength(0);
  });

  it("does not duplicate the rich preview with a native title tooltip", () => {
    const fullTitle = "A long task title that is trimmed by the sidebar width";
    const tree = render(
      <SidebarTaskRow
        onArchiveTask={vi.fn()}
        onOpenTask={vi.fn()}
        onRestoreTask={vi.fn()}
        showArchived={false}
        task={task({ title: fullTitle })}
      />,
    );

    expect(tree.root.findByProps({ className: "task-title" }).props.title).toBeUndefined();
  });

  it("renders the full Agent title when it contains machine-looking text", () => {
    const tree = render(
      <SidebarTaskRow
        onArchiveTask={vi.fn()}
        onOpenTask={vi.fn()}
        onRestoreTask={vi.fn()}
        showArchived={false}
        task={task({ title: "QA multitab long 1782881214972: retry run" })}
      />,
    );

    expect(tree.root.findByProps({ className: "task-title" }).children.join(""))
      .toBe("QA multitab long 1782881214972: retry run");
    expect(tree.root.findByProps({ className: "task-title" }).props.title).toBeUndefined();
    expect(tree.root.findAllByProps({ className: "task-meta-reference" })).toHaveLength(0);
  });
});

describe("SidebarNativeSessionRow", () => {
  it("forks a supported active Native Session from its row menu", () => {
    const onForkNativeSession = vi.fn();
    const session = nativeSession({ session_id: "session_1", title: "Existing session" });
    const tree = render(
      <SidebarNativeSessionRow
        {...nativeSessionRowCallbacks()}
        archived={false}
        canFork
        nativeSessionAgentId="codex"
        nativeSessionAgentName="Codex"
        onForkNativeSession={onForkNativeSession}
        session={session}
      />,
    );

    act(() => tree.root.findByProps({ "aria-label": "Task actions for Existing session" }).props.onClick());
    act(() => buttonWithText(tree, "Fork session").props.onClick());

    expect(onForkNativeSession).toHaveBeenCalledWith(session);
  });

  it("uses the shared agent-left layout while opening task history", () => {
    const tree = render(
      <SidebarNativeSessionRow
        {...nativeSessionRowCallbacks()}
        archived={false}
        nativeSessionAgentId="codex"
        nativeSessionAgentName="Codex"
        nativeSessionsAdoptingSessionId="session_1"
        onOpenNativeSession={vi.fn()}
        session={nativeSession({ session_id: "session_1" })}
      />,
    );

    expect(tree.root.findByProps({ className: "task-agent-icon" }).props["aria-label"]).toBe("Agent: Codex");
    expect(tree.root.findByProps({ className: "task-trailing-indicator" }).props["aria-label"]).toBe("Opening task");
    expect(tree.root.findAllByProps({ className: "state-mark external-session-mark active" })).toHaveLength(0);
  });

  it("uses row click to open listed history and keeps Open task out of its action menu", () => {
    const session = nativeSession({ session_id: "session_1", title: "Existing session" });
    const onOpenNativeSession = vi.fn();
    const tree = render(
      <SidebarNativeSessionRow
        {...nativeSessionRowCallbacks()}
        archived={false}
        nativeSessionAgentId="codex"
        nativeSessionAgentName="Codex"
        onOpenNativeSession={onOpenNativeSession}
        session={session}
      />,
    );

    const buttons = tree.root.findAllByType("button");
    expect(buttons[0].props.disabled).toBe(false);
    expect(buttons[1].props.title).toBe("Task actions");
    expect(buttons.some((button) => button.props.title === "Open task")).toBe(false);
    expect(tree.root.findByProps({ className: "task-agent-icon" }).props["aria-label"]).toBe("Agent: Codex");
    expect(tree.root.findByProps({ className: "task-meta-age" })).toBeDefined();
    expect(tree.root.findByProps({ className: "task-title" }).props.title).toBeUndefined();

    act(() => buttons[0].props.onClick());

    expect(onOpenNativeSession).toHaveBeenCalledWith(session);

    act(() => buttons[1].props.onClick());
    const menuLabels = tree.root.findAllByProps({ role: "menuitem" })
      .map((button) => button.children.join(""));
    expect(menuLabels).not.toContain("Open task");
    expect(menuLabels.some((label) => label.endsWith("Archive task"))).toBe(true);
  });

  it("renames and pins listed history with the same row actions as an adopted Task", async () => {
    const session = nativeSession({ session_id: "session_1", title: "Existing session", pinned: false });
    const onSetNativeSessionPinned = vi.fn(async () => undefined);
    const onSetNativeSessionTitle = vi.fn(async () => undefined);
    const tree = render(
      <SidebarNativeSessionRow
        {...nativeSessionRowCallbacks()}
        archived={false}
        nativeSessionAgentId="codex"
        nativeSessionAgentName="Codex"
        onSetNativeSessionPinned={onSetNativeSessionPinned}
        onSetNativeSessionTitle={onSetNativeSessionTitle}
        session={session}
      />,
    );

    act(() => tree.root.findByProps({ "aria-label": "Task actions for Existing session" }).props.onClick());
    expect(tree.root.findAllByProps({ role: "menuitem" }).map((item) => item.children.at(-1)))
      .toEqual(["Task details", "Rename task", "Pin task", "Archive task"]);

    act(() => buttonWithText(tree, "Rename task").props.onClick());
    act(() => tree.root.findByProps({ "aria-label": "Rename Existing session" }).props.onChange({ target: { value: "Renamed session" } }));
    await act(async () => tree.root.findByProps({ className: "task-rename-form" }).props.onSubmit({ preventDefault: vi.fn() }));
    expect(onSetNativeSessionTitle).toHaveBeenCalledWith(session, "Renamed session");

    act(() => tree.root.findByProps({ "aria-label": "Task actions for Existing session" }).props.onClick());
    await act(async () => buttonWithText(tree, "Pin task").props.onClick());
    expect(onSetNativeSessionPinned).toHaveBeenCalledWith(session, true);
  });

  it("automatically clears a failed Native Session pin notice", async () => {
    vi.useFakeTimers();
    try {
      const session = nativeSession({ session_id: "session_pin_error", title: "Existing session", pinned: false });
      const tree = render(
        <SidebarNativeSessionRow
          {...nativeSessionRowCallbacks()}
          archived={false}
          nativeSessionAgentId="codex"
          nativeSessionAgentName="Codex"
          onSetNativeSessionPinned={vi.fn().mockRejectedValue(new Error("Unable to save pin"))}
          session={session}
        />,
      );

      act(() => tree.root.findByProps({ "aria-label": "Task actions for Existing session" }).props.onClick());
      await act(async () => buttonWithText(tree, "Pin task").props.onClick());
      expect(tree.root.findByProps({ role: "alert" }).children.join("")).toBe("Unable to save pin");

      act(() => {
        vi.advanceTimersByTime(5_000);
      });
      expect(tree.root.findAllByProps({ role: "alert" })).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("uses a Native Session as the in-menu Project cleanup cutoff", async () => {
    const session = nativeSession({ agent_id: "codex", session_id: "session_1", title: "Existing session" });
    const cutoff = {
      kind: "nativeSession",
      agentId: "codex",
      nativeSessionId: "session_1",
    } as TaskArchiveOlderCutoff;
    const onArchiveOlderNativeSessions = vi.fn().mockResolvedValue(
      archiveOlderResult(cutoff, ["older_1"]),
    );
    const tree = render(
      <SidebarNativeSessionRow
        {...nativeSessionRowCallbacks()}
        archived={false}
        nativeSessionAgentId="codex"
        nativeSessionAgentName="Codex"
        onArchiveOlderNativeSessions={onArchiveOlderNativeSessions}
        session={session}
      />,
    );

    act(() => tree.root.findByProps({ "aria-label": "Task actions for Existing session" }).props.onClick());
    await act(async () => buttonWithText(tree, "Archive older tasks…").props.onClick());

    expect(onArchiveOlderNativeSessions).toHaveBeenCalledWith(cutoff, true);
    expect(elementTexts(tree, "strong")).toContain("Archive 1 older task?");
    expect(elementTexts(tree, "p")).toContain("Only tasks before “Existing session” in this project will move to Archive.");
  });

  it("shows complete Task details for listed Agent history", () => {
    const tree = render(
      <SidebarNativeSessionRow
        {...nativeSessionRowCallbacks()}
        archived={false}
        nativeSessionAgentId="codex"
        nativeSessionAgentName="Codex"
        onOpenNativeSession={vi.fn()}
        session={nativeSession({
          cwd: "/workspace/OpenAIDE",
          last_activity: "2026-07-20T10:00:00Z",
          title: "Existing session",
        })}
      />,
    );

    act(() => tree.root.findByProps({ "aria-label": "Task actions for Existing session" }).props.onClick());
    act(() => tree.root.findByProps({ className: "task-row-details-action" }).props.onClick());

    const details = tree.root.findByProps({ className: "task-row-details" });
    expect(details.findAllByType("strong").map((item) => item.children.join("")))
      .toEqual(["Existing session", "/workspace/OpenAIDE"]);
    expect(details.findByProps({ className: "task-preview-source-action" }).children.join(""))
      .toBe("· Open to load");
  });

  it("archives listed Agent history from its action menu", () => {
    const onArchiveNativeSession = vi.fn();
    const session = nativeSession({ session_id: "session_1", title: "Existing session" });
    const tree = render(
      <SidebarNativeSessionRow
        {...nativeSessionRowCallbacks()}
        archived={false}
        nativeSessionAgentId="codex"
        nativeSessionAgentName="Codex"
        onArchiveNativeSession={onArchiveNativeSession}
        onOpenNativeSession={vi.fn()}
        session={session}
      />,
    );

    act(() => tree.root.findByProps({ "aria-label": "Task actions for Existing session" }).props.onClick());
    const archive = tree.root.findAllByProps({ role: "menuitem" })
      .find((button) => button.children.join("").includes("Archive"));
    expect(archive).toBeDefined();
    act(() => archive?.props.onClick());

    expect(onArchiveNativeSession).toHaveBeenCalledWith(session);
  });

  it("shows the delayed rich preview for a Native Session that is not yet adopted", () => {
    vi.useFakeTimers();
    vi.stubGlobal("window", {
      innerHeight: 800,
      innerWidth: 1200,
      matchMedia: () => ({ matches: false }),
    });
    vi.stubGlobal("document", {
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });
    const rowNode = {
      getBoundingClientRect: () => ({ bottom: 72, height: 32, left: 8, right: 296, top: 40, width: 288, x: 8, y: 40 }),
    } as HTMLElement;
    const onOpenNativeSession = vi.fn();
    const session = nativeSession({ cwd: "/workspace/OpenAIDE", title: "Existing session" });
    const tree = render(
      <SidebarTaskPreviewProvider>
        <SidebarNativeSessionRow
          {...nativeSessionRowCallbacks()}
          archived={false}
          nativeSessionAgentId="codex"
          nativeSessionAgentName="Codex"
          onOpenNativeSession={onOpenNativeSession}
          session={session}
        />
      </SidebarTaskPreviewProvider>,
      { createNodeMock: (element) => (element.props as { className?: string }).className === "task-row external-session-row" ? rowNode : null },
    );
    const row = tree.root.findByProps({ className: "task-row external-session-row" });

    act(() => row.props.onPointerEnter());
    act(() => {
      vi.advanceTimersByTime(1_000);
    });

    const preview = tree.root.findByProps({ role: "dialog" });
    expect(preview.findByType("header").findByType("strong").children.join("")).toBe("Existing session");
    expect(preview.findAllByType("strong").map((item) => item.children.join(""))).toEqual(["Existing session", "/workspace/OpenAIDE"]);
    expect(onOpenNativeSession).not.toHaveBeenCalled();

    const helpTrigger = preview.findByProps({ "aria-label": "What loading from Codex means" });
    expect(helpTrigger.children.join("")).toBe("From Codex");
    expect(preview.findByProps({ className: "task-preview-source-action" }).children.join(""))
      .toBe("· Open to load");
    act(() => helpTrigger.props.onPointerEnter());
    expect(preview.findByProps({ role: "tooltip" }).children.join(" ")).toContain(
      "Opening it creates an OpenAIDE task and loads its message history.",
    );

    act(() => tree.root.findAllByProps({ "aria-label": "Open Existing session" })[0].props.onClick());
    expect(tree.root.findAllByProps({ role: "dialog" })).toHaveLength(0);
    expect(onOpenNativeSession).toHaveBeenCalledWith(session);
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("shows the Native Session preview only when its primary action receives focus", () => {
    vi.stubGlobal("window", {
      innerHeight: 800,
      innerWidth: 1200,
      matchMedia: () => ({ matches: false }),
    });
    vi.stubGlobal("document", {
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });
    const rowNode = {
      getBoundingClientRect: () => ({ bottom: 72, height: 32, left: 8, right: 296, top: 40, width: 288, x: 8, y: 40 }),
    } as HTMLElement;
    try {
      const tree = render(
        <SidebarTaskPreviewProvider>
          <SidebarNativeSessionRow
            {...nativeSessionRowCallbacks()}
            archived={false}
            nativeSessionAgentId="codex"
            nativeSessionAgentName="Codex"
            session={nativeSession({ title: "Existing session" })}
          />
        </SidebarTaskPreviewProvider>,
        { createNodeMock: (element) => (element.props as { className?: string }).className === "task-row external-session-row" ? rowNode : null },
      );
      const row = tree.root.findByProps({ className: "task-row external-session-row" });
      const actions = tree.root.findByProps({ "aria-label": "Task actions for Existing session" });
      const open = tree.root.findByProps({ "aria-label": "Open Existing session" });

      act(() => row.props.onFocus?.({ target: actions }));
      expect(tree.root.findAllByProps({ role: "dialog" })).toHaveLength(0);

      act(() => open.props.onFocus?.());

      expect(tree.root.findAllByProps({ role: "dialog" })).toHaveLength(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("disables listed session actions while adoption is pending", () => {
    const tree = render(
      <SidebarNativeSessionRow
        {...nativeSessionRowCallbacks()}
        archived={false}
        nativeSessionAgentId="codex"
        nativeSessionAgentName="Codex"
        nativeSessionsAdoptingSessionId="session_1"
        onOpenNativeSession={vi.fn()}
        session={nativeSession({ session_id: "session_1" })}
      />,
    );

    expect(tree.root.findAllByType("button").map((button) => button.props.disabled)).toEqual([true, true]);
    expect(tree.root.findAllByType("button")[1].props.title).toBe("Opening task");
    expect(tree.root.findByProps({ className: "task-trailing-indicator" }).props["aria-label"]).toBe("Opening task");
  });

  it("keeps other Native Sessions clickable while one adoption is pending", () => {
    const onOpenNativeSession = vi.fn();
    const session = nativeSession({ session_id: "session_2", title: "Another session" });
    const tree = render(
      <SidebarNativeSessionRow
        {...nativeSessionRowCallbacks()}
        archived={false}
        nativeSessionAgentId="codex"
        nativeSessionAgentName="Codex"
        nativeSessionsAdoptingSessionId="session_1"
        onOpenNativeSession={onOpenNativeSession}
        session={session}
      />,
    );

    const buttons = tree.root.findAllByType("button");
    expect(buttons.map((button) => button.props.disabled)).toEqual([false, false]);

    act(() => buttons[0].props.onClick());
    expect(onOpenNativeSession).toHaveBeenCalledWith(session);
  });
});

describe("Sidebar", () => {
  it("offers a clear action and identifies search results", () => {
    const onSearchChange = vi.fn();
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        onSearchChange={onSearchChange}
        searchQuery="release"
        showArchived={false}
        tasks={[]}
      />,
    );

    expect(tree.root.findByProps({ className: "task-section-title" }).children.join("")).toBe("Search results");

    act(() => tree.root.findByProps({ "aria-label": "Clear task search" }).props.onClick());

    expect(onSearchChange).toHaveBeenCalledWith("");
  });

  it("replaces the list with server search results while the field has text", () => {
    const search = vi.fn(async () => ({ hits: [], truncated: false }));
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        onSearchNavigation={search}
        searchQuery="release"
        showArchived={false}
        tasks={[task()]}
      />,
    );

    expect(tree.root.findAllByProps({ "aria-label": "Search results" }).length).toBeGreaterThan(0);
    expect(tree.root.findAllByType(SidebarTaskRow)).toHaveLength(0);
  });

  it("keeps the normal list while server search has no text to answer", () => {
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        onSearchNavigation={vi.fn()}
        searchQuery="   "
        showArchived={false}
        tasks={[task()]}
      />,
    );

    expect(tree.root.findAllByProps({ "aria-label": "Search results" })).toHaveLength(0);
  });

  it("clears the search on Escape from the field", () => {
    const onSearchChange = vi.fn();
    const preventDefault = vi.fn();
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        onSearchChange={onSearchChange}
        searchQuery="release"
        showArchived={false}
        tasks={[]}
      />,
    );

    act(() => tree.root.findByProps({ "aria-label": "Search tasks" }).props.onKeyDown({ key: "Escape", preventDefault }));
    expect(onSearchChange).toHaveBeenCalledWith("");

    onSearchChange.mockClear();
    act(() => tree.root.findByProps({ "aria-label": "Search tasks" }).props.onKeyDown({ key: "a", preventDefault }));
    expect(onSearchChange).not.toHaveBeenCalled();
  });

  it("hides the clear action and restores the task-list label without a query", () => {
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        showArchived={false}
        tasks={[]}
      />,
    );

    expect(tree.root.findAllByProps({ "aria-label": "Clear task search" })).toHaveLength(0);
    expect(tree.root.findByProps({ className: "task-section-title" }).children.join("")).toBe("Tasks");
    expect(tree.root.findByProps({ className: "task-list" }).props["aria-label"]).toBe("Tasks");
  });

  it("identifies and clears archive search results", () => {
    const onSearchChange = vi.fn();
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        onSearchChange={onSearchChange}
        searchQuery="release"
        showArchived={true}
        tasks={[]}
      />,
    );

    expect(tree.root.findByType("small").children).toEqual(["Search results"]);
    expect(tree.root.findAllByProps({ "aria-label": "Search results" }).length).toBeGreaterThan(0);

    act(() => tree.root.findByProps({ "aria-label": "Clear archive search" }).props.onClick());
    expect(onSearchChange).toHaveBeenCalledWith("");
  });

  it("exposes when scrolled task content continues above the visible list", () => {
    const taskList = { clientHeight: 120, scrollHeight: 360, scrollTop: 0 };
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        showArchived={false}
        tasks={[task()]}
      />,
      {
        createNodeMock: (element) => (
          (element.props as { className?: string }).className === "task-list" ? taskList : null
        ),
      },
    );
    const taskListShell = tree.root.findByProps({ className: "task-list-shell" });
    const renderedTaskList = tree.root.findByProps({ className: "task-list" });

    expect(taskListShell.props["data-more-above"]).toBe("false");

    taskList.scrollTop = 3;
    act(() => renderedTaskList.props.onScroll({ currentTarget: taskList }));

    expect(taskListShell.props["data-more-above"]).toBe("true");
  });

  it("does not render a phantom project group from a removed project selection", () => {
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        projects={[{ projectId: "project_openaide", label: "OpenAIDE" }]}
        showArchived={false}
        tasks={[task({
          project_id: "project_openaide",
          project_label: "OpenAIDE",
          workspace_root: "/workspace/OpenAIDE",
        })]}
      />,
    );

    expect(tree.root.findAllByType(SidebarProjectTaskGroup)).toHaveLength(1);
    expect(textContent(tree)).not.toContain("Current workspace");
  });

  it("replaces the ordinary empty state with an actionable folder setup state", () => {
    const onOpenWorkspaceFolder = vi.fn();
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions({ loading: true })}
        onOpenWorkspaceFolder={onOpenWorkspaceFolder}
        projects={[{ projectId: "project_stale", label: "Current workspace" }]}
        showArchived={false}
        tasks={[]}
      />,
    );

    expect(textContent(tree)).toContain("Open a folder to start a task");
    expect(textContent(tree)).not.toContain("No tasks yet.");
    expect(textContent(tree)).not.toContain("Refreshing tasks");
    expect(tree.root.findAllByType(SidebarProjectTaskGroup)).toHaveLength(0);

    act(() => buttonWithText(tree, "Open Folder").props.onClick());
    expect(onOpenWorkspaceFolder).toHaveBeenCalledOnce();
  });

  it("marks hidden navigation inert and outside the accessibility tree", () => {
    const tree = render(
      <TestSidebar
        hiddenFromAccessibility
        nativeSessions={nativeSessions()}
        showArchived={false}
        tasks={[]}
        {...sidebarCallbacks()}
      />,
    );

    const sidebar = tree.root.findByType("aside");
    expect(sidebar.props["aria-hidden"]).toBe(true);
    expect(sidebar.props.inert).toBe(true);
  });

  it("can expose the task navigation as a modal drawer", () => {
    const tree = render(
      <TestSidebar
        modal
        nativeSessions={nativeSessions()}
        showArchived={false}
        tasks={[]}
        {...sidebarCallbacks()}
      />,
    );

    const sidebar = tree.root.findByType("aside");
    expect(sidebar.props.role).toBe("dialog");
    expect(sidebar.props["aria-modal"]).toBe(true);
    expect(sidebar.props["aria-label"]).toBe("Task navigation");
  });

  it("shows archived native sessions with Restore instead of opening them", () => {
    const onOpenNativeSession = vi.fn();
    const onRestoreNativeSession = vi.fn();
    const session = nativeSession({ agent_id: "codex", session_id: "session_1", title: "Existing" });
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions({ items: [session] })}
        onOpenNativeSession={onOpenNativeSession}
        onRestoreNativeSession={onRestoreNativeSession}
        showArchived={true}
        tasks={[]}
      />,
    );

    expect(tree.root.findAllByProps({ className: "task-row external-session-row" })).toHaveLength(1);
    act(() => tree.root.findByProps({ "aria-label": "Task actions for Existing" }).props.onClick());
    act(() => buttonWithText(tree, "Restore task").props.onClick());
    expect(onRestoreNativeSession).toHaveBeenCalledWith(session);
    expect(onOpenNativeSession).not.toHaveBeenCalled();
  });

  it("pages Archive only by its hidden rows, since Archive never waits for discovery", () => {
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={navigationState([
          navigationGroup("project_1", "OpenAIDE", [], { hidden: 3 }),
        ])}
        showArchived
        tasks={[]}
      />,
    );

    expect(tree.root.findAllByProps({ className: "project-task-more" })).toHaveLength(1);
  });

  it("renders native-session errors without hiding valid rows", () => {
    const onRecoverNativeSessions = vi.fn();
    const tree = render(
      <TestSidebar
        nativeSessions={nativeSessions({
          error: "OpenCode needs Node.js. Its sessions show here once it is set up.",
          recoveryKind: "nodeJsRequired",
          recoveryAgentLabel: "OpenCode",
          items: [nativeSession({ session_id: "session_1", title: "Existing" })],
        })}
        onRecoverNativeSessions={onRecoverNativeSessions}
        showArchived={false}
        tasks={[]}
        {...sidebarCallbacks()}
      />,
    );

    expect(tree.root.findByProps({ className: "native-session-recovery" }).findByType("span").children)
      .toEqual(["OpenCode needs Node.js. Its sessions show here once it is set up."]);
    expect(tree.root.findByProps({ className: "native-session-recovery" }).findByType("button").children).toEqual(["Set up OpenCode"]);
    act(() => tree.root.findByProps({ className: "native-session-recovery" }).findByType("button").props.onClick());
    expect(onRecoverNativeSessions).toHaveBeenCalledWith("nodeJsRequired");
    expect(tree.root.findAllByProps({ className: "task-row external-session-row" })).toHaveLength(1);
  });

  it("offers Sign in and Disable when an Agent needs authentication", () => {
    const onRecoverNativeSessions = vi.fn();
    const onDisableRecoveredAgent = vi.fn();
    const tree = render(
      <TestSidebar
        nativeSessions={nativeSessions({
          error: "Codex needs sign-in. Sign in or disable Codex to continue.",
          recoveryKind: "authRequired",
          recoveryAgentId: "codex",
          recoveryAgentLabel: "Codex",
        })}
        onDisableRecoveredAgent={onDisableRecoveredAgent}
        onRecoverNativeSessions={onRecoverNativeSessions}
        showArchived={false}
        tasks={[]}
        {...sidebarCallbacks()}
      />,
    );

    expect(textContent(tree)).toContain("Codex needs sign-in. Sign in or disable Codex to continue.");
    act(() => buttonWithText(tree, "Sign in").props.onClick());
    expect(onRecoverNativeSessions).toHaveBeenCalledWith("authRequired");
    act(() => buttonWithText(tree, "Disable Codex").props.onClick());
    expect(onDisableRecoveredAgent).toHaveBeenCalledWith("codex", false);
  });

  it("confirms here when disabling a recovered Agent would interrupt running Tasks", async () => {
    // The App Server asks for the acknowledgement, and the Sidebar has to show it where the
    // Disable button is: a Settings-only error would leave this click with no visible response.
    const onDisableRecoveredAgent = vi.fn(async (_agentId: string, accepted?: boolean) =>
      accepted ? { kind: "applied" as const } : { kind: "confirmation-required" as const, runningTaskCount: 2 });
    const tree = render(
      <TestSidebar
        nativeSessions={nativeSessions({
          error: "Codex needs sign-in. Sign in or disable Codex to continue.",
          recoveryKind: "authRequired",
          recoveryAgentId: "codex",
          recoveryAgentLabel: "Codex",
        })}
        onDisableRecoveredAgent={onDisableRecoveredAgent}
        onRecoverNativeSessions={vi.fn()}
        showArchived={false}
        tasks={[]}
        {...sidebarCallbacks()}
      />,
    );

    await act(async () => {
      await buttonWithText(tree, "Disable Codex").props.onClick();
    });

    expect(onDisableRecoveredAgent).toHaveBeenCalledWith("codex", false);
    expect(tree.root.findAllByProps({ "aria-label": "Disable Codex" })).toHaveLength(1);
    expect(textContent(tree)).toContain("2 running Tasks");

    act(() => buttonWithText(tree, "Cancel").props.onClick());
    expect(tree.root.findAllByProps({ "aria-label": "Disable Codex" })).toHaveLength(0);
    expect(onDisableRecoveredAgent).toHaveBeenCalledTimes(1);

    await act(async () => {
      await buttonWithText(tree, "Disable Codex").props.onClick();
    });
    act(() => buttonWithText(tree, "Disable Agent").props.onClick());

    expect(onDisableRecoveredAgent).toHaveBeenLastCalledWith("codex", true);
  });

  it("keeps saved rows visible while the Codex integration installs", () => {
    const tree = render(
      <TestSidebar
        installingAgentLabel="Codex"
        nativeSessions={nativeSessions({
          items: [nativeSession({ session_id: "session_1", title: "Existing" })],
        })}
        showArchived={false}
        tasks={[]}
        {...sidebarCallbacks()}
      />,
    );

    const activity = tree.root.findByProps({ className: "native-session-activity" });
    expect(activity.props["aria-busy"]).toBe(true);
    expect(textContent(tree)).toContain("Installing the Codex integration…");
    expect(textContent(tree)).toContain("This can take a minute.");
    expect(tree.root.findAllByProps({ className: "task-row external-session-row" })).toHaveLength(1);
  });

  it("names the Agent whose integration installs", () => {
    const tree = render(
      <TestSidebar
        installingAgentLabel="Claude Code"
        nativeSessions={nativeSessions({ items: [] })}
        showArchived={false}
        tasks={[]}
        {...sidebarCallbacks()}
      />,
    );

    expect(textContent(tree)).toContain("Installing the Claude Code integration…");
  });

  it("refreshes external sessions from the sidebar header", () => {
    const onRefreshNavigation = vi.fn();
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        onRefreshNavigation={onRefreshNavigation}
        showArchived={false}
        tasks={[]}
      />,
    );

    act(() => tree.root.findByProps({ "aria-label": "Refresh tasks" }).props.onClick());

    expect(onRefreshNavigation).toHaveBeenCalledWith();
  });

  it("keeps the native-session refresh action adjacent to the Tasks title", () => {
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        showArchived={false}
        tasks={[]}
      />,
    );

    const header = tree.root.findByProps({ className: "task-section-head" });
    const [title, tools] = header.findAllByType("span");

    expect(title.props.className).toBe("task-section-title");
    expect(title.children.join("")).toBe("Tasks");
    expect(tools.props.className).toBe("task-section-tools");
    expect(tools.findByProps({ "aria-label": "Refresh tasks" })).toBeDefined();
  });

  it("marks Settings as the sole current navigation destination", () => {
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        activeTaskId="task_1"
        nativeSessions={nativeSessions()}
        settingsActive
        showArchived={false}
        tasks={[task({ task_id: "task_1" })]}
      />,
    );

    const settings = tree.root.findByProps({ "aria-current": "page" });
    expect(settings.props.className).toContain("settings-button selected");
  });

  it("marks the gear while an update waits and reads the words out after Settings", () => {
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        settingsStatus="Update available"
        showArchived={false}
        tasks={[]}
      />,
    );

    // The words stay off screen: beside the computer switch they were cut to "Upda…".
    expect(tree.root.findAllByProps({ className: "settings-status-dot" })).toHaveLength(1);
    expect(tree.root.findByProps({ className: "settings-button-copy" }).findByProps({ className: "visually-hidden" }).children)
      .toEqual([", ", "Update available"]);
  });

  it("shows no dot when nothing waits in Settings", () => {
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        showArchived={false}
        tasks={[]}
      />,
    );

    expect(tree.root.findAllByProps({ className: "settings-status-dot" })).toHaveLength(0);
  });

  it("describes background refresh in the control tooltip without extra status text", () => {
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions({ loading: true })}
        showArchived={false}
        tasks={[]}
      />,
    );

    expect(textContent(tree)).not.toContain("Refreshing tasks");
    expect(tree.root.findByProps({ "aria-label": "Refresh tasks" }).props.disabled).toBe(true);
    expect(tree.root.findByProps({ "aria-label": "Refresh tasks" }).props.title).toBe("Refreshing tasks");
  });

  it("hides the external-session refresh control in archive mode", () => {
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        showArchived={true}
        tasks={[]}
      />,
    );

    expect(tree.root.findAllByProps({ "aria-label": "Refresh tasks" })).toHaveLength(0);
  });

  it("opens Archive as a secondary destination instead of an equal tab", () => {
    const onToggleArchived = vi.fn();
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        onToggleArchived={onToggleArchived}
        showArchived={false}
        tasks={[]}
      />,
    );

    expect(tree.root.findAllByProps({ className: "task-mode-tabs" })).toHaveLength(0);
    const archive = tree.root.findByProps({ className: "archive-navigation" });

    act(() => archive.props.onClick());

    expect(onToggleArchived).toHaveBeenCalledTimes(1);
  });

  it("renders Archive as a visibly read-only secondary destination", () => {
    const onToggleArchived = vi.fn();
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        onToggleArchived={onToggleArchived}
        showArchived={true}
        tasks={[]}
      />,
    );

    expect(tree.root.findByProps({ className: "archive-section-head" }).findByType("strong").children).toEqual(["Archive"]);
    expect(tree.root.findByType("small").children).toEqual(["Tasks and Native Sessions"]);
    expect(tree.root.findAllByProps({ children: "New task" })).toHaveLength(0);
    act(() => tree.root.findByProps({ "aria-label": "Back to tasks" }).props.onClick());
    expect(onToggleArchived).toHaveBeenCalledTimes(1);
  });

  it("uses compact agent icons without repeating agent names", () => {
    const sameAgent = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        showArchived={false}
        tasks={[task({ task_id: "task_1" }), task({ task_id: "task_2" })]}
      />,
    );
    expect(sameAgent.root.findAllByProps({ className: "task-trailing-agent-name" })).toHaveLength(0);
    expect(sameAgent.root.findAllByProps({ className: "task-agent-icon" })).toHaveLength(2);
    expect(sameAgent.root.findAllByProps({ className: "task-meta-age" })).toHaveLength(2);

    const mixedAgent = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        showArchived={false}
        tasks={[
          task({ task_id: "task_1", agent_name: "Codex" }),
          task({ task_id: "task_2", agent_id: "gpt", agent_name: "GPT" }),
        ]}
      />,
    );
    expect(mixedAgent.root.findAllByProps({ className: "task-trailing-agent-name" })).toHaveLength(0);
  });

  it("renders task-list errors instead of empty copy", () => {
    const tree = render(
      <TestSidebar
        nativeSessions={nativeSessions()}
        showArchived={false}
        taskListError="Unable to load tasks from App Server"
        tasks={[]}
        {...sidebarCallbacks()}
      />,
    );

    expect(tree.root.findAllByProps({ className: "empty-list" }).map((item) => item.children.join(""))).toEqual([
      "Unable to load tasks from App Server",
    ]);
  });

  it("shows task loading instead of a false empty state before navigation arrives", () => {
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        loadingTasks
        nativeSessions={nativeSessions()}
        showArchived={false}
        tasks={[]}
      />,
    );

    expect(tree.root.findByProps({ className: "empty-list" }).children.join("")).toBe("Loading tasks.");
  });

  it("keeps an existing Task list free of loading copy while another Task opens", () => {
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        loadingTasks
        nativeSessions={nativeSessions()}
        showArchived={false}
        tasks={[task({ task_id: "task-existing" })]}
      />,
    );

    expect(tree.root.findAllByProps({ className: "empty-list" })).toHaveLength(0);
    expect(tree.root.findAllByType(SidebarTaskRow)).toHaveLength(1);
  });

  it("renders the groups App Server sends in its order, including empty Projects", () => {
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        projects={[
          { projectId: "project_1", label: "OpenAIDE" },
          { projectId: "project_2", label: "No tasks yet" },
        ]}
        showArchived={false}
        tasks={[]}
      />,
    );

    expect(tree.root.findAllByProps({ className: "empty-list" })).toHaveLength(0);
    expect(
      tree.root.findAllByProps({ className: "project-task-group" }).map((group) => group.props["aria-label"]),
    ).toEqual(["OpenAIDE", "No tasks yet"]);
    expect(tree.root.findAllByProps({ className: "project-task-group-new" })).toHaveLength(0);
  });

  it("renders native sessions inside the selected project group in grouped mode", () => {
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions({
          items: [nativeSession({ session_id: "session_1", title: "Current session" })],
        })}
        projects={[{ projectId: "project_1", label: "OpenAIDE" }]}
        showArchived={false}
        tasks={[]}
      />,
    );

    const group = tree.root.findByProps({ className: "project-task-group" });
    expect(group.props["aria-label"]).toBe("OpenAIDE");
    const counts = group.findByProps({ className: "project-task-group-counts" });
    expect(counts.children[0]).toBe("1");
    expect(counts.findByProps({ className: "project-task-group-counts-unit" }).children.join("")).toBe(" task");
    expect(group.findAllByProps({ className: "task-row external-session-row" })).toHaveLength(1);
    expect(tree.root.findAllByProps({ className: "task-row external-session-row" })).toHaveLength(1);

    act(() => tree.root.findByProps({ className: "project-task-group-toggle" }).props.onClick());

    expect(group.findByProps({ className: "project-task-group-rows collapsed" }).props["aria-hidden"]).toBe(true);
  });

  it("uses the primary new task action instead of per-project create controls", () => {
    const onNewTask = vi.fn();
    const tree = render(
      <TestSidebar
        {...sidebarCallbacks()}
        nativeSessions={nativeSessions()}
        onNewTask={onNewTask}
        projects={[{ projectId: "project_1", label: "OpenAIDE" }]}
        showArchived={false}
        tasks={[
          task({
            task_id: "task_1",
            project_id: "project_1",
            project_label: "OpenAIDE",
          }),
        ]}
      />,
    );

    expect(tree.root.findAllByProps({ className: "project-task-group-new" })).toHaveLength(0);
    act(() => tree.root.findAllByType("button")[0].props.onClick());

    expect(onNewTask).toHaveBeenCalledWith();
  });
});

describe("Sidebar Navigation view", () => {
  const rows = (count: number, prefix = "task") =>
    Array.from({ length: count }, (_, index) => taskRow(task({
      task_id: `${prefix}_${index}`,
      title: `${prefix} ${index}`,
      project_id: "project_1",
    })));

  it("renders rows in the order App Server sent them, without sorting", () => {
    const group = navigationGroup("project_1", "OpenAIDE", [
      taskRow(task({ task_id: "task_old", title: "Old", last_activity: "2020-01-01T00:00:00.000Z" })),
      taskRow(task({ task_id: "task_new", title: "New", last_activity: "2026-01-01T00:00:00.000Z" })),
    ]);
    const tree = render(<Sidebar {...sidebarCallbacks()} nativeSessions={navigationState([group])} showArchived={false} />);

    expect(rowTitles(tree)).toEqual(["Old", "New"]);
  });

  it("raises the Project's history limit by one page from Show more and shows the hidden count", () => {
    const onSetProjectHistoryLimit = vi.fn();
    const group = navigationGroup("project_1", "OpenAIDE", rows(3), { total: 12, hidden: 9 });
    const tree = render(
      <Sidebar
        {...sidebarCallbacks()}
        historyLimit={3}
        nativeSessions={navigationState([group])}
        onSetProjectHistoryLimit={onSetProjectHistoryLimit}
        showArchived={false}
      />,
    );

    expect(rowTitles(tree)).toHaveLength(3);
    const more = tree.root.findByProps({ className: "project-task-more" });
    expect(textContent(tree)).toMatch(/Show .*more/);
    act(() => more.props.onClick());

    expect(onSetProjectHistoryLimit).toHaveBeenCalledTimes(1);
    const [projectId, limit] = onSetProjectHistoryLimit.mock.calls[0]!;
    expect(projectId).toBe("project_1");
    expect(limit).toBeGreaterThan(3);
  });

  describe("Show more asks for exactly the rows its label names", () => {
    const live = (id: string) => taskRow(task({ task_id: id, title: id, project_id: "project_1", status: "active" }), true);
    const others = [navigationGroup("project_2", "Two", []), navigationGroup("project_3", "Three", [])];
    const press = (group: ReturnType<typeof navigationGroup>, activeTaskId?: string) => {
      const onSetProjectHistoryLimit = vi.fn();
      const tree = render(
        <Sidebar
          {...sidebarCallbacks()}
          activeTaskId={activeTaskId}
          historyLimit={3}
          nativeSessions={navigationState([group, ...others])}
          onSetProjectHistoryLimit={onSetProjectHistoryLimit}
          showArchived={false}
        />,
      );
      const more = tree.root.findByProps({ className: "project-task-more" });
      const named = Number(/Show (\d+) more/.exec(more.children.join(""))?.[1]);
      act(() => more.props.onClick());
      expect(onSetProjectHistoryLimit.mock.calls.map(([projectId]) => projectId)).toEqual(["project_1"]);
      return { named, limit: onSetProjectHistoryLimit.mock.calls[0]![1] as number };
    };

    it("asks for one page in a Project that shows only live rows, as in the top zone", () => {
      const { named, limit } = press(navigationGroup("project_1", "OpenAIDE", [live("l1"), live("l2")], { total: 14, hidden: 12 }));

      // No history row is shown, so the history limit that reveals N more rows is N.
      expect(named).toBeGreaterThan(0);
      expect(limit).toBe(named);
    });

    it("asks for one page beyond the history window a Project already shows", () => {
      const { named, limit } = press(navigationGroup("project_1", "OpenAIDE", [live("l1"), ...rows(3)], { total: 14, hidden: 10 }));

      expect(limit).toBe(3 + named);
    });

    it("asks for one page beyond the idle rows of a top-zone Project's latest stretch", () => {
      const { named, limit } = press(navigationGroup("project_1", "OpenAIDE", [live("l1"), ...rows(1)], { total: 14, hidden: 12 }));

      expect(limit).toBe(1 + named);
    });

    it("counts the open row, which App Server marks live, as a shown history row", () => {
      const open = taskRow(task({ task_id: "task_open", title: "Open", project_id: "project_1" }), true);
      const { named, limit } = press(
        navigationGroup("project_1", "OpenAIDE", [open, ...rows(2)], { total: 14, hidden: 11 }),
        "task_open",
      );

      expect(limit).toBe(3 + named);
    });
  });

  it("offers Show more while discovery has not covered the Project even with nothing hidden", () => {
    const group = navigationGroup("project_1", "OpenAIDE", rows(2), { undiscovered: true });
    const tree = render(<Sidebar {...sidebarCallbacks()} nativeSessions={navigationState([group])} showArchived={false} />);

    expect(tree.root.findAllByProps({ className: "project-task-more" })).toHaveLength(1);
  });

  it("offers no Show more once everything is shown and discovered", () => {
    const group = navigationGroup("project_1", "OpenAIDE", rows(2));
    const tree = render(<Sidebar {...sidebarCallbacks()} nativeSessions={navigationState([group])} showArchived={false} />);

    expect(tree.root.findAllByProps({ className: "project-task-more" })).toHaveLength(0);
  });

  it("collapses a Project back to the default window so expanding shows its rows at once", () => {
    const onSetProjectHistoryLimit = vi.fn();
    const group = navigationGroup("project_1", "OpenAIDE", rows(2));
    const render1 = (overrides: Record<string, number>) => (
      <Sidebar
        {...sidebarCallbacks()}
        historyLimitOverrides={overrides}
        nativeSessions={navigationState([group])}
        onSetProjectHistoryLimit={onSetProjectHistoryLimit}
        showArchived={false}
      />
    );
    const tree = render(render1({ project_1: 13 }));
    const toggle = () => tree.root.findAllByType("button").find((button) =>
      typeof button.props["aria-expanded"] === "boolean")!;

    act(() => toggle().props.onClick());
    expect(onSetProjectHistoryLimit.mock.calls).toEqual([["project_1", undefined]]);

    // The default rows kept arriving while collapsed, so expanding asks App Server for nothing.
    act(() => tree.update(render1({})));
    act(() => toggle().props.onClick());
    expect(onSetProjectHistoryLimit.mock.calls).toEqual([["project_1", undefined]]);
  });

  it("keeps live rows visible while their Project is collapsed and hides idle rows", () => {
    const group = navigationGroup("project_1", "OpenAIDE", [
      taskRow(task({ task_id: "task_live", title: "Live", status: "active" }), true),
      taskRow(task({ task_id: "task_idle", title: "Idle" })),
    ]);
    const tree = render(
      <Sidebar
        {...sidebarCallbacks()}
        nativeSessions={navigationState([group])}
        showArchived={false}
      />,
    );
    expect(rowTitles(tree)).toEqual(["Live", "Idle"]);

    act(() => tree.root.findAllByType("button").find((button) =>
      typeof button.props["aria-expanded"] === "boolean")!.props.onClick());

    const collapsed = tree.root.findByProps({ className: "project-task-group-rows collapsed" });
    expect(collapsed.props.inert).toBe(true);
    expect(collapsed.findAll((node) => node.props.className === "task-title").map((node) => node.children.join("")))
      .toEqual(["Idle"]);
  });

  it("shows the idle open Task even when it is past the limit", () => {
    const group = navigationGroup("project_1", "OpenAIDE", [
      taskRow(task({ task_id: "task_open", title: "Open" })),
    ], { hidden: 5, total: 6 });
    const tree = render(
      <Sidebar
        {...sidebarCallbacks()}
        activeTaskId="task_open"
        nativeSessions={navigationState([group])}
        showArchived={false}
      />,
    );

    expect(rowTitles(tree)).toEqual(["Open"]);
  });

  it("shows a refreshing state for a group still being discovered", () => {
    const group = navigationGroup("project_1", "OpenAIDE", [], { undiscovered: true, discovery: "loading" });
    const tree = render(<Sidebar {...sidebarCallbacks()} nativeSessions={navigationState([group])} showArchived={false} />);

    expect(rowTitles(tree)).toEqual([]);
    expect(tree.root.findAllByProps({ className: "project-task-group" })).toHaveLength(1);
    expect(groupCount(tree)).toBe("Loading…");
  });

  it("keeps a known task count while discovery looks for more", () => {
    // App Server refreshes every Project's listing every five minutes; the header must not
    // flash "Loading…" over a count it already has.
    const group = navigationGroup("project_1", "OpenAIDE", [], { total: 96, hidden: 96, discovery: "loading" });
    const tree = render(<Sidebar {...sidebarCallbacks()} nativeSessions={navigationState([group])} showArchived={false} />);

    expect(groupCount(tree)).toBe("96 tasks");
  });
});

function groupCount(tree: ReturnType<typeof render>) {
  const flatten = (node: unknown): string => typeof node === "string"
    ? node
    : node && typeof node === "object" && "children" in node
      ? ((node as { children: unknown[] }).children ?? []).map(flatten).join("")
      : "";
  return flatten(tree.root.findByProps({ className: "project-task-group-counts" }));
}

type TestSidebarProps = Omit<React.ComponentProps<typeof Sidebar>, "historyLimit" | "historyLimitOverrides" | "onSetProjectHistoryLimit" | "onRefreshNavigation" | "nativeSessions"> & {
  tasks?: TaskSummary[];
  nativeSessions: NativeSessionsState;
  historyLimit?: number;
  historyLimitOverrides?: Record<string, number>;
  onSetProjectHistoryLimit?: (projectId: string, limit: number | undefined) => void;
  onRefreshNavigation?: () => void;
};

/**
 * Renders the Sidebar from the rows a test lists, in the order given: App Server owns ordering
 * and limiting, so the Sidebar must show them unchanged. Tasks and Native Sessions go to the
 * group of their Project; a Task that is not inactive is a live row.
 */
function TestSidebar({ tasks = [], nativeSessions: sessions, projects = [], ...props }: TestSidebarProps) {
  const groups = new Map<string, ReturnType<typeof navigationGroup>>();
  const groupFor = (projectId: string, label: string) => {
    let group = groups.get(projectId);
    if (!group) {
      group = navigationGroup(projectId, label, []);
      groups.set(projectId, group);
    }
    return group;
  };
  for (const project of projects) groupFor(project.projectId, project.label);
  for (const item of tasks) {
    groupFor(item.project_id ?? "project_1", item.project_label ?? "Project").rows.push(taskRow(item, item.status !== "inactive"));
  }
  for (const session of sessions.items) groupFor(session.project_id ?? "project_1", "Project").rows.push(sessionRow(session));
  const all = [...groups.values()].map((group) => ({ ...group, total: group.rows.length }));
  return (
    <Sidebar
      historyLimit={20}
      historyLimitOverrides={{}}
      onRefreshNavigation={() => undefined}
      onSetProjectHistoryLimit={() => undefined}
      projects={projects}
      {...props}
      nativeSessions={{ ...sessions, groups: sessions.groups.length > 0 ? sessions.groups : all }}
    />
  );
}

function taskRows(tree: ReturnType<typeof render>) {
  return tree.root.findAll((node) =>
    node.props.role === "listitem" &&
    typeof node.props.className === "string" &&
    node.props.className.includes("task-row"),
  );
}

function localTaskRows(tree: ReturnType<typeof render>) {
  return taskRows(tree).filter((node) => !node.props.className.includes("external-session-row"));
}

function rowTitles(tree: ReturnType<typeof render>) {
  return taskRows(tree).map((row) => row.findByProps({ className: "task-title" }).children.join(""));
}

function render(element: React.ReactElement, options?: Parameters<typeof create>[1]) {
  let tree: ReturnType<typeof create> | undefined;
  act(() => {
    tree = create(element, options);
  });
  return tree!;
}

function textContent(tree: ReturnType<typeof render>) {
  return tree.root.findAll((node) => typeof node.children[0] === "string")
    .flatMap((node) => node.children.filter((child): child is string => typeof child === "string"))
    .join(" ");
}

function elementTexts(tree: ReturnType<typeof render>, type: React.ElementType) {
  return tree.root.findAllByType(type).map((element) => element.children.join(""));
}

function buttonWithText(tree: ReturnType<typeof render>, label: string) {
  const button = tree.root.findAllByType("button")
    .find((candidate) => candidate.children.some((child) => child === label));
  if (!button) throw new Error(`Button not found: ${label}`);
  return button;
}

function sidebarCallbacks() {
  return {
    nativeSessionAgentId: "codex",
    nativeSessionAgentName: "Codex",
    onArchiveTask: vi.fn(),
    onArchiveNativeSession: vi.fn(),
    onRefreshNavigation: vi.fn(),
    historyLimit: 20,
    historyLimitOverrides: {},
    onSetProjectHistoryLimit: vi.fn(),
    onNewTask: vi.fn(),
    onOpenNativeSession: vi.fn(),
    onOpenTask: vi.fn(),
    onRestoreTask: vi.fn(),
    onRestoreNativeSession: vi.fn(),
    onSearchChange: vi.fn(),
    onSearchNavigation: vi.fn(async () => ({ hits: [], truncated: false })),
    onSettings: vi.fn(),
    onToggleArchived: vi.fn(),
    searchQuery: "",
  };
}

function nativeSessionRowCallbacks() {
  return {
    onArchiveNativeSession: vi.fn(),
    onOpenNativeSession: vi.fn(),
    onRestoreNativeSession: vi.fn(),
  };
}

function nativeSessions(overrides: Partial<NativeSessionsState> = {}): NativeSessionsState {
  return {
    items: [],
    groups: [],
    loaded: true,
    loading: false,
    ...overrides,
  };
}

function nativeSession(overrides: Partial<AgentListedSession> = {}): AgentListedSession {
  return {
    cwd: "/workspace",
    session_id: "session",
    last_activity: "2026-05-22T00:00:00.000Z",
    updated_at: "2026-05-22T00:00:00.000Z",
    ...overrides,
  };
}

function task(overrides: Partial<TaskSummary> = {}): TaskSummary {
  return {
    agent_id: "codex",
    agent_name: "Codex",
    created_at: "2026-05-22T00:00:00.000Z",
    isolation: "local",
    last_activity: "2026-05-22T00:00:00.000Z",
    message_history_version: 1,
    has_messages: true,
    status: "inactive",
    task_id: "task",
    task_version: 1,
    title: "Task",
    unread: false,
    pinned: false,
    updated_at: "2026-05-22T00:00:00.000Z",
    workspace_root: "/workspace",
    ...overrides,
  };
}

function archiveOlderResult(
  cutoff: TaskArchiveOlderCutoff,
  eligibleTaskIds: string[],
): TaskArchiveOlderResult {
  return {
    archivedNativeSessions: [],
    archivedTaskIds: [],
    cutoff,
    eligibleNativeSessions: [],
    eligibleTaskIds: eligibleTaskIds as TaskArchiveOlderResult["eligibleTaskIds"],
    projectId: "project_1" as TaskArchiveOlderResult["projectId"],
    protected: [],
    protectedNativeSessions: [],
  };
}
