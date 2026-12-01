import type { AppState } from "./store";

export type LiveTextSignal = { messageId: string; channel: "agent" | "thought"; eventToken: string };

/** Records the latest live-text event of one Chat, keyed by `chatKey`, for its channel. */
export function applyLiveTextSignal(state: AppState, key: string, signal: LiveTextSignal): AppState {
  return {
    ...state,
    taskLiveTextPresentation: {
      ...state.taskLiveTextPresentation,
      [key]: {
        ...state.taskLiveTextPresentation[key],
        [signal.channel]: {
          messageId: signal.messageId,
          eventToken: signal.eventToken,
        },
      },
    },
  };
}
