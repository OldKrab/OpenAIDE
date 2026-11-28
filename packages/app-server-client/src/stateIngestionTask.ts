import type {
  AppServerEventPayload,
  SubscriptionSnapshot,
  TaskSnapshot,
} from "./generated/protocol.js";
import type { TaskReplicaSnapshot } from "./backendConnection.js";
import { applyChatChanges, resolveReplyChat } from "./chatChanges.js";
import type { SnapshotUpdate } from "./stateIngestionTypes.js";
import { changed, unchanged } from "./stateIngestionTypes.js";

export function updateTaskSnapshot(
  snapshot: TaskReplicaSnapshot,
  payload: AppServerEventPayload,
): SnapshotUpdate {
  const task = snapshot.task;

  switch (payload.kind) {
    case "taskChanged":
      if (payload.taskId !== task.task.taskId || payload.revision <= task.revision) return unchanged(snapshot);
      if (payload.revision !== task.revision + 1) return {
        kind: "resyncRequired",
        reason: "taskRevisionGap",
        detail: { eventRevision: payload.revision, heldRevision: task.revision },
      };
      return applyTaskChanges(snapshot, payload.revision, payload.changes);
    case "taskHistorySyncUpdated":
      return payload.taskId === task.task.taskId
        && payload.historySync.generation >= task.historySync.generation
        ? changed({ ...snapshot, task: { ...task, historySync: payload.historySync } })
        : unchanged(snapshot);
    case "taskRequestsUpdated":
      return payload.taskId === task.task.taskId
        ? changed({ ...snapshot, task: { ...task, pendingRequests: payload.requests } })
        : unchanged(snapshot);
    default:
      return unchanged(snapshot);
  }
}

/**
 * Installs a Task subscribe reply (ADR-0086). The reply's fields are always current and
 * complete. Its Chat is the tail page (`full`), or the Chat of `retained`, the copy the client
 * offered as its known version, brought current with the missed `deltas`. `undefined` means
 * the reply cannot be built on `retained`, and the caller must subscribe again without a
 * known version.
 */
export function installTaskReply(
  reply: Extract<SubscriptionSnapshot, { kind: "task" }>,
  retained?: TaskReplicaSnapshot,
): TaskReplicaSnapshot | undefined {
  const { task, chatVersion, chatSync } = reply;
  if (chatSync.kind !== "full" && retained?.task.task.taskId !== task.task.taskId) return undefined;
  const chat = resolveReplyChat(chatSync, task.chat, retained?.task.chat);
  return chat ? { kind: "task", task: { ...task, chat }, chatVersion } : undefined;
}

function applyTaskChanges(
  snapshot: TaskReplicaSnapshot,
  revision: number,
  changes: Extract<AppServerEventPayload, { kind: "taskChanged" }>["changes"],
): SnapshotUpdate {
  let task: TaskSnapshot = {
    ...snapshot.task,
    revision,
    task: changes.task ?? snapshot.task.task,
    activeTurnStartedAt: changes.activeTurnStartedAt === undefined
      ? snapshot.task.activeTurnStartedAt
      : changes.activeTurnStartedAt,
    backgroundCommands: changes.backgroundCommands ?? snapshot.task.backgroundCommands,
    lifecycle: changes.lifecycle ?? snapshot.task.lifecycle,
    preparation: changes.preparation ?? snapshot.task.preparation,
    permissionPolicy: changes.permissionPolicy ?? snapshot.task.permissionPolicy,
    agentConfig: changes.agentConfig ?? snapshot.task.agentConfig,
    agentCommands: changes.agentCommands ?? snapshot.task.agentCommands,
    sendCapability: changes.sendCapability ?? snapshot.task.sendCapability,
    messageQueue: changes.messageQueue ?? snapshot.task.messageQueue,
    inputCapabilities: changes.inputCapabilities ?? snapshot.task.inputCapabilities,
    contextUsage: changes.contextUsage === undefined
      ? snapshot.task.contextUsage
      : changes.contextUsage,
    currentPlan: changes.currentPlan === undefined
      ? snapshot.task.currentPlan
      : changes.currentPlan,
  };

  const chat = applyChatChanges(task.chat, changes.chat ?? []);
  if (!chat) {
    return {
      kind: "resyncRequired",
      reason: "missingChatItem",
      detail: { eventRevision: revision, heldRevision: snapshot.task.revision },
    };
  }
  task = { ...task, chat };
  // A commit's notification can follow a later one from the other publisher (synchronous commit
  // versus streamed text), so the Chat version never goes back.
  return changed({ ...snapshot, task, chatVersion: Math.max(snapshot.chatVersion, changes.chatVersion ?? 0) });
}
