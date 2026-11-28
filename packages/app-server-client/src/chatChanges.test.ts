import { describe, expect, it } from "vitest";
import type {
  AppServerEventPayload,
  ChatItem,
  ChatSnapshot,
  ChatSync,
  MessageId,
  SubagentId,
  SubscriptionSnapshot,
  TaskChatChange,
  TaskId,
  TaskSnapshot,
  TaskSummary,
} from "./generated/protocol.js";
import { applyChatChange, applyChatChanges } from "./chatChanges.js";
import { installSubagentHistoryReply, updateSubagentHistorySnapshot } from "./stateIngestionEntities.js";
import { installTaskReply, updateTaskSnapshot } from "./stateIngestionTask.js";
import type { SnapshotUpdate } from "./stateIngestionTypes.js";

const taskId = "task_1" as TaskId;
const subagentId = "subagent_1" as SubagentId;

function item(messageId: string, text: string): ChatItem {
  return { messageId: messageId as MessageId, role: "agent", status: "complete", parts: [{ kind: "text", text }] };
}

function chat(items: ChatItem[], hasMoreBefore = false): ChatSnapshot {
  return { items, hasMoreBefore, hasMessages: items.length > 0 };
}

function textOf(chatItem: ChatItem | undefined): string | undefined {
  const part = chatItem?.parts[0];
  return part?.kind === "text" ? part.text : undefined;
}

describe("applyChatChange", () => {
  it("appends a row at the end and replaces the whole Chat on replace", () => {
    const held = chat([item("a", "one")]);

    expect(applyChatChange(held, { kind: "append", item: item("b", "two") })?.items.map((row) => row.messageId))
      .toEqual(["a", "b"]);
    expect(applyChatChange(held, { kind: "replace", chat: chat([item("z", "new")]) })?.items.map((row) => row.messageId))
      .toEqual(["z"]);
  });

  it("upserts a held row in place and appends text to a held row", () => {
    const held = chat([item("a", "one"), item("b", "two")]);

    const upserted = applyChatChange(held, { kind: "upsert", item: item("a", "uno") });
    const extended = applyChatChange(held, { kind: "appendText", messageId: "b" as MessageId, text: "!" });

    expect(upserted?.items.map(textOf)).toEqual(["uno", "two"]);
    expect(extended?.items.map(textOf)).toEqual(["one", "two!"]);
  });

  it.each<[string, TaskChatChange]>([
    ["an upsert", { kind: "upsert", item: item("old", "x") }],
    ["a text append", { kind: "appendText", messageId: "old" as MessageId, text: "x" }],
  ])("ignores %s to a message of an unloaded older page", (_, change) => {
    const held = chat([item("a", "one")], true);

    expect(applyChatChange(held, change)).toBe(held);
  });

  it.each<[string, TaskChatChange]>([
    ["an upsert", { kind: "upsert", item: item("old", "x") }],
    ["a text append", { kind: "appendText", messageId: "old" as MessageId, text: "x" }],
  ])("cannot apply %s to a message a complete Chat lacks", (_, change) => {
    expect(applyChatChange(chat([item("a", "one")]), change)).toBeUndefined();
  });

  it("stops at the first change it cannot apply", () => {
    const changes: TaskChatChange[] = [
      { kind: "append", item: item("b", "two") },
      { kind: "appendText", messageId: "missing" as MessageId, text: "x" },
    ];

    expect(applyChatChanges(chat([item("a", "one")]), changes)).toBeUndefined();
  });
});

function taskSummary(): TaskSummary {
  return {
    taskId,
    projectId: "project-1" as never,
    agentId: "agent-1" as never,
    lifecycle: "open",
    title: { value: "Task", source: "user" },
    status: "idle",
    updatedAt: "1",
    lastActivity: "1",
    unread: false,
    hasMessages: false,
    workspaceAvailable: true,
  };
}

function taskSnapshot(held: ChatSnapshot): TaskSnapshot {
  return {
    task: taskSummary(),
    lifecycle: "open",
    revision: 4,
    permissionPolicy: "askEveryTime",
    preparation: { kind: "ready" },
    agentConfig: { state: "ready", options: [] },
    agentCommands: { state: "ready", commands: [] },
    sendCapability: { state: "ready", blockers: [] },
    messageQueue: { revision: 0, items: [] },
    chat: held,
    historySync: { state: "idle", generation: 0 },
    subagents: { totalCount: 0, runningCount: 0, attentionCount: 0, available: true },
    pendingRequests: [],
  };
}

