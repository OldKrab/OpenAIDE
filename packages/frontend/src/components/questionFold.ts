/*
 * An answered Question folds into its own record: the form shrinks to the record's
 * place and fades, the record fades in under it, and Chat around it slides to its new place
 * instead of jumping. It follows the Allow card's fold (permissionFold.ts): same spring, same
 * overlay above the list, phone only, and none under reduced motion.
 */
import { isPhone, prefersReducedMotion, spring } from "./permissionFold";

/** How long the virtual list may take to measure the record and move the rows after it. */
const SETTLE_WAIT_MS = 140;
const ROW = ".message-list-virtual-row";

/** Called while the answered form is still on the page, in the commit that replaces it with its record. */
export function foldQuestionCard(card: HTMLElement) {
  if (!isPhone() || prefersReducedMotion()) return;
  const shell = card.closest<HTMLElement>(".message-list-shell");
  const cardRow = card.closest<HTMLElement>(ROW);
  const list = shell?.querySelector<HTMLElement>(".message-list");
  if (!shell || !list || !cardRow) return;
  const from = card.getBoundingClientRect();
  const view = list.getBoundingClientRect();
  if (from.bottom < view.top || from.top > view.bottom) return;

  // The list builds a new row element when the Question changes state, so rows are matched by their place in the list.
  const rowAt = (index: string) => list.querySelector<HTMLElement>(`${ROW}[data-index="${index}"]`);
  const before = new Map<string, number>();
  for (const row of list.querySelectorAll<HTMLElement>(`${ROW}[data-index]`)) before.set(row.dataset.index!, row.getBoundingClientRect().top);
  const cardIndex = cardRow.dataset.index;

  const origin = shell.getBoundingClientRect();
  const layer = document.createElement("div");
  layer.className = "permission-fold";
  layer.setAttribute("aria-hidden", "true");
  Object.assign(layer.style, { left: `${view.left - origin.left}px`, top: `${view.top - origin.top}px`, width: `${view.width}px`, height: `${view.height}px` });
  const ghost = card.cloneNode(true) as HTMLElement;
  ghost.inert = true;
  ghost.removeAttribute("id");
  // React sets picks and typed text as properties, which a clone does not copy.
  const fields = card.querySelectorAll<HTMLInputElement>("input, textarea, select");
  ghost.querySelectorAll<HTMLInputElement>("input, textarea, select").forEach((field, index) => {
    field.removeAttribute("name");
    field.value = fields[index]?.value ?? "";
    if ("checked" in field) field.checked = fields[index]?.checked ?? false;
  });
  Object.assign(ghost.style, { position: "absolute", margin: "0", left: `${from.left - view.left}px`, top: `${from.top - view.top}px`, width: `${from.width}px`, height: `${from.height}px` });
  layer.append(ghost);
  shell.append(layer);

  const record = () => (cardIndex === undefined ? null : rowAt(cardIndex)?.querySelector<HTMLElement>(".q-done") ?? null);
  const offsets = () => [...before].flatMap(([index, top]) => {
    const row = rowAt(index);
    return row ? [[row, top - row.getBoundingClientRect().top] as const] : [];
  });
  // Until the movement starts, Chat and the record are held where the form left them.
  let held: Animation[] = [];
  const release = () => { held.forEach((animation) => animation.cancel()); held = []; };
  const hold = () => {
    release();
    for (const [row, gap] of offsets()) if (Math.abs(gap) > 1) held.push(row.animate([{ translate: `0 ${gap}px` }, { translate: `0 ${gap}px` }], { duration: 1000 }));
    const done = record();
    if (done) held.push(done.animate([{ opacity: 0 }, { opacity: 0 }], { duration: 1000 }));
  };
  queueMicrotask(hold);

  const started = performance.now();
  let last = "";
  const go = () => {
    // The list measures the record after it appears and moves later rows a frame after that; wait until it is still.
    const now = offsets().map(([, gap]) => Math.round(gap)).join(",");
    const waiting = performance.now() - started < SETTLE_WAIT_MS;
    if (waiting && (now !== last || !record())) { last = now; hold(); requestAnimationFrame(go); return; }
    release();
    const { easing, duration } = spring();
    // Measured before the rows start moving, so the form lands where the record comes to rest.
    const done = record();
    const end = done?.getBoundingClientRect();
    for (const [row, gap] of offsets()) if (Math.abs(gap) > 1) row.animate([{ translate: `0 ${gap}px` }, { translate: "0 0" }], { duration, easing });
    for (const child of ghost.children) child.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 120, easing: "ease-out", fill: "both" });
    if (!done || !end) {
      ghost.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 160, easing: "ease-out", fill: "both" }).finished.then(() => layer.remove(), () => layer.remove());
      return;
    }
    ghost.animate(
      [
        { top: `${from.top - view.top}px`, height: `${from.height}px`, opacity: 1, offset: 0 },
        { opacity: 1, offset: 0.45 },
        { top: `${end.top - view.top}px`, height: `${end.height}px`, opacity: 0, offset: 1 },
      ],
      { duration, easing, fill: "both" },
    ).finished.then(() => layer.remove(), () => layer.remove());
    done.animate([{ opacity: 0 }, { opacity: 0, offset: 0.35 }, { opacity: 1 }], { duration, easing: "linear" });
  };
  requestAnimationFrame(go);
}
