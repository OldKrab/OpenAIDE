/*
 * What an answered permission card leaves behind on the phone. An allowed card folds
 * into the progress line that continues from it, and its sentence moves there; a refused one
 * fades. Chat that loses the card's height moves to its new place instead of jumping.
 */
const FADE_MS = 160;
/** How long the progress line may take to replace the card. */
const LINE_WAIT_MS = 140;
const LINE_HEIGHT = 38;
const TITLE = ".permission-ask-title";

/** Called while the answered card is still on the page, in the commit that removes it. */
export function foldPermissionCard(card: HTMLElement, allowed: boolean) {
  if (!isPhone() || prefersReducedMotion()) return;
  const shell = card.closest<HTMLElement>(".message-list-shell");
  const cardRow = card.closest<HTMLElement>(".message-list-virtual-row");
  const list = shell?.querySelector<HTMLElement>(".message-list");
  if (!shell || !list || !cardRow) return;
  const from = card.getBoundingClientRect();
  const view = list.getBoundingClientRect();
  if (from.bottom < view.top || from.top > view.bottom) return;

  // Rows keep their elements, so a row above the card tells how far Chat moves without it.
  const anchor = cardRow.previousElementSibling as HTMLElement | null;
  const anchorTop = anchor?.getBoundingClientRect().top;
  const title = card.querySelector<HTMLElement>(TITLE);
  const titleRect = title?.getBoundingClientRect();
  const titleStyle = title ? { color: getComputedStyle(title).color, fontSize: getComputedStyle(title).fontSize, fontWeight: getComputedStyle(title).fontWeight, lineHeight: getComputedStyle(title).lineHeight } : undefined;

  const origin = shell.getBoundingClientRect();
  const layer = document.createElement("div");
  layer.className = "permission-fold";
  layer.setAttribute("aria-hidden", "true");
  Object.assign(layer.style, { left: `${view.left - origin.left}px`, top: `${view.top - origin.top}px`, width: `${view.width}px`, height: `${view.height}px` });
  const ghost = card.cloneNode(true) as HTMLElement;
  ghost.inert = true;
  Object.assign(ghost.style, { position: "absolute", margin: "0", left: `${from.left - view.left}px`, top: `${from.top - view.top}px`, width: `${from.width}px`, height: `${from.height}px` });
  layer.append(ghost);
  shell.append(layer);

  // React may remove the card just before a paint; until the movement starts, Chat is held where it was.
  let held: Animation[] = [];
  const release = () => { held.forEach((animation) => animation.cancel()); held = []; };
  const hold = () => {
    release();
    const gap = anchor?.isConnected && anchorTop !== undefined ? anchorTop - anchor.getBoundingClientRect().top : 0;
    if (Math.abs(gap) > 1) held = [...list.querySelectorAll<HTMLElement>(".message-list-virtual-row")].map((row) => row.animate([{ translate: `0 ${gap}px` }, { translate: `0 ${gap}px` }], { duration: 1000 }));
  };
  queueMicrotask(hold);
  const started = performance.now();
  const go = () => {
    const line = [...list.querySelectorAll<HTMLElement>(".working-status-progress")].at(-1);
    if (!line && allowed && performance.now() - started < LINE_WAIT_MS) { hold(); requestAnimationFrame(go); return; }
    release();
    const { easing, duration } = spring();
    const moved = anchor?.isConnected && anchorTop !== undefined ? anchorTop - anchor.getBoundingClientRect().top : 0;
    const end = line?.getBoundingClientRect();
    const label = line?.querySelector<HTMLElement>(".working-status-label");
    const labelRect = label?.getBoundingClientRect();
    if (Math.abs(moved) > 1) {
      for (const row of list.querySelectorAll<HTMLElement>(".message-list-virtual-row")) {
        row.animate([{ translate: `0 ${moved}px` }, { translate: "0 0" }], { duration, easing });
      }
    }
    const nextAsks = list.querySelector(".permission-card.pending") !== null;
    if (!allowed || nextAsks || !end || !labelRect || !label) {
      ghost.animate([{ opacity: 1 }, { opacity: 0 }], { duration: FADE_MS, easing: "ease-out", fill: "both" }).finished.then(() => layer.remove(), () => layer.remove());
      return;
    }
    for (const child of ghost.children) child.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 120, easing: "ease-out", fill: "both" });
    const landing = end.top + end.height / 2 - LINE_HEIGHT / 2 - view.top;
    ghost.animate(
      [
        { top: `${from.top - view.top}px`, height: `${from.height}px`, opacity: 1, offset: 0 },
        { opacity: 1, offset: 0.35 },
        { opacity: 0, offset: 0.9 },
        { top: `${landing}px`, height: `${LINE_HEIGHT}px`, opacity: 0, offset: 1 },
      ],
      { duration, easing, fill: "both" },
    ).finished.then(() => layer.remove(), () => layer.remove());
    const oneLine = title && titleRect && titleRect.height < parseFloat(titleStyle!.lineHeight) * 1.5;
    const sameSentence = title && titleRect && oneLine && title.textContent?.trim() === label.textContent?.trim();
    if (!sameSentence) {
      line!.animate([{ opacity: 0 }, { opacity: 0, offset: 0.4 }, { opacity: 1 }], { duration, easing: "linear" });
      return;
    }
    const sentence = label.cloneNode(true) as HTMLElement;
    sentence.removeAttribute("role");
    sentence.removeAttribute("aria-live");
    Object.assign(sentence.style, { position: "absolute", margin: "0", left: `${labelRect.left - view.left}px`, top: `${labelRect.top - view.top}px`, width: `${labelRect.width}px` });
    layer.append(sentence);
    // Same words, same size: the row's copy would only be a second one.
    ghost.querySelector<HTMLElement>(TITLE)!.style.visibility = "hidden";
    const labelStyle = getComputedStyle(label);
    // The sentence keeps the title's type at first and takes over the line's on the way.
    const grown = parseFloat(titleStyle!.fontSize) / parseFloat(labelStyle.fontSize);
    sentence.style.transformOrigin = "0 50%";
    sentence.style.overflow = "visible";
    sentence.style.fontSize = labelStyle.fontSize;
    sentence.animate([{ color: titleStyle!.color, fontWeight: titleStyle!.fontWeight }, { color: labelStyle.color, fontWeight: labelStyle.fontWeight }], { duration, easing: "ease-out", fill: "both" });
    sentence.animate([
      { transform: `translate(${titleRect.left - labelRect.left}px, ${titleRect.top + titleRect.height / 2 - labelRect.top - labelRect.height / 2}px) scale(${grown})` },
      { transform: "none" },
    ], { duration, easing, fill: "both" });
    label.animate([{ opacity: 0 }, { opacity: 0 }], { duration });
    for (const part of line!.children) if (part !== label) part.animate([{ opacity: 0 }, { opacity: 0, offset: 0.45 }, { opacity: 1 }], { duration, easing: "linear" });
  };
  requestAnimationFrame(go);
}

// TODO: the Question fold shares these; if a third card folds, move them with the layer setup into one module.
let springValue: { duration: number; easing: string } | undefined;
/** A spring sampled for the compositor: it starts at once and arrives softly, without overshoot. */
export function spring() {
  if (springValue) return springValue;
  const speed = 17.5;
  const points: number[] = [];
  let seconds = 0;
  do {
    seconds += 1 / 60;
    points.push(1 - (1 + speed * seconds) * Math.exp(-speed * seconds));
  } while (points[points.length - 1] < 0.9985);
  points[points.length - 1] = 1;
  springValue = { duration: Math.round(seconds * 1000), easing: `linear(0, ${points.map((point) => point.toFixed(4)).join(", ")})` };
  return springValue;
}

export function isPhone() {
  return document.body.dataset.shell === "web" && window.matchMedia("(max-width: 760px)").matches;
}

export function prefersReducedMotion() {
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}
