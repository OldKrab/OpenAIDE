import { Component, type ReactNode, type RefObject } from "react";
import type { NavigationGroupState, NavigationRowState } from "../state/store";
import { reducedMotion } from "./composerMotion";
import { SLIDE_EASING, SLIDE_MS } from "./heightSlide";

/** The reduced-motion fade `growIn` also uses. */
const REDUCED_FADE_MS = 120;
/** A restrained lift while a group or row passes over others; it settles before the move ends. */
const LIFT_SHADOW = "0 6px 18px rgb(0 0 0 / 0.22)";
const NO_SHADOW = "0 0 0 rgb(0 0 0 / 0)";
const GROUPS = ":scope > section[data-project-id]";
/** Rows a group shows; a row folding out sits in a wrapper and is not one of them. */
const ROWS = ":is(.project-task-group-rows-inner, .project-task-group-live) > .task-row";

/** One identity per row, for React keys, the row arrival and exit motion, and the Project motion. */
export function navigationRowKey(row: NavigationRowState, nativeSessionAgentId: string) {
  return row.kind === "task"
    ? `task:${row.task.task_id}`
    : `session:${row.session.agent_id ?? nativeSessionAgentId}:${row.session.session_id}`;
}

type ProjectGroupMotionProps = {
  children: ReactNode;
  /** App Server's groups in its order; the motion reads them only to tell when to measure. */
  groups: readonly NavigationGroupState[];
  /** The `.task-list` whose direct `section[data-project-id]` children are the groups. */
  list: RefObject<HTMLElement | null>;
  nativeSessionAgentId: string;
  /** Another view (the Archive) replaces the groups rather than moving them, so it never slides. */
  view: string;
};

type GroupSnapshot = {
  list: HTMLElement;
  /** Project ids top to bottom. */
  order: string[];
  /** Group tops in the list's scrolled content, as seen: a slide in flight included. */
  tops: Map<string, number>;
  /** Per group, each row's top relative to its group, as seen. */
  rows: Map<string, Map<string, number>>;
  /** Groups whose rows changed. When two groups trade places, these are the ones that moved. */
  changed: ReadonlySet<string>;
};

/**
 * Slides each Project group from where it was to where App Server's next Navigation frame puts it
 * (FLIP), and each row that changed place inside its group likewise. It runs only when the group
 * order or a group's rows change; it renders its children unchanged and decides nothing about
 * order or membership. Rows arriving and leaving animate in their group (`useRowArrivalMotion`,
 * `useRowPresence`) before this measures, so the slide starts from the layout where arrivals have
 * no height and exits full height, and every movement shares `SLIDE_MS` and `SLIDE_EASING` to stay
 * in step. A class, because `getSnapshotBeforeUpdate` is React's one read of the DOM between
 * rendering a frame and committing it.
 *
 * The list's scroll anchoring is off from the measurement until the slides settle: the browser
 * would otherwise move the scroll position after the commit to follow an anchor inside a group that
 * moved (to the top, when the user had scrolled to it), so every slide would start from a place the
 * user never saw.
 */
export class ProjectGroupMotion extends Component<ProjectGroupMotionProps> {
  getSnapshotBeforeUpdate(previous: ProjectGroupMotionProps): GroupSnapshot | null {
    const { groups, list, nativeSessionAgentId, view } = this.props;
    if (previous.groups === groups || previous.view !== view || !list.current) return null;
    const before = groupRowKeys(previous.groups, nativeSessionAgentId);
    const after = groupRowKeys(groups, nativeSessionAgentId);
    if (layoutSignature(before) === layoutSignature(after)) return null;
    const changed = new Set([...after].filter(([id, keys]) => before.has(id) && before.get(id) !== keys).map(([id]) => id));
    holdScrollAnchor(list.current);
    return measure(list.current, changed);
  }

  componentDidUpdate(_previous: ProjectGroupMotionProps, _state: unknown, snapshot: GroupSnapshot | null) {
    if (!snapshot) return;
    const settled = () => releaseScrollAnchor(snapshot.list);
    if (snapshot.list.isConnected) play(snapshot, settled);
    else settled();
  }

  render() {
    return this.props.children;
  }
}

function groupRowKeys(groups: readonly NavigationGroupState[], nativeSessionAgentId: string) {
  return new Map(groups.map((group) => [
    group.projectId,
    group.rows.map((row) => navigationRowKey(row, nativeSessionAgentId)).join("\u0001"),
  ]));
}

function layoutSignature(rows: Map<string, string>) {
  return [...rows].map(([id, keys]) => `${id}\u0002${keys}`).join("\u0000");
}

function groupsOf(list: HTMLElement) {
  return [...list.querySelectorAll<HTMLElement>(GROUPS)];
}

