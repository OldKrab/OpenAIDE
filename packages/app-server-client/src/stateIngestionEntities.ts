import type {
  AppServerEventPayload,
  SubscriptionSnapshot,
  TerminalOutputSnapshot,
  ToolDetailSnapshot,
} from "./generated/protocol.js";
import type {
  EntityReplicaSnapshot,
  SubagentHistoryReplicaSnapshot,
  ToolDetailReplicaSnapshot,
} from "./backendConnection.js";
import { applyChatChanges, resolveReplyChat } from "./chatChanges.js";
import type { SnapshotUpdate } from "./stateIngestionTypes.js";
import { changed, unchanged } from "./stateIngestionTypes.js";

/**
 * The content version of an entity copy, offered as `knownVersion` when the client subscribes
 * again (ADR-0086): a Task's or Subagent History's Chat version, a Tool detail's artifact
 * sequence. A Subagent History whose Chat could not be read holds no Chat to build on, so it
 * offers none.
 */
export function entityVersion(snapshot: EntityReplicaSnapshot): number | undefined {
  switch (snapshot.kind) {
    case "task":
      return snapshot.chatVersion;
    case "toolDetail":
      return snapshot.details.revision;
    case "subagentHistory":
      return snapshot.history.availability === "unavailable" ? undefined : snapshot.chatVersion;
  }
}

/**
 * Installs a Tool detail subscribe reply. The reply's fields are always current and complete.
 * Its terminal output is all of it (`full`), or that of `retained`, the copy the client offered
 * as its known version, with the missed appends added. `undefined` means the reply cannot be
 * built on `retained`, and the caller must subscribe again without a known version.
 */
export function installToolDetailReply(
  reply: Extract<SubscriptionSnapshot, { kind: "toolDetail" }>,
  retained?: ToolDetailReplicaSnapshot,
): ToolDetailReplicaSnapshot | undefined {
  const { taskId, artifactId, details, terminalSync } = reply;
  if (terminalSync.kind === "full") return { kind: "toolDetail", taskId, artifactId, details };
  if (!retained || retained.taskId !== taskId || retained.artifactId !== artifactId) return undefined;
  const terminalOutputs = terminalSync.kind === "deltas"
    ? appendTerminalOutput(retained.details.terminalOutputs ?? [], terminalSync.appends)
    : retained.details.terminalOutputs;
  return { kind: "toolDetail", taskId, artifactId, details: { ...details, terminalOutputs } };
}

/**
 * Installs a Subagent History subscribe reply: its fields are always current and complete, its
 * Chat is resolved as a Task's is (`resolveReplyChat`). `undefined` means the reply cannot be
 * built on `retained`, and the caller must subscribe again without a known version.
 */
export function installSubagentHistoryReply(
  reply: Extract<SubscriptionSnapshot, { kind: "subagentHistory" }>,
  retained?: SubagentHistoryReplicaSnapshot,
): SubagentHistoryReplicaSnapshot | undefined {
  const { history, chatVersion, chatSync } = reply;
  if (
    chatSync.kind !== "full"
    && (
      !retained
      || retained.history.taskId !== history.taskId
      || retained.history.subagentId !== history.subagentId
    )
  ) return undefined;
  const chat = resolveReplyChat(chatSync, history.chat, retained?.history.chat);
  if (!chat) return undefined;
  const startCursor = chatSync.kind === "full" ? history.startCursor : retained?.history.startCursor;
  return { kind: "subagentHistory", history: { ...history, chat, startCursor }, chatVersion };
}

/** Applies one Tool detail notification: its fields and terminal appends, to its version. */
export function updateToolDetailSnapshot(
  snapshot: ToolDetailReplicaSnapshot,
  payload: AppServerEventPayload,
): SnapshotUpdate {
  if (payload.kind !== "toolDetailChanged"
    || payload.taskId !== snapshot.taskId
    || payload.artifactId !== snapshot.artifactId) {
    return unchanged(snapshot);
  }
  // A baseline can race with dispatch of the durable delta it already contains.
  if (payload.revision <= snapshot.details.revision) return unchanged(snapshot);
  if (payload.revision !== snapshot.details.revision + 1) {
    return {
      kind: "resyncRequired",
      reason: "toolDetailRevisionGap",
      detail: { eventRevision: payload.revision, heldRevision: snapshot.details.revision },
    };
  }
  let details: ToolDetailSnapshot = snapshot.details;
  let terminalOutputs = snapshot.details.terminalOutputs ?? [];
  for (const delta of payload.deltas) {
    if (delta.kind === "replaceDetails") {
      details = delta.details;
    } else {
      terminalOutputs = appendTerminalOutput(terminalOutputs, [delta]);
    }
  }
  return changed({
    ...snapshot,
    details: { ...details, revision: payload.revision, terminalOutputs },
  });
}

/**
 * Applies one Subagent History notification: the Chat changes of one frame, through the Task's
 * `applyChatChanges`, and the plan. A change to a message the copy should hold but does not
 * makes the replica re-read the history.
 */
export function updateSubagentHistorySnapshot(
  snapshot: SubagentHistoryReplicaSnapshot,
  payload: AppServerEventPayload,
): SnapshotUpdate {
  const history = snapshot.history;
  if (payload.kind !== "subagentHistoryChanged"
    || payload.taskId !== history.taskId
    || payload.subagentId !== history.subagentId) {
    return unchanged(snapshot);
  }
  // A baseline can race with dispatch of a frame it already contains.
  if (payload.chatVersion <= snapshot.chatVersion) return unchanged(snapshot);
  const chat = applyChatChanges(history.chat, payload.chat ?? []);
  if (!chat) {
    return {
      kind: "resyncRequired",
      reason: "missingChatItem",
      detail: { eventRevision: payload.chatVersion, heldRevision: snapshot.chatVersion },
    };
  }
  return changed({
    kind: "subagentHistory",
    history: {
      ...history,
      availability: chat.hasMessages ? "available" : history.availability,
      chat,
      currentPlan: payload.currentPlan === undefined ? history.currentPlan : payload.currentPlan,
    },
    chatVersion: payload.chatVersion,
  });
}

function appendTerminalOutput(
  outputs: TerminalOutputSnapshot[],
  appends: { terminalId: string; data: string }[],
): TerminalOutputSnapshot[] {
  const next = outputs.map((terminal) => ({ ...terminal }));
  for (const append of appends) {
    const existing = next.find((terminal) => terminal.terminalId === append.terminalId);
    if (existing) existing.output += append.data;
    else next.push({ terminalId: append.terminalId, output: append.data });
  }
  return next;
}
