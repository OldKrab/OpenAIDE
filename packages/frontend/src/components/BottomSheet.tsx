import { useId, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent, type ReactNode, type RefObject } from "react";
import { X } from "lucide-react";
import { reducedMotion, spring } from "./composerMotion";

/** The sheet's opening and closing; the sheet header drags it down. */
const SHEET_SPRING = 26;
const SHEET_RETURN_SPRING = 30;
const SHEET_CLOSE_MS = 200;
const BACKDROP_FADE_IN_MS = 220;
/** A drag past this share of the sheet's height, or a faster flick, closes it. */
const CLOSE_DRAG_SHARE = 0.25;
const CLOSE_FLICK_PX_PER_MS = 0.5;
const FLICK_SPAN_MS = 100;

/**
 * A phone's list of choices, thumb high, rising from the bottom edge (DESIGN.md: phones use
 * bottom sheets). A native modal dialog: focus stays inside, Escape and a tap outside close it,
 * and focus goes back through `returnFocus` once it has closed, because a tap does not always
 * focus the control that opened it. The header follows a finger down and closes the sheet past
 * a quarter of its height or on a flick. The caller owns `open` and the rows; the sheet stays
 * mounted until its closing motion ends.
 *
 * TODO: `ComposerOptionsSheet` repeats this dialog, motion and drag with its own header; move it
 * onto this component so the phone's sheets cannot drift apart.
 */
export function BottomSheet({ children, className, closeLabel, onClose, open, returnFocus, title }: {
  children: ReactNode;
  className?: string;
  closeLabel: string;
  onClose: () => void;
  open: boolean;
  returnFocus: () => void;
  title: ReactNode;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const [shown, setShown] = useState(open);
  if (open && !shown) setShown(true);

  useLayoutEffect(() => {
    const element = dialog.current;
    if (!element || !shown) return undefined;
    if (open) {
      if (!element.open) element.showModal();
      if (!reducedMotion() && typeof element.animate === "function") {
        const { duration, easing } = spring(SHEET_SPRING);
        element.animate([{ transform: "translateY(100%)" }, { transform: "translateY(0)" }], { duration, easing });
        element.animate([{ opacity: 0 }, { opacity: 1 }], { duration: BACKDROP_FADE_IN_MS, easing: "ease-out", pseudoElement: "::backdrop" });
      }
      return undefined;
    }
    const finish = () => {
      element.close();
      element.style.transform = "";
      setShown(false);
      setTimeout(returnFocus, 0);
    };
    if (reducedMotion() || typeof element.animate !== "function") {
      finish();
      return undefined;
    }
    const from = element.style.transform || "translateY(0)";
    const leaving = element.animate([{ transform: from }, { transform: "translateY(100%)" }], { duration: SHEET_CLOSE_MS, easing: "cubic-bezier(0.4, 0, 1, 1)", fill: "forwards" });
    const fading = element.animate([{ opacity: 1 }, { opacity: 0 }], { duration: SHEET_CLOSE_MS, easing: "ease-in", fill: "forwards", pseudoElement: "::backdrop" });
    leaving.onfinish = () => {
      finish();
      leaving.cancel();
      fading.cancel();
    };
    return () => { leaving.onfinish = null; };
    // The sheet opens and closes on `open`; `returnFocus` is read when it has closed.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, shown]);

  const drag = useSheetDrag(dialog, onClose);
  if (!shown) return null;
  return (
    <dialog
      aria-labelledby={titleId}
      className={["bottom-sheet", className].filter(Boolean).join(" ")}
      onCancel={(event) => { event.preventDefault(); onClose(); }}
      onClick={(event) => { if (event.target === event.currentTarget) onClose(); }}
      ref={dialog}
    >
      <div className="bottom-sheet-grip" {...drag}>
        <span aria-hidden="true" className="bottom-sheet-handle" />
        <div className="bottom-sheet-header">
          <h2 id={titleId}>{title}</h2>
          <button aria-label={closeLabel} className="bottom-sheet-close" onClick={onClose} type="button"><X size={20} /></button>
        </div>
      </div>
      {/* Buttons, not radios: a row acts at once, as a pick in a menu does, and arrows do not move a choice. */}
      <div aria-labelledby={titleId} className="bottom-sheet-list" role="group">
        {children}
      </div>
    </dialog>
  );
}

function useSheetDrag(dialog: RefObject<HTMLDialogElement | null>, close: () => void) {
  const start = useRef<{ y: number; id: number; samples: { y: number; t: number }[] } | undefined>(undefined);
  return {
    onPointerDown: (event: ReactPointerEvent<HTMLElement>) => {
      if ((event.target as HTMLElement).closest("button")) return;
      start.current = { y: event.clientY, id: event.pointerId, samples: [{ y: event.clientY, t: event.timeStamp }] };
      event.currentTarget.setPointerCapture(event.pointerId);
    },
    onPointerMove: (event: ReactPointerEvent<HTMLElement>) => {
      const drag = start.current;
      const element = dialog.current;
      if (!drag || !element || drag.id !== event.pointerId) return;
      drag.samples.push({ y: event.clientY, t: event.timeStamp });
      element.style.transform = `translateY(${Math.max(0, event.clientY - drag.y)}px)`;
    },
    onPointerUp: (event: ReactPointerEvent<HTMLElement>) => {
      const drag = start.current;
      const element = dialog.current;
      start.current = undefined;
      if (!drag || !element) return;
      const last = drag.samples.at(-1)!;
      const travelled = Math.max(0, last.y - drag.y);
      const recent = drag.samples.filter((sample) => event.timeStamp - sample.t <= FLICK_SPAN_MS);
      const first = recent[0] ?? last;
      const speed = event.timeStamp - first.t > 0 ? (last.y - first.y) / (event.timeStamp - first.t) : 0;
      if (travelled > element.offsetHeight * CLOSE_DRAG_SHARE || speed > CLOSE_FLICK_PX_PER_MS) {
        close();
        return;
      }
      element.style.transform = "";
      if (travelled > 0 && !reducedMotion()) {
        const { duration, easing } = spring(SHEET_RETURN_SPRING);
        element.animate([{ transform: `translateY(${travelled}px)` }, { transform: "translateY(0)" }], { duration, easing });
      }
    },
    onPointerCancel: () => {
      start.current = undefined;
      if (dialog.current) dialog.current.style.transform = "";
    },
  };
}