function rowsOf(section: HTMLElement) {
  return [...section.querySelectorAll<HTMLElement>(ROWS)];
}

/** The row's identity from the attributes the row components set; the same as `navigationRowKey`. */
function rowIdentity(row: HTMLElement) {
  const { agentId, sessionId, taskId } = row.dataset;
  if (taskId) return `task:${taskId}`;
  return sessionId ? `session:${agentId ?? ""}:${sessionId}` : undefined;
}

/** Where the list's scrolled content starts on screen, so a scroll or a drawer sliding is no move. */
function contentOrigin(list: HTMLElement) {
  return list.getBoundingClientRect().top - list.scrollTop;
}

function measure(list: HTMLElement, changed: ReadonlySet<string>): GroupSnapshot {
  const origin = contentOrigin(list);
  const order: string[] = [];
  const tops = new Map<string, number>();
  const rows = new Map<string, Map<string, number>>();
  for (const section of groupsOf(list)) {
    const id = section.dataset.projectId!;
    const top = section.getBoundingClientRect().top;
    order.push(id);
    tops.set(id, top - origin);
    const offsets = new Map<string, number>();
    for (const row of rowsOf(section)) {
      const key = rowIdentity(row);
      if (key) offsets.set(key, row.getBoundingClientRect().top - top);
    }
    rows.set(id, offsets);
  }
  return { list, order, tops, rows, changed };
}

/** Motions in flight per list; its scroll anchoring returns when the last one settles. */
const anchorHolds = new WeakMap<HTMLElement, number>();

function holdScrollAnchor(list: HTMLElement) {
  anchorHolds.set(list, (anchorHolds.get(list) ?? 0) + 1);
  list.style.overflowAnchor = "none";
}

function releaseScrollAnchor(list: HTMLElement) {
  const holds = (anchorHolds.get(list) ?? 1) - 1;
  if (holds > 0) {
    anchorHolds.set(list, holds);
    return;
  }
  anchorHolds.delete(list);
  list.style.overflowAnchor = "";
}

/** This module's slides in flight, so the next frame restarts them from where they are seen. */
const slides = new WeakMap<HTMLElement, Animation>();

type Lift = { background: string; radius: string };

function release(element: HTMLElement) {
  const animation = slides.get(element);
  if (!animation) return;
  slides.delete(element);
  animation.cancel();
  clearLift(element);
}

function clearLift(element: HTMLElement) {
  element.style.position = "";
  element.style.zIndex = "";
  element.style.backgroundColor = "";
  element.style.backgroundImage = "";
  element.style.borderRadius = "";
}

/** Plays the difference between the snapshot and the committed layout; `settled` runs once it ends. */
function play(snapshot: GroupSnapshot, settled: () => void) {
  const { list } = snapshot;
  const sections = groupsOf(list);
  // Measure the new layout without the transforms of slides still in flight.
  for (const section of sections) {
    release(section);
    for (const row of rowsOf(section)) release(row);
  }
  const kept = sections.filter((section) => snapshot.tops.has(section.dataset.projectId!));
  const movers = movedGroups(kept, snapshot);
  if (reducedMotion()) {
    // No travel: a group that changed place only fades in where it now is.
    for (const section of movers) section.animate([{ opacity: 0 }, { opacity: 1 }], { duration: REDUCED_FADE_MS, easing: "ease-out" });
    settled();
    return;
  }
  const origin = contentOrigin(list);
  const background = sidebarBackground(list);
  const moves: { element: HTMLElement; dy: number; lift?: Lift }[] = [];
  for (const section of kept) {
    const id = section.dataset.projectId!;
    const top = section.getBoundingClientRect().top;
    const dy = snapshot.tops.get(id)! - (top - origin);
    if (Math.abs(dy) >= 0.5) moves.push({ element: section, dy, lift: movers.has(section) ? { background, radius: "8px" } : undefined });
    const before = snapshot.rows.get(id)!;
    for (const row of rowsOf(section)) {
      const old = before.get(rowIdentity(row) ?? "");
      if (old === undefined) continue;
      const rowDy = old - (row.getBoundingClientRect().top - top);
      // A row moving up passes over the one moving down.
      if (Math.abs(rowDy) >= 0.5) moves.push({ element: row, dy: rowDy, lift: rowDy > 0 ? { background, radius: "" } : undefined });
    }
  }
  // Every measurement is done before the first transform is written, so none reads a moved box.
  let pending = moves.length;
  const settledOne = () => { pending -= 1; if (pending === 0) settled(); };
  for (const { element, dy, lift } of moves) slide(element, dy, settledOne, lift);
  if (moves.length === 0) settled();
}

