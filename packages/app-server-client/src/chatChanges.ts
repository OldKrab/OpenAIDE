import type { ChatSnapshot, ChatSync, MessagePart, TaskChatChange } from "./generated/protocol.js";

/**
 * Applies one Chat change to a held Chat: the one rule for a Task's Chat and a Subagent's, for
 * live notifications and for the deltas of a subscribe reply (ADR-0086).
 *
 * A Chat holds a tail window. A change to a message the copy does not hold belongs to an older
 * page when the copy has older pages unloaded (`hasMoreBefore`), and is ignored. Otherwise the
 * copy should hold the message, so the change cannot be applied and `undefined` tells the
 * caller to take a fresh baseline. An `append` only ever adds a row at the end.
 */
export function applyChatChange(chat: ChatSnapshot, change: TaskChatChange): ChatSnapshot | undefined {
  switch (change.kind) {
    case "append":
      return { ...chat, items: [...chat.items, change.item], hasMessages: true };
    case "replace":
      return change.chat;
    case "upsert":
    case "appendText": {
      const messageId = change.kind === "upsert" ? change.item.messageId : change.messageId;
      const index = chat.items.findIndex((item) => item.messageId === messageId);
      if (index === -1) return chat.hasMoreBefore ? chat : undefined;
      const items = chat.items.map((item, itemIndex) => {
        if (itemIndex !== index) return item;
        return change.kind === "upsert"
          ? change.item
          : { ...item, parts: appendTextToMessageParts(item.parts, change.text) };
      });
      return { ...chat, items };
    }
  }
}

/** Applies Chat changes in order; `undefined` when one cannot be applied. */
export function applyChatChanges(chat: ChatSnapshot, changes: readonly TaskChatChange[]): ChatSnapshot | undefined {
  let current: ChatSnapshot | undefined = chat;
  for (const change of changes) {
    current = applyChatChange(current, change);
    if (!current) return undefined;
  }
  return current;
}

/**
 * The Chat a subscribe reply leaves the client with: the reply's tail page (`full`), or the
 * client's retained Chat brought current with the reply's deltas. `undefined` when the reply
 * cannot be built on the retained Chat, and the caller must subscribe again without a known
 * version.
 */
export function resolveReplyChat(
  sync: ChatSync,
  replyChat: ChatSnapshot,
  retained: ChatSnapshot | undefined,
): ChatSnapshot | undefined {
  if (sync.kind === "full") return replyChat;
  if (!retained) return undefined;
  return sync.kind === "deltas" ? applyChatChanges(retained, sync.changes) : retained;
}

export function appendTextToMessageParts(parts: MessagePart[], text: string): MessagePart[] {
  const last = parts.at(-1);
  if (last?.kind !== "text") return [...parts, { kind: "text", text }];
  return [...parts.slice(0, -1), { ...last, text: last.text + text }];
}
