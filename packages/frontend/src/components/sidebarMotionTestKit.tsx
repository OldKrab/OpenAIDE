import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, vi } from "vitest";
import type { TaskSummary } from "@openaide/app-shell-contracts";
import type { NavigationGroupState } from "../state/store";
import { navigationState } from "./navigationTestFixtures";
import { Sidebar } from "./Sidebar";

/** A Web Animation the motion started; the test ends it with `finish` or `cancel`. */
export type Played = {
  element: HTMLElement;
  keyframes: Keyframe[];
  animation: { onfinish: (() => void) | null; oncancel: (() => void) | null; cancel: () => void; finish: () => void };
};

/** Group tops in the fake layout: far apart, so any group's move is unmistakable. */
const GROUP_SPACING = 1000;
const HEADER_HEIGHT = 40;
const ROW_HEIGHT = 32;

/**
 * A stand-in for the browser's layout: jsdom lays nothing out. A Project group's top follows its
 * place among the groups, and a row's top its place among its siblings, so the top of anything the
 * motion measures follows the DOM order React committed. Transforms are ignored, as no slide is
 * ever seen half-way here.
 */
export function fakeTop(element: Element): number {
  const parent = element.parentElement;
  if (!parent) return 0;
  if (element.matches("section[data-project-id]")) {
    return GROUP_SPACING * [...parent.querySelectorAll(":scope > section[data-project-id]")].indexOf(element);
  }
  const section = element.closest("section[data-project-id]");
  if (section && section !== element) return fakeTop(section) + HEADER_HEIGHT + ROW_HEIGHT * [...parent.children].indexOf(element);
  return 0;
}

export function task(overrides: Partial<TaskSummary> = {}): TaskSummary {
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

/**
 * Renders the production Sidebar into jsdom and records every animation it starts. Register it at
 * the top of a `describe`; `show` renders one Navigation frame, as App Server would send it.
 */
export function sidebarMotionHarness() {
  const harness = {
    container: undefined as unknown as HTMLDivElement,
    played: [] as Played[],
    reduced: false,
    root: undefined as unknown as Root,
  };

  beforeEach(() => {
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    harness.container = document.createElement("div");
    document.body.append(harness.container);
    harness.root = createRoot(harness.container);
    harness.played = [];
    harness.reduced = false;
    Object.defineProperty(HTMLElement.prototype, "animate", {
      configurable: true,
      value(this: HTMLElement, keyframes: Keyframe[]) {
        const animation: Played["animation"] = {
          onfinish: null,
          oncancel: null,
          cancel: () => animation.oncancel?.(),
          finish: () => animation.onfinish?.(),
        };
        harness.played.push({ element: this, keyframes, animation });
        return animation;
      },
    });
    Object.defineProperty(HTMLElement.prototype, "getBoundingClientRect", {
      configurable: true,
      value(this: HTMLElement) {
        const top = fakeTop(this);
        return { top, bottom: top + ROW_HEIGHT, left: 0, right: 240, width: 240, height: ROW_HEIGHT, x: 0, y: top, toJSON: () => ({}) };
      },
    });
    Object.defineProperty(window, "matchMedia", {
      configurable: true,
      value: (query: string) => ({
        matches: query.includes("prefers-reduced-motion") && harness.reduced,
        media: query,
        addEventListener: () => undefined,
        removeEventListener: () => undefined,
      }),
    });
  });

  afterEach(() => {
    act(() => harness.root.unmount());
    harness.container.remove();
    delete (HTMLElement.prototype as Partial<HTMLElement>).animate;
    delete (HTMLElement.prototype as Partial<HTMLElement>).getBoundingClientRect;
    delete (window as Partial<Window>).matchMedia;
    vi.restoreAllMocks();
  });

  const show = (groups: NavigationGroupState[], props: { historyLimit?: number; activeTaskId?: string } = {}) => act(() => harness.root.render(
    <Sidebar
      activeTaskId={props.activeTaskId}
      historyLimit={props.historyLimit ?? 3}
      historyLimitOverrides={{}}
      nativeSessionAgentId="codex"
      nativeSessionAgentName="Codex"
      nativeSessions={navigationState(groups)}
      onArchiveNativeSession={() => undefined}
      onArchiveTask={() => undefined}
      onNewTask={() => undefined}
      onOpenNativeSession={() => undefined}
      onOpenTask={() => undefined}
      onRefreshNavigation={() => undefined}
      onRestoreNativeSession={() => undefined}
      onRestoreTask={() => undefined}
      onSearchChange={() => undefined}
      onSearchNavigation={async () => ({ hits: [], truncated: false })}
      onSetProjectHistoryLimit={() => undefined}
      onSettings={() => undefined}
      onToggleArchived={() => undefined}
      searchQuery=""
      showArchived={false}
    />,
  ));

  const group = (projectId: string) =>
    harness.container.querySelector<HTMLElement>(`section[data-project-id="${projectId}"]`)!;
  /** The titles a user sees in a group, top to bottom; a row folding out is hidden and not among them. */
  const visibleTitles = (projectId: string) => [...group(projectId).querySelectorAll<HTMLElement>(".task-title")]
    .filter((title) => !title.closest("[aria-hidden='true']"))
    .map((title) => title.textContent);
  /** Every title still in the DOM, a row folding out included. */
  const renderedTitles = (projectId: string) => [...group(projectId).querySelectorAll<HTMLElement>(".task-title")]
    .map((title) => title.textContent);
  const rowOf = (title: string) => [...harness.container.querySelectorAll<HTMLElement>(".task-row")]
    .find((row) => row.querySelector(".task-title")?.textContent === title)!;
  /** The animations started on `element` or on the box that wraps it while it folds out. */
  const playedOn = (element: Element) => {
    const exit = element.closest("[data-row-exit]");
    return harness.played.filter((entry) => entry.element === element || entry.element === exit);
  };

  return { harness, show, group, visibleTitles, renderedTitles, rowOf, playedOn };
}
