import { useEffect, useRef } from "react";
import { TASK_MARK_READ, type BackendConnection, type TaskId } from "@openaide/app-server-client";

type TaskAttentionReadReceiptOptions = {
  backendConnection?: Pick<BackendConnection, "request">;
  revision?: number;
  taskId?: string;
  unread: boolean;
};

/** Acknowledges output only after user activity that still belongs to this Task. */
export function useTaskAttentionReadReceipt({
  backendConnection,
  revision,
  taskId,
  unread,
}: TaskAttentionReadReceiptOptions) {
  const pendingReceipt = useRef<string | undefined>(undefined);

  useEffect(() => {
    if (!backendConnection?.request || !taskId || !unread || typeof window === "undefined") return;
    const receiptKey = `${taskId}:${revision ?? "unknown"}`;
    const ownerDocument = typeof document === "undefined" ? undefined : document;
    const ownerPath = typeof window.location?.pathname === "string"
      ? window.location.pathname
      : undefined;
    let cancelled = false;


    const acknowledge = (event: Event) => {
      if (typeof Element !== "undefined" && (!(event.target instanceof Element)
        || !event.target.closest(".task-conversation, .task-work-stack .composer"))) return;
      if (cancelled) return;
      if (ownerPath !== undefined && window.location.pathname !== ownerPath) return;
      if (ownerDocument?.visibilityState === "hidden") return;
      if (pendingReceipt.current === receiptKey) return;
      pendingReceipt.current = receiptKey;
      // The reply is an acknowledgement (ADR-0074): cleared unread arrives on the
      // Task subscription like every other Task change.
      void backendConnection.request(TASK_MARK_READ, { taskId: taskId as TaskId }).catch(() => {
        // Keep unread authoritative and let the next attention event retry.
      }).finally(() => {
        if (pendingReceipt.current === receiptKey) pendingReceipt.current = undefined;
      });
    };

    window.addEventListener("wheel", acknowledge, true);
    window.addEventListener("touchmove", acknowledge, true);
    window.addEventListener("pointerdown", acknowledge, true);
    window.addEventListener("keydown", acknowledge, true);

    return () => {
      cancelled = true;
      window.removeEventListener("wheel", acknowledge, true);
      window.removeEventListener("touchmove", acknowledge, true);
      window.removeEventListener("pointerdown", acknowledge, true);
      window.removeEventListener("keydown", acknowledge, true);

    };
  }, [backendConnection, revision, taskId, unread]);
}
