import { useEffect, useId, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent, type RefObject } from "react";
import { Check, ChevronsUpDown, Plus, X } from "lucide-react";
import type { ComputersSnapshot } from "../services/computers";
import { useComputerSwitch, type ComputerSwitch } from "../services/computerSwitch";
import { PlaceIcon, computerLinkWords, notePlaceInUse, phonePlaceOrder, placeInSentence, placeInUse, placesOf, type ComputerLink, type Place } from "./computerPlaces";
import { usePlaceHold } from "./ComputerHoldMenu";
import { focusPlaceControl } from "./ComputerSwitchStatus";
import { reducedMotion, spring } from "./composerMotion";
import { rememberDrawerAfterSwitch } from "./switchArrival";

/**
 * The phone's computer switch (ADR-0070), at the end of the drawer's Settings row.
 *
 * One button for any number of places: it names the place in use. A tap opens the Computers sheet,
 * which lists the place in use first and then the others by when they were last used, so the
 * computer the user came from is the row right under it. Holding the button grows the other
 * places out of it, the last used right above the finger, and lifting the finger on one switches
 * there in one move (`usePlaceHold`).
 *
 * The wait stays where the user tapped: the drawer stays open, the button shows the place being
 * connected, the list of the computer being left dims, and `ComputerSwitchStatus` says what is
 * happening. After the shell replaces the page, the drawer opens again on the new computer's list
 * (`switchArrival`).
 */
export function PhoneComputerSwitch({ drawerOpen, link, onUseAnotherComputer, snapshot, switcher }: {
  /** Whether the drawer is on screen: a switch that outlives it lands where the shell sends it. */
  drawerOpen: boolean;
  link: ComputerLink;
  onUseAnotherComputer: () => void;
  snapshot: ComputersSnapshot;
  switcher: ComputerSwitch;
}) {
  const state = useComputerSwitch(switcher);
  const [sheetOpen, setSheetOpen] = useState(false);
  const control = useRef<HTMLSpanElement>(null);
  const places = placesOf(snapshot);
  const inUse = placeInUse(snapshot);
  // The button names the place being connected at once; a refusal or Cancel brings it back. While
  // the switch asks about unsent input it stays, because nothing has started yet.
  const shown = state.pending ?? inUse;
  const busy = state.pending !== undefined || state.confirming !== undefined;
  useEffect(() => { notePlaceInUse(inUse); }, [inUse]);

  // Anything but a switch that took effect withdraws the request to open the drawer again.
  const wasBusy = useRef(false);
  useEffect(() => {
    if (wasBusy.current && !busy) rememberDrawerAfterSwitch(false);
    wasBusy.current = busy;
  }, [busy]);
  // A drawer closed mid-switch stays closed on arrival, and one opened again opens there.
  useEffect(() => {
    if (state.pending !== undefined) rememberDrawerAfterSwitch(drawerOpen);
  }, [drawerOpen, state.pending]);

  const choose = (id: string) => {
    if (busy || id === inUse) return;
    rememberDrawerAfterSwitch(true);
    // The switch reports its own failure; the status line shows it.
    void switcher.request(id || undefined).catch(() => undefined);
  };
  // While another place connects, the one being left shows no dot: one signal, on the target.
  const linkOf = (place: Place) => (place.id === state.pending ? "switching" : place.id === inUse && place.id && !busy ? link : undefined);
  const shownPlace = places.find((place) => place.id === shown) ?? places[0];
  const ordered = phonePlaceOrder(places, inUse);
  const hold = usePlaceHold({
    disabled: busy,
    onPick: choose,
    places: ordered.filter((place) => place.id !== inUse).map((place) => ({ id: place.id, label: place.label, icon: <PlaceIcon device={snapshot.device} kind={place.kind} /> })),
  });
  if (!shownPlace) return null;

  return (
    <span className="place-control" ref={control}>
      <button
        aria-busy={busy || undefined}
        aria-expanded={sheetOpen}
        aria-haspopup="dialog"
        aria-label={state.pending !== undefined ? `Connecting to ${placeInSentence(snapshot, shownPlace.id)}` : `Working on ${placeInSentence(snapshot, shownPlace.id)}. Change computer`}
        className="place-chip"
        data-holding={hold.holding || undefined}
        onClick={() => { if (hold.takeClick()) setSheetOpen(true); }}
        type="button"
        {...hold.handlers}
      >
        {/* The ring takes the icon's place, so connecting changes no width. */}
        {state.pending !== undefined ? <span aria-hidden="true" className="place-ring" /> : <PlaceIcon device={snapshot.device} kind={shownPlace.kind} />}
        <span className="place-chip-name">{shownPlace.label}</span>
        {state.pending !== undefined ? null : <PlaceState link={linkOf(shownPlace)} />}
        <ChevronsUpDown aria-hidden="true" className="place-chip-chevron" size={14} />
      </button>
      {hold.list}
      <PlaceSheet
        device={snapshot.device}
        inUse={inUse}
        linkOf={linkOf}
        onChoose={(place) => { setSheetOpen(false); choose(place.id); }}
        onClose={() => setSheetOpen(false)}
        onUseAnotherComputer={() => { setSheetOpen(false); onUseAnotherComputer(); }}
        open={sheetOpen}
        pending={state.pending}
        places={ordered}
        returnFocus={() => focusPlaceControl(control.current)}
      />
    </span>
  );
}

