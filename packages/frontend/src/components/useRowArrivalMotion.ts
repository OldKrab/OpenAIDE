import { useLayoutEffect, useRef, type RefObject } from "react";
import { SLIDE_EASING, SLIDE_MS } from "./heightSlide";

const REDUCED_FADE_MS = 120;

/**
 * Grows in the rows an open sidebar group gains, such as the ones Show more brings, so the rows,
 * Show more and the Projects below slide down instead of jumping. App Server still decides which
 * rows the group has; this only animates the render in which their keys first appear.
 *
 * `rowKeys` must list the group's items in the order `list` renders them as direct `.task-row`
 * or `.project-task-more` children while `open`; an item folding out sits in a wrapper that is
 * neither. `exitsFold` says the rows leaving this group fold out (`useRowPresence`), so a row taking
 * one's place grows in step with that fold instead of keeping still.
 */
export function useRowArrivalMotion(
  list: RefObject<HTMLElement | null>,
  rowKeys: readonly string[],
  open: boolean,
  exitsFold = false,
) {
  const previous = useRef<readonly string[]>(undefined);
  const signature = rowKeys.join("\u0000");
  useLayoutEffect(() => {
    const before = previous.current;
    previous.current = rowKeys;
    // The first render and a closed group keep still. Without a fold, so does one row taking
    // another's place (a new Task pushing the oldest out of the window): growing one while the
    // other vanishes would bounce everything below. Only a group that grows has rows arriving then.
    if (!before || !open || !list.current) return;
    if (rowKeys.length <= before.length && !exitsFold) return;
    const rows = list.current.querySelectorAll<HTMLElement>(":scope > :is(.task-row, .project-task-more)");
    if (rows.length !== rowKeys.length) return;
    const known = new Set(before);
    const reduced = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false;
    rowKeys.forEach((key, index) => {
      if (!known.has(key)) growIn(rows[index], reduced);
    });
    // `signature` stands for `rowKeys`, which is a new array on every render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [signature, open, list]);
}

/** Grows one row from nothing to its height while it fades in; with reduced motion it only fades in. */
export function growIn(row: HTMLElement, reduced: boolean) {
  if (reduced) {
    row.animate([{ opacity: 0 }, { opacity: 1 }], { duration: REDUCED_FADE_MS, easing: "ease-out" });
    return;
  }
  const height = row.offsetHeight;
  // Clipped while it grows, so its title never spills over the row below.
  row.style.overflow = "hidden";
  const animation = row.animate(
    [
      { height: "0px", minHeight: "0px", opacity: 0 },
      { height: `${height}px`, minHeight: `${height}px`, opacity: 1 },
    ],
    { duration: SLIDE_MS, easing: SLIDE_EASING },
  );
  const settle = () => { row.style.overflow = ""; };
  animation.onfinish = settle;
  animation.oncancel = settle;
}
