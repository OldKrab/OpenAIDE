import type { AppAction } from "./appReducer";
import { retainSnapshotWindow } from "./chatPageMerge";
import { applyLiveTextSignal, type LiveTextSignal } from "./liveTextState";
import { chatKey, type AppState, type SubagentChatState } from "./store";

type MappedSubagentHistory = Required<Pick<SubagentChatState, "window" | "availability">>
  & Pick<SubagentChatState, "plan">;

export type SubagentChatAction =
  | {
      type: "subagentChat:history";
      taskId: string;
      subagentId: string;
      chat: MappedSubagentHistory;
      liveText?: LiveTextSignal;
    }
  | { type: "subagentChat:error"; taskId: string; subagentId: string; message: string }
  | { type: "subagentChat:close"; taskId: string; subagentId: string };

/**
 * Subagent Chat state, applied by the rules the Task's own Chat follows: a new live tail keeps
 * the older rows already paged in (`retainSnapshotWindow`), and live text is a change-driven
 * signal. Closing a Subagent drops everything keyed to it, so selection stays ephemeral.
 */
export function reduceSubagentChatState(state: AppState, action: AppAction): AppState | undefined {
  switch (action.type) {
    case "subagentChat:history": {
      const key = chatKey(action.taskId, action.subagentId);
      const previous = state.subagentChats[key]?.window;
      const retained = previous
        ? retainSnapshotWindow(state.chatPages[key], previous, action.chat.window)
        : undefined;
      const { [key]: _page, ...otherPages } = state.chatPages;
      const next: AppState = {
        ...state,
        subagentChats: {
          ...state.subagentChats,
          [key]: {
            window: action.chat.window,
            availability: action.chat.availability,
            plan: action.chat.plan,
          },
        },
        chatPages: retained ? { ...otherPages, [key]: retained } : otherPages,
      };
      return action.liveText ? applyLiveTextSignal(next, key, action.liveText) : next;
    }
    case "subagentChat:error": {
      const key = chatKey(action.taskId, action.subagentId);
      return {
        ...state,
        subagentChats: {
          ...state.subagentChats,
          [key]: { ...state.subagentChats[key], error: action.message },
        },
      };
    }
    case "subagentChat:close": {
      const key = chatKey(action.taskId, action.subagentId);
      if (!state.subagentChats[key] && !state.chatPages[key] && !state.taskLiveTextPresentation[key]) {
        return state;
      }
      const { [key]: _chat, ...subagentChats } = state.subagentChats;
      const { [key]: _page, ...chatPages } = state.chatPages;
      const { [key]: _liveText, ...taskLiveTextPresentation } = state.taskLiveTextPresentation;
      return { ...state, subagentChats, chatPages, taskLiveTextPresentation };
    }
    default:
      return undefined;
  }
}
