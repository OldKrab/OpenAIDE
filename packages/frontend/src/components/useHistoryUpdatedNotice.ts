import { useEffect, useRef, useState } from "react";
import type { TaskSnapshot } from "@openaide/app-shell-contracts";

/**
 * Whether the "History updated" notice shows now. A terminal state in the opening baseline
 * describes earlier work, so only a transition observed by this mounted Task surface
 * interrupts the live status, and only for a moment.
 */
export function useHistoryUpdatedNotice(snapshot: TaskSnapshot) {
  const [showHistoryUpdated, setShowHistoryUpdated] = useState(false);
  const historyUpdateKey = `${snapshot.task.task_id}:${snapshot.history_sync.generation}`;
  const announcedHistoryUpdate = useRef<string | undefined>(
    snapshot.history_sync.state === "updated" ? historyUpdateKey : undefined,
  );
  const observedHistoryTask = useRef(snapshot.task.task_id);
  useEffect(() => {
    if (observedHistoryTask.current !== snapshot.task.task_id) {
      observedHistoryTask.current = snapshot.task.task_id;
      announcedHistoryUpdate.current = snapshot.history_sync.state === "updated"
        ? historyUpdateKey
        : undefined;
      setShowHistoryUpdated(false);
      return undefined;
    }
    if (snapshot.history_sync.state !== "updated") {
      setShowHistoryUpdated(false);
      return undefined;
    }
    if (announcedHistoryUpdate.current === historyUpdateKey) {
      setShowHistoryUpdated(false);
      return undefined;
    }
    announcedHistoryUpdate.current = historyUpdateKey;
    setShowHistoryUpdated(true);
    const timer = window.setTimeout(() => setShowHistoryUpdated(false), 2_000);
    return () => window.clearTimeout(timer);
  }, [snapshot.history_sync.generation, snapshot.history_sync.state, snapshot.task.task_id]);
  return showHistoryUpdated && announcedHistoryUpdate.current === historyUpdateKey;
}
