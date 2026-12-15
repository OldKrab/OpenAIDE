// @vitest-environment jsdom

import { act, useRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatMessage } from "@openaide/app-shell-contracts";
import { coalesceAdjacentActivities } from "../state/chatActivityCoalescing";
import { useChatFoldMotion, useChatFoldTransition } from "./chatFoldTransition";
import { buildTaskChatTimelineRows, type TaskChatTimelineRow } from "./TaskChatTimeline";

const created_at = "2026-01-01T00:00:00Z";

function agent(id: string, text: string, phase?: "commentary" | "finalAnswer"): ChatMessage {
  return {
    cursor: id, identity: id, message_type: "agent_message", message_id: id,
    message: { kind: "agent_message", id, role: "agent", phase, parts: [{ kind: "text", text }], created_at },
  };
}

function read(id: string): ChatMessage {
  return {
    cursor: id, identity: id, message_type: "activity", message_id: id,
    message: {
      kind: "activity", id, title: "Read", status: "completed", created_at, collapsed: true,
      steps: [{ kind: "tool", tool_call_id: id, name: "read", status: "completed" }],
    },
  };
}

const user: ChatMessage = {
  cursor: "u", identity: "u", message_type: "user", message_id: "u",
  message: { kind: "user", id: "u", text: "Find it", created_at },
};

/** The Chat's rows for these items, built as TaskView builds them. */
function rowsOf(items: ChatMessage[]) {
  return buildTaskChatTimelineRows({
    archived: false,
    chat: { items, hasBefore: false, pending: false } as never,
    items: coalesceAdjacentActivities(items),
    timelineStatusLabel: "Working",
  });
}

const working = [user, agent("c1", "Checking", "commentary"), read("t1"), agent("c2", "Found it", "commentary")];
const answering = [...working, agent("answer", "Here", "finalAnswer")];

type Played = { row: HTMLElement; keyframes: Keyframe[]; animation: Animation };

describe("folding progress into a group in the Chat", () => {
  let root: Root;
  let container: HTMLElement;
  let played: Played[];
  let reduced: boolean;

  beforeEach(() => {
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    vi.useFakeTimers();
    vi.spyOn(console, "info").mockImplementation(() => {});
    played = [];
    reduced = false;
    window.matchMedia = ((query: string) => ({ matches: reduced && query.includes("reduce") })) as never;
    Element.prototype.animate = function (this: HTMLElement, keyframes: Keyframe[]) {
      const animation = { cancel: vi.fn(), finish: vi.fn(), onfinish: null } as unknown as Animation;
      played.push({ row: this, keyframes, animation });
      return animation;
    } as never;
    container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
  });

  afterEach(() => {
    act(() => root.unmount());
    container.remove();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  function Chat({ rows, scope }: { rows: TaskChatTimelineRow[]; scope: string }) {
    const list = useRef<HTMLDivElement>(null);
    const shown = useChatFoldTransition(rows, scope);
    useChatFoldMotion(list, shown);
    return (
      <div ref={list}>
        {shown.map((row) => (
          <div className="message-list-virtual-row" data-fold={row.kind === "message" ? row.fold : undefined} data-key={row.key} key={row.key} />
        ))}
      </div>
    );
  }

  const show = (items: ChatMessage[], scope = "task") => act(() => root.render(<Chat rows={rowsOf(items)} scope={scope} />));
  const shownKeys = () => [...container.querySelectorAll<HTMLElement>("[data-key]")].map((row) => row.dataset.key);
  const playedOn = (key: string) => played.filter((entry) => entry.row.dataset.key === key).map((entry) => entry.keyframes);

  it("shrinks the swallowed rows after the group growing in their place, then drops them", () => {
    show(working);
    expect(shownKeys()).toEqual(["message:u", "message:c1", "message:t1", "message:c2", "timeline-status"]);

    show(answering);

    // The group took the first note's key; the rows it swallowed shrink under it, above the answer.
    expect(shownKeys()).toEqual([
      "message:u", "message:c1", "folding:message:c1", "folding:message:t1", "folding:message:c2", "message:answer", "timeline-status",
    ]);
    expect(playedOn("message:c1")[0]?.[0]).toMatchObject({ height: "0px", opacity: 0 });
    for (const key of ["folding:message:c1", "folding:message:t1", "folding:message:c2"]) {
      expect(playedOn(key)[0]?.at(-1), key).toMatchObject({ height: "0px", opacity: 0 });
    }
    expect(playedOn("message:answer")).toEqual([]);

    // The answer keeps streaming during the fold; the held rows stay until the slide ends.
    show([...working, agent("answer", "Here it is", "finalAnswer")]);
    expect(shownKeys()).toContain("folding:message:t1");
    expect(played).toHaveLength(4);

    act(() => vi.advanceTimersByTime(240)); // timing: mocked — the fold's hold on the fake clock
    expect(shownKeys()).toEqual(["message:u", "message:c1", "message:answer", "timeline-status"]);
  });

  it("only fades the group in with reduced motion", () => {
    reduced = true;
    show(working);
    show(answering);

    expect(shownKeys()).toEqual(["message:u", "message:c1", "message:answer", "timeline-status"]);
    expect(played.map((entry) => [entry.row.dataset.key, entry.keyframes])).toEqual([
      ["message:c1", [{ opacity: 0 }, { opacity: 1 }]],
    ]);
  });

  it("does not fold rows of another Chat into this one", () => {
    show(working, "task-a");
    show(answering, "task-b");

    expect(shownKeys()).toEqual(["message:u", "message:c1", "message:answer", "timeline-status"]);
    expect(played).toEqual([]);
  });

  it("leaves an ordinary Tool run growing as it was", () => {
    show([user, read("t1")]);
    show([user, read("t1"), read("t2")]);

    expect(shownKeys()).toEqual(["message:u", "message:t1", "timeline-status"]);
    expect(played).toEqual([]);
  });
});
