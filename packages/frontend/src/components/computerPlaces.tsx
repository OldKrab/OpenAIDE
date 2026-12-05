import { Laptop, Monitor, Server, Smartphone } from "lucide-react";
import { computerName, currentComputer, type ComputersSnapshot } from "../services/computers";
import type { BackendConnectionState } from "./appControllerBackendLifecycle";

/**
 * The places the computer switch offers (ADR-0070): this device and the paired or SSH computers,
 * with the order the user last used them in. Presentation only; the shell owns the computers and
 * the switch itself (`ComputerSwitch`).
 */

/** The link to the computer in use, as the switch shows it. */
export type ComputerLink = "connected" | "connecting" | "reconnecting" | "notResponding" | "notConnected";

export const computerLinkWords: Record<ComputerLink, string> = {
  connected: "Connected",
  connecting: "Connecting…",
  reconnecting: "Reconnecting…",
  notResponding: "Not responding",
  notConnected: "Not connected",
};

export function computerLink(state: BackendConnectionState): ComputerLink {
  switch (state.status) {
    case "ready":
      return state.unresponsive ? "notResponding" : "connected";
    case "connecting":
      return "connecting";
    case "reconnecting":
      return "reconnecting";
    case "unavailable":
      return "notConnected";
  }
}

/** A place to work on. The empty id is this device, as the shell's switch request names it. */
export type Place = { id: string; label: string; kind: "here" | "computer" | "ssh" };

/**
 * This device, then the other computers in the order they were added. A phone that cannot run its
 * own workspace is left out unless it is in use: Settings sets it up instead.
 */
export function placesOf(snapshot: ComputersSnapshot): Place[] {
  const inUse = currentComputer(snapshot);
  const offersHere = !inUse || snapshot.thisDeviceReady !== false;
  return [
    ...(offersHere ? [{ id: "", label: snapshot.device === "phone" ? "This phone" : "This computer", kind: "here" as const }] : []),
    ...snapshot.computers.map((computer) => ({ id: computer.id, label: computerName(computer), kind: computer.ssh ? "ssh" as const : "computer" as const })),
  ];
}

/** The place in use: its id, or the empty id for this device. */
export function placeInUse(snapshot: ComputersSnapshot) {
  return currentComputer(snapshot)?.id ?? "";
}

/** This device in the middle of a sentence; computers keep their own names. */
export function placeInSentence(snapshot: ComputersSnapshot, id: string) {
  if (id === "") return snapshot.device === "phone" ? "this phone" : "this computer";
  return placesOf(snapshot).find((place) => place.id === id)?.label ?? "the computer";
}

const PLACE_HISTORY_KEY = "openaide.placeHistory";
const PLACE_HISTORY_LIMIT = 8;

/**
 * Places this device used, most recent first, kept in device storage. The switch notes the place
 * in use whenever it renders, so a switch from Settings or a shell command counts the same as one
 * from the switch, and nothing has to be written before the shell replaces the page.
 * TODO: move this order into ComputersSnapshot. The shell owns the computers and their use, so it
 * could keep the order for every page and Settings, and the order would survive cleared web storage.
 */
export function placeHistory(): string[] {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(PLACE_HISTORY_KEY) ?? "[]");
    return Array.isArray(stored) ? stored.filter((id): id is string => typeof id === "string") : [];
  } catch {
    return [];
  }
}

export function notePlaceInUse(id: string) {
  const history = placeHistory();
  if (history[0] === id) return;
  try {
    localStorage.setItem(PLACE_HISTORY_KEY, JSON.stringify([id, ...history.filter((other) => other !== id)].slice(0, PLACE_HISTORY_LIMIT)));
  } catch {
    // Presentation only: without storage the order falls back to the order the computers were added.
  }
}

function byRecency(places: Place[]) {
  const history = placeHistory();
  const recency = (place: Place) => {
    const at = history.indexOf(place.id);
    return at < 0 ? history.length : at;
  };
  return [...places].sort((a, b) => recency(a) - recency(b));
}

/**
 * The phone's order: the place in use, then the other computers, the most recently used first,
 * then this phone. Going back to the computer the user came from is the row under the one in use;
 * a phone mostly drives a computer and rarely runs Tasks itself.
 */
export function phonePlaceOrder(places: Place[], inUse: string): Place[] {
  const others = places.filter((place) => place.id !== inUse);
  return [
    ...places.filter((place) => place.id === inUse),
    ...byRecency(others.filter((place) => place.kind !== "here")),
    ...others.filter((place) => place.kind === "here"),
  ];
}

/** The desktop's order: the places other than the one in use, the most recently used first. */
export function desktopPlaceOrder(places: Place[], inUse: string): Place[] {
  return byRecency(places.filter((place) => place.id !== inUse));
}

/** This device is a phone or a laptop; computers are monitors, and SSH computers servers. */
export function PlaceIcon({ device, kind, size = 16 }: { device: ComputersSnapshot["device"]; kind: Place["kind"]; size?: number }) {
  if (kind === "here") return device === "phone" ? <Smartphone aria-hidden="true" size={size} /> : <Laptop aria-hidden="true" size={size} />;
  if (kind === "ssh") return <Server aria-hidden="true" size={size} />;
  return <Monitor aria-hidden="true" size={size} />;
}
