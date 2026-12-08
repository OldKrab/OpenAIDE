// @vitest-environment jsdom

import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ComputerSwitchResult, ComputersSnapshot } from "../services/computers";
import { computerSwitch } from "../services/computerSwitch";
import { computerLink, desktopPlaceOrder, notePlaceInUse, phonePlaceOrder, placeHistory, placesOf } from "./computerPlaces";
import { DesktopComputerSwitch } from "./ComputerSwitchDesktop";
import { PhoneComputerSwitch } from "./ComputerSwitchPhone";
import { ComputerSwitchStatus } from "./ComputerSwitchStatus";
import { navigationGroup, navigationState } from "./navigationTestFixtures";
import { Sidebar } from "./Sidebar";
import { rememberDrawerAfterSwitch, takeDrawerAfterSwitch } from "./switchArrival";

const linux = { id: "linux-key", name: "devbox", current: true };
const pc = { id: "pc-key", name: "OLD-PC", current: false };
const box = { id: "box-key", name: "build-box", current: false, ssh: "box" };
const phoneOnLinux: ComputersSnapshot = { device: "phone", computers: [linux, pc] };

type Use = (id?: string, operationId?: string) => Promise<ComputerSwitchResult>;

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  localStorage.clear();
  sessionStorage.clear();
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  vi.spyOn(console, "info").mockImplementation(() => undefined);
  vi.spyOn(console, "warn").mockImplementation(() => undefined);
  // jsdom has neither modal dialogs nor pointer capture.
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) { this.open = true; };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) { this.open = false; };
  Element.prototype.setPointerCapture = () => undefined;
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function switcherFor(snapshot: ComputersSnapshot, use: Use, cancel?: () => Promise<void>) {
  return computerSwitch({ snapshot: () => snapshot, subscribe: () => () => undefined, use, cancel, forget: async () => undefined });
}

function draw(content: ReactNode) {
  act(() => root.render(<aside className="sidebar">{content}</aside>));
}

const chip = () => container.querySelector<HTMLButtonElement>(".place-chip")!;
const statusLine = () => container.querySelector<HTMLElement>(".place-status")!;
const sheetRows = () => [...document.querySelectorAll<HTMLButtonElement>(".place-sheet-row")];
const buttonNamed = (text: string) => [...document.querySelectorAll("button")].find((button) => button.textContent === text)!;

function pointer(type: string, target: Element, { x = 0, y = 0, pointerType = "touch" } = {}) {
  act(() => {
    target.dispatchEvent(new PointerEvent(type, { bubbles: true, button: 0, clientX: x, clientY: y, pointerId: 1, pointerType }));
  });
}

/** The rows have no layout in jsdom; each gets a 40 px band from the top so a finger can be over one. */
function layOutRows(selector: string) {
  document.querySelectorAll<HTMLElement>(selector).forEach((row, index) => {
    row.getBoundingClientRect = () => ({ left: 0, right: 200, top: index * 40, bottom: index * 40 + 40, width: 200, height: 40, x: 0, y: index * 40, toJSON: () => undefined });
  });
}

describe("computer places", () => {
  it("lists this device first, then computers in the order added", () => {
    expect(placesOf(phoneOnLinux).map((place) => [place.label, place.kind])).toEqual([["This phone", "here"], ["devbox", "computer"], ["OLD-PC", "computer"]]);
    expect(placesOf({ device: "computer", computers: [box] }).map((place) => [place.label, place.kind])).toEqual([["This computer", "here"], ["build-box", "ssh"]]);
  });

  it("leaves out a phone not set up for its own workspace, unless it is in use", () => {
    expect(placesOf({ ...phoneOnLinux, thisDeviceReady: false }).map((place) => place.label)).toEqual(["devbox", "OLD-PC"]);
    expect(placesOf({ device: "phone", computers: [pc], thisDeviceReady: false }).map((place) => place.label)).toEqual(["This phone", "OLD-PC"]);
  });

  it("orders the phone's places by use: the one in use, the computer used before it, then this phone", () => {
    notePlaceInUse("pc-key");
    notePlaceInUse("box-key");
    notePlaceInUse("linux-key");
    const places = placesOf({ device: "phone", computers: [linux, pc, box] });
    expect(phonePlaceOrder(places, "linux-key").map((place) => place.label)).toEqual(["devbox", "build-box", "OLD-PC", "This phone"]);
    expect(desktopPlaceOrder(places, "linux-key").map((place) => place.label)).toEqual(["build-box", "OLD-PC", "This phone"]);
  });

  it("keeps the last eight places, most recent first", () => {
    for (let index = 0; index < 10; index += 1) notePlaceInUse(`computer-${index}`);
    notePlaceInUse("computer-9");
    expect(placeHistory()).toEqual(["computer-9", "computer-8", "computer-7", "computer-6", "computer-5", "computer-4", "computer-3", "computer-2"]);
  });

  it("reads the link from the session state", () => {
    expect(computerLink({ status: "ready" })).toBe("connected");
    expect(computerLink({ status: "ready", unresponsive: true })).toBe("notResponding");
    expect(computerLink({ status: "connecting" })).toBe("connecting");
    expect(computerLink({ status: "reconnecting", message: "" })).toBe("reconnecting");
    expect(computerLink({ status: "unavailable", message: "" })).toBe("notConnected");
  });
});

