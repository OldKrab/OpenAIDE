import type { ChatMessage, TaskSnapshot } from "@openaide/app-shell-contracts";
import type { ChatPageState } from "./store";
import { coalesceAdjacentActivities } from "./chatActivityCoalescing";
import { visibleNormalizedChatItems } from "./chatItemNormalization";
import { mergeMessageRowsPreferRight, mergePageState, type ChatWindow } from "./chatPageMerge";

export { mergePageState };

export type RenderedChat = {
  items: ChatMessage[];
  hasBefore: boolean;
  beforeCursor?: string;
  pending: boolean;
  error?: string;
};

/**
 * The presentation pass every Chat history gets, Main Agent or Subagent: hide placeholder
 * activity, then fold each uninterrupted run of Tools, Thoughts and completed commentary into one group.
 */
export function presentedChatItems(items: ChatMessage[]): ChatMessage[] {
  return coalesceAdjacentActivities(visibleNormalizedChatItems(items));
}

export function renderedChat(snapshot: TaskSnapshot, pageState: ChatPageState | undefined): RenderedChat {
  return renderedChatWindow(snapshot.chat, pageState);
}

/** The one pass that turns a Chat's live tail and its loaded older pages into the rendered Chat. */
export function renderedChatWindow(window: ChatWindow, pageState: ChatPageState | undefined): RenderedChat {
  const olderItems = pageState?.olderItems ?? [];
  const items = presentedChatItems(mergeMessageRowsPreferRight(olderItems, window.items));
  const hasBefore = pageState ? pageState.hasBefore : window.has_before;
  return {
    items,
    hasBefore,
    beforeCursor: pageState?.startCursor ?? window.start_cursor,
    pending: pageState?.pending ?? false,
    error: pageState?.error,
  };
}
