import { useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { ChevronsUpDown, Plus } from "lucide-react";
import type { ComputersSnapshot } from "../services/computers";
import { useComputerSwitch, type ComputerSwitch } from "../services/computerSwitch";
import { PlaceIcon, desktopPlaceOrder, notePlaceInUse, placeInSentence, placeInUse, placesOf, type ComputerLink, type Place } from "./computerPlaces";
import { reducedMotion, spring } from "./composerMotion";

/**
 * The desktop's computer switch (ADR-0070): the phone's button at the desktop's density.
 *
 * The button names the computer in use. Pressing it opens the list of the other places at once,
 * grown out of the button with the one used last right above it, so a mouse goes back in one move:
 * press, slide up one row, let go, as a desktop pop-up menu has always allowed. A click leaves the
 * list open for an ordinary pick. The shell's Switch Computer command opens it with the last used
 * place already chosen, so the shortcut and Enter switch back, and the command pressed again moves
 * on to the next place; digits pick a row, Escape closes it.
 *
 * The wait and a failure are `ComputerSwitchStatus` above Settings: the sidebar stays on screen,
 * so the Task stays in front of the user while the other computer connects.
 */

/** How far a pointer travels before a press counts as a drag rather than a click. */
const DRAG_SLOP_PX = 4;
const MENU_SPRING = 38;

type MenuOpen = { anchor: DOMRect; via: "press" | "click" | "key"; active: number | undefined };

const shortcutLabel = () => (typeof navigator !== "undefined" && navigator.userAgent.includes("Mac") ? "⌘⇧S" : "Ctrl+Shift+S");

export function DesktopComputerSwitch({ link, onUseAnotherComputer, openRequest, snapshot, switcher }: {
  link: ComputerLink;
  onUseAnotherComputer: () => void;
  /**
   * Increments when the shell's Switch Computer command (Ctrl/Cmd+Shift+S) asks for the list;
   * absent when the shell has no such command.
   */
  openRequest?: number;
  snapshot: ComputersSnapshot;
  switcher: ComputerSwitch;
}) {
  const state = useComputerSwitch(switcher);
  const button = useRef<HTMLButtonElement>(null);
  const [menu, setMenu] = useState<MenuOpen>();
  const press = useRef<{ id: number; x: number; y: number; moved: boolean } | undefined>(undefined);
  const swallowClick = useRef(false);
  const places = placesOf(snapshot);
  const inUse = placeInUse(snapshot);
  const busy = state.pending !== undefined || state.confirming !== undefined;
  const shown = state.pending ?? inUse;
  const shownPlace = places.find((place) => place.id === shown) ?? places[0];
  const others = desktopPlaceOrder(places, inUse);
  // The last row adds a computer; the rest are places.
  const count = others.length + 1;
  useEffect(() => { notePlaceInUse(inUse); }, [inUse]);

  const open = (via: MenuOpen["via"]) => {
    if (busy || !button.current) return;
    setMenu({ anchor: button.current.getBoundingClientRect(), via, active: via === "key" ? 0 : undefined });
  };
  const close = (outcome: "picked" | "dismissed", returnFocus: boolean) => {
    if (!menu) return;
    console.info(`computer_switch_menu outcome=${outcome} via=${menu.via}`);
    setMenu(undefined);
    press.current = undefined;
    if (returnFocus) setTimeout(() => button.current?.focus(), 0);
  };
  const pick = (index: number) => {
    close("picked", menu?.via === "key");
    if (index === others.length) {
      onUseAnotherComputer();
      return;
    }
    const place = others[index];
    if (!place || busy) return;
    // The switch reports its own failure; the status line shows it.
    void switcher.request(place.id || undefined).catch(() => undefined);
  };

  // The shell's command opens the list with the last used place chosen; pressed again while the
  // list is open, it moves on to the next place, as a window switcher does.
  const seenRequest = useRef(openRequest);
  useEffect(() => {
    if (openRequest === seenRequest.current) return;
    seenRequest.current = openRequest;
    button.current?.focus();
    if (!menu) open("key");
    else setMenu({ ...menu, via: "key", active: menu.active === undefined ? 0 : (menu.active + 1) % count });
    // Only a new request acts; the list it finds is read as it is now.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [openRequest]);

  // A press elsewhere, a resize or leaving the window closes the list.
  useEffect(() => {
    if (!menu) return undefined;
    const outside = (event: PointerEvent) => {
      const target = event.target as Node;
      if (button.current?.contains(target) || document.querySelector(".place-menu")?.contains(target)) return;
      close("dismissed", false);
    };
    const away = () => close("dismissed", false);
    document.addEventListener("pointerdown", outside, true);
    window.addEventListener("resize", away);
    window.addEventListener("blur", away);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("resize", away);
      window.removeEventListener("blur", away);
    };
  });

  const onPointerDown = (event: ReactPointerEvent<HTMLButtonElement>) => {
    if (event.pointerType !== "mouse" || event.button !== 0) return;
    if (menu) {
      swallowClick.current = true;
      close("dismissed", false);
      return;
    }
    if (busy) return;
    press.current = { id: event.pointerId, x: event.clientX, y: event.clientY, moved: false };
    // Moves keep coming to the button while the pointer is over the list.
    event.currentTarget.setPointerCapture(event.pointerId);
    open("press");
  };
  const onPointerMove = (event: ReactPointerEvent<HTMLButtonElement>) => {
    const current = press.current;
    if (!current || current.id !== event.pointerId || !menu) return;
    if (!current.moved && Math.hypot(event.clientX - current.x, event.clientY - current.y) > DRAG_SLOP_PX) current.moved = true;
    const over = rowAt(event.clientX, event.clientY);
    if (over !== menu.active) setMenu({ ...menu, active: over });
  };
  const onPointerUp = (event: ReactPointerEvent<HTMLButtonElement>) => {
    const current = press.current;
    if (!current || current.id !== event.pointerId) return;
    press.current = undefined;
    swallowClick.current = true;
    const over = rowAt(event.clientX, event.clientY);
    if (over !== undefined) {
      pick(over);
      return;
    }
    // A click, or a release back on the button, leaves the list open; a drag let go elsewhere closes it.
    const onButton = button.current?.contains(document.elementFromPoint(event.clientX, event.clientY));
    if (current.moved && !onButton) close("dismissed", false);
    else setMenu((shown) => shown && { ...shown, via: "click" });
  };
  const onClick = () => {
    // Mouse presses open the list themselves; this is the keyboard's and a touch screen's click.
    if (swallowClick.current) {
      swallowClick.current = false;
      return;
    }
    if (menu) close("dismissed", true);
    else open("key");
  };
  const onKeyDown = (event: ReactKeyboardEvent) => {
    if (!menu) {
      if (event.key === "ArrowUp" || event.key === "ArrowDown") {
        event.preventDefault();
        open("key");
      }
      return;
    }
    const active = menu.active;
    const choose = (next: number) => {
      event.preventDefault();
      setMenu({ ...menu, active: next });
    };
    // The list grows upward, so Up goes to places used longer ago.
    if (event.key === "ArrowUp") return choose(active === undefined ? 0 : Math.min(count - 1, active + 1));
    if (event.key === "ArrowDown") return choose(active === undefined ? 0 : Math.max(0, active - 1));
    if (event.key === "Home") return choose(0);
    if (event.key === "End") return choose(count - 1);
    if ((event.key === "Enter" || event.key === " ") && active !== undefined) {
      event.preventDefault();
      pick(active);
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      close("dismissed", true);
      return;
    }
    if (event.key === "Tab") {
      close("dismissed", false);
      return;
    }
    if (/^[1-9]$/.test(event.key) && !event.altKey && !event.ctrlKey && !event.metaKey) {
      const index = Number(event.key) - 1;
      if (index < others.length) {
        event.preventDefault();
        pick(index);
      }
    }
  };

  const menuId = useId();
  const optionId = (index: number) => `${menuId}-${index}`;
  if (!shownPlace) return null;
  const dot = state.pending === undefined && shownPlace.id && !busy ? link : undefined;
  const title = `Working on ${placeInSentence(snapshot, shownPlace.id)}${openRequest !== undefined ? ` · ${shortcutLabel()}` : ""}`;
  return (
    <span className="place-control">
      <button
        // A select-only combobox: focus stays here and names the chosen row of the list.
        aria-activedescendant={menu?.active !== undefined ? optionId(menu.active) : undefined}
        aria-busy={busy || undefined}
        aria-controls={menu ? menuId : undefined}
        aria-expanded={menu !== undefined}
        aria-haspopup="listbox"
        aria-keyshortcuts={openRequest !== undefined ? "Control+Shift+S Meta+Shift+S" : undefined}
        aria-label={state.pending !== undefined ? `Connecting to ${placeInSentence(snapshot, shownPlace.id)}` : `Working on ${placeInSentence(snapshot, shownPlace.id)}. Change computer`}
        className="place-chip place-chip-desktop"
        data-holding={menu ? "" : undefined}
        onClick={onClick}
        onKeyDown={onKeyDown}
        onPointerCancel={() => { press.current = undefined; }}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        ref={button}
        role="combobox"
        title={title}
        type="button"
      >
        {state.pending !== undefined ? <span aria-hidden="true" className="place-ring" /> : <PlaceIcon device={snapshot.device} kind={shownPlace.kind} size={15} />}
        <span className="place-chip-name">{shownPlace.label}</span>
        {dot ? <span aria-hidden="true" className="place-dot" data-link={dot} /> : null}
        <ChevronsUpDown aria-hidden="true" className="place-chip-chevron" size={13} />
      </button>
      {menu ? createPortal(
        <PlaceMenu
          active={menu.active}
          anchor={menu.anchor}
          device={snapshot.device}
          id={menuId}
          onHover={(index) => { if (!press.current) setMenu((shown) => shown && { ...shown, active: index }); }}
          onPick={(index) => { if (!press.current) pick(index); }}
          optionId={optionId}
          places={others}
        />,
        document.body,
      ) : null}
    </span>
  );
}

/** The row under the pointer, by the rows' boxes: moves go to the button that captured them. */
function rowAt(x: number, y: number) {
  for (const row of document.querySelectorAll<HTMLElement>(".place-menu [data-menu-index]")) {
    const box = row.getBoundingClientRect();
    if (x >= box.left && x <= box.right && y >= box.top && y <= box.bottom) return Number(row.dataset.menuIndex);
  }
  return undefined;
}

/**
 * The list itself. Focus stays on the button, which names the chosen row through
 * `aria-activedescendant`, so a press, a click and the keyboard all drive one list.
 */
function PlaceMenu({ active, anchor, device, id, onHover, onPick, optionId, places }: {
  active: number | undefined;
  anchor: DOMRect;
  device: ComputersSnapshot["device"];
  id: string;
  onHover: (index: number | undefined) => void;
  onPick: (index: number) => void;
  optionId: (index: number) => string;
  places: Place[];
}) {
  const element = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (reducedMotion() || typeof element.current?.animate !== "function") return;
    const { duration, easing } = spring(MENU_SPRING);
    element.current.animate([
      { opacity: 0, transform: "translateY(6px) scale(0.96)" },
      { opacity: 1, transform: "none" },
    ], { duration, easing });
  }, []);
  const row = (index: number, content: ReactNode, extra?: string) => (
    <div
      aria-selected={active === index}
      className={`place-menu-row${extra ? ` ${extra}` : ""}`}
      data-active={active === index || undefined}
      data-menu-index={index}
      id={optionId(index)}
      key={index}
      onClick={() => onPick(index)}
      onPointerEnter={() => onHover(index)}
      role="option"
    >
      {content}
    </div>
  );
  return (
    <div
      aria-label="Switch to"
      className="place-menu"
      id={id}
      onPointerLeave={() => onHover(undefined)}
      ref={element}
      role="listbox"
      style={{ bottom: window.innerHeight - anchor.top + 6, right: Math.max(8, window.innerWidth - anchor.right), minWidth: Math.max(220, anchor.width) }}
    >
      {places.map((place, index) => row(index, (
        <>
          <PlaceIcon device={device} kind={place.kind} size={15} />
          <span className="place-menu-name">{place.label}</span>
          {place.kind === "ssh" ? <small>SSH</small> : null}
          {index < 9 ? <kbd aria-hidden="true">{index + 1}</kbd> : null}
        </>
      )))}
      <div aria-hidden="true" className="place-menu-rule" />
      {row(places.length, (
        <>
          <Plus aria-hidden="true" size={15} />
          <span className="place-menu-name">Use another computer…</span>
        </>
      ), "place-menu-add")}
    </div>
  );
}
