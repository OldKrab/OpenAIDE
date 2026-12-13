import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";

/**
 * Motion of the voice parts of the Composer: rows that grow in and shrink out so what is below
 * travels instead of jumping, a mic button that slides in from zero width, and fades for the
 * recording strip. Reduced motion turns every one into a short fade.
 */

const GROW_EASE = "cubic-bezier(0.2, 0, 0, 1)";

export type VoiceMotion = {
  enter?: (element: HTMLElement) => Animation | undefined;
  exit?: (element: HTMLElement) => Animation | undefined;
  /** Runs once the exit finished and the element is gone. */
  removed?: () => void;
};

function animatable(element: HTMLElement) {
  return typeof element.animate === "function";
}

function reduceMotion() {
  return typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

export function fade(element: HTMLElement, to: 0 | 1, duration: number) {
  if (!animatable(element)) return undefined;
  return element.animate(
    [{ opacity: to === 1 ? 0 : Number(getComputedStyle(element).opacity) }, { opacity: to }],
    { duration, easing: "ease-out", fill: to === 1 ? "none" : "forwards" },
  );
}

/**
 * The height a grow or shrink aims at. Where the browser can animate to `auto` (the rows opt in
 * with `interpolate-size`), the target follows content that changes mid-animation, such as a
 * notice arriving while a tile still grows; elsewhere it is the height measured at the start.
 */
function naturalHeight(element: HTMLElement) {
  const interpolates = typeof CSS !== "undefined" && typeof CSS.supports === "function"
    && CSS.supports("interpolate-size", "allow-keywords");
  return interpolates ? "auto" : `${element.offsetHeight}px`;
}

function clipWhileRunning(element: HTMLElement, animation: Animation) {
  element.style.overflow = "hidden";
  const clear = () => { element.style.overflow = ""; };
  animation.addEventListener("finish", clear);
  animation.addEventListener("cancel", clear);
  return animation;
}

/**
 * Grows a row from nothing while it fades in. The grid gap above a first row appears at once,
 * so `gapHost` (the next row) starts pulled up by the gap and travels down with the growth.
 */
export function growIn(element: HTMLElement, gap = 0, gapHost?: Element | null) {
  if (!animatable(element)) return undefined;
  if (reduceMotion()) return fade(element, 1, 120);
  const timing = { duration: 200, easing: GROW_EASE };
  if (gap && gapHost instanceof HTMLElement) gapHost.animate([{ marginTop: `${-gap}px` }, { marginTop: "0px" }], timing);
  return clipWhileRunning(element, element.animate([{ height: "0px", opacity: 0 }, { height: naturalHeight(element), opacity: 1 }], timing));
}

/** The reverse of {@link growIn}; it holds its end until the row is removed. */
export function shrinkOut(element: HTMLElement, gap = 0, gapHost?: Element | null) {
  if (!animatable(element)) return undefined;
  if (reduceMotion()) return fade(element, 0, 120);
  element.style.overflow = "hidden";
  const timing = { duration: 160, easing: "ease-out", fill: "forwards" as const };
  if (gap && gapHost instanceof HTMLElement) gapHost.animate([{ marginTop: "0px" }, { marginTop: `${-gap}px` }], timing);
  return element.animate([{ height: naturalHeight(element), opacity: 1 }, { height: "0px", opacity: 0 }], timing);
}

/** Drops the gap compensation {@link shrinkOut} held on the next row. */
export function releaseGapHost(gapHost?: Element | null) {
  if (!(gapHost instanceof HTMLElement) || typeof gapHost.getAnimations !== "function") return;
  gapHost.getAnimations()
    .filter((animation) => !(animation instanceof CSSTransition) && !(animation instanceof CSSAnimation))
    .forEach((animation) => animation.cancel());
}

/** The row gap of the grid the element sits in. */
export function rowGapOf(element: HTMLElement) {
  const grid = element.parentElement;
  return grid ? parseFloat(getComputedStyle(grid).rowGap) || 0 : 0;
}

function actionsGap(element: HTMLElement) {
  const row = element.closest(".composer-actions");
  return row ? parseFloat(getComputedStyle(row).columnGap) || 0 : 0;
}

/** A button that slides in from zero width, so its neighbours travel instead of jumping. */
export function widthIn(element: HTMLElement) {
  if (!animatable(element)) return undefined;
  if (reduceMotion()) return fade(element, 1, 120);
  const width = element.offsetWidth;
  const gap = actionsGap(element);
  return clipWhileRunning(element, element.animate(
    [
      { width: "0px", minWidth: "0px", marginLeft: `${-gap}px`, opacity: 0, scale: 0.85 },
      { width: `${width}px`, minWidth: `${width}px`, marginLeft: "0px", opacity: 1, scale: 1 },
    ],
    { duration: 200, easing: GROW_EASE },
  ));
}

export function widthOut(element: HTMLElement) {
  if (!animatable(element)) return undefined;
  if (reduceMotion()) return fade(element, 0, 120);
  const width = element.offsetWidth;
  const gap = actionsGap(element);
  element.style.overflow = "hidden";
  return element.animate(
    [
      { width: `${width}px`, minWidth: `${width}px`, marginLeft: "0px", opacity: 1, scale: 1 },
      { width: "0px", minWidth: "0px", marginLeft: `${-gap}px`, opacity: 0, scale: 0.85 },
    ],
    { duration: 140, easing: "ease-out", fill: "forwards" },
  );
}

/**
 * Turns true one frame after mount, so what is present on the first render appears without
 * an entrance. Without animation frames (a non-DOM renderer) it turns true once mounted.
 */
function useSettledAfterFirstFrame() {
  const settled = useRef(false);
  useEffect(() => {
    if (typeof requestAnimationFrame !== "function") {
      settled.current = true;
      return;
    }
    const frame = requestAnimationFrame(() => { settled.current = true; });
    return () => cancelAnimationFrame(frame);
  }, []);
  return settled;
}

/**
 * Keeps the last value on screen while its exit runs, and plays the entrance when a value
 * arrives after the first frame. An exit ends on its animation's own finish; without an
 * animation (no Web Animations, as in tests) the value leaves at once.
 */
export function useVoicePresence<T>(value: T | undefined, motion: VoiceMotion) {
  const [kept, setKept] = useState<T | undefined>(value);
  if (value !== undefined && value !== kept) setKept(value);
  const leaving = value === undefined && kept !== undefined;
  const elementRef = useRef<HTMLElement | null>(null);
  const exitRef = useRef<Animation | undefined>(undefined);
  // The first render stays still: a Composer that opens with a voice message shows it.
  const settled = useSettledAfterFirstFrame();
  const motionRef = useRef(motion);
  motionRef.current = motion;
  const ref = useCallback((element: HTMLElement | null) => {
    elementRef.current = element;
    if (element && settled.current) motionRef.current.enter?.(element);
  }, []);
  useLayoutEffect(() => {
    if (!leaving) {
      // Back before the exit finished: drop the exit and stay.
      exitRef.current?.cancel();
      exitRef.current = undefined;
      return;
    }
    const finish = () => {
      setKept(undefined);
      motionRef.current.removed?.();
    };
    const element = elementRef.current;
    const animation = element ? motionRef.current.exit?.(element) : undefined;
    if (!animation) {
      finish();
      return;
    }
    exitRef.current = animation;
    animation.onfinish = () => {
      if (exitRef.current === animation) finish();
    };
  }, [leaving]);
  return { value: leaving ? kept : value ?? kept, leaving, ref };
}

/** One entry of {@link useVoicePresenceList}: live, or kept while its exit runs. */
export type PresentEntry<T> = { key: string; item: T; leaving: boolean; entering: boolean };

type PresenceSlot = { key: string; leaving: boolean; entering: boolean };

/**
 * {@link useVoicePresence} for a list: a removed item stays at its place, marked `leaving`,
 * until `exited` is called for it; an item added after the first frame is marked `entering`.
 */
export function useVoicePresenceList<T>(items: readonly T[], keyOf: (item: T) => string) {
  const keys = items.map(keyOf);
  const [slots, setSlots] = useState<PresenceSlot[]>(() => keys.map((key) => ({ key, leaving: false, entering: false })));
  // The last item of every shown key, so a leaving entry keeps rendering what it showed.
  const lastItems = useRef(new Map<string, T>());
  items.forEach((item, index) => lastItems.current.set(keys[index], item));
  const settled = useSettledAfterFirstFrame();
  const merged = mergePresence(slots, keys, settled.current);
  if (!samePresence(merged, slots)) setSlots(merged);
  const exited = useCallback((key: string) => {
    setSlots((current) => current.filter((slot) => !(slot.key === key && slot.leaving)));
  }, []);
  useEffect(() => {
    for (const key of lastItems.current.keys()) {
      if (!merged.some((slot) => slot.key === key)) lastItems.current.delete(key);
    }
  });
  const entries: PresentEntry<T>[] = merged.flatMap((slot) => {
    const item = lastItems.current.get(slot.key);
    return item === undefined ? [] : [{ ...slot, item }];
  });
  return { entries, exited };
}

/** The shown slots after `keys` changed: new keys at their place, removed ones kept as leaving. */
export function mergePresence(shown: readonly PresenceSlot[], keys: readonly string[], settled: boolean) {
  const live = new Map(keys.map((key, index) => [key, index]));
  const result: PresenceSlot[] = [];
  const placed = new Set<string>();
  let cursor = 0;
  const placeUpTo = (end: number) => {
    for (; cursor < end; cursor += 1) {
      const key = keys[cursor];
      if (placed.has(key)) continue;
      const previous = shown.find((slot) => slot.key === key);
      result.push({ key, leaving: false, entering: previous ? previous.entering : settled });
      placed.add(key);
    }
  };
  for (const slot of shown) {
    const index = live.get(slot.key);
    if (index === undefined) {
      result.push(slot.leaving ? slot : { ...slot, leaving: true });
      continue;
    }
    placeUpTo(index);
    if (!placed.has(slot.key)) {
      result.push({ key: slot.key, leaving: false, entering: slot.entering });
      placed.add(slot.key);
    }
    cursor = Math.max(cursor, index + 1);
  }
  placeUpTo(keys.length);
  return result;
}

function samePresence(left: readonly PresenceSlot[], right: readonly PresenceSlot[]) {
  return left.length === right.length && left.every((slot, index) => {
    const other = right[index];
    return slot.key === other.key && slot.leaving === other.leaving && slot.entering === other.entering;
  });
}
