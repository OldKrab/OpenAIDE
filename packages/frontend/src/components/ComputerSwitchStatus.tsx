import { useEffect, useRef, useState, type RefObject } from "react";
import { CircleAlert, X } from "lucide-react";
import type { ComputersSnapshot } from "../services/computers";
import { useComputerSwitch, type ComputerSwitch } from "../services/computerSwitch";
import { placeInSentence, placeInUse } from "./computerPlaces";
import { rememberDrawerAfterSwitch, useArrivedFromSwitch } from "./switchArrival";

/**
 * A switch's wait and failure, shown in the navigation where the user chose the computer
 * (ADR-0070): the phone's drawer stays open and the desktop's sidebar stays on screen, so the line
 * sits right above Settings and the switch. The full Connecting page covers the Task only when the
 * navigation is out of sight (`WorkbenchConnectionSurface`).
 */

/** Focus goes back to the switch after the sheet or the status line changes. */
export function focusPlaceControl(root: ParentNode | null | undefined) {
  root?.querySelector<HTMLElement>(".place-chip")?.focus();
}

/** What steps back in the navigation while another computer connects: dimmed by CSS, out of reach here. */
const STEPS_BACK = ".task-list-shell, .sidebar-search, .add-project-button, .sidebar-actions > button, .archive-navigation";

/**
 * While a switch connects, the list of the computer being left is dimmed and cannot be used: a tap
 * on a Task there would open it on the computer the user is leaving. `inert` keeps keyboard and
 * screen reader users out of it too, not only fingers.
 */
export function useStepBackWhileSwitching(root: RefObject<HTMLElement | null>, switching: boolean) {
  useEffect(() => {
    if (!switching) return undefined;
    const parts = [...(root.current?.querySelectorAll<HTMLElement>(STEPS_BACK) ?? [])];
    for (const part of parts) part.inert = true;
    return () => {
      for (const part of parts) part.inert = false;
    };
  }, [root, switching]);
}

/** How long the line takes to close; its words stay until then so they do not vanish first. */
const STATUS_CLOSE_MS = 280;
/** A status region filled after it mounts is announced; one that mounts with its words is not. */
const ARRIVAL_ANNOUNCE_DELAY_MS = 150;

type StatusWords = { kind: "pending" | "failed"; name: string; message?: string; target: string };

/**
 * One line: connecting with Cancel, or where the user still is and why, with Try again. It opens
 * by height so the list above moves rather than jumps. A closed line is out of the Tab order and
 * the accessibility tree; what it says is announced by one status region, which also says where
 * the user is on the page after a switch.
 */
export function ComputerSwitchStatus({ drawer, onOpenSettings, snapshot, switcher }: {
  /** The line sits in the phone's drawer, which a switch from here opens again on arrival. */
  drawer: boolean;
  /** Opens Settings on its computers section; offered when a switch fails. */
  onOpenSettings?: () => void;
  snapshot: ComputersSnapshot;
  switcher: ComputerSwitch;
}) {
  const state = useComputerSwitch(switcher);
  const root = useRef<HTMLDivElement>(null);
  const inUse = placeInUse(snapshot);
  const nameOf = (id: string) => placeInSentence(snapshot, id);
  const { pending, failed } = state;
  const open = pending !== undefined || failed !== undefined;
  const [words, setWords] = useState<StatusWords>();
  const shownWords: StatusWords | undefined = pending !== undefined ? { kind: "pending", name: nameOf(pending), target: pending }
    : failed ? { kind: "failed", name: nameOf(failed.id), message: failed.message, target: failed.id }
    : undefined;
  // The closing line keeps its last words until it has closed.
  if (shownWords && (shownWords.kind !== words?.kind || shownWords.target !== words.target || shownWords.message !== words.message)) setWords(shownWords);
  useEffect(() => {
    if (open) return undefined;
    const timer = setTimeout(() => setWords(undefined), STATUS_CLOSE_MS);
    return () => clearTimeout(timer);
  }, [open]);

  const arrived = useArrivedFromSwitch();
  const [arrival, setArrival] = useState("");
  const arrivalName = nameOf(inUse);
  useEffect(() => {
    if (!arrived) return undefined;
    const timer = setTimeout(() => setArrival(`Now using ${arrivalName}`), ARRIVAL_ANNOUNCE_DELAY_MS);
    return () => clearTimeout(timer);
    // Said once, for the page the switch arrived on.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const announcement = pending !== undefined ? `Connecting to ${nameOf(pending)}`
    : failed ? `Still on ${nameOf(inUse)}. ${failed.message || `Couldn’t switch to ${nameOf(failed.id)}.`}`
    : arrival;

  // The pressed button goes away with the line, so focus returns to the switch.
  const thenFocusSwitch = (act: () => void) => () => {
    const navigation = root.current?.closest(".sidebar");
    act();
    setTimeout(() => focusPlaceControl(navigation), 0);
  };
  const retry = (target: string) => {
    if (drawer) rememberDrawerAfterSwitch(true);
    // The switch reports its own failure; the line shows it.
    void switcher.request(target || undefined).catch(() => undefined);
  };

  return (
    <>
      <span className="visually-hidden" role="status">{announcement}</span>
      <div aria-hidden={!open || undefined} className="place-status" data-kind={words?.kind} data-open={open || undefined} inert={!open} ref={root}>
        <div className="place-status-inner">
          {words?.kind === "pending" ? (
            <>
              {/* The switch below already turns; the line says what and offers Cancel. */}
              <span className="place-status-copy"><strong>Connecting to {words.name}…</strong></span>
              {state.cancellable ? <button className="place-status-action" onClick={thenFocusSwitch(() => switcher.cancel())} type="button">Cancel</button> : null}
            </>
          ) : words?.kind === "failed" ? (
            <>
              <CircleAlert aria-hidden="true" className="place-status-alert" size={16} />
              <span className="place-status-copy">
                {/* Where the user still is; the shell's own sentence says why and what to check. */}
                <strong>Still on {nameOf(inUse)}</strong>
                <small>{words.message || `Couldn’t switch to ${words.name}.`}</small>
              </span>
              <button aria-label="Dismiss" className="place-status-dismiss" onClick={thenFocusSwitch(() => switcher.dismiss())} type="button"><X size={18} /></button>
              <span className="place-status-actions">
                <button className="place-status-action place-status-retry" onClick={thenFocusSwitch(() => retry(words.target))} type="button">
                  Try again
                </button>
                {onOpenSettings ? (
                  <button className="place-status-link" onClick={() => { switcher.dismiss(); onOpenSettings(); }} type="button">Connection settings</button>
                ) : null}
              </span>
            </>
          ) : null}
        </div>
      </div>
    </>
  );
}
