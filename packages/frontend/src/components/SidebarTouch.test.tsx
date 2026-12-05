// timing-file: mocked — long-press hold time runs on Vitest fake timers.
import { act, create } from "react-test-renderer";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TaskSummary } from "@openaide/app-shell-contracts";
import type { NativeSessionsState } from "../state/store";
import { navigationGroup, navigationState, taskRow } from "./navigationTestFixtures";
import { Sidebar } from "./Sidebar";
import { SidebarTaskRow } from "./SidebarTaskRow";
import { LONG_PRESS_DELAY_MS, LONG_PRESS_SLOP_PX } from "./useTouchLongPress";
import { PULL_REFRESH_THRESHOLD_PX } from "./usePullToRefresh";

beforeEach(() => {
  (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("task row long press", () => {
  it("opens the row's actions after a still touch and swallows the release tap", () => {
    const onOpenTask = vi.fn();
    const tree = renderRow(onOpenTask);
    const row = tree.root.findByProps({ role: "listitem" });

    act(() => row.props.onPointerDown(pointer("touch", 20, 20)));
    expect(menuTrigger(tree).props["aria-expanded"]).toBe(false);
    act(() => { vi.advanceTimersByTime(LONG_PRESS_DELAY_MS); });
    expect(menuTrigger(tree).props["aria-expanded"]).toBe(true);

    const click = { preventDefault: vi.fn(), stopPropagation: vi.fn() };
    act(() => row.props.onPointerUp(pointer("touch", 20, 20)));
    act(() => row.props.onClickCapture(click));
    expect(click.stopPropagation).toHaveBeenCalled();
    expect(onOpenTask).not.toHaveBeenCalled();
  });

  it("leaves mouse presses and moving touches to their ordinary meaning", () => {
    const tree = renderRow(vi.fn());
    const row = tree.root.findByProps({ role: "listitem" });

    act(() => row.props.onPointerDown(pointer("mouse", 20, 20)));
    act(() => { vi.advanceTimersByTime(LONG_PRESS_DELAY_MS); });
    expect(menuTrigger(tree).props["aria-expanded"]).toBe(false);

    act(() => row.props.onPointerDown(pointer("touch", 20, 20)));
    act(() => row.props.onPointerMove(pointer("touch", 20, 20 + LONG_PRESS_SLOP_PX + 1)));
    act(() => { vi.advanceTimersByTime(LONG_PRESS_DELAY_MS); });
    expect(menuTrigger(tree).props["aria-expanded"]).toBe(false);

    const click = { preventDefault: vi.fn(), stopPropagation: vi.fn() };
    act(() => row.props.onClickCapture(click));
    expect(click.stopPropagation).not.toHaveBeenCalled();
  });

  it("drops the press when the drawer swipe takes the finger before it leaves the slop", () => {
    const page = stubPage();
    const tree = renderRow(vi.fn());
    const row = tree.root.findByProps({ role: "listitem" });
    const drawerShell = new page.Node();

    act(() => row.props.onPointerDown(rowPointer(page, 20, 20)));
    // The drawer captures at 8 px, so the row never sees the move that would cross its 10 px slop.
    act(() => { page.capture(drawerShell); });
    act(() => { vi.advanceTimersByTime(LONG_PRESS_DELAY_MS); });

    expect(menuTrigger(tree).props["aria-expanded"]).toBe(false);
  });

  it("keeps the press when the touch is captured inside the row it landed on", () => {
    const page = stubPage();
    const tree = renderRow(vi.fn());
    const row = tree.root.findByProps({ role: "listitem" });
    const down = rowPointer(page, 20, 20);

    act(() => row.props.onPointerDown(down));
    // A touch is captured implicitly by the element under it on its first move: that is not a takeover.
    act(() => { page.capture(down.currentTarget.child); });
    act(() => { page.move(22, 21); });
    act(() => { vi.advanceTimersByTime(LONG_PRESS_DELAY_MS); });

    expect(menuTrigger(tree).props["aria-expanded"]).toBe(true);
  });

  it("drops the press when the finger moves past the slop while another element has it", () => {
    const page = stubPage();
    const tree = renderRow(vi.fn());
    const row = tree.root.findByProps({ role: "listitem" });

    act(() => row.props.onPointerDown(rowPointer(page, 20, 20)));
    act(() => { page.move(20 + LONG_PRESS_SLOP_PX + 1, 20); });
    act(() => { vi.advanceTimersByTime(LONG_PRESS_DELAY_MS); });

    expect(menuTrigger(tree).props["aria-expanded"]).toBe(false);
  });
});

describe("task list pull to refresh", () => {
  it("refreshes when a pull from the top passes the threshold", () => {
    const onRefreshNavigation = vi.fn();
    const tree = renderSidebar(onRefreshNavigation);
    const list = tree.root.findByProps({ role: "list" });

    act(() => list.props.onTouchStart(touch(100, 100)));
    act(() => list.props.onTouchMove(touch(100, 100 + PULL_REFRESH_THRESHOLD_PX / 2)));
    act(() => list.props.onTouchEnd());
    expect(onRefreshNavigation).not.toHaveBeenCalled();

    act(() => list.props.onTouchStart(touch(100, 100)));
    act(() => list.props.onTouchMove(touch(100, 110)));
    act(() => list.props.onTouchMove(touch(100, 100 + PULL_REFRESH_THRESHOLD_PX + 10)));
    expect(tree.root.findByProps({ className: "task-pull-refresh" }).props["data-armed"]).toBe(true);
    act(() => list.props.onTouchEnd());
    expect(onRefreshNavigation).toHaveBeenCalledTimes(1);
  });

  it("leaves a horizontal drag to the drawer swipe", () => {
    const onRefreshNavigation = vi.fn();
    const tree = renderSidebar(onRefreshNavigation);
    const list = tree.root.findByProps({ role: "list" });

    act(() => list.props.onTouchStart(touch(100, 100)));
    act(() => list.props.onTouchMove(touch(40, 104)));
    act(() => list.props.onTouchMove(touch(40, 100 + PULL_REFRESH_THRESHOLD_PX + 10)));
    act(() => list.props.onTouchEnd());
    expect(onRefreshNavigation).not.toHaveBeenCalled();
  });
});

function renderRow(onOpenTask: (taskId: string) => void) {
  let tree: ReturnType<typeof create> | undefined;
  act(() => {
    tree = create(
      <SidebarTaskRow
        onArchiveTask={vi.fn()}
        onOpenTask={onOpenTask}
        onRestoreTask={vi.fn()}
        showArchived={false}
        task={task()}
      />,
    );
  });
  return tree!;
}

function renderSidebar(onRefreshNavigation: () => void) {
  const nativeSessions: NativeSessionsState = navigationState([
    navigationGroup("project_1", "Project", [taskRow(task())]),
  ]);
  let tree: ReturnType<typeof create> | undefined;
  act(() => {
    tree = create(
      <Sidebar
        nativeSessionAgentId="codex"
        nativeSessionAgentName="Codex"
        nativeSessions={nativeSessions}
        onArchiveNativeSession={vi.fn()}
        onArchiveTask={vi.fn()}
        onRefreshNavigation={onRefreshNavigation}
        onNewTask={vi.fn()}
        onOpenNativeSession={vi.fn()}
        onOpenTask={vi.fn()}
        onRestoreNativeSession={vi.fn()}
        onRestoreTask={vi.fn()}
        onSearchChange={vi.fn()}
        onSettings={vi.fn()}
        onToggleArchived={vi.fn()}
        onSearchNavigation={vi.fn()}
        searchQuery=""
        showArchived={false}
        historyLimit={20}
        historyLimitOverrides={{}}
        onSetProjectHistoryLimit={vi.fn()}
      />,
      // The list is scrolled to its top, where a pull may start.
      { createNodeMock: () => ({ scrollTop: 0, scrollHeight: 0, clientHeight: 0 }) },
    );
  });
  return tree!;
}

function menuTrigger(tree: ReturnType<typeof create>) {
  return tree.root.findByProps({ className: "task-row-action" });
}

function pointer(pointerType: string, clientX: number, clientY: number) {
  return { clientX, clientY, isPrimary: true, pointerId: 1, pointerType };
}

/**
 * Gives the long press the window it watches: these tests render without a DOM, so the row, its
 * child and the drawer shell are plain nodes that only know which nodes they contain.
 */
function stubPage() {
  class FakeNode {
    readonly children: FakeNode[] = [];
    contains(other: unknown): boolean {
      return other === this || this.children.some((child) => child.contains(other));
    }
  }
  const listeners = new Map<string, Set<(event: object) => void>>();
  vi.stubGlobal("window", {
    addEventListener: (type: string, listener: (event: object) => void) => {
      listeners.set(type, (listeners.get(type) ?? new Set()).add(listener));
    },
    removeEventListener: (type: string, listener: (event: object) => void) => listeners.get(type)?.delete(listener),
  });
  vi.stubGlobal("Node", FakeNode);
  const fire = (type: string, fields: object) => {
    for (const listener of [...(listeners.get(type) ?? [])]) listener({ pointerId: 1, ...fields });
  };
  return {
    Node: FakeNode,
    capture: (target: FakeNode) => fire("gotpointercapture", { target }),
    move: (clientX: number, clientY: number) => fire("pointermove", { clientX, clientY }),
  };
}

function rowPointer(page: ReturnType<typeof stubPage>, clientX: number, clientY: number) {
  const rowNode = new page.Node();
  const child = new page.Node();
  rowNode.children.push(child);
  return { ...pointer("touch", clientX, clientY), currentTarget: Object.assign(rowNode, { child }) };
}

function touch(clientX: number, clientY: number) {
  return { touches: [{ clientX, clientY }] };
}

function task(): TaskSummary {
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
  };
}
