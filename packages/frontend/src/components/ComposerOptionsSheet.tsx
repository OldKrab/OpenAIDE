import { ChevronLeft, X } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { ComposerOptionsPanel, ValueList, type PanelOption } from "./ComposerOptionsPanel";
import { RollingText } from "./RollingText";
import { reducedMotion, slideHeight, spring } from "./composerMotion";

type SelectOption = Extract<PanelOption, { kind: "select" }>;

/** How long a picked value stays in sight, with its check, before the sheet goes back to the options. */
const BACK_AFTER_PICK_MS = 260;
/** A drag down past this share of the sheet's height, or a flick faster than this, closes it. */
const CLOSE_DRAG_SHARE = 0.25;
const CLOSE_FLICK_PX_PER_MS = 0.5;

/**
 * The phone's Agent options as a sheet from the bottom edge, the way phone design systems
 * present settings at compact width instead of a popover. Every row is full width and thumb high.
 *
 * Two pages share the sheet. The first lists every option in the Agent's order: a switch flips and
 * a few short values change in place (ComposerOptionsPanel decides from each option's own values);
 * any other option is a row with its value and a chevron. Tapping that row slides its values in on
 * a page of their own, with the option's description and its groups; a pick marks the value, then
 * the sheet slides back and the row rolls to the new value. One page at a time, so a list of forty
 * values gets the whole sheet instead of scrolling inside another scrolling box.
 *
 * Owns only presentation: which page shows and the sheet's movement. Values, pending changes and
 * failures come from ComposerRunOptions exactly as for the popover.
 *
 * A native modal `<dialog>`: the browser keeps focus inside, makes the page behind inert, closes on
 * Escape (routed through onOpenChange so the close can animate) and returns focus to the chip.
 * Closes on a tap outside, on ✕, and on a drag or flick down from the header.
 */
export function ComposerOptionsSheet({ error, onOpenChange, open, options, status }: {
  error?: string;
  onOpenChange: (open: boolean) => void;
  open: boolean;
  options: PanelOption[];
  status?: string;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const listId = useId();
  const [shown, setShown] = useState(open);
  const [page, setPage] = useState<string>();
  // Rows are drawn only once the dialog is open: a segment row measures itself when drawn, and inside
  // a dialog that is not open yet every box measures zero.
  const [live, setLive] = useState(false);
  // The page change being drawn: its direction and the body's height before it, for the slide.
  const turn = useRef<{ from: number; forward: boolean } | undefined>(undefined);
  const rootScroll = useRef(0);
  // The option whose page was last open: going back, focus returns to its row.
  const lastPage = useRef<string | undefined>(undefined);
  const backTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  if (open && !shown) setShown(true);
  useEffect(() => () => clearTimeout(backTimer.current), []);

  const pageOption = options.find((option): option is SelectOption => option.key === page && option.kind === "select");

  // Opening and closing. The sheet stays mounted while it slides away, then the dialog closes.
  useLayoutEffect(() => {
    const element = dialog.current;
    if (!element || !shown) return undefined;
    if (open) {
      if (!element.open) element.showModal();
      setPage(undefined);
      setLive(true);
      if (!reducedMotion() && typeof element.animate === "function") {
        const { duration, easing } = spring(26);
        element.animate([{ transform: "translateY(100%)" }, { transform: "translateY(0)" }], { duration, easing });
        element.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 220, easing: "ease-out", pseudoElement: "::backdrop" });
      }
      return undefined;
    }
    const finish = () => { element.close(); element.style.transform = ""; setShown(false); setLive(false); };
    if (reducedMotion() || typeof element.animate !== "function") { finish(); return undefined; }
    const from = element.style.transform || "translateY(0)";
    const leaving = element.animate([{ transform: from }, { transform: "translateY(100%)" }], { duration: 220, easing: "cubic-bezier(0.4, 0, 1, 1)", fill: "forwards" });
    const fading = element.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 220, easing: "ease-in", fill: "forwards", pseudoElement: "::backdrop" });
    leaving.onfinish = () => { finish(); leaving.cancel(); fading.cancel(); };
    return () => { leaving.onfinish = null; };
  }, [open, shown]);

  // A page change: the body travels from its old height to the new one while the page slides in
  // from the side it came from. Going back, the options page returns to where it was scrolled.
  useLayoutEffect(() => {
    const element = body.current;
    const change = turn.current;
    if (!element || !change) return;
    turn.current = undefined;
    if (change.forward) {
      const chosen = element.querySelector<HTMLElement>("[data-marker-target]");
      element.scrollTop = chosen ? Math.max(0, chosen.offsetTop - element.clientHeight / 2 + chosen.offsetHeight / 2) : 0;
    } else {
      element.scrollTop = rootScroll.current;
      const left = lastPage.current;
      if (left) element.querySelector<HTMLElement>(`[data-option-key="${CSS.escape(left)}"]`)?.focus({ preventScroll: true });
    }
    if (reducedMotion()) return;
    slideHeight(element, change.from, 30);
    const { duration, easing } = spring(30);
    element.firstElementChild?.animate?.([
      { opacity: 0, transform: `translateX(${change.forward ? 28 : -28}px)` },
      { opacity: 1, transform: "none" },
    ], { duration, easing });
  }, [page]);

  const go = (next: string | undefined) => {
    const element = body.current;
    clearTimeout(backTimer.current);
    if (!element || next === page) return;
    if (next !== undefined) rootScroll.current = element.scrollTop;
    lastPage.current = page;
    turn.current = { from: element.getBoundingClientRect().height, forward: next !== undefined };
    setPage(next);
  };

  const drag = useSheetDrag(dialog, () => onOpenChange(false));

  if (!shown) return null;
  return (
    <dialog
      aria-labelledby={titleId}
      className="oa-popup-surface composer-options-popup composer-options-sheet"
      // A press on the backdrop lands on the dialog itself; every press inside lands on a child.
      onClick={(event) => { if (event.target === event.currentTarget) onOpenChange(false); }}
      onCancel={(event) => { event.preventDefault(); if (page) go(undefined); else onOpenChange(false); }}
      ref={dialog}
    >
      <div className="composer-sheet-grip" {...drag}>
        <span aria-hidden="true" className="composer-sheet-handle" />
        <div className="composer-sheet-header">
          {pageOption ? (
            <button aria-label="Back to options" className="composer-sheet-icon-button" onClick={() => go(undefined)} type="button">
              <ChevronLeft size={22} />
            </button>
          ) : null}
          <h2 className="composer-sheet-title" id={titleId}><RollingText text={pageOption?.label ?? "Options"} /></h2>
          <button aria-label="Close options" className="composer-sheet-icon-button" onClick={() => onOpenChange(false)} type="button">
            <X size={20} />
          </button>
        </div>
      </div>
      <div className="composer-sheet-body" ref={body}>
        {!live ? null : pageOption ? (
          <div className="composer-options-panel composer-sheet-page" key={pageOption.key}>
            {pageOption.description ? <p className="composer-sheet-description">{pageOption.description}</p> : null}
            {pageOption.disabled && status ? <p className="composer-options-status-line" role="status">{status}</p> : null}
            <ValueList
              chosen={pageOption.pending ?? pageOption.current}
              disabled={pageOption.disabled}
              id={listId}
              labelledBy={titleId}
              onPick={(valueId) => {
                const chosen = pageOption.pending ?? pageOption.current;
                if (valueId !== chosen) pageOption.choose(valueId);
                clearTimeout(backTimer.current);
                backTimer.current = setTimeout(() => go(undefined), valueId === chosen ? 0 : BACK_AFTER_PICK_MS);
              }}
              pending={pageOption.pending}
              values={pageOption.values}
            />
          </div>
        ) : (
          <div className="composer-sheet-page" key="options" role="menu" aria-labelledby={titleId}>
            <ComposerOptionsPanel error={error} onOpenList={go} options={options} status={status} />
          </div>
        )}
      </div>
    </dialog>
  );
}