describe("switch arrival", () => {
  it("opens the drawer once on the page after a switch from it", () => {
    rememberDrawerAfterSwitch(true);
    expect(takeDrawerAfterSwitch()).toBe(true);
    expect(takeDrawerAfterSwitch()).toBe(false);
  });

  it("forgets a withdrawn or stale request", () => {
    rememberDrawerAfterSwitch(true);
    rememberDrawerAfterSwitch(false);
    expect(takeDrawerAfterSwitch()).toBe(false);
    // timing: expiry — a request older than the 30 s the page allows for a switch to take effect.
    sessionStorage.setItem("openaide.drawerAfterSwitch", String(Date.now() - 31_000));
    expect(takeDrawerAfterSwitch()).toBe(false);
  });
});

describe("PhoneComputerSwitch", () => {
  function render(use: Use, { cancel, onOpenSettings = vi.fn(), onUseAnotherComputer = vi.fn(), snapshot = phoneOnLinux } = {} as {
    cancel?: () => Promise<void>;
    onOpenSettings?: () => void;
    onUseAnotherComputer?: () => void;
    snapshot?: ComputersSnapshot;
  }) {
    const switcher = switcherFor(snapshot, use, cancel);
    draw(
      <>
        <ComputerSwitchStatus drawer onOpenSettings={onOpenSettings} snapshot={snapshot} switcher={switcher} />
        <PhoneComputerSwitch drawerOpen link="connected" onUseAnotherComputer={onUseAnotherComputer} snapshot={snapshot} switcher={switcher} />
      </>,
    );
    return { switcher, onOpenSettings, onUseAnotherComputer };
  }

  it("names the place in use and opens the Computers sheet on a tap", () => {
    notePlaceInUse("pc-key");
    render(vi.fn<Use>());
    expect(chip().getAttribute("aria-label")).toBe("Working on devbox. Change computer");
    expect(chip().querySelector(".place-dot")?.getAttribute("data-link")).toBe("connected");
    act(() => chip().click());
    expect(document.querySelector<HTMLDialogElement>("dialog.place-sheet")?.open).toBe(true);
    expect(sheetRows().map((row) => row.querySelector(".bottom-sheet-name")?.textContent)).toEqual(["devbox", "OLD-PC", "This phone", "Use another computer"]);
    expect(sheetRows()[0].getAttribute("aria-current")).toBe("true");
    expect(sheetRows()[0].textContent).toContain("Paired computer · In use");
  });

  it("switches from the sheet and shows the wait in the drawer", () => {
    const use = vi.fn<Use>(() => new Promise(() => undefined));
    render(use, { cancel: vi.fn(async () => undefined) });
    act(() => chip().click());
    act(() => sheetRows()[1].click());
    expect(use).toHaveBeenCalledWith("pc-key", expect.any(String));
    expect(document.querySelector<HTMLDialogElement>("dialog.place-sheet")).toBeNull();
    expect(chip().getAttribute("aria-label")).toBe("Connecting to OLD-PC");
    expect(chip().querySelector(".place-ring")).toBeTruthy();
    expect(statusLine().hasAttribute("data-open")).toBe(true);
    expect(statusLine().textContent).toBe("Connecting to OLD-PC…Cancel");
    expect(container.querySelector("[role='status']")?.textContent).toBe("Connecting to OLD-PC");
    expect(takeDrawerAfterSwitch()).toBe(true);
  });

  it("switches back to this phone without an id", () => {
    const use = vi.fn<Use>(() => new Promise(() => undefined));
    render(use);
    act(() => chip().click());
    act(() => sheetRows()[2].click());
    expect(use).toHaveBeenCalledWith(undefined, expect.any(String));
  });

  it("says where the user still is when a switch fails, and tries again", async () => {
    const use = vi.fn<Use>(async () => { throw new Error("Can’t reach OLD-PC. Make sure it is on."); });
    render(use);
    act(() => chip().click());
    await act(async () => sheetRows()[1].click());
    expect(statusLine().textContent).toContain("Still on devbox");
    expect(statusLine().textContent).toContain("Can’t reach OLD-PC. Make sure it is on.");
    expect(container.querySelector("[role='status']")?.textContent).toBe("Still on devbox. Can’t reach OLD-PC. Make sure it is on.");
    // A failed switch does not open the drawer on some later page.
    expect(takeDrawerAfterSwitch()).toBe(false);
    await act(async () => buttonNamed("Try again").click());
    expect(use).toHaveBeenCalledTimes(2);
    expect(use).toHaveBeenLastCalledWith("pc-key", expect.any(String));
    act(() => container.querySelector<HTMLButtonElement>("button[aria-label='Dismiss']")!.click());
    expect(statusLine().hasAttribute("data-open")).toBe(false);
    expect(statusLine().hasAttribute("inert")).toBe(true);
  });

  it("leads from a failure to Connection settings", async () => {
    const { onOpenSettings } = render(vi.fn<Use>(async () => { throw new Error("Can’t reach OLD-PC."); }));
    act(() => chip().click());
    await act(async () => sheetRows()[1].click());
    act(() => buttonNamed("Connection settings").click());
    expect(onOpenSettings).toHaveBeenCalledOnce();
    expect(statusLine().hasAttribute("data-open")).toBe(false);
  });

  it("ends the sheet with Use another computer", () => {
    const { onUseAnotherComputer } = render(vi.fn<Use>());
    act(() => chip().click());
    act(() => buttonNamed("Use another computer").click());
    expect(onUseAnotherComputer).toHaveBeenCalledOnce();
  });

  it("grows the other places out of a held button and switches where the finger lifts", () => {
    vi.useFakeTimers();
    notePlaceInUse("pc-key");
    const use = vi.fn<Use>(() => new Promise(() => undefined));
    render(use);
    pointer("pointerdown", chip(), { x: 50, y: 300 });
    // timing: mocked — the hold opens after its 180 ms on the fake clock.
    act(() => vi.advanceTimersByTime(180));
    const rows = () => [...document.querySelectorAll<HTMLElement>(".place-hold-row")];
    expect(document.querySelector(".place-hold")?.getAttribute("aria-hidden")).toBe("true");
    expect(rows().map((row) => row.textContent)).toEqual(["OLD-PC", "This phone"]);
    layOutRows(".place-hold-row");
    pointer("pointermove", chip(), { x: 50, y: 20 });
    expect(rows()[0].hasAttribute("data-over")).toBe(true);
    pointer("pointerup", chip(), { x: 50, y: 20 });
    expect(use).toHaveBeenCalledWith("pc-key", expect.any(String));
    expect(document.querySelector(".place-hold")).toBeNull();
    expect(console.info).toHaveBeenCalledWith("computer_switch_hold outcome=picked places=2");
    // The click that follows the release does not also open the sheet.
    act(() => chip().click());
    expect(document.querySelector("dialog.place-sheet")).toBeNull();
  });

  it("does nothing when the finger lifts away from the list", () => {
    vi.useFakeTimers();
    const use = vi.fn<Use>();
    render(use);
    pointer("pointerdown", chip(), { x: 50, y: 300 });
    // timing: mocked — the hold opens after its 180 ms on the fake clock.
    act(() => vi.advanceTimersByTime(180));
    layOutRows(".place-hold-row");
    pointer("pointermove", chip(), { x: 50, y: 250 });
    pointer("pointerup", chip(), { x: 50, y: 250 });
    expect(use).not.toHaveBeenCalled();
    expect(document.querySelector(".place-hold")).toBeNull();
    expect(console.info).toHaveBeenCalledWith("computer_switch_hold outcome=dismissed places=2");
  });
});