/** The place's link: a dot for the computer in use, a ring while one is being connected. */
function PlaceState({ link }: { link: ComputerLink | "switching" | undefined }) {
  if (!link) return null;
  if (link === "switching") return <span aria-hidden="true" className="place-ring" />;
  return <span aria-hidden="true" className="place-dot" data-link={link} />;
}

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
 * Every place, thumb high, and the way to add one. A native modal dialog, as the Composer's
 * options sheet: focus stays inside, Escape and a tap outside close it, focus returns to the
 * button. Picking a place closes the sheet at once; the switch shows the wait in the drawer.
 */
function PlaceSheet({ device, inUse, linkOf, onChoose, onClose, onUseAnotherComputer, open, pending, places, returnFocus }: {
  device: ComputersSnapshot["device"];
  inUse: string;
  linkOf: (place: Place) => ComputerLink | "switching" | undefined;
  onChoose: (place: Place) => void;
  onClose: () => void;
  onUseAnotherComputer: () => void;
  open: boolean;
  pending: string | undefined;
  places: Place[];
  returnFocus: () => void;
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
    // A tap does not always focus the button that opened the sheet, so focus is handed back to it.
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
      className="place-sheet"
      onCancel={(event) => { event.preventDefault(); onClose(); }}
      onClick={(event) => { if (event.target === event.currentTarget) onClose(); }}
      ref={dialog}
    >
      <div className="place-sheet-grip" {...drag}>
        <span aria-hidden="true" className="place-sheet-handle" />
        <div className="place-sheet-header">
          <h2 id={titleId}>Computers</h2>
          <button aria-label="Close computers" className="place-sheet-close" onClick={onClose} type="button"><X size={20} /></button>
        </div>
      </div>
      {/* Buttons, not radios: a row acts at once, as a pick in a menu does, and arrows do not move a choice. */}
      <div aria-labelledby={titleId} className="place-sheet-list" role="group">
        {places.map((place) => {
          const state = linkOf(place);
          const kind = placeKind(place, state);
          return (
            <button
              aria-current={place.id === inUse || undefined}
              aria-disabled={pending !== undefined || undefined}
              className="place-sheet-row"
              data-chosen={place.id === (pending ?? inUse) || undefined}
              key={place.id || "here"}
              onClick={() => (pending === undefined ? onChoose(place) : undefined)}
              type="button"
            >
              <span className="place-sheet-icon"><PlaceIcon device={device} kind={place.kind} size={20} /></span>
              <span className="place-sheet-copy">
                <span className="place-sheet-name">{place.label}</span>
                {kind ? <small>{kind}</small> : null}
              </span>
              {state === "switching" ? <span aria-hidden="true" className="place-ring" /> : place.id === (pending ?? inUse) ? <Check aria-hidden="true" className="place-sheet-check" size={20} /> : null}
            </button>
          );
        })}
        <button className="place-sheet-row place-sheet-add" onClick={onUseAnotherComputer} type="button">
          <span className="place-sheet-icon"><Plus aria-hidden="true" size={20} /></span>
          <span className="place-sheet-copy"><span className="place-sheet-name">Use another computer</span></span>
        </button>
      </div>
    </dialog>
  );
}

function placeKind(place: Place, state: ComputerLink | "switching" | undefined) {
  if (state === "switching") return "Connecting…";
  const kind = place.kind === "here" ? "" : place.kind === "ssh" ? "Over SSH" : "Paired computer";
  const link = state === undefined ? "" : state === "connected" ? "In use" : computerLinkWords[state];
  return [kind, link].filter(Boolean).join(" · ");
}

/** The sheet's header follows a finger down; past a quarter of its height, or on a flick, it closes. */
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
