import { useEffect, useRef, type Dispatch } from "react";
import { keepDrafts, takeKeptDrafts } from "../services/keptDrafts";
import type { AppAction } from "../state/appReducer";
import type { AppState } from "../state/store";
import { composerDraftTexts } from "./composerDraftPolicy";

/** Keep text across a page restart within this client. Never persist attachment handles,
 * file contents or a pending Send. The App Server retains confirmed draft options. */
export function useDraftRecovery(
  ready: boolean, clientId: string, state: AppState, dispatch: Dispatch<AppAction>, preparedId?: string,
) {
  const restored = useRef<string | undefined>(undefined);
  const { newTask, taskInputs, appServerStateRootId } = state;
  useEffect(() => {
    if (!ready || !appServerStateRootId || typeof window === "undefined") return;
    const key = JSON.stringify(["draft", appServerStateRootId, clientId]);
    if (restored.current !== key) {
      restored.current = key;
      const drafts = takeKeptDrafts(key);
      if (drafts) {
        const message = "Attachments from the previous session are unavailable. Add them again before sending.";
        if (drafts.newTask && !newTask.prompt) dispatch({ type: "prompt", prompt: drafts.newTask });
        if (drafts.lostNewTaskAttachments) dispatch({ type: "submit:error", message });
        for (const [taskId, prompt] of Object.entries(drafts.tasks)) {
          if (!taskInputs[taskId]?.prompt) dispatch({ type: "taskInput:prompt", taskId, prompt });
        }
        for (const taskId of drafts.lostTaskAttachments ?? []) {
          dispatch({ type: "taskInput:error", taskId, message });
        }
        return;
      }
    }
    const drafts = composerDraftTexts({ newTask, taskInputs });
    const lostNewTaskAttachments = !newTask.pending && Boolean(newTask.context.length
      || (preparedId && taskInputs[preparedId]?.context.length));
    const lostTaskAttachments = Object.keys(taskInputs).filter((id) => id !== preparedId
      && !taskInputs[id].pending && taskInputs[id].context.length > 0);
    if (!keepDrafts(key, { ...drafts, lostNewTaskAttachments, lostTaskAttachments })) {
      console.warn("draft_recovery_write_failed error_kind=storage");
    }
  }, [ready, clientId, appServerStateRootId, preparedId, newTask, taskInputs, dispatch]);
}
