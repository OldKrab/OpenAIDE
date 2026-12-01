import { describe, expect, it } from "vitest";
import type { ChatMessage, MessagePage } from "@openaide/app-shell-contracts";
import { appReducer } from "./appReducer";
import { renderedChatWindow } from "./chatPaging";
import { chatKey, createInitialState, type AppState } from "./store";

const SUB = "subagent_1";
const KEY = chatKey("task_1", SUB);

function message(id: string, text: string): ChatMessage {
  return {
    message_id: id,
    cursor: `cursor_${id}`,
    identity: id,
    message: { kind: "agent_message", id, role: "agent", parts: [{ kind: "text", text }], created_at: "t" },
  } as unknown as ChatMessage;
}

function history(items: ChatMessage[], hasBefore = false) {
  return {
    window: { items, has_before: hasBefore, start_cursor: items[0]?.cursor },
    availability: "available" as const,
  };
}

function page(items: ChatMessage[], hasBefore: boolean): MessagePage {
  return {
    task_id: "task_1",
    items,
    has_before: hasBefore,
    has_messages: true,
    total_count: items.length,
    version: 1,
    start_cursor: items[0]?.cursor,
  } as MessagePage;
}

describe("Subagent Chat state", () => {
  it("keeps a Subagent's Chat apart from the Task's under one key shape", () => {
    expect(chatKey("task_1")).toBe("task_1");
    expect(chatKey("task_1", SUB)).not.toBe(chatKey("task_1"));
    expect(chatKey("task_1", SUB)).not.toBe(chatKey("task_1", "subagent_2"));
  });

  it("stores the live window and plan, and reports a failed baseline until the next one", () => {
    let state = createInitialState();
    state = appReducer(state, { type: "subagentChat:error", taskId: "task_1", subagentId: SUB, message: "offline" });
    expect(state.subagentChats[KEY]).toEqual({ error: "offline" });

    state = appReducer(state, {
      type: "subagentChat:history",
      taskId: "task_1",
      subagentId: SUB,
      chat: history([message("m1", "hi")]),
    });
    expect(state.subagentChats[KEY]?.error).toBeUndefined();
    expect(state.subagentChats[KEY]?.window?.items.map((item) => item.message_id)).toEqual(["m1"]);
  });

  it("pages earlier rows by the Task's paging actions and keeps them while the tail advances", () => {
    let state = createInitialState();
    state = appReducer(state, {
      type: "subagentChat:history", taskId: "task_1", subagentId: SUB, chat: history([message("m2", "b")], true),
    });
    state = appReducer(state, { type: "chatPage:start", taskId: "task_1", subagentId: SUB, requestGeneration: 1 });
    expect(state.chatPages[KEY]?.pending).toBe(true);
    expect(state.chatPages["task_1"]).toBeUndefined();
    state = appReducer(state, {
      type: "chatPage:result", taskId: "task_1", subagentId: SUB, requestGeneration: 1,
      page: page([message("m1", "a")], false),
    });
    state = appReducer(state, {
      type: "subagentChat:history", taskId: "task_1", subagentId: SUB,
      chat: history([message("m2", "b"), message("m3", "c")], true),
    });

    const rendered = renderedChatWindow(state.subagentChats[KEY]!.window!, state.chatPages[KEY]);
    expect(rendered.items.map((item) => item.message_id)).toEqual(["m1", "m2", "m3"]);
    expect(rendered.hasBefore).toBe(false);
    expect(rendered.pending).toBe(false);
  });

  it("keeps a failed earlier page's error and lets the live row win over a stale paged copy", () => {
    let state = createInitialState();
    state = appReducer(state, {
      type: "subagentChat:history", taskId: "task_1", subagentId: SUB, chat: history([message("m2", "new")], true),
    });
    state = appReducer(state, { type: "chatPage:start", taskId: "task_1", subagentId: SUB, requestGeneration: 1 });
    state = appReducer(state, {
      type: "chatPage:error", taskId: "task_1", subagentId: SUB, requestGeneration: 1, message: "boom",
    });
    expect(renderedChatWindow(state.subagentChats[KEY]!.window!, state.chatPages[KEY]).error).toBe("boom");

    // A page that holds an older copy of a row the tail now carries: the live copy is kept.
    state = appReducer(state, { type: "chatPage:start", taskId: "task_1", subagentId: SUB, requestGeneration: 2 });
    state = appReducer(state, {
      type: "chatPage:result", taskId: "task_1", subagentId: SUB, requestGeneration: 2,
      page: page([message("m1", "a"), message("m2", "stale")], false),
    });
    const rendered = renderedChatWindow(state.subagentChats[KEY]!.window!, state.chatPages[KEY]);
    expect(rendered.items.map((item) => item.message_id)).toEqual(["m1", "m2"]);
    expect(rendered.items[1]?.message).toMatchObject({ parts: [{ kind: "text", text: "new" }] });
  });

  it("ignores a page result for a Subagent that was closed", () => {
    let state = createInitialState();
    state = appReducer(state, {
      type: "subagentChat:history", taskId: "task_1", subagentId: SUB, chat: history([message("m2", "b")], true),
    });
    state = appReducer(state, { type: "chatPage:start", taskId: "task_1", subagentId: SUB, requestGeneration: 1 });
    state = appReducer(state, { type: "subagentChat:close", taskId: "task_1", subagentId: SUB });
    const after = appReducer(state, {
      type: "chatPage:result", taskId: "task_1", subagentId: SUB, requestGeneration: 1,
      page: page([message("m1", "a")], false),
    });
    expect(after.chatPages[KEY]).toBeUndefined();
  });

  it("tracks live text per Chat and drops a Subagent's state on close", () => {
    let state: AppState = createInitialState();
    state = appReducer(state, {
      type: "subagentChat:history", taskId: "task_1", subagentId: SUB, chat: history([message("m1", "a")]),
      liveText: { messageId: "m1", channel: "agent", eventToken: "7" },
    });
    state = appReducer(state, {
      type: "taskChat:liveText", taskId: "task_1", messageId: "main_1", channel: "agent", eventToken: "3",
    });
    expect(state.taskLiveTextPresentation[KEY]?.agent).toEqual({ messageId: "m1", eventToken: "7" });
    expect(state.taskLiveTextPresentation["task_1"]?.agent).toEqual({ messageId: "main_1", eventToken: "3" });

    state = appReducer(state, { type: "subagentChat:close", taskId: "task_1", subagentId: SUB });
    expect(state.subagentChats[KEY]).toBeUndefined();
    expect(state.taskLiveTextPresentation[KEY]).toBeUndefined();
    expect(state.taskLiveTextPresentation["task_1"]).toBeDefined();
  });
});
