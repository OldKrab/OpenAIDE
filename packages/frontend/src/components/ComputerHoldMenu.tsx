import { useLayoutEffect, useRef, useState, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { reducedMotion, spring } from "./composerMotion";

/**
 * How long a still press waits before the list grows out of the button. A tap lifts sooner than
 * this; a third of a second felt slow.
 */
const HOLD_MS = 180;
/** A finger that travels this far before the list opens has decided: up opens it at once, any other way ends the press. */
const HOLD_SLOP_PX = 8;
/** A release is followed by a click on the button, which must not also open the sheet. */
const CLICK_AFTER_RELEASE_MS = 400;
/** Short vibrations where the device offers them: the list opened, the finger reached a row. */
const OPEN_TICK_MS = 8;
const ROW_TICK_MS = 4;

export type HoldPlace = { id: string; label: string; icon: ReactNode };

type Press = { id: number; x: number; y: number; open: boolean; over?: string; target: HTMLElement; timer: ReturnType<typeof setTimeout> };

/**
 * Press, slide, release on the phone's computer button, a marking menu. Holding the button grows
 * a short list of the other places upward out of it, the one used last right above the finger;
 * sliding marks a place and lifting the finger on it switches there. Lifting anywhere else does
 * nothing. A tap is still a tap: the caller opens its full sheet.
 *
 * The list is pointer-only and hidden from assistive technology, because the tap path offers the
 * same places with focus and names. It is drawn in `document.body`, outside the drawer, whose
 * transform would otherwise move a fixed element with it.
 */
export function usePlaceHold({ disabled, onPick, places }: {
  disabled: boolean;
  onPick: (id: string) => void;
  places: HoldPlace[];
}) {
  const [menu, setMenu] = useState<{ anchor: DOMRect; over?: string }>();
  const press = useRef<Press | undefined>(undefined);
  const swallowClick = useRef(false);

  const close = (outcome: "picked" | "dismissed" | "cancelled") => {
    const current = press.current;
    if (!current) return;
    clearTimeout(current.timer);
    press.current = undefined;
    if (current.open) {
      console.info(`computer_switch_hold outcome=${outcome} places=${places.length}`);
      setMenu(undefined);
    }
  };

  const open = (pointer: number) => {
    const current = press.current;
    if (!current || current.id !== pointer || current.open) return;
    clearTimeout(current.timer);
    current.open = true;
    // Moves keep coming to the button while the finger is over the list.
    try {
      current.target.setPointerCapture(pointer);
    } catch {
      // The pointer already ended; its pointerup closes the press.
    }
    navigator.vibrate?.(OPEN_TICK_MS);
    setMenu({ anchor: current.target.getBoundingClientRect() });
  };

  const handlers = {
    onPointerDown: (event: ReactPointerEvent<HTMLElement>) => {
      // The press belongs to the button: the drawer's own swipe must not start from it.
      event.stopPropagation();
      if (disabled || places.length === 0 || (event.pointerType === "mouse" && event.button !== 0)) return;
      const target = event.currentTarget;
      const pointer = event.pointerId;
      clearTimeout(press.current?.timer);
      press.current = {
        id: pointer,
        x: event.clientX,
        y: event.clientY,
        open: false,
        target,
        timer: setTimeout(() => open(pointer), HOLD_MS),
      };
    },
    onPointerMove: (event: ReactPointerEvent<HTMLElement>) => {
      const current = press.current;
      if (!current || current.id !== event.pointerId) return;
      if (!current.open) {
        const dx = event.clientX - current.x;
        const dy = event.clientY - current.y;
        if (Math.hypot(dx, dy) <= HOLD_SLOP_PX) return;
        // A finger already sliding up toward the list need not wait for it.
        if (-dy > Math.abs(dx)) open(event.pointerId);
        else {
          close("cancelled");
          return;
        }
        if (!press.current?.open) return;
      }
      event.stopPropagation();
      const over = placeAt(event.clientX, event.clientY);
      if (over === current.over) return;
      current.over = over;
      if (over !== undefined) navigator.vibrate?.(ROW_TICK_MS);
      setMenu((shown) => shown && { ...shown, over });
    },
    onPointerUp: (event: ReactPointerEvent<HTMLElement>) => {
      const current = press.current;
      if (!current || current.id !== event.pointerId) return;
      if (!current.open) {
        close("cancelled");
        return;
      }
      swallowClick.current = true;
      setTimeout(() => { swallowClick.current = false; }, CLICK_AFTER_RELEASE_MS);
      const over = current.over;
      close(over === undefined ? "dismissed" : "picked");
      if (over !== undefined) onPick(over);
    },
    onPointerCancel: () => close("cancelled"),
    // A long press on Android also asks for the page's context menu.
    onContextMenu: (event: ReactMouseEvent) => event.preventDefault(),
  };

  const list = menu ? createPortal(<HoldList anchor={menu.anchor} over={menu.over} places={places} />, document.body) : null;
  return {
    handlers,
    list,
    holding: menu !== undefined,
    /** False for the click that follows a release: the button must not also open its sheet. */
    takeClick: () => !swallowClick.current,
  };
}

/**
 * The place under the finger, by the rows' boxes: the list takes no pointer events (moves go to the
 * button that captured them), and the browser's hit test skips such elements.
 */
function placeAt(x: number, y: number) {
  for (const row of document.querySelectorAll<HTMLElement>(".place-hold [data-hold-place]")) {
    const box = row.getBoundingClientRect();
    if (x >= box.left && x <= box.right && y >= box.top && y <= box.bottom) return row.dataset.holdPlace;
  }
  return undefined;
}

function HoldList({ anchor, over, places }: { anchor: DOMRect; over?: string; places: HoldPlace[] }) {
  const element = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (reducedMotion() || typeof element.current?.animate !== "function") return;
    const { duration, easing } = spring(34);
    element.current.animate([
      { opacity: 0, transform: "translateY(8px) scale(0.94)" },
      { opacity: 1, transform: "none" },
    ], { duration, easing });
  }, []);
  return (
    <div
      aria-hidden="true"
      className="place-hold"
      ref={element}
      style={{ bottom: window.innerHeight - anchor.top + 8, right: Math.max(8, window.innerWidth - anchor.right), minWidth: anchor.width }}
    >
      {places.map((place) => (
        <div className="place-hold-row" data-hold-place={place.id} data-over={over === place.id || undefined} key={place.id || "here"}>
          {place.icon}
          <span>{place.label}</span>
        </div>
      ))}
    </div>
  );
}