/** The Chat of one scope, held at version 7, and the ways to bring it forward. */
type Scope = {
  held(chat: ChatSnapshot): unknown;
  notify(held: unknown, changes: TaskChatChange[]): SnapshotUpdate;
  reply(sync: ChatSync, replyChat: ChatSnapshot, retained?: unknown): unknown;
  chatOf(replica: unknown): ChatSnapshot | undefined;
};

type TaskReplica = Parameters<typeof updateTaskSnapshot>[0];
type HistoryReplica = Parameters<typeof updateSubagentHistorySnapshot>[0];

const scopes: Record<string, Scope> = {
  task: {
    held: (held) => ({ kind: "task", task: taskSnapshot(held), chatVersion: 7 }),
    notify: (held, changes) => updateTaskSnapshot(held as TaskReplica, {
      kind: "taskChanged",
      taskId,
      revision: 5,
      changes: { chat: changes, chatVersion: 9 },
    }),
    reply: (sync, replyChat, retained) => installTaskReply(
      { kind: "task", task: taskSnapshot(replyChat), chatVersion: 9, chatSync: sync } as Extract<SubscriptionSnapshot, { kind: "task" }>,
      retained as TaskReplica | undefined,
    ),
    chatOf: (replica) => (replica as TaskReplica | undefined)?.task.chat,
  },
  "Subagent History": {
    held: (held) => ({
      kind: "subagentHistory",
      history: { taskId, subagentId, availability: "available", chat: held },
      chatVersion: 7,
    }),
    notify: (held, changes) => updateSubagentHistorySnapshot(held as HistoryReplica, {
      kind: "subagentHistoryChanged",
      taskId,
      subagentId,
      chatVersion: 9,
      chat: changes,
    } as AppServerEventPayload),
    reply: (sync, replyChat, retained) => installSubagentHistoryReply(
      {
        kind: "subagentHistory",
        history: { taskId, subagentId, availability: "available", chat: replyChat },
        chatVersion: 9,
        chatSync: sync,
      },
      retained as HistoryReplica | undefined,
    ),
    chatOf: (replica) => (replica as HistoryReplica | undefined)?.history.chat,
  },
};

describe.each(Object.entries(scopes))("the %s Chat", (_, scope) => {
  const changes: TaskChatChange[] = [
    { kind: "append", item: item("b", "two") },
    { kind: "appendText", messageId: "a" as MessageId, text: "!" },
    { kind: "upsert", item: item("b", "deux") },
  ];

  it("applies a notification's changes in order through the shared rule", () => {
    const update = scope.notify(scope.held(chat([item("a", "one")])), changes);

    expect(update.kind).toBe("updated");
    if (update.kind !== "updated") return;
    expect(scope.chatOf(update.snapshot)?.items.map(textOf)).toEqual(["one!", "deux"]);
  });

  it("applies the deltas of a subscribe reply on the retained Chat through the same rule", () => {
    const retained = scope.held(chat([item("a", "one")]));

    const installed = scope.reply({ kind: "deltas", changes }, chat([]), retained);

    expect(scope.chatOf(installed)?.items.map(textOf)).toEqual(["one!", "deux"]);
  });

  it("keeps the retained Chat for a current reply and takes the page for a full one", () => {
    const retained = scope.held(chat([item("a", "one")]));

    expect(scope.chatOf(scope.reply({ kind: "current" }, chat([]), retained))?.items.map(textOf)).toEqual(["one"]);
    expect(scope.chatOf(scope.reply({ kind: "full" }, chat([item("z", "page")]), retained))?.items.map(textOf))
      .toEqual(["page"]);
  });

  it("asks for a fresh baseline when a reply's deltas do not fit, or there is no retained copy", () => {
    const unfit: TaskChatChange[] = [{ kind: "appendText", messageId: "absent" as MessageId, text: "x" }];

    expect(scope.reply({ kind: "deltas", changes: unfit }, chat([]), scope.held(chat([item("a", "one")])))).toBeUndefined();
    expect(scope.reply({ kind: "current" }, chat([]), undefined)).toBeUndefined();
  });

  it("ignores a change to an unloaded older page and resyncs on one to a complete Chat", () => {
    const outside: TaskChatChange[] = [{ kind: "upsert", item: item("old", "x") }];

    const windowed = scope.notify(scope.held(chat([item("a", "one")], true)), outside);
    const complete = scope.notify(scope.held(chat([item("a", "one")])), outside);

    expect(windowed.kind).toBe("updated");
    if (windowed.kind === "updated") {
      expect(scope.chatOf(windowed.snapshot)?.items.map((row) => row.messageId)).toEqual(["a"]);
    }
    expect(complete).toMatchObject({ kind: "resyncRequired", reason: "missingChatItem" });
  });
});
