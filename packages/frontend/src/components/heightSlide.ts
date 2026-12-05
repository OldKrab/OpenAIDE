/** The one movement for a box in a Chat card that shows more or less of itself. */
export const SLIDE_MS = 200;
export const SLIDE_EASING = "cubic-bezier(0.2, 0, 0, 1)";

/** A short ease-out change of height; what is below the box moves with it. */
export function slide(element: HTMLElement, from: number, to: number, done?: () => void) {
  element.style.overflow = "hidden";
  const animation = element.animate([{ maxHeight: `${from}px` }, { maxHeight: `${to}px` }], { duration: SLIDE_MS, easing: SLIDE_EASING });
  const finish = () => {
    // Closing holds the end height until React applies the closed state, or the whole box flashes for a frame.
    if (done) element.style.maxHeight = `${to}px`;
    else element.style.overflow = "";
    done?.();
  };
  animation.onfinish = finish;
  animation.oncancel = finish;
}
