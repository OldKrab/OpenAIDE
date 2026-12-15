import { useEffect, useLayoutEffect, useMemo, useState, type RefObject } from "react";
import type { TaskChatTimelineRow } from "./TaskChatTimeline";
import { SLIDE_EASING, SLIDE_MS } from "./heightSlide";

/*
 * The fold of progress notes into a work group, as the Chat shows it.
 *
 * When the Agent's final answer starts, the presentation pass (chatActivityCoalescing.ts) replaces the notes and Tool
 * rows before it with one group in a single update. Shown as is, the rows vanish and the answer jumps up. Here the
 * Chat keeps the swallowed rows for one short exit after the group: they shrink to nothing while the group grows in
 * where the first of them was, so the block closes into one line and the answer travels up with it.
 *
 * Only presentation: App Server's Chat and the coalesced rows are already final, and the held rows leave on a timer.
 */

type MessageRow = Extract<TaskChatTimelineRow, { kind: "message" }>;

/** One fold in progress: the group row it produced and the rows it swallowed, as they were last shown. */
export type ChatFold = {
  groupKey: string;
  /** The group took the row key of the note it starts with, so the group row itself is new and grows in. */
  groupArrives: boolean;
  leaving: MessageRow[];
};

/** How long a fold holds its swallowed rows: one shared slide, plus a frame for the last one to paint. */
const FOLD_HOLD_MS = SLIDE_MS + 40;
const REDUCED_FADE_MS = 120;

/**
 * The folds between two consecutive row lists of one Chat. A fold is a group with a progress note that swallowed
 * the rows right after its own place, at least one of them a note; any other change of rows is not one.
 */
export function chatFolds(previous: readonly TaskChatTimelineRow[], next: readonly TaskChatTimelineRow[]): ChatFold[] {
  const previousIndex = new Map(previous.map((row, index) => [row.key, index]));
  const nextByKey = new Map(next.map((row) => [row.key, row]));
  const retained = (row: TaskChatTimelineRow) => {
    const after = nextByKey.get(row.key);
    return after !== undefined && sameShape(row, after);
  };
  const folds: ChatFold[] = [];
  for (const row of next) {
    if (!isProgressGroup(row)) continue;
    const index = previousIndex.get(row.key);
    if (index === undefined) continue;
    // A group that was already there grows by the rows after it; a note that became the group leaves too.
    const groupArrives = !sameShape(previous[index], row);
    const leaving: MessageRow[] = [];
    for (let at = groupArrives ? index : index + 1; at < previous.length; at += 1) {
      const candidate = previous[at];
      if (candidate.kind !== "message" || retained(candidate)) break;
      leaving.push(candidate);
    }
    if (leaving.some(isProgressNote)) folds.push({ groupKey: row.key, groupArrives, leaving });
  }
  return folds;
}

/** The rows to render: the current rows, each folding group followed by the rows it is swallowing. */
export function rowsWithFolds(rows: readonly TaskChatTimelineRow[], folds: readonly ChatFold[]): TaskChatTimelineRow[] {
  if (folds.length === 0) return rows as TaskChatTimelineRow[];
  const byGroup = new Map(folds.map((fold) => [fold.groupKey, fold]));
  return rows.flatMap((row) => {
    const fold = byGroup.get(row.key);
    if (!fold || row.kind !== "message") return [row];
    return [
      fold.groupArrives ? { ...row, fold: "arriving" as const } : row,
      // A swallowed row keeps its message but takes a key of its own, since the group may now own its old one.
      ...fold.leaving.map((leaving) => ({ ...leaving, key: `folding:${leaving.key}`, fold: "leaving" as const })),
    ];
  });
}

/**
 * Holds the rows a fold swallows for one exit. `scope` names the Chat: rows of another Task or Subagent never fold
 * into this one's. With reduced motion nothing is held; the group only fades in.
 */
