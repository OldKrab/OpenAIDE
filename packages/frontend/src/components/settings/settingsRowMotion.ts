import { useLayoutEffect, useRef, type RefObject } from "react";
import { growIn } from "../useRowArrivalMotion";

/** Leaving runs a little faster than arriving and still eases out, so nobody waits on it. */
const EXIT_MS = 160;
const REDUCED_FADE_MS = 120;

type Rendered = { keys: readonly string[]; context: string; rows: Map<string, HTMLElement> };

/**
 * Moves a Settings list when its items change: a row the list gains grows in, and a row it loses
 * shrinks away, so the rows and groups below slide instead of jumping. A forgotten computer or a
 * removed device leaves this way, and a newly paired device arrives this way.
 *
 * The owner of the items still decides what the list holds; this only animates a commit. A leaving
 * row is the element React just removed, put back where it was, inert and hidden from assistive
 * technology, for the length of its exit, so it shows exactly what was on screen.
 *
 * The first render, a list that was empty (its first data), a list that empties, and a change of
 * `context` (a search, or the list now being about another computer) keep still: those replace the
 * list rather than change it. Rows render as direct children carrying `data-row-key`.
 */
export function useSettingsRowMotion(list: RefObject<HTMLUListElement | null>, rowKeys: readonly string[], context: string) {
  const previous = useRef<Rendered>(undefined);
  const signature = rowKeys.join("\u0000");
  useLayoutEffect(() => {
    const element = list.current;
    const rows = new Map<string, HTMLElement>();
    element?.querySelectorAll<HTMLElement>(":scope > [data-row-key]:not([data-leaving])").forEach((row) => {
      rows.set(row.dataset.rowKey ?? "", row);
    });
    const before = previous.current;
    previous.current = { keys: rowKeys, context, rows };
    if (!element || !before || before.context !== context || !before.keys.length || !rowKeys.length) return;
    // Without the Web Animations API (an old WebView, jsdom) rows change in place.
    if (typeof element.animate !== "function") return;
    const reduced = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false;
    const known = new Set(before.keys);
    for (const key of rowKeys) {
      const row = rows.get(key);
      if (!known.has(key) && row) growIn(row, reduced);
    }
    const kept = new Set(rowKeys);
    const placed = new Map(rows);
    before.keys.forEach((key, index) => {
      const row = before.rows.get(key);
      if (kept.has(key) || !row || row.isConnected) return;
      // Back after the nearest earlier row still on screen, which may be another leaving row.
      const anchorKey = before.keys.slice(0, index).reverse().find((earlier) => placed.has(earlier));
      const anchor = anchorKey === undefined ? undefined : placed.get(anchorKey);
      element.insertBefore(row, anchor ? anchor.nextSibling : element.firstChild);
      placed.set(key, row);
      shrinkAway(row, reduced);
    });
    // `signature` stands for `rowKeys`, a new array on every render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [signature, context, list]);
}

function shrinkAway(row: HTMLElement, reduced: boolean) {
  row.dataset.leaving = "";
  row.inert = true;
  row.setAttribute("aria-hidden", "true");
  const height = row.offsetHeight;
  // Clipped while it shrinks, so its text never spills over the row below.
  row.style.overflow = "hidden";
  const animation = reduced
    ? row.animate([{ opacity: 1 }, { opacity: 0 }], { duration: REDUCED_FADE_MS, easing: "ease-out", fill: "forwards" })
    : row.animate(
      [
        { height: `${height}px`, minHeight: `${height}px`, opacity: 1 },
        { height: "0px", minHeight: "0px", opacity: 0 },
      ],
      { duration: EXIT_MS, easing: "ease-out", fill: "forwards" },
    );
  const done = () => row.remove();
  animation.onfinish = done;
  animation.oncancel = done;
}
