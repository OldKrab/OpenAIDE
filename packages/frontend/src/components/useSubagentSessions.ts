import { useCallback, useEffect, useRef, useState } from "react";
import type {
  AppServerSession,
  SubagentCatalogSnapshot,
  TaskId,
} from "@openaide/app-server-client";

type SubagentConnection = Pick<AppServerSession, "subscribeState">;

/**
 * Owns the ephemeral inspection selection and the Task's Subagent catalog replica. A selected
 * Subagent's Chat is not held here: `subscribeChat` keeps it in the app store, keyed like the
 * Task's own Chat, so both Chats share one state, paging and live-text path. Durable identity,
 * hierarchy, status and history remain App Server-owned.
 */
export function useSubagentSessions({
  connection,
  enabled,
  subscribeChat,
  taskId,
}: {
  connection?: SubagentConnection;
  enabled: boolean;
  /** Subscribes one Subagent's Chat into the store and returns the stop function. */
  subscribeChat: (subagentId: string) => () => void;
  taskId: string;
}) {
  const [catalog, setCatalog] = useState<SubagentCatalogSnapshot>();
  // A selection names its Task, so a Task switch drops it in the same render rather than
  // briefly subscribing the new Task to the old Subagent id.
  const [selection, setSelection] = useState<{ taskId: string; subagentId: string }>();
  const selectedSubagentId = selection?.taskId === taskId ? selection.subagentId : undefined;
  const [unseen, setUnseen] = useState<Set<string>>(() => new Set());
  // Bumped to subscribe the selected Subagent's Chat again after a failed baseline.
  const [chatAttempt, setChatAttempt] = useState(0);
  const revisions = useRef(new Map<string, number>());
  const selectedRef = useRef<string | undefined>(undefined);
  const subscribeChatRef = useRef(subscribeChat);
  selectedRef.current = selectedSubagentId;
  subscribeChatRef.current = subscribeChat;

  useEffect(() => {
    setCatalog(undefined);
    setUnseen(new Set());
    revisions.current = new Map();
  }, [taskId]);

  useEffect(() => {
    if (!connection || !enabled) return;
    return connection.subscribeState(
      { kind: "subagentCatalog", taskId: taskId as TaskId },
      {
        onSnapshot(snapshot) {
          if (snapshot.kind !== "subagentCatalog") return;
          const next = snapshot.catalog;
          setUnseen((current) => {
            const updated = new Set(current);
            for (const entry of next.entries) {
              const prior = revisions.current.get(entry.subagentId);
              if (prior !== undefined && entry.historyRevision > prior && entry.subagentId !== selectedRef.current) {
                updated.add(entry.subagentId);
              }
              revisions.current.set(entry.subagentId, entry.historyRevision);
            }
            return updated;
          });
          setCatalog(next);
        },
      },
    );
  }, [connection, enabled, taskId]);

  useEffect(() => {
    if (!enabled || !selectedSubagentId) return;
    setUnseen((current) => {
      if (!current.has(selectedSubagentId)) return current;
      const updated = new Set(current);
      updated.delete(selectedSubagentId);
      return updated;
    });
    return subscribeChatRef.current(selectedSubagentId);
  }, [chatAttempt, enabled, selectedSubagentId, taskId]);

  const selectSubagent = useCallback(
    (subagentId: string | undefined) => setSelection(subagentId ? { taskId, subagentId } : undefined),
    [taskId],
  );
  const retryChat = useCallback(() => setChatAttempt((attempt) => attempt + 1), []);
  const selected = catalog?.entries.find((entry) => entry.subagentId === selectedSubagentId);

  return {
    catalog,
    retryChat,
    selected,
    selectedSubagentId,
    selectSubagent,
    unseen,
  };
}
