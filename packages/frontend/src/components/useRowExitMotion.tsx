import { useCallback, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { reducedMotion } from "./composerMotion";
import { SLIDE_EASING, SLIDE_MS } from "./heightSlide";

const REDUCED_FADE_MS = 120;

/** One item a Project group renders: in App Server's latest frame, or folding out after it left. */
export type RowPresence<T> = { key: string; item: T; leaving: boolean };

type PresenceState<T> = {
  /** The latest items, so a row that leaves folds out as it last looked. */
  items: readonly T[];
  animate: boolean;
  /** Keys in render order: the latest items, with leaving ones kept where they were. */
  order: readonly string[];
  leaving: ReadonlyMap<string, T>;
};

/**
 * Keeps the items App Server dropped from a group rendered once more while they fold out, in the
 * place they left, instead of vanishing. The server still owns which items the group has; this
 * only holds an item that left until its exit finishes (`RowExit` reports `done`). Without
 * `animate` (a closed group, reduced motion, no Web Animations) items leave at once.
 */
export function useRowPresence<T>(items: readonly T[], keyOf: (item: T) => string, animate: boolean) {
  const [state, setState] = useState(() => nextPresence(undefined, items, keyOf, animate));
  let current = state;
  // Derived during render, so the commit that drops a row already holds its exit: the group and
  // Project motion measure one layout with exits at full height and arrivals at none.
  if (!sameItems(state.items, items) || state.animate !== animate) {
    current = nextPresence(state, items, keyOf, animate);
    setState(current);
  }
  const done = useCallback((key: string) => setState((previous) => {
    if (!previous.leaving.has(key)) return previous;
    const leaving = new Map(previous.leaving);
    leaving.delete(key);
    return { ...previous, leaving, order: previous.order.filter((candidate) => candidate !== key) };
  }), []);
  const present = new Map(items.map((item) => [keyOf(item), item]));
  const entries: RowPresence<T>[] = current.order.map((key) => present.has(key)
    ? { key, item: present.get(key)!, leaving: false }
    : { key, item: current.leaving.get(key)!, leaving: true });
  return { entries, done, leavingCount: current.leaving.size };
}

/** The presence after App Server's latest items; pure, so the merge can be reasoned about alone. */
export function nextPresence<T>(
  previous: PresenceState<T> | undefined,
  items: readonly T[],
  keyOf: (item: T) => string,
  animate: boolean,
): PresenceState<T> {
  const keys = items.map(keyOf);
  if (!previous || !animate) return { items, animate, order: keys, leaving: new Map() };
  const present = new Set(keys);
  const leaving = new Map<string, T>();
  for (const [key, item] of previous.leaving) if (!present.has(key)) leaving.set(key, item);
  for (const item of previous.items) {
    const key = keyOf(item);
    if (!present.has(key)) leaving.set(key, item);
  }
  const order = mergeOrder(previous.order.filter((key) => present.has(key) || leaving.has(key)), keys);
  return { items, animate, order, leaving };
}

/**
 * The new keys in their order, each key only in `previous` placed just after the key that preceded
 * it there (or first), so a leaving row folds out where the user last saw it and a new last item,
 * such as Show more, stays below it.
 */
function mergeOrder(previous: readonly string[], next: readonly string[]) {
  const nextKeys = new Set(next);
  const after = new Map<string | undefined, string[]>();
  let anchor: string | undefined;
  for (const key of previous) {
    if (nextKeys.has(key)) anchor = key;
    else after.set(anchor, [...(after.get(anchor) ?? []), key]);
  }
  return [...(after.get(undefined) ?? []), ...next.flatMap((key) => [key, ...(after.get(key) ?? [])])];
}

function sameItems<T>(left: readonly T[], right: readonly T[]) {
  return left === right || (left.length === right.length && left.every((item, index) => item === right[index]));
}

/**
 * Renders a row that left its group for one fold-out, then reports `done` so the group drops it.
 * It is inert and hidden from assistive technology: the row is already gone from App Server's view.
 * `done` must keep its identity across renders, or the fold restarts.
 */
export function RowExit({ children, done, rowKey }: { children: ReactNode; done: (key: string) => void; rowKey: string }) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element || typeof element.animate !== "function") {
      done(rowKey);
      return undefined;
    }
    const animation = foldOut(element);
    let mounted = true;
    // A cancelled fold (the group closed over it) still ends the exit, or the row would stay.
    const finish = () => { if (mounted) done(rowKey); };
    animation.onfinish = finish;
    animation.oncancel = finish;
    return () => {
      mounted = false;
      animation.cancel();
    };
  }, [done, rowKey]);
  return <div aria-hidden="true" className="sidebar-row-exit" data-row-exit="" inert ref={ref}>{children}</div>;
}

/**
 * Folds a row out: its height goes to nothing while it fades, the mirror of `growIn`, with the same
 * duration and easing so a row arriving in its place and the Projects below stay in step. It holds
 * the folded end until React removes it, or the row would flash back for a frame.
 */
export function foldOut(element: HTMLElement) {
  const height = element.offsetHeight;
  return element.animate(
    [
      { height: `${height}px`, opacity: 1 },
      { opacity: 0, offset: 0.6 },
      { height: "0px", opacity: 0 },
    ],
    { duration: SLIDE_MS, easing: SLIDE_EASING, fill: "forwards" },
  );
}

/**
 * Fades a group's count or "Show N more" in when App Server changes it, so the new number reads as
 * news. Text that just appeared (`""` before) is left to the arrival motion, one motion per element.
 */
export function useTextFade(ref: RefObject<HTMLElement | null>, text: string) {
  const previous = useRef(text);
  useLayoutEffect(() => {
    if (previous.current === text) return;
    const appeared = previous.current === "";
    previous.current = text;
    if (appeared) return;
    const element = ref.current;
    if (!element || typeof element.animate !== "function") return;
    element.animate([{ opacity: 0.25 }, { opacity: 1 }], {
      duration: reducedMotion() ? REDUCED_FADE_MS : SLIDE_MS,
      easing: "ease-out",
    });
  }, [ref, text]);
}

/** Whether a group should hold leaving rows for a fold: never with reduced motion or without Web Animations. */
export function canFoldRows() {
  return typeof window !== "undefined" && typeof HTMLElement.prototype.animate === "function" && !reducedMotion();
}
