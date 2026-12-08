import { useEffect, useRef, useState } from "react";
import { Check, ChevronsUpDown, Plus } from "lucide-react";
import type { ComputersSnapshot } from "../services/computers";
import { useComputerSwitch, type ComputerSwitch } from "../services/computerSwitch";
import { PlaceIcon, computerLinkWords, notePlaceInUse, phonePlaceOrder, placeInSentence, placeInUse, placesOf, type ComputerLink, type Place } from "./computerPlaces";
import { usePlaceHold } from "./ComputerHoldMenu";
import { focusPlaceControl } from "./ComputerSwitchStatus";
import { BottomSheet } from "./BottomSheet";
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

/**
 * Every place, thumb high, and the way to add one, in the shared phone sheet. Picking a place
 * closes the sheet at once; the switch shows the wait in the drawer.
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
  return (
    <BottomSheet className="place-sheet" closeLabel="Close computers" onClose={onClose} open={open} returnFocus={returnFocus} title="Computers">
      {places.map((place) => {
        const state = linkOf(place);
        const kind = placeKind(place, state);
        return (
          <button
            aria-current={place.id === inUse || undefined}
            aria-disabled={pending !== undefined || undefined}
            className="bottom-sheet-row place-sheet-row"
            data-chosen={place.id === (pending ?? inUse) || undefined}
            key={place.id || "here"}
            onClick={() => (pending === undefined ? onChoose(place) : undefined)}
            type="button"
          >
            <span className="bottom-sheet-icon"><PlaceIcon device={device} kind={place.kind} size={20} /></span>
            <span className="bottom-sheet-copy">
              <span className="bottom-sheet-name">{place.label}</span>
              {kind ? <small>{kind}</small> : null}
            </span>
            {state === "switching" ? <span aria-hidden="true" className="place-ring" /> : place.id === (pending ?? inUse) ? <Check aria-hidden="true" className="place-sheet-check" size={20} /> : null}
          </button>
        );
      })}
      <button className="bottom-sheet-row place-sheet-row place-sheet-add" onClick={onUseAnotherComputer} type="button">
        <span className="bottom-sheet-icon"><Plus aria-hidden="true" size={20} /></span>
        <span className="bottom-sheet-copy"><span className="bottom-sheet-name">Use another computer</span></span>
      </button>
    </BottomSheet>
  );
}

function placeKind(place: Place, state: ComputerLink | "switching" | undefined) {
  if (state === "switching") return "Connecting…";
  const kind = place.kind === "here" ? "" : place.kind === "ssh" ? "Over SSH" : "Paired computer";
  const link = state === undefined ? "" : state === "connected" ? "In use" : computerLinkWords[state];
  return [kind, link].filter(Boolean).join(" · ");
}
