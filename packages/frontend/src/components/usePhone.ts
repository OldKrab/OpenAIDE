import { useSyncExternalStore } from "react";

const QUERY = "(max-width: 760px)";

/** The phone layout of the web shell; false while rendering without a window. */
export function usePhone() {
  return useSyncExternalStore(subscribe, isPhone, () => false);
}

function subscribe(changed: () => void) {
  if (typeof window === "undefined" || !window.matchMedia) return () => {};
  const media = window.matchMedia(QUERY);
  media.addEventListener?.("change", changed);
  return () => media.removeEventListener?.("change", changed);
}

function isPhone() {
  return typeof document !== "undefined" && document.body?.dataset.shell === "web" && Boolean(window.matchMedia?.(QUERY).matches);
}