/**
 * The header follows a finger down and lets go: past a quarter of the sheet, or on a quick flick,
 * the sheet closes from where the finger left it; otherwise it springs back. Release speed is the
 * travel over the last 100 ms, as the drawer measures it, so a slow drag that stops does not count
 * as a flick.
 *
 * TODO: `BottomSheet` now owns this dialog, motion and drag for the phone's other sheets; move this
 * sheet onto it, giving it a way to show this sheet's own header and pages.
 */
function useSheetDrag(dialog: React.RefObject<HTMLDialogElement | null>, close: () => void) {
  const start = useRef<{ y: number; id: number; samples: { y: number; t: number }[] } | undefined>(undefined);
  const offset = (y: number) => Math.max(0, y - (start.current?.y ?? y));
  return {
    onPointerDown: (event: React.PointerEvent<HTMLElement>) => {
      if ((event.target as HTMLElement).closest("button")) return;
      start.current = { y: event.clientY, id: event.pointerId, samples: [{ y: event.clientY, t: event.timeStamp }] };
      event.currentTarget.setPointerCapture(event.pointerId);
    },
    onPointerMove: (event: React.PointerEvent<HTMLElement>) => {
      const drag = start.current;
      const element = dialog.current;
      if (!drag || !element || drag.id !== event.pointerId) return;
      drag.samples.push({ y: event.clientY, t: event.timeStamp });
      element.style.transform = `translateY(${offset(event.clientY)}px)`;
    },
    onPointerUp: (event: React.PointerEvent<HTMLElement>) => {
      const drag = start.current;
      const element = dialog.current;
      start.current = undefined;
      if (!drag || !element) return;
      // The last move, not the lift: a lift may report no position of its own.
      const last = drag.samples.at(-1)!;
      const travelled = Math.max(0, last.y - drag.y);
      const recent = drag.samples.filter((sample) => event.timeStamp - sample.t <= 100);
      const first = recent[0] ?? last;
      const speed = event.timeStamp - first.t > 0 ? (last.y - first.y) / (event.timeStamp - first.t) : 0;
      if (travelled > element.offsetHeight * CLOSE_DRAG_SHARE || speed > CLOSE_FLICK_PX_PER_MS) {
        close();
        return;
      }
      element.style.transform = "";
      if (travelled > 0 && !reducedMotion()) {
        const { duration, easing } = spring(30);
        element.animate([{ transform: `translateY(${travelled}px)` }, { transform: "translateY(0)" }], { duration, easing });
      }
    },
    onPointerCancel: () => {
      start.current = undefined;
      if (dialog.current) dialog.current.style.transform = "";
    },
  };
}
