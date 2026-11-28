import { act, create } from "react-test-renderer";
import { beforeEach, describe, expect, it } from "vitest";
import type { ChatItem, MessageId, SubagentHistorySnapshot, TaskId } from "@openaide/app-server-client";
import type { TaskSnapshot } from "@openaide/app-shell-contracts";

import { createProtocolSubagentHistoryMapper } from "../state/appServerProtocolMapping";
import { type ChatPageState, type SubagentChatState } from "../state/store";
import { useTaskHistoryView, type OpenSubagentChat } from "./useTaskHistoryView";

function search(messageId: string, status: "running" | "completed" = "completed"): ChatItem {
  return {
    messageId: messageId as MessageId,
    role: "agent",
    status: status === "running" ? "streaming" : "complete",
    parts: [{
      kind: "activity",
      title: `Search ${messageId}`,
      status,
      steps: [{ kind: "tool", name: "search", status, permissionOutcomes: [] }],
    }],
  } as ChatItem;
}

function reply(messageId: string, text: string): ChatItem {
  return {
    messageId: messageId as MessageId,
    role: "agent",
    status: "complete",
    parts: [{ kind: "text", text }],
  } as ChatItem;
}

function history(items: ChatItem[], extra: Partial<SubagentHistorySnapshot> = {}): SubagentHistorySnapshot {
  return {
    taskId: "task-1" as TaskId,
    subagentId: "subagent-1",
    availability: "available",
    chat: { items, hasMoreBefore: false, hasMessages: items.length > 0 },
    ...extra,
  } as unknown as SubagentHistorySnapshot;
}

describe("useTaskHistoryView", () => {
  let latest: ReturnType<typeof useTaskHistoryView>;
  const snapshot = {
    task: { updated_at: "2026-10-28T12:00:00.000Z" },
    chat: { items: [], has_before: false },
  } as unknown as TaskSnapshot;

  beforeEach(() => {
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  });

  function Probe({ subagent }: { subagent?: OpenSubagentChat }) {
    latest = useTaskHistoryView({ chatPageState: undefined, snapshot, subagent });
    return null;
  }

  function open(chat: SubagentChatState | undefined, page?: ChatPageState): OpenSubagentChat {
    return { chat, page };
  }

  const mapHistory = createProtocolSubagentHistoryMapper("2026-10-28T12:00:00.000Z");

  it("groups a Subagent's uninterrupted activity the way Main Agent Chat does", () => {
    const items = [search("s1"), search("s2"), reply("r1", "Found it."), search("s3")];
    let renderer: ReturnType<typeof create> | undefined;
    act(() => {
      renderer = create(<Probe subagent={open(mapHistory(history(items)))} />);
    });

    expect(latest.chat.items.map((item) => item.message.kind)).toEqual(["activity", "agent_message", "activity"]);
    const group = latest.chat.items[0].message;
    expect(group.kind === "activity" ? group.steps : []).toHaveLength(2);
    act(() => renderer?.unmount());
  });

  it("keeps a settled group's identity when a later history update appends a row", () => {
    const first = [search("s1"), search("s2"), reply("r1", "Found it.")];
    let renderer: ReturnType<typeof create> | undefined;
    const mapped = mapHistory(history(first));
    act(() => {
      renderer = create(<Probe subagent={open(mapped)} />);
    });
    const settled = latest.chat.items[0];

    // The replica shares the unchanged row objects, so the mapper returns the same messages.
    const next = mapHistory(history([...first, search("s3", "running")]));
    act(() => renderer?.update(<Probe subagent={open(next)} />));

    expect(latest.chat.items).toHaveLength(3);
    expect(latest.chat.items[0]).toBe(settled);
    act(() => renderer?.unmount());
  });

  it("is loading with nothing to show before the first baseline, without a paging spinner", () => {
    act(() => { create(<Probe subagent={open(undefined)} />); });
    expect(latest.chat).toMatchObject({ items: [], hasBefore: false, pending: false });
    expect(latest.chat.error).toBeUndefined();
  });

  it("reports a failed baseline and an unavailable history as the Chat's error", () => {
    act(() => { create(<Probe subagent={open({ error: "Unable to load" })} />); });
    expect(latest.chat.error).toBe("Unable to load");

    act(() => {
      create(<Probe subagent={open(mapHistory(history([], { availability: "unavailable" })))} />);
    });
    expect(latest.chat.error).toBe("This subagent history is unavailable.");
  });

  it("follows the open Subagent's plan and paging state, not the Task's", () => {
    const plan = { entries: [{ content: "Run", priority: "high", status: "inProgress" }] };
    const mapped = mapHistory(history([reply("r2", "tail")], {
      currentPlan: plan as never,
      chat: { items: [reply("r2", "tail")], hasMoreBefore: true, hasMessages: true },
    } as never));
    act(() => {
      create(<Probe subagent={open(mapped, {
        olderItems: [mapHistory(history([reply("r1", "older")])).window!.items[0]!],
        hasBefore: false,
        pending: true,
      })} />);
    });
    expect(latest.chat.items.map((item) => item.message_id)).toEqual(["r1", "r2"]);
    expect(latest.chat.hasBefore).toBe(false);
    expect(latest.chat.pending).toBe(true);
    expect(latest.visiblePlan?.entries[0]?.status).toBe("in_progress");
  });
});
