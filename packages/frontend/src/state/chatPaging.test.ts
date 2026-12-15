import { describe, expect, it } from "vitest";
import type { ActivityStep, ChatMessage, MessagePage, TaskSnapshot } from "@openaide/app-shell-contracts";
import { mergePageState, renderedChat, renderedChatWindow } from "./chatPaging";

describe("chatPaging", () => {
  it("renders a Subagent's window exactly as the Task's Chat for the same rows and page state", () => {
    const tail = [
      thoughtMessage("t1", "Think"),
      thoughtMessage("t2", "ing"),
      agentMessage("answer", "Complete response including the final chunk"),
    ];
    const pageState = {
      olderItems: [agentMessage("older", "Earlier"), agentMessage("answer", "Complete response")],
      hasBefore: true,
      startCursor: "older_cursor",
      pending: true,
      error: "Page failed",
    };
    for (const state of [undefined, pageState]) {
      const main = renderedChat(snapshot(tail), state);
      const child = renderedChatWindow(
        { items: tail, has_before: false, start_cursor: "cursor_t1" },
        state,
      );
      expect(child).toEqual(main);
    }
  });

  it("merges older page state by first-seen message id order", () => {
    const state = mergePageState(
      { olderItems: [agentMessage("m2", "old m2"), agentMessage("m3", "old m3")], hasBefore: true, pending: true, error: "loading" },
      page([agentMessage("m1", "new m1"), agentMessage("m2", "new m2")], false),
    );

    expect(state.olderItems.map((item) => item.message_id)).toEqual(["m1", "m2", "m3"]);
    expect((state.olderItems[1].message as Extract<ChatMessage["message"], { kind: "agent_message" }>).parts[0]).toEqual({
      kind: "text",
      text: "new m2",
    });
    expect(state.hasBefore).toBe(false);
    expect(state.startCursor).toBe("cursor_m1");
    expect(state.pending).toBe(false);
    expect(state.error).toBeUndefined();
  });

  it("uses page state metadata over snapshot metadata when rendering", () => {
    const chat = renderedChat(snapshot([agentMessage("m2", "tail")]), {
      olderItems: [agentMessage("m1", "older")],
      hasBefore: true,
      startCursor: "older_cursor",
      pending: true,
      error: "Page failed",
    });

    expect(chat.items.map((item) => item.message_id)).toEqual(["m1", "m2"]);
    expect(chat.hasBefore).toBe(true);
    expect(chat.beforeCursor).toBe("older_cursor");
    expect(chat.pending).toBe(true);
    expect(chat.error).toBe("Page failed");
  });

  it("uses the live tail value when loaded history contains a stale copy of the same row", () => {
    const chat = renderedChat(snapshot([
      agentMessage("answer", "Complete response including the final chunk"),
    ]), {
      olderItems: [
        agentMessage("older", "Earlier context"),
        agentMessage("answer", "Complete response"),
      ],
      hasBefore: false,
      pending: false,
    });

    expect(chat.items.map((item) => item.message_id)).toEqual(["older", "answer"]);
    expect(chat.items[1]?.message).toMatchObject({
      kind: "agent_message",
      parts: [{ kind: "text", text: "Complete response including the final chunk" }],
    });
  });

  it("keeps progress visible until a marked answer starts, then folds the whole run in order across pages", () => {
    const before = [
      agentMessage("p1", "Reading", "commentary"),
      activityMessage("read", "Read", "completed", true, [{ kind: "tool", name: "read", status: "completed" }]),
      thoughtMessage("t", "Check"),
      agentMessage("p2", "Checked", "commentary"),
    ];
    const final = agentMessage("reply", "Result", "completedAnswer");
    expect(renderedChat(snapshot(before), undefined).items.map(row => row.message_id))
      .toEqual(["p1", "read", "p2"]);
    // An unmarked reply is not known to end the work, so the notes stay where they are.
    expect(renderedChat(snapshot([...before, agentMessage("reply", "Res")]), undefined).items.map(row => row.message_id))
      .toEqual(["p1", "read", "p2", "reply"]);
    // The first chunk of a marked answer folds them, before App Server confirms the turn.
    expect(renderedChat(snapshot([...before, agentMessage("reply", "Res", "finalAnswer")]), undefined).items)
      .toMatchObject([{ message_id: "p1", message: { kind: "activity", collapsed: true } }, { message_id: "reply" }]);
    const chat = renderedChat(snapshot([before[3], final]), {
      olderItems: before.slice(0, 3), pending: false, hasBefore: false,
    });
    expect(chat.items).toMatchObject([
      { message: { kind: "activity", collapsed: true, steps: [
        { kind: "commentary", message_id: "p1", text: "Reading" },
        { kind: "tool", name: "read" },
        { kind: "thought", message_id: "t" },
        { kind: "commentary", message_id: "p2", text: "Checked" },
      ] } },
      final,
    ]);
    expect(renderedChat(snapshot([...before, final]), undefined).items[0]).toBe(chat.items[0]);
  });

  it("does not fold a stopped or unclassified exchange when the next answer succeeds", () => {
    const first = agentMessage("old", "Checking", "commentary");
    const latest = agentMessage("progress", "Verifying", "commentary");
    const answer = agentMessage("answer", "Finished", "completedAnswer");
    for (const boundary of [
      agentMessage("legacy", "Legacy"),
      { ...agentMessage("user", ""), message: { kind: "user", id: "user", text: "Continue", created_at: "1" } },
      { ...agentMessage("stop", ""), message: { kind: "interruption", id: "stop", message: "Stopped", reason: "canceled", recoverable: false, created_at: "1" } },
    ] satisfies ChatMessage[]) {
      const items = renderedChat(snapshot([first, boundary, latest, answer]), undefined).items;
      expect(items).toMatchObject([first, boundary, { message: {
        kind: "activity", steps: [{ kind: "commentary", text: "Verifying" }],
      } }, answer]);
    }
  });

  it("groups consecutive Thoughts while preserving their message identities", () => {
    const chat = renderedChat(snapshot([thoughtMessage("m1", "Think"), thoughtMessage("m2", "ing")]), undefined);

    expect(chat.items).toHaveLength(1);
    expect(chat.items[0]).toMatchObject({
      message_id: "m1",
      cursor: "cursor_m2",
      message: {
        kind: "activity",
        steps: [
          { kind: "thought", message_id: "m1", text: "Think" },
          { kind: "thought", message_id: "m2", text: "ing" },
        ],
      },
    });
  });

  it("hides legacy anonymous replay copies already contained in a sourced Thought", () => {
    const session = "019fcc2e-6a55-7832-8abd-e5392d24406c";
    const sourcedId = `acp:${session}:thought:item-90`;
    const replayId = `acp:${session}:replay:thought:duplicate:0`;
    const chat = renderedChat(snapshot([
      thoughtMessage(sourcedId, "**Assessing signing****Deferring signing****Clarifying trade-offs**"),
      thoughtMessage(replayId, "**Deferring signing****Clarifying trade-offs**"),
    ]), undefined);

    expect(chat.items).toHaveLength(1);
    expect(chat.items[0]).toMatchObject({
      message_id: sourcedId,
      message: { kind: "agent_message", role: "thought" },
    });
  });

  it("keeps one Thought as a standalone Thinking disclosure", () => {
    const chat = renderedChat(snapshot([thoughtMessage("m1", "Inspect the request")]), undefined);

    expect(chat.items).toHaveLength(1);
    expect(chat.items[0]).toMatchObject({
      message_id: "m1",
      message: {
        kind: "agent_message",
        id: "m1",
        role: "thought",
        parts: [{ kind: "text", text: "Inspect the request" }],
      },
    });
  });

  it("preserves distinct Agent message identities instead of joining short adjacent text", () => {
    const chat = renderedChat(
      snapshot([
        agentMessage("m1", "Run"),
        agentMessage("m2", " `"),
        agentMessage("m3", "pwd"),
      ]),
      undefined,
    );

    expect(chat.items.map((item) => item.message_id)).toEqual(["m1", "m2", "m3"]);
    expect(chat.items.map((item) => item.message)).toMatchObject([
      { kind: "agent_message", id: "m1", role: "agent", parts: [{ kind: "text", text: "Run" }] },
      { kind: "agent_message", id: "m2", role: "agent", parts: [{ kind: "text", text: " `" }] },
      { kind: "agent_message", id: "m3", role: "agent", parts: [{ kind: "text", text: "pwd" }] },
    ]);
  });

  it("groups adjacent activity and thought rows into one tool run", () => {
    const chat = renderedChat(
      snapshot([
        activityMessage("m1", "exec_command", "completed", false, [
          { kind: "tool", tool_call_id: "tool-1", name: "execute", status: "completed", input_summary: "git status" },
        ]),
        thoughtMessage("thought-1", "Check the test result"),
        activityMessage("m2", "exec_command", "running", true, [
          { kind: "tool", tool_call_id: "tool-2", name: "execute", status: "running", input_summary: "npm test" },
        ]),
        activityMessage("m3", "exec_command", "error", true, [
          { kind: "command", command_label: "cargo test", status: "error", exit_code: 1 },
        ]),
      ]),
      undefined,
    );

    expect(chat.items).toHaveLength(1);
    expect(chat.items[0]).toMatchObject({
      message_id: "m1",
      cursor: "cursor_m3",
      message: {
        kind: "activity",
        title: "Commands",
        status: "completed",
        steps: [
          { kind: "tool", tool_call_id: "tool-1", input_summary: "git status" },
          { kind: "thought", message_id: "thought-1", text: "Check the test result" },
          { kind: "tool", tool_call_id: "tool-2", input_summary: "npm test" },
          { kind: "command", command_label: "cargo test" },
        ],
      },
    });
  });

  it("preserves an unchanged grouped activity row while later live text changes", () => {
    const activities = [
      activityMessage("m1", "Read file", "completed", true, [
        { kind: "tool", name: "read", status: "completed", input_summary: "src/main.ts" },
      ]),
      activityMessage("m2", "Search files", "completed", true, [
        { kind: "tool", name: "search", status: "completed", input_summary: "needle" },
      ]),
    ];
    const first = renderedChat(snapshot([...activities, agentMessage("answer", "Partial")]), undefined);
    const second = renderedChat(snapshot([...activities, agentMessage("answer", "Partial response")]), undefined);

    expect(second.items[0]).toBe(first.items[0]);
  });

  it("labels grouped activity by the work represented in the run", () => {
    const terminalChat = renderedChat(
      snapshot([
        activityMessage("m1", "write_stdin", "completed", true, [{ kind: "text", text: "npm", level: "info" }]),
        activityMessage("m2", "write_stdin", "completed", true, [{ kind: "text", text: " test", level: "info" }]),
      ]),
      undefined,
    );
    const toolChat = renderedChat(
      snapshot([
        activityMessage("m3", "Search files", "completed", true, [
          { kind: "tool", name: "search", status: "completed", input_summary: "alpha" },
        ]),
        activityMessage("m4", "Read file", "completed", true, [
          { kind: "tool", name: "read", status: "completed", input_summary: "src/main.ts" },
        ]),
      ]),
      undefined,
    );

    expect(terminalChat.items).toHaveLength(1);
    expect(terminalChat.items[0]?.message).toMatchObject({
      kind: "activity",
      title: "Terminal input",
      collapsed: true,
      steps: [{ kind: "text", text: "npm" }, { kind: "text", text: " test" }],
    });
    expect(toolChat.items).toHaveLength(1);
    expect(toolChat.items[0]?.message).toMatchObject({
      kind: "activity",
      title: "Tool activity",
      collapsed: true,
      steps: [
        { kind: "tool", input_summary: "alpha" },
        { kind: "tool", input_summary: "src/main.ts" },
      ],
    });
  });

  it("keeps a text-only Agent outcome outside adjacent Tool groups", () => {
    const chat = renderedChat(
      snapshot([
        activityMessage("tool-before", "Read file", "completed", true, [
          { kind: "tool", name: "read", status: "completed", input_summary: "src/main.ts" },
        ]),
        activityMessage("prompt-limit", "Agent stopped", "error", false, [
          { kind: "text", text: "The Agent reached its token limit.", level: "error" },
        ]),
        activityMessage("tool-after", "Search files", "completed", true, [
          { kind: "tool", name: "search", status: "completed", input_summary: "retry" },
        ]),
      ]),
      undefined,
    );

    expect(chat.items.map((item) => item.message_id)).toEqual([
      "tool-before",
      "prompt-limit",
      "tool-after",
    ]);
    expect(chat.items[1]?.message).toMatchObject({
      kind: "activity",
      title: "Agent stopped",
      status: "error",
      steps: [{ kind: "text", text: "The Agent reached its token limit." }],
    });
  });
});

