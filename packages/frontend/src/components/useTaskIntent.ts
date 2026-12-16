import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import type { TaskVisitIntent } from "@openaide/app-server-client";
import { supportsVisit, visitTask } from "../intents/taskReadIntents";
import { recordFrontendLifecycleEvent } from "../services/frontendLifecycleTelemetry";
import type { WebviewBootstrap } from "../state/surfaceTypes";
import type { AppControllerBackendConnection } from "./appControllerBackendLifecycle";
import type { NewTaskController } from "./newTaskController";

/** Only deliberate Composer actions may attach an Agent. App Server owns the deadlines. */
export function useTaskIntent(
  connection: AppControllerBackendConnection | undefined,
  ready: boolean,
  bootstrap: WebviewBootstrap,
  controller: NewTaskController,
) {
  const requested = useSyncExternalStore(controller.subscribe, controller.preparationRequested);
  const draft = useSyncExternalStore(controller.subscribe, controller.getSnapshot);
  const [busy, setBusy] = useState(false);
  const enabled = supportsVisit(connection);
  const draftId = draft?.task.task_id;
  const sleeping = draft?.preparation?.kind === "preparing" && draft.preparation.suspended;
  const taskId = bootstrap.surface === "task" ? bootstrap.taskId : undefined;
  const onNewTask = bootstrap.surface === "task" && !taskId;
  const sequence = useRef(Promise.resolve());
  const previousRouteWasNewTask = useRef(onNewTask);

  useEffect(() => {
    // Returning from Settings or browser history can bypass the New Task action.
    // A visibility change alone keeps a suspended draft asleep.
    if (onNewTask && !previousRouteWasNewTask.current && sleeping) controller.requestPreparation();
    previousRouteWasNewTask.current = onNewTask;
  }, [controller, onNewTask, sleeping]);

  useEffect(() => {
    if (!enabled || !connection || !ready || typeof document === "undefined" || !document.addEventListener) return;
    let composed = false;
    let lastActivity = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const report = (id: string, intent: TaskVisitIntent) => {
      // Keep an older Away from overtaking a return or the beginning of an upload.
      sequence.current = sequence.current.then(async () => {
        const start = performance.now();
        const fields = { task_id: id, intent, attempt: 1 };
        recordFrontendLifecycleEvent(connection, "task_visit_started", fields);
        try {
          await visitTask(connection, id, intent);
          recordFrontendLifecycleEvent(connection, "task_visit_completed", {
            ...fields, outcome: "ok", duration_ms: Math.round(performance.now() - start),
          });
        } catch (error) {
          if (intent === "compose") composed = false;
          recordFrontendLifecycleEvent(connection, "task_visit_completed", {
            ...fields, outcome: "failed", duration_ms: Math.round(performance.now() - start),
            error_kind: error instanceof Error ? error.name : "unknown",
          });
        }
      });
    };
    const update = (active: boolean) => {
      clearTimeout(timer);
      if (!draftId || sleeping) return;
      const away = !onNewTask || document.visibilityState === "hidden";
      report(draftId, busy ? "busy" : away ? "away" : active ? "active" : "visible");
      lastActivity = performance.now();
    };
    const visibility = () => update(false);
    const activity = () => update(true);
    const interact = (event: Event) => {
      if (!(event.target instanceof Element) || !event.target.closest(".composer, .new-task-context-anchor")) return;
      if (event instanceof KeyboardEvent && !event.target.closest("[role='option'], [aria-expanded='true']")
        && !["ArrowDown", "ArrowUp", "Enter", "Tab"].includes(event.key)) return;
      if (taskId) {
        if (!composed) {
          composed = true;
          report(taskId, "compose");
        }
        return;
      }
      if (!onNewTask) return;
      if (event.type === "pointerdown" && !event.target.closest("button, [role='option'], [role='menuitem']")) return;
      controller.requestPreparation();
      if (!draftId || busy) return;
      // Coalesce keystrokes without dropping the final edit.
      clearTimeout(timer);
      if (performance.now() - lastActivity >= 1000) activity();
      else timer = setTimeout(activity, 1000);
    };
    visibility();
    const events = ["input", "paste", "drop", "pointerdown", "click", "change", "keydown"];
    for (const type of events) document.addEventListener(type, interact, true);
    document.addEventListener("visibilitychange", visibility);
    return () => {
      clearTimeout(timer);
      for (const type of events) document.removeEventListener(type, interact, true);
      document.removeEventListener("visibilitychange", visibility);
    };
  }, [busy, connection, controller, draftId, enabled, onNewTask, ready, sleeping, taskId]);

  // Capture typing before version negotiation finishes. Acquisition waits for readiness.
  return enabled || !ready ? { requested, request: controller.requestPreparation, retry: () => controller.retryPreparation(), setBusy, ready } : undefined;
}