export function useChatFoldTransition(rows: readonly TaskChatTimelineRow[], scope: string) {
  const [held, setHeld] = useState<{ scope: string; rows: readonly TaskChatTimelineRow[]; folds: ChatFold[] }>(
    () => ({ scope, rows, folds: [] }),
  );
  let current = held;
  if (held.rows !== rows || held.scope !== scope) {
    // Derived during render, so the frame that loses the rows already shows them leaving.
    const sameChat = held.scope === scope;
    const reduced = prefersReducedMotion();
    const found = sameChat
      ? chatFolds(held.rows, rows).map((fold) => (reduced ? { ...fold, leaving: [] } : fold))
      : [];
    const keys = new Set(rows.map((row) => row.key));
    const kept = sameChat ? held.folds.filter((fold) => keys.has(fold.groupKey)) : [];
    if (found.length > 0) {
      console.info("chat_progress_fold_started", {
        folds: found.length,
        rows: found.reduce((count, fold) => count + fold.leaving.length, 0),
        reduced_motion: reduced,
      });
    }
    current = { scope, rows, folds: [...kept.filter((fold) => !found.some((next) => next.groupKey === fold.groupKey)), ...found] };
    setHeld(current);
  }
  const folds = current.folds;
  const foldKeys = folds.map((fold) => fold.groupKey).join("\u0000");
  useEffect(() => {
    if (!foldKeys) return;
    const ending = new Set(foldKeys.split("\u0000"));
    const timer = window.setTimeout(() => {
      setHeld((state) => ({ ...state, folds: state.folds.filter((fold) => !ending.has(fold.groupKey)) }));
    }, prefersReducedMotion() ? REDUCED_FADE_MS : FOLD_HOLD_MS);
    return () => window.clearTimeout(timer);
  }, [foldKeys]);
  const currentRows = current.rows;
  return useMemo(() => rowsWithFolds(currentRows, folds), [currentRows, folds]);
}

/**
 * Plays each fold's rows once, in the frame they appear: a swallowed row shrinks to nothing, taking its gap along,
 * and the group grows to its height. The virtualizer measures every frame of it, so the rows below move with them.
 */
export function useChatFoldMotion(list: RefObject<HTMLElement | null>, rows: readonly TaskChatTimelineRow[]) {
  const signature = rows.flatMap((row) => (row.kind === "message" && row.fold ? [`${row.key}:${row.fold}`] : [])).join("\u0000");
  useLayoutEffect(() => {
    if (!signature || !list.current) return;
    const reduced = prefersReducedMotion();
    for (const row of list.current.querySelectorAll<HTMLElement>(".message-list-virtual-row[data-fold]")) {
      if (played.has(row)) continue;
      played.add(row);
      playFold(row, row.dataset.fold === "leaving", reduced);
    }
  }, [list, signature]);
}

/** Rows whose fold motion already ran; a row element plays it once however often it renders. */
const played = new WeakSet<HTMLElement>();

function playFold(row: HTMLElement, leaving: boolean, reduced: boolean) {
  if (reduced) {
    row.animate([{ opacity: leaving ? 1 : 0 }, { opacity: leaving ? 0 : 1 }], {
      duration: REDUCED_FADE_MS, easing: "ease-out", fill: leaving ? "forwards" : "none",
    });
    return;
  }
  const height = row.offsetHeight;
  const gap = getComputedStyle(row).paddingBlockEnd;
  const shut = { height: "0px", minHeight: "0px", paddingBlockEnd: "0px", opacity: 0 };
  const open = { height: `${height}px`, minHeight: `${height}px`, paddingBlockEnd: gap, opacity: 1 };
  // Clipped while it changes, so text never spills over the row below.
  row.style.overflow = "hidden";
  const animation = row.animate(leaving ? [open, shut] : [shut, open], {
    duration: SLIDE_MS, easing: SLIDE_EASING, fill: "both",
  });
  // A leaving row holds its shut frame until it unmounts. A growing one gives its height back, so the group can
  // still open, close and grow afterwards.
  if (!leaving) {
    const release = () => {
      animation.cancel();
      row.style.overflow = "";
    };
    animation.onfinish = release;
  }
}

function prefersReducedMotion() {
  return typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true;
}

function sameShape(before: TaskChatTimelineRow, after: TaskChatTimelineRow) {
  if (before.kind !== "message" || after.kind !== "message") return before.kind === after.kind;
  return before.message.message.kind === after.message.message.kind;
}

function isProgressNote(row: TaskChatTimelineRow) {
  return row.kind === "message"
    && (row.message.message.kind === "agent_message"
      ? row.message.message.phase === "commentary"
      : row.message.message.kind === "activity" && row.message.message.steps.some((step) => step.kind === "commentary"));
}

function isProgressGroup(row: TaskChatTimelineRow) {
  return row.kind === "message"
    && row.message.message.kind === "activity"
    && row.message.message.steps.some((step) => step.kind === "commentary");
}
