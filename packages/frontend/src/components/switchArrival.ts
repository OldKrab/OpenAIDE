import { useEffect, useState } from "react";

/**
 * A switch started from the phone's drawer lands on the new computer's list. The shell replaces the
 * page to switch (ADR-0070), so the request to open the drawer again crosses that reload in session
 * storage, and the new page reads it once when its drawer state is created.
 */

const ARRIVAL_DRAWER_KEY = "openaide.drawerAfterSwitch";
/** A request older than this belongs to a switch that never took effect on this page's tab. */
const ARRIVAL_REQUEST_MAX_AGE_MS = 30_000;
/** How long the arriving rows settle in, however long the App Server takes to list them. */
const ARRIVAL_SETTLE_MS = 1500;

let arrivedAt = 0;

/**
 * Asks the next page to open the drawer, or withdraws that. Written before the shell is asked,
 * because a shell may replace the page before its answer arrives; any other ending withdraws it.
 */
export function rememberDrawerAfterSwitch(remember: boolean) {
  try {
    if (remember) sessionStorage.setItem(ARRIVAL_DRAWER_KEY, String(Date.now()));
    else sessionStorage.removeItem(ARRIVAL_DRAWER_KEY);
  } catch {
    // Presentation only: without storage the new page opens with the drawer closed.
  }
}

/**
 * True once, on the first page after a switch from the drawer: it consumes the request, so the
 * drawer state calls it only when it is first created.
 */
export function takeDrawerAfterSwitch(): boolean {
  try {
    const stored = Number(sessionStorage.getItem(ARRIVAL_DRAWER_KEY));
    sessionStorage.removeItem(ARRIVAL_DRAWER_KEY);
    const arrived = stored > 0 && Date.now() - stored < ARRIVAL_REQUEST_MAX_AGE_MS;
    if (arrived) {
      arrivedAt = performance.now();
      console.info("computer_switch_drawer_restored");
    }
    return arrived;
  } catch {
    return false;
  }
}

/** True for the first moments of a page the drawer opened on after a switch. */
export function useArrivedFromSwitch() {
  const [arrived, setArrived] = useState(() => arrivedAt > 0 && performance.now() - arrivedAt < ARRIVAL_SETTLE_MS);
  useEffect(() => {
    if (!arrived) return undefined;
    const timer = setTimeout(() => setArrived(false), Math.max(0, ARRIVAL_SETTLE_MS - (performance.now() - arrivedAt)));
    return () => clearTimeout(timer);
  }, [arrived]);
  return arrived;
}