/**
 * Slides `element` from `dy` away back to its place. A lifted element passes over its neighbours
 * on the sidebar's own background, with a shadow that rises and settles.
 */
function slide(element: HTMLElement, dy: number, settled: () => void, lift?: Lift) {
  if (lift) {
    const own = getComputedStyle(element).backgroundColor;
    element.style.position = "relative";
    element.style.zIndex = "1";
    element.style.backgroundColor = lift.background;
    // A selected row keeps its tint over the opaque background.
    if (own && own !== "rgba(0, 0, 0, 0)") element.style.backgroundImage = `linear-gradient(${own}, ${own})`;
    element.style.borderRadius = lift.radius;
  }
  const keyframes: Keyframe[] = lift
    ? [
      { transform: `translateY(${dy}px)`, boxShadow: NO_SHADOW },
      { offset: 0.5, boxShadow: LIFT_SHADOW },
      { transform: "none", boxShadow: NO_SHADOW },
    ]
    : [{ transform: `translateY(${dy}px)` }, { transform: "none" }];
  const animation = element.animate(keyframes, { duration: SLIDE_MS, easing: SLIDE_EASING });
  slides.set(element, animation);
  const settle = () => {
    settled();
    // A newer frame that restarted this slide owns the element's lift now.
    if (slides.get(element) !== animation) return;
    slides.delete(element);
    clearLift(element);
  };
  animation.onfinish = settle;
  animation.oncancel = settle;
}

/** The groups that travel past others, lifted while they pass. */
function movedGroups(now: HTMLElement[], snapshot: GroupSnapshot) {
  const index = new Map(snapshot.order.map((id, position) => [id, position]));
  const ids = now.map((section) => section.dataset.projectId!);
  const preferred = new Set(ids.flatMap((id, position) => snapshot.changed.has(id) ? [position] : []));
  const moved = movedPositions(ids.map((id) => index.get(id)!), preferred);
  return new Set(now.filter((_, position) => moved.has(position)));
}

/**
 * Positions (in `sequence`, the old index of each item in new order) that moved past others:
 * everything outside the longest run that kept its relative order. When runs tie, as in a swap,
 * an item at a `preferred` position is the one that moved.
 */
export function movedPositions(sequence: readonly number[], preferred: ReadonlySet<number> = new Set()) {
  const weight = (position: number): number => (preferred.has(position) ? 0.999 : 1);
  const total = sequence.map((_, position) => weight(position));
  const previous = sequence.map(() => -1);
  let best = -1;
  for (let i = 0; i < sequence.length; i += 1) {
    for (let j = 0; j < i; j += 1) {
      if (sequence[j]! < sequence[i]! && total[j]! + weight(i) > total[i]!) {
        total[i] = total[j]! + weight(i);
        previous[i] = j;
      }
    }
    if (best < 0 || total[i]! > total[best]!) best = i;
  }
  const kept = new Set<number>();
  for (let i = best; i >= 0; i = previous[i]!) kept.add(i);
  return new Set(sequence.map((_, position) => position).filter((position) => !kept.has(position)));
}

/**
 * The first opaque background behind the list, read at play time because each App Shell paints
 * its sidebar differently (a near-flat gradient on the web, the window chrome on macOS).
 */
function sidebarBackground(list: HTMLElement) {
  for (let element: HTMLElement | null = list; element; element = element.parentElement) {
    const style = getComputedStyle(element);
    // A gradient's midpoint stands in for it; the web sidebar's is nearly flat.
    const stops = gradientStops(style.backgroundImage);
    if (stops) return `color-mix(in oklab, ${stops[0]} 50%, ${stops[stops.length - 1]})`;
    const color = style.backgroundColor;
    if (color && color !== "transparent" && !/rgba\(.*,\s*0\)$/.test(color)) return color;
  }
  return "Canvas";
}

/** The colour stops of a plain `linear-gradient(a, b, …)`, or undefined for anything else. */
function gradientStops(image: string) {
  const match = /^linear-gradient\((.*)\)$/.exec(image.trim());
  if (!match) return undefined;
  const parts: string[] = [];
  let depth = 0;
  let current = "";
  for (const char of match[1]!) {
    if (char === "(") depth += 1;
    if (char === ")") depth -= 1;
    if (char === "," && depth === 0) {
      parts.push(current.trim());
      current = "";
    } else current += char;
  }
  parts.push(current.trim());
  // A leading direction or angle is not a colour, and a stop's position is not part of it.
  const colors = parts.filter((part) => !/^(to |-?[\d.]+(deg|turn|rad))/.test(part)).map((part) => part.replace(/\s+[\d.]+%$/, ""));
  return colors.length >= 2 ? colors : undefined;
}
