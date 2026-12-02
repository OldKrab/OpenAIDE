import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";

type MobileNavigationGesture = {
  captured: boolean;
  pointerId: number;
  progress: number;
  startX: number;
  startY: number;
  startingOpen: boolean;
  tracking: boolean;
  velocityX: number;
  previousX: number;
  previousTime: number;
};

/**
 * Marks a full-screen page that has no navigation button. A swipe that starts on it does not open
 * the drawer: the page's own Back would then close the page behind the open drawer.
 */
const NO_NAVIGATION_SWIPE = "[data-no-navigation-swipe]";
/**
 * Places where a sideways drag already means something else, so it never opens the closed drawer:
 * opt-out pages, popups and dialogs drawn over the shell, and fields where a drag moves the caret.
 */
const KEEPS_SIDEWAYS_DRAG = [
  NO_NAVIGATION_SWIPE,
  "dialog",
  "[role='dialog']",
  "[aria-modal='true']",
  "input",
  "textarea",
  "select",
  "[contenteditable]:not([contenteditable='false'])",
].join(", ");
const CAPTURE_DISTANCE = 8;
const MAX_VERTICAL_DRIFT = 42;
const SETTLE_PROGRESS = 0.42;
const SETTLE_VELOCITY = 0.45;

/**
 * Owns ephemeral, touch-driven presentation state for the mobile task drawer.
 *
 * A rightward swipe that starts anywhere on the shell opens the drawer, not only one from the left
 * edge: Android gesture navigation and iOS Safari keep the edge for their own Back, so an edge-only
 * swipe never reaches the page there. Vertical pans stay with the browser through `pan-y`.
 */
export function useMobileNavigation(enabled: boolean) {
  const [open, setOpen] = useState(false);
  const [dragProgress, setDragProgress] = useState<number>();
  const gestureRef = useRef<MobileNavigationGesture | undefined>(undefined);

  useEffect(() => {
    if (enabled) return;
    gestureRef.current = undefined;
    setDragProgress(undefined);
    setOpen(false);
  }, [enabled]);

  const beginSwipe = (event: ReactPointerEvent<HTMLElement>) => {
    if (!enabled || !isMobileWebViewport()) return;
    if (event.isPrimary === false) return;
    if (event.pointerType === "mouse" && event.buttons !== 1) return;
    if (!open && keepsSidewaysDrag(event.target, event.currentTarget)) return;
    if (gestureRef.current) setDragProgress(undefined);
    gestureRef.current = {
      captured: false,
      pointerId: event.pointerId,
      progress: open ? 1 : 0,
      startX: event.clientX,
      startY: event.clientY,
      startingOpen: open,
      tracking: true,
      velocityX: 0,
      previousX: event.clientX,
      previousTime: event.timeStamp,
    };
  };

  const trackSwipe = (event: ReactPointerEvent<HTMLElement>) => {
    const gesture = gestureRef.current;
    if (!gesture?.tracking || gesture.pointerId !== event.pointerId) return;
    const deltaX = event.clientX - gesture.startX;
    const deltaY = event.clientY - gesture.startY;
    if (Math.abs(deltaY) > MAX_VERTICAL_DRIFT && Math.abs(deltaY) > Math.abs(deltaX)) {
      gesture.tracking = false;
      return;
    }
    // A closed drawer only answers a rightward swipe, so leftward swipes keep their own meaning.
    const opening = !gesture.startingOpen;
    if (!gesture.captured && (opening ? deltaX : Math.abs(deltaX)) >= CAPTURE_DISTANCE
      && Math.abs(deltaX) > Math.abs(deltaY) * 1.2) {
      event.currentTarget?.setPointerCapture?.(event.pointerId);
      gesture.captured = true;
    }
    if (!gesture.captured) return;

    const elapsed = event.timeStamp - gesture.previousTime;
    if (elapsed > 0) gesture.velocityX = (event.clientX - gesture.previousX) / elapsed;
    gesture.previousX = event.clientX;
    gesture.previousTime = event.timeStamp;
    const drawerWidth = mobileDrawerWidth(window.innerWidth);
    const rawProgress = (gesture.startingOpen ? 1 : 0) + deltaX / drawerWidth;
    gesture.progress = resistedProgress(rawProgress);
    setDragProgress(gesture.progress);
  };

  const endSwipe = (event: ReactPointerEvent<HTMLElement>) => {
    const gesture = gestureRef.current;
    if (!gesture || gesture.pointerId !== event.pointerId) return;
    if (gesture.captured) {
      event.currentTarget?.releasePointerCapture?.(event.pointerId);
      const progress = Math.min(1, Math.max(0, gesture.progress));
      const releaseVelocity = event.timeStamp - gesture.previousTime <= 80 ? gesture.velocityX : 0;
      const shouldOpen = releaseVelocity >= SETTLE_VELOCITY
        || (releaseVelocity > -SETTLE_VELOCITY && progress >= SETTLE_PROGRESS);
      setOpen(shouldOpen);
      setDragProgress(undefined);
    }
    gestureRef.current = undefined;
  };

  const cancelSwipe = (event: ReactPointerEvent<HTMLElement>) => {
    const gesture = gestureRef.current;
    if (!gesture || gesture.pointerId !== event.pointerId) return;
    if (gesture.captured) event.currentTarget?.releasePointerCapture?.(event.pointerId);
    setOpen(gesture.startingOpen);
    setDragProgress(undefined);
    gestureRef.current = undefined;
  };

  return {
    active: open || dragProgress !== undefined,
    beginSwipe,
    cancelSwipe,
    dragProgress,
    dragging: dragProgress !== undefined,
    endSwipe,
    open,
    setOpen,
    trackSwipe,
  };
}

/**
 * True when a swipe that starts on `target` belongs to something inside the shell: a surface from
 * `KEEPS_SIDEWAYS_DRAG`, an element that turns off browser touch handling to run its own drag
 * (`touch-action: none`, such as reorder grips), or content scrolled sideways, which a rightward
 * swipe scrolls back first.
 */
function keepsSidewaysDrag(target: EventTarget | null, shell: Element) {
  const start = target as Element | null;
  if (start?.closest?.(KEEPS_SIDEWAYS_DRAG)) return true;
  for (let element = start; element && element !== shell; element = element.parentElement) {
    if (element.scrollLeft > 0) return true;
    const style = element.ownerDocument?.defaultView?.getComputedStyle(element);
    if (style?.touchAction === "none") return true;
  }
  return false;
}

function resistedProgress(progress: number) {
  if (progress < 0) return -Math.min(0.025, Math.abs(progress) * 0.08);
  if (progress > 1) return 1 + Math.min(0.025, (progress - 1) * 0.08);
  return progress;
}

/** The drawer's rendered width; mirrors the `.sidebar` width rule in part-11.css. */
export function mobileDrawerWidth(viewportWidth: number) {
  return Math.max(1, Math.min(360, viewportWidth - 56));
}

/** True at phone widths, where navigation becomes a drawer. */
export function isMobileWebViewport() {
  if (typeof window === "undefined") return false;
  if (typeof window.matchMedia === "function") return window.matchMedia("(max-width: 760px)").matches;
  return window.innerWidth <= 760;
}

/** Visible, enabled controls of the mobile navigation drawer, in focus order. */
export function mobileNavigationFocusableElements(root: HTMLElement) {
  return Array.from(
    root.querySelectorAll<HTMLElement>(
      ".sidebar button:not(:disabled), .sidebar input:not(:disabled)",
    ),
  ).filter((element) => element.offsetParent !== null);
}
