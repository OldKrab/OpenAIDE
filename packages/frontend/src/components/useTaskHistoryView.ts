import { useMemo } from "react";
import type { TaskSnapshot } from "@openaide/app-shell-contracts";

import { renderedChat, renderedChatWindow, type RenderedChat } from "../state/chatPaging";
import type { ChatPageState, SubagentChatState } from "../state/store";

/** The open Subagent's Chat state from the app store, when a Subagent is open. */
export type OpenSubagentChat = {
  chat?: SubagentChatState;
  page?: ChatPageState;
};

/**
 * The chat and plan a Task View renders. They follow the open Subagent's Chat when one is open,
 * and fall back to the Task's own Chat. Both go through the same rendering pass
 * (`renderedChat` / `renderedChatWindow`); the App Server owns both projections, so this only
 * selects which Chat's state to render.
 */
export function useTaskHistoryView({
  chatPageState,
  snapshot,
  subagent,
}: {
  chatPageState: ChatPageState | undefined;
  snapshot: TaskSnapshot;
  subagent?: OpenSubagentChat;
}) {
  const mainChat = useMemo(() => renderedChat(snapshot, chatPageState), [chatPageState, snapshot]);
  const childChat = useMemo<RenderedChat | undefined>(() => {
    if (!subagent) return undefined;
    const { chat, page } = subagent;
    const rendered = chat?.window
      ? renderedChatWindow(chat.window, page)
      : { items: [], hasBefore: false, pending: false };
    return {
      ...rendered,
      error: chat?.error
        ?? (chat?.availability === "unavailable" ? "This subagent history is unavailable." : rendered.error),
    };
  }, [subagent]);
  const visiblePlan = subagent ? subagent.chat?.plan : snapshot.current_plan;

  return { chat: childChat ?? mainChat, visiblePlan };
}