function snapshot(items: ChatMessage[]): TaskSnapshot {
  return {
    lifecycle: "open",
    permission_policy: "ask_every_time",
    task: {
      task_id: "task_1",
      title: "Task",
      status: "inactive",
      task_version: 1,
      message_history_version: 1,
      has_messages: items.length > 0,
      unread: false,
      pinned: false,
      created_at: "2026-05-17T00:00:00Z",
      updated_at: "2026-05-17T00:00:00Z",
      last_activity: "2026-05-17T00:00:00Z",
      agent_id: "codex",
      agent_name: "Codex",
      isolation: "local",
      workspace_root: "/workspace",
    },
    chat: page(items, false),
    active_requests: [],
    history_sync: { state: "idle", generation: 0 },
    send_capability: { state: "ready" },
    settings_summary: { agent_id: "codex", isolation: "local" },
    revision: 1,
  };
}

function page(items: ChatMessage[], hasBefore: boolean): MessagePage {
  return {
    task_id: "task_1",
    items,
    has_before: hasBefore,
    has_messages: items.length > 0,
    total_count: items.length,
    version: 1,
    start_cursor: items[0]?.cursor,
    end_cursor: items.at(-1)?.cursor,
  };
}

function agentMessage(id: string, text: string, phase?: "commentary" | "finalAnswer" | "completedAnswer"): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "agent_message",
    message_id: id,
    message: {
      kind: "agent_message",
      id,
      role: "agent",
      ...(phase ? { phase } : {}),
      parts: [{ kind: "text", text }],
      created_at: "2026-05-17T00:00:00Z",
    },
  };
}

function thoughtMessage(id: string, text: string): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "agent_message",
    message_id: id,
    message: {
      kind: "agent_message",
      id,
      role: "thought",
      parts: [{ kind: "text", text }],
      created_at: "2026-05-17T00:00:00Z",
    },
  };
}

function activityMessage(
  id: string,
  title: string,
  status: "running" | "completed" | "error",
  collapsed: boolean,
  steps: ActivityStep[],
): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "activity",
    message_id: id,
    message: {
      kind: "activity",
      id,
      title,
      status,
      created_at: "2026-05-17T00:00:00Z",
      collapsed,
      steps,
    },
  };
}
