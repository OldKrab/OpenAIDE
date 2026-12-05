/*
 * The drawer's way home: one critically damped spring, so it continues at the finger's
 * speed and never passes its end. The compositor plays it, so a Task that opens meanwhile cannot
 * make it stutter, and the stylesheet keeps the two resting places.
 */
const STIFFNESS = 23;
/** The distance, in drawer widths, at which the movement is over. */
const REST = 0.0012;
const FRAME_MS = 1000 / 60;

type Flight = { animations: Animation[]; from: number; target: number; velocity: number };

export class DrawerMotion {
  private flight: Flight | undefined;

  /** Where the drawer is while it moves by itself; `undefined` when it rests or follows the finger. */
  get now(): { progress: number; velocity: number } | undefined {
    const flight = this.flight;
    const elapsed = flight?.animations[0]?.currentTime;
    if (!flight || typeof elapsed !== "number") return undefined;
    return { progress: springAt(flight, elapsed / 1000), velocity: speedAt(flight, elapsed / 1000) };
  }

  /** Moves from `from` to `target`; `velocity` is in drawer widths per second. */
  go(from: number, target: number, velocity: number) {
    this.stop();
    const sidebar = drawerPart(".sidebar");
    const backdrop = drawerPart(".mobile-navigation-backdrop");
    if (!sidebar?.animate || !backdrop?.animate || prefersReducedMotion() || Math.abs(target - from) < REST) return;
    const flight: Flight = { animations: [], from, target, velocity: withoutOvershoot(from, target, velocity) };
    const path = flightPath(flight);
    const timing = { duration: (path.length - 1) * FRAME_MS, easing: "linear", fill: "forwards" } as const;
    flight.animations = [
      sidebar.animate(path.map((p) => ({ transform: `translateX(${((p - 1) * 100).toFixed(3)}%)`, visibility: "visible" })), timing),
      backdrop.animate(path.map((p) => ({ opacity: Math.max(0, Math.min(1, p)).toFixed(4) })), timing),
    ];
    this.flight = flight;
    flight.animations[0].finished.then(() => { if (this.flight === flight) this.stop(); }, () => undefined);
  }

  /** Holds the drawer where the finger touched it. */
  hold() {
    for (const animation of this.flight?.animations ?? []) animation.pause();
  }

  /** Gives the drawer back to the stylesheet, or to the finger. */
  stop() {
    const flight = this.flight;
    this.flight = undefined;
    for (const animation of flight?.animations ?? []) animation.cancel();
  }
}

function springAt({ from, target, velocity }: Flight, seconds: number) {
  const distance = from - target;
  return target + (distance + (velocity + STIFFNESS * distance) * seconds) * Math.exp(-STIFFNESS * seconds);
}

function speedAt({ from, target, velocity }: Flight, seconds: number) {
  const pull = velocity + STIFFNESS * (from - target);
  return (velocity - STIFFNESS * pull * seconds) * Math.exp(-STIFFNESS * seconds);
}

/** A faster start than this would carry the drawer past its end and show a gap beside it. */
function withoutOvershoot(from: number, target: number, velocity: number) {
  const limit = STIFFNESS * Math.abs(target - from);
  return target > from ? Math.min(velocity, limit) : Math.max(velocity, -limit);
}

function flightPath(flight: Flight) {
  const path = [flight.from];
  const low = Math.min(0, flight.from);
  const high = Math.max(1, flight.from);
  for (let frame = 1; frame < 90; frame += 1) {
    const progress = springAt(flight, (frame * FRAME_MS) / 1000);
    path.push(Math.max(low, Math.min(high, progress)));
    if (Math.abs(progress - flight.target) < REST) break;
  }
  path.push(flight.target);
  return path;
}

function drawerPart(selector: string) {
  if (typeof document === "undefined") return null;
  return document.querySelector<HTMLElement>(`.web-workbench-shell ${selector}`);
}

function prefersReducedMotion() {
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}