describe("DesktopComputerSwitch", () => {
  const desktopOnLinux: ComputersSnapshot = { device: "computer", computers: [linux, pc] };

  function render(use: Use, { openRequest, onUseAnotherComputer = vi.fn() }: { openRequest?: number; onUseAnotherComputer?: () => void } = {}) {
    const switcher = switcherFor(desktopOnLinux, use);
    const drawSwitch = (request?: number) => draw(
      <DesktopComputerSwitch link="connected" onUseAnotherComputer={onUseAnotherComputer} openRequest={request} snapshot={desktopOnLinux} switcher={switcher} />,
    );
    drawSwitch(openRequest);
    return { drawSwitch, onUseAnotherComputer };
  }
  const options = () => [...document.querySelectorAll<HTMLElement>(".place-menu [role='option']")];
  const chosen = () => document.getElementById(chip().getAttribute("aria-activedescendant") ?? "")?.textContent;
  const key = (name: string) => act(() => {
    chip().dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, key: name }));
  });

  it("opens with the last used place chosen when the shell's command asks, and moves on when asked again", () => {
    notePlaceInUse("pc-key");
    notePlaceInUse("linux-key");
    const use = vi.fn<Use>(() => new Promise(() => undefined));
    const { drawSwitch } = render(use, { openRequest: 0 });
    expect(chip().getAttribute("aria-keyshortcuts")).toBe("Control+Shift+S Meta+Shift+S");
    drawSwitch(1);
    expect(options().map((option) => option.textContent)).toEqual(["OLD-PC1", "This computer2", "Use another computer…"]);
    expect(chosen()).toBe("OLD-PC1");
    drawSwitch(2);
    expect(chosen()).toBe("This computer2");
    key("Enter");
    expect(use).toHaveBeenCalledWith(undefined, expect.any(String));
    expect(options()).toEqual([]);
  });

  it("offers no shortcut when the shell has no Switch Computer command", () => {
    render(vi.fn<Use>());
    expect(chip().hasAttribute("aria-keyshortcuts")).toBe(false);
    expect(chip().title).toBe("Working on devbox");
  });

  it("picks a row by its number and ignores numbers without one", () => {
    notePlaceInUse("pc-key");
    const use = vi.fn<Use>(() => new Promise(() => undefined));
    render(use);
    key("ArrowUp");
    key("3");
    expect(use).not.toHaveBeenCalled();
    key("1");
    expect(use).toHaveBeenCalledWith("pc-key", expect.any(String));
  });

  it("closes on Escape and gives focus back to the button", () => {
    vi.useFakeTimers();
    render(vi.fn<Use>());
    key("ArrowDown");
    expect(chip().getAttribute("aria-expanded")).toBe("true");
    key("Escape");
    act(() => vi.runOnlyPendingTimers());
    expect(chip().getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(chip());
  });

  it("ends with Use another computer", () => {
    const { onUseAnotherComputer } = render(vi.fn<Use>());
    key("ArrowUp");
    key("End");
    key("Enter");
    expect(onUseAnotherComputer).toHaveBeenCalledOnce();
  });

  it("switches where a mouse press is released after sliding onto a row", () => {
    notePlaceInUse("pc-key");
    const use = vi.fn<Use>(() => new Promise(() => undefined));
    render(use);
    pointer("pointerdown", chip(), { x: 50, y: 300, pointerType: "mouse" });
    expect(options()).toHaveLength(3);
    layOutRows(".place-menu [data-menu-index]");
    pointer("pointermove", chip(), { x: 50, y: 20, pointerType: "mouse" });
    pointer("pointerup", chip(), { x: 50, y: 20, pointerType: "mouse" });
    expect(use).toHaveBeenCalledWith("pc-key", expect.any(String));
    expect(console.info).toHaveBeenCalledWith("computer_switch_menu outcome=picked via=press");
  });
});

