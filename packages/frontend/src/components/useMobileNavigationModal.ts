import { useEffect, useRef, type KeyboardEvent as ReactKeyboardEvent, type RefObject } from "react";
import { mobileNavigationFocusableElements } from "./useMobileNavigation";

/**
 * Makes the phone's open navigation drawer modal: Escape closes it, the page behind it is inert
 * and hidden from assistive technology, focus starts in the drawer, and Tab stays inside it. A
 * dialog opened from the drawer, such as the Computers sheet, keeps its own Escape and focus.
 *
 * Returns the Tab trap for the shell element that holds the drawer.
 */
export function useMobileNavigationModal(open: boolean, close: () => void, mainSurfaceRef: RefObject<HTMLElement | null>) {
  const closeRef = useRef(close);
  closeRef.current = close;

  useEffect(() => {
    if (!open) return undefined;
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape" && !insideOpenDialog(event.target)) closeRef.current();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open]);

  useEffect(() => {
    const mainSurface = mainSurfaceRef.current;
    if (!mainSurface) return undefined;
    if (!open) {
      mainSurface.removeAttribute("aria-hidden");
      mainSurface.removeAttribute("inert");
      return undefined;
    }
    mainSurface.setAttribute("inert", "");
    mainSurface.setAttribute("aria-hidden", "true");
    const shell = mainSurface.closest<HTMLElement>(".web-workbench-shell");
    // Arriving from a computer switch, focus rests on the drawer itself: a control focused on a
    // fresh page draws a focus ring the user did not ask for. Otherwise the drawer covers the top
    // bar, so focus starts on the drawer's first control.
    const arrivedOn = shell?.querySelector<HTMLElement>(".sidebar[data-arrived]");
    if (arrivedOn) arrivedOn.focus();
    else (shell ? mobileNavigationFocusableElements(shell)[0] : undefined)?.focus();
    return () => {
      mainSurface.removeAttribute("aria-hidden");
      mainSurface.removeAttribute("inert");
    };
  }, [mainSurfaceRef, open]);

  return (event: ReactKeyboardEvent<HTMLElement>) => {
    if (!open || event.key !== "Tab" || insideOpenDialog(event.target)) return;
    const focusable = mobileNavigationFocusableElements(event.currentTarget);
    if (focusable.length === 0) return;
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    const active = document.activeElement;
    if (event.shiftKey && active === first) {
      event.preventDefault();
      last.focus();
      return;
    }
    if (!event.shiftKey && active === last) {
      event.preventDefault();
      first.focus();
    }
  };
}

/** A modal dialog opened from the drawer handles its own keys; the browser keeps focus inside it. */
function insideOpenDialog(target: EventTarget | null) {
  return target instanceof Element && target.closest("dialog[open]") !== null;
}
