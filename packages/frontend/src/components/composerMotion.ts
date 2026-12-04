/**
 * The phone Composer's movement in one place. Everything moves on one critically damped
 * spring sampled into a CSS `linear()` curve, so it starts at once, arrives softly and never
 * bounces; the Chat's cards use the same spring (speed 17.5). Every helper does nothing when the
 * person asked for reduced motion, so callers never branch on it.
 */

const springs = new Map<number, { duration: number; easing: string }>();

/** A spring of the given speed as a duration and a `linear()` easing; higher is quicker. */
export function spring(speed = 22) {
  const cached = springs.get(speed);
  if (cached) return cached;
  const points: number[] = [];
  let seconds = 0;
  do {
    seconds += 1 / 60;
    points.push(1 - (1 + speed * seconds) * Math.exp(-speed * seconds));
  } while (points[points.length - 1] < 0.9985);
  points[points.length - 1] = 1;
  const value = { duration: Math.round(seconds * 1000), easing: `linear(0, ${points.map((point) => point.toFixed(4)).join(", ")})` };
  springs.set(speed, value);
  return value;
}

export function reducedMotion() {
  return typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true;
}

/**
 * Lets a box take its new height by travelling there from the old one. The caller measures before
 * the change and calls this after React has rendered it. Returns the running animation, if any,
 * so a caller that needs the final layout (a scroll into view) can wait for it.
 */
export function slideHeight(element: HTMLElement | null, from: number, speed = 30): Animation | undefined {
  if (!element || reducedMotion() || typeof element.animate !== "function") return undefined;
  const to = element.getBoundingClientRect().height;
  if (Math.abs(to - from) < 1) return undefined;
  const { duration, easing } = spring(speed);
  return element.animate([{ height: `${from}px`, overflow: "clip" }, { height: `${to}px`, overflow: "clip" }], { duration, easing });
}

/**
 * Scrolls the nearest scrolling ancestor just enough to show the element, and nothing above it:
 * `scrollIntoView` would also scroll the Chat behind a fixed popup.
 */
export function scrollIntoNearest(element: HTMLElement) {
  let scroller = element.parentElement;
  while (scroller) {
    const overflow = getComputedStyle(scroller).overflowY;
    if ((overflow === "auto" || overflow === "scroll") && scroller.scrollHeight > scroller.clientHeight) break;
    scroller = scroller.parentElement;
  }
  if (!scroller) return;
  const view = scroller.getBoundingClientRect();
  const box = element.getBoundingClientRect();
  const delta = box.bottom > view.bottom ? Math.min(box.bottom - view.bottom, box.top - view.top) : box.top < view.top ? box.top - view.top : 0;
  if (Math.abs(delta) < 1) return;
  scroller.scrollBy({ top: delta, behavior: reducedMotion() ? "auto" : "smooth" });
}