describe("Sidebar computer switch", () => {
  function renderSidebar(computers: ComputersSnapshot) {
    const switcher = switcherFor(computers, vi.fn<Use>());
    act(() => root.render(
      <Sidebar
        computerSwitch={switcher}
        computers={computers}
        historyLimit={20}
        historyLimitOverrides={{}}
        nativeSessionAgentId="codex"
        nativeSessionAgentName="Codex"
        nativeSessions={navigationState([navigationGroup("project_1", "Project", [])])}
        onArchiveNativeSession={vi.fn()}
        onArchiveTask={vi.fn()}
        onNewTask={vi.fn()}
        onOpenNativeSession={vi.fn()}
        onOpenTask={vi.fn()}
        onRefreshNavigation={vi.fn()}
        onRestoreNativeSession={vi.fn()}
        onRestoreTask={vi.fn()}
        onSearchChange={vi.fn()}
        onSearchNavigation={vi.fn()}
        onSetProjectHistoryLimit={vi.fn()}
        onSettings={vi.fn()}
        onToggleArchived={vi.fn()}
        onUseAnotherComputer={vi.fn()}
        searchQuery=""
        showArchived={false}
      />,
    ));
  }

  it("stays out of the way until another computer exists", () => {
    renderSidebar({ device: "computer", computers: [] });
    expect(container.querySelector(".place-chip")).toBeNull();
    expect(container.querySelector(".place-status")).toBeNull();
    renderSidebar({ device: "computer", computers: [pc] });
    expect(chip().getAttribute("aria-label")).toBe("Working on this computer. Change computer");
  });
});
