import { useCallback, useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { DrawerMotion } from "./drawerMotion";
import { takeDrawerAfterSwitch } from "./switchArrival";

type MobileNavigationGesture = {
  captured: boolean;
  /** Touched while the drawer was moving by itself: it waits where it was. */
  caught: boolean;
  pointerId: number;
  progress: number;
  startX: number;
  startY: number;
  startTime: number;
  startingOpen: boolean;
  startProgress: number;
  tracking: boolean;
  /** Where the finger was lately, oldest first: enough to tell a throw from a stop. */
  samples: PointerSample[];
  /** Everything under the finger that could scroll, and where it was when the finger landed. */
  scrollers: ScrollerStart[];
};

type ScrollerStart = { element: Element; top: number; left: number };

type PointerSample = { x: number; time: number };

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
/**
 * A drawer let go without a throw goes where the finger took it once it has travelled this share of
 * its width from where the swipe began. Judging the place instead ("open while 42% shows") sent a
 * drawer dragged halfway closed, held still and let go, back open.
 */
const SETTLE_TRAVEL = 0.25;
/** Pixels per millisecond; a release faster than this decides by its direction alone. */
const SETTLE_VELOCITY = 0.45;
/** The release speed is the distance the finger covered over this last stretch of time. */
const RELEASE_SPEED_SPAN_MS = 100;
/** A finger that last moved longer ago than this was holding still when it lifted. */
const RELEASE_STILL_MS = 80;
/** Drawer widths per second; a touch screen sometimes reports a much faster last movement. */
const MAX_RELEASE_VELOCITY = 12;
/** A touch on the moving drawer longer than this stopped it; a shorter one is a tap on what is there. */
const TAP_MS = 220;

/**
 * Owns ephemeral, touch-driven presentation state for the mobile task drawer.
 *
 * A rightward swipe that starts anywhere on the shell opens the drawer, not only one from the left
 * edge: Android gesture navigation and iOS Safari keep the edge for their own Back, so an edge-only
 * swipe never reaches the page there. Vertical pans stay with the browser through `pan-y` until the
 * drawer takes the swipe; from then on the drawer cancels the browser's scrolling.
 */
export function useMobileNavigation(enabled: boolean) {
  // A computer switch started from the drawer lands on the new computer's list (switchArrival).
  const [open, setOpenState] = useState(() => enabled && takeDrawerAfterSwitch());
  const [dragProgress, setDragProgress] = useState<number>();
  const gestureRef = useRef<MobileNavigationGesture | undefined>(undefined);
  const openRef = useRef(open);
  const motionRef = useRef<DrawerMotion | undefined>(undefined);
  const motion = motionRef.current ??= new DrawerMotion();

  /** Rests the drawer at `next`, moving there from `from` at `velocity` drawer widths per second. */
  const settle = useCallback((next: boolean, from: number, velocity: number) => {
    openRef.current = next;
    motion.go(from, next ? 1 : 0, velocity);
    setOpenState(next);
    setDragProgress(undefined);
  }, [motion]);
  const setOpen = useCallback((next: boolean) => {
    const now = motion.now;
    if (next === openRef.current) return;
    settle(next, now?.progress ?? (openRef.current ? 1 : 0), now?.velocity ?? 0);
  }, [motion, settle]);

  useEffect(() => {
    if (enabled) return;
    gestureRef.current = undefined;
    openRef.current = false;
    motion.stop();
    setDragProgress(undefined);
    setOpenState(false);
  }, [enabled, motion]);

  // One swipe moves either the drawer or Chat, never both. `pan-y` alone does not promise that:
  // Safari can still scroll vertically after a swipe began sideways. So while the drawer holds a
  // swipe, every touchmove the browser still lets us cancel is cancelled. Chrome stops offering
  // that after its own first decision, without scrolling; a scroll it does start ends the drawer's
  // swipe through `pointercancel`. The listener has to be non-passive, which makes the browser
  // wait for the page before it starts a scroll; it returns at once unless the drawer holds a swipe.
  useEffect(() => {
    if (!enabled || typeof window === "undefined" || typeof window.addEventListener !== "function") return undefined;
    const holdTouch = (event: TouchEvent) => {
      if (gestureRef.current?.captured && event.cancelable) event.preventDefault();
    };
    window.addEventListener("touchmove", holdTouch, { capture: true, passive: false });
    return () => window.removeEventListener("touchmove", holdTouch, { capture: true });
  }, [enabled]);

  // The caught drawer is held by its own movement until the finger's place is on the page.
  const dragging = dragProgress !== undefined;
  useLayoutEffect(() => {
    if (dragging) motion.stop();
  }, [dragging, motion]);

  const beginSwipe = (event: ReactPointerEvent<HTMLElement>) => {
    if (!enabled || !isMobileWebViewport()) return;
    if (event.isPrimary === false) return;
    if (event.pointerType === "mouse" && event.buttons !== 1) return;
    const now = motion.now;
    // A drawer on its way can be caught by its visible part.
    const onMovingDrawer = now !== undefined && event.clientX <= now.progress * mobileDrawerWidth(window.innerWidth);
    if (!open && !onMovingDrawer && keepsSidewaysDrag(event.target, event.currentTarget)) return;
    if (gestureRef.current) setDragProgress(undefined);
    if (onMovingDrawer) {
      motion.hold();
      // This touch is about the drawer: the row under it does not start its long press.
      event.stopPropagation?.();
    }
    const progress = onMovingDrawer ? now.progress : open ? 1 : 0;
    gestureRef.current = {
      captured: false,
      caught: onMovingDrawer,
      pointerId: event.pointerId,
      progress,
      startX: event.clientX,
      startY: event.clientY,
      startTime: event.timeStamp,
      startingOpen: open,
      startProgress: progress,
      tracking: true,
      samples: [{ x: event.clientX, time: event.timeStamp }],
      scrollers: scrollersUnder(event.target, event.currentTarget),
    };
  };

  const trackSwipe = (event: ReactPointerEvent<HTMLElement>) => {
    const gesture = gestureRef.current;
    if (!gesture?.tracking || gesture.pointerId !== event.pointerId) return;
    const deltaX = event.clientX - gesture.startX;
    const deltaY = event.clientY - gesture.startY;
    // Firefox starts scrolling a diagonal swipe without a pointercancel and keeps sending moves; a
    // finger that then turns sideways must not take the drawer along with the scrolling Chat.
    if (scrolledSince(gesture.scrollers)) {
      if (gesture.captured) {
        console.info(`drawer_swipe_cancelled reason=browser_scrolling progress=${gesture.progress.toFixed(2)} starting_open=${gesture.startingOpen}`);
        event.currentTarget?.releasePointerCapture?.(event.pointerId);
        gestureRef.current = undefined;
        settle(gesture.startingOpen, gesture.progress, 0);
        return;
      }
      gesture.tracking = false;
      release(gesture);
      return;
    }
    if (Math.abs(deltaY) > MAX_VERTICAL_DRIFT && Math.abs(deltaY) > Math.abs(deltaX)) {
      gesture.tracking = false;
      release(gesture);
      return;
    }
    // A closed drawer only answers a rightward swipe, so leftward swipes keep their own meaning.
    const opening = !gesture.startingOpen && !gesture.caught;
    if (!gesture.captured && (opening ? deltaX : Math.abs(deltaX)) >= CAPTURE_DISTANCE
      && Math.abs(deltaX) > Math.abs(deltaY) * 1.2) {
      event.currentTarget?.setPointerCapture?.(event.pointerId);
      gesture.captured = true;
      if (gesture.caught) {
        // The compositor was ahead of the page when the finger landed; only now its place is known.
        gesture.startProgress = motion.now?.progress ?? gesture.startProgress;
        gesture.startX = event.clientX;
      }
    }
    if (!gesture.captured) return;

    recordSample(gesture.samples, event.clientX, event.timeStamp);
    const drawerWidth = mobileDrawerWidth(window.innerWidth);
    const rawProgress = gesture.startProgress + (event.clientX - gesture.startX) / drawerWidth;
    gesture.progress = resistedProgress(rawProgress);
    setDragProgress(gesture.progress);
  };

  /** A caught drawer whose finger did nothing with it goes on to where it was going. */
  const release = (gesture: MobileNavigationGesture) => {
    if (gesture.caught && !gesture.captured) motion.go(motion.now?.progress ?? gesture.startProgress, openRef.current ? 1 : 0, 0);
    gesture.caught = false;
  };

  const endSwipe = (event: ReactPointerEvent<HTMLElement>) => {
    const gesture = gestureRef.current;
    if (!gesture || gesture.pointerId !== event.pointerId) return;
    if (gesture.captured) {
      event.currentTarget?.releasePointerCapture?.(event.pointerId);
      const progress = Math.min(1, Math.max(0, gesture.progress));
      const releaseVelocity = releaseSpeed(gesture.samples, event.timeStamp);
      // A caught drawer had no resting place to start from, so it goes to the nearer end.
      const byPlace = gesture.caught
        ? progress >= 0.5
        : (Math.abs(progress - (gesture.startingOpen ? 1 : 0)) >= SETTLE_TRAVEL) !== gesture.startingOpen;
      const shouldOpen = releaseVelocity >= SETTLE_VELOCITY
        || (releaseVelocity > -SETTLE_VELOCITY && byPlace);
      const widthsPerSecond = releaseVelocity * 1000 / mobileDrawerWidth(window.innerWidth);
      settle(shouldOpen, gesture.progress, Math.max(-MAX_RELEASE_VELOCITY, Math.min(MAX_RELEASE_VELOCITY, widthsPerSecond)));
    } else {
      if (gesture.caught && event.timeStamp - gesture.startTime > TAP_MS) ignoreNextClick(event.currentTarget);
      release(gesture);
    }
    gestureRef.current = undefined;
  };

  const cancelSwipe = (event: ReactPointerEvent<HTMLElement>) => {
    const gesture = gestureRef.current;
    if (!gesture || gesture.pointerId !== event.pointerId) return;
    if (gesture.captured) {
      // The browser took a swipe the drawer was following; Chat scrolling under a moved drawer
      // shows up here.
      console.info(`drawer_swipe_cancelled reason=pointercancel progress=${gesture.progress.toFixed(2)} starting_open=${gesture.startingOpen}`);
      event.currentTarget?.releasePointerCapture?.(event.pointerId);
      settle(gesture.startingOpen, gesture.progress, 0);
    } else {
      release(gesture);
    }
    gestureRef.current = undefined;
  };

  return {
    active: open || dragging,
    beginSwipe,
    cancelSwipe,
    dragProgress,
    dragging,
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

/**
 * The elements between `target` and the shell, the shell included, that have something to scroll.
 * A swipe during which one of them moves belongs to the browser. A Chat that follows streamed output
 * also moves on its own, so a sideways swipe at that moment is left to the browser too.
 */
function scrollersUnder(target: EventTarget | null, shell: Element): ScrollerStart[] {
  const scrollers: ScrollerStart[] = [];
  for (let element = target as Element | null; element; element = element.parentElement) {
    if (element.scrollHeight > element.clientHeight || element.scrollWidth > element.clientWidth) {
      scrollers.push({ element, top: element.scrollTop, left: element.scrollLeft });
    }
    if (element === shell) break;
  }
  return scrollers;
}

function scrolledSince(scrollers: ScrollerStart[]) {
  return scrollers.some(({ element, left, top }) => Math.abs(element.scrollTop - top) >= 1 || Math.abs(element.scrollLeft - left) >= 1);
}

/** A finger that held the moving drawer did not mean the row it happened to rest on. */
function ignoreNextClick(shell: HTMLElement) {
  const ignore = (event: Event) => { event.stopPropagation(); event.preventDefault(); };
  shell.addEventListener("click", ignore, { capture: true, once: true });
  // A click follows its pointerup at once, so a later one is a new tap.
  setTimeout(() => shell.removeEventListener("click", ignore, { capture: true }), 80);
}

/** Keeps the samples of the last `RELEASE_SPEED_SPAN_MS`, plus the one just before, where the finger was then. */
function recordSample(samples: PointerSample[], x: number, time: number) {
  samples.push({ x, time });
  while (samples.length > 2 && samples[1].time <= time - RELEASE_SPEED_SPAN_MS) samples.shift();
}

/**
 * Pixels per millisecond over the finger's last stretch. A still finger sends no moves, so the slip
 * of a few pixels as it lifts is measured against where it rested, not against the previous move a
 * few milliseconds earlier, which made it read as a throw.
 */
function releaseSpeed(samples: PointerSample[], releasedAt: number) {
  const last = samples[samples.length - 1];
  if (!last || releasedAt - last.time > RELEASE_STILL_MS) return 0;
  const since = samples[0];
  const span = last.time - since.time;
  return span > 0 ? (last.x - since.x) / span : 0;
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
