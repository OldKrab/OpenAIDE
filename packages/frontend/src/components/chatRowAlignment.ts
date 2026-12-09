import { useCallback, useLayoutEffect, useMemo, useRef } from "react";
import type { MutableRefObject } from "react";
import type { Virtualizer } from "@tanstack/react-virtual";
import type { TaskChatReadingAnchor, TaskChatScrollState } from "../state/store";

/** How a row alignment ended, for the caller's persistence and diagnostics. */
export type RowAlignment = {
  attempts: number;
  /** The last correction applied, measured from the row's rendered position. */
  lastDeltaPx?: number;
  /** `cancelled`: reader input, another alignment, or unmount took over first. */
  outcome: "aligned" | "cancelled" | "missing" | "unaligned";
};

type PendingAlignment = {
  attempts: number;
  frame: number;
  onSettled: (alignment: RowAlignment) => void;
};

const MAX_ALIGNMENT_ATTEMPTS = 5;

/**
 * Places one keyed Chat row at a viewport offset once it is rendered.
 *
 * The virtualizer computes offsets from estimates for rows it has not
 * measured, so a pixel offset saved earlier can name a different message. Each
 * frame corrects from the row's rendered position instead, until it holds or
 * the attempts run out. One alignment runs at a time; a new one replaces it,
 * and every alignment reports exactly one outcome.
 */
export function useChatRowAlignment(
  messageListRef: MutableRefObject<HTMLDivElement | null>,
  virtualizer: Virtualizer<HTMLDivElement, HTMLDivElement>,
) {
  const pendingRef = useRef<PendingAlignment | undefined>(undefined);

  const cancel = useCallback(() => {
    const pending = pendingRef.current;
    if (!pending) return;
    pendingRef.current = undefined;
    if (typeof cancelAnimationFrame === "function") cancelAnimationFrame(pending.frame);
    pending.onSettled({ attempts: pending.attempts, outcome: "cancelled" });
  }, []);

  const align = useCallback((
    anchor: TaskChatReadingAnchor,
    onSettled: (alignment: RowAlignment) => void,
  ) => {
    cancel();
    if (typeof requestAnimationFrame !== "function") return;
    const settle = (alignment: RowAlignment) => {
      pendingRef.current = undefined;
      onSettled(alignment);
    };
    const correct = (attempt: number) => {
      const messageList = messageListRef.current;
      if (!messageList) {
        settle({ attempts: attempt + 1, outcome: "missing" });
        return;
      }
      const row = [...messageList.querySelectorAll<HTMLElement>("[data-row-key]")]
        .find((candidate) => candidate.dataset.rowKey === anchor.key);
      if (row) {
        const viewportTop = messageList.getBoundingClientRect().top;
        const delta = row.getBoundingClientRect().top - viewportTop - anchor.viewportOffset;
        const aligned = Math.abs(delta) <= 0.5;
        if (!aligned) virtualizer.scrollBy(delta);
        if (aligned || attempt >= MAX_ALIGNMENT_ATTEMPTS) {
          settle({
            attempts: attempt + 1,
            lastDeltaPx: Math.round(delta),
            outcome: aligned ? "aligned" : "unaligned",
          });
          return;
        }
      } else if (attempt >= MAX_ALIGNMENT_ATTEMPTS) {
        settle({ attempts: attempt + 1, outcome: "missing" });
        return;
      }
      pendingRef.current = {
        attempts: attempt + 1,
        frame: requestAnimationFrame(() => correct(attempt + 1)),
        onSettled,
      };
    };
    pendingRef.current = { attempts: 0, frame: requestAnimationFrame(() => correct(0)), onSettled };
  }, [cancel, messageListRef, virtualizer]);

  // A layout cleanup: a passive one runs after the next Task's restore has
  // started its alignment, and would cancel it.
  useLayoutEffect(() => cancel, [cancel]);

  const isActive = useCallback(() => pendingRef.current !== undefined, []);

  return useMemo(() => ({ align, cancel, isActive }), [align, cancel, isActive]);
}

/** Whether an alignment left the row where the reader is meant to see it. */
export function rowAlignmentLanded({ outcome }: RowAlignment) {
  return outcome === "aligned" || outcome === "unaligned";
}

/** The first message row the reader can see, and its top relative to the viewport. */
export function firstVisibleMessageAnchor(messageList: HTMLDivElement): TaskChatReadingAnchor | undefined {
  const viewportTop = messageList.getBoundingClientRect().top;
  const row = [...messageList.querySelectorAll<HTMLElement>(
    '.message-list-virtual-row[data-row-kind="message"][data-row-key]',
  )].find((candidate) => candidate.getBoundingClientRect().bottom > viewportTop);
  const key = row?.dataset.rowKey;
  return row && key
    ? { key, viewportOffset: row.getBoundingClientRect().top - viewportTop }
    : undefined;
}

/** The Chat position to save for a Task; a reader's position names its message. */
export function chatScrollState(
  messageList: HTMLDivElement,
  ownership: TaskChatScrollState["ownership"],
): TaskChatScrollState {
  const readingAnchor = ownership === "reading" ? firstVisibleMessageAnchor(messageList) : undefined;
  return readingAnchor
    ? { ownership, readingAnchor, scrollTop: messageList.scrollTop }
    : { ownership, scrollTop: messageList.scrollTop };
}
