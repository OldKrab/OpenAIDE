// @vitest-environment jsdom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ComputerSwitchResult, ComputersSnapshot } from "../services/computers";
import { computerSwitch } from "../services/computerSwitch";
import { AppSidebarFrame } from "./AppSidebarFrame";
import { WorkbenchConnectionSurface, connectionSurfaceTaskListError, connectionSurfaceTitle } from "./ComputerSwitchPage";

const linux = { id: "linux-key", name: "old-linux", current: true };
const oldPc = { id: "pc-key", name: "OLD-PC", current: false };
const snapshot: ComputersSnapshot = { device: "phone", computers: [linux, oldPc] };

describe("WorkbenchConnectionSurface", () => {
  let container: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    vi.spyOn(console, "info").mockImplementation(() => undefined);
    vi.spyOn(console, "warn").mockImplementation(() => undefined);
  });

  afterEach(() => {
    act(() => root.unmount());
    container.remove();
    vi.restoreAllMocks();
  });

  function render(
    use: (id?: string) => Promise<ComputerSwitchResult>,
    { appServerError, cancel, drawerOpen = false, onOpenSettings }: { appServerError?: string; cancel?: () => Promise<void>; drawerOpen?: boolean; onOpenSettings?: () => void } = {},
  ) {
    const switcher = computerSwitch({ snapshot: () => snapshot, subscribe: () => () => undefined, use, cancel, forget: async () => undefined });
    const draw = (open: boolean) => act(() => root.render(
      <WorkbenchConnectionSurface appServerError={appServerError} drawerOpen={open} onOpenSettings={onOpenSettings} onRetry={vi.fn()} snapshot={snapshot} switcher={switcher}>
        <p>Task</p>
      </WorkbenchConnectionSurface>,
    ));
    draw(drawerOpen);
    return { switcher, draw };
  }
  const heading = () => container.querySelector("h2")?.textContent;
  const button = (text: string) => [...container.querySelectorAll("button")].find((candidate) => candidate.textContent === text)!;

  it("leaves the wait to the open drawer and keeps the Task on screen", () => {
    const { switcher } = render(() => new Promise(() => undefined), { drawerOpen: true });
    act(() => void switcher.request("pc-key"));
    expect(container.textContent).toBe("Task");
  });

  it("leaves the wait to a desktop sidebar on screen", () => {
    const switcher = computerSwitch({ snapshot: () => snapshot, subscribe: () => () => undefined, use: () => new Promise(() => undefined), forget: async () => undefined });
    act(() => root.render(
      <AppSidebarFrame sidebar={<nav />}>
        <WorkbenchConnectionSurface onRetry={vi.fn()} snapshot={snapshot} switcher={switcher}>
          <p>Task</p>
        </WorkbenchConnectionSurface>
      </AppSidebarFrame>,
    ));
    act(() => void switcher.request("pc-key"));
    expect(container.querySelector("p")?.textContent).toBe("Task");
    expect(container.querySelector("h2")).toBeNull();
  });

  it("shows the wait as a page once the drawer closes, and cancels back to the computer in use", async () => {
    let answer!: (result: ComputerSwitchResult) => void;
    const cancel = vi.fn(async () => answer("cancelled"));
    const { switcher, draw } = render(() => new Promise((resolve) => { answer = resolve; }), { cancel, drawerOpen: true });
    act(() => void switcher.request("pc-key"));
    draw(false);
    expect(heading()).toBe("Connecting to OLD-PC");
    expect(container.querySelector("p")?.textContent).toBe("You stay on old-linux until it answers.");
    expect(container.querySelector("[aria-busy='true']")).toBeTruthy();
    await act(async () => button("Cancel").click());
    expect(cancel).toHaveBeenCalledOnce();
    expect(container.textContent).toBe("Task");
  });

  it("says why a switch failed, retries it, and goes back on request", async () => {
    const use = vi.fn(async (): Promise<ComputerSwitchResult> => { throw new Error("Can’t reach OLD-PC. Make sure it is on."); });
    const { switcher } = render(use);
    await act(async () => switcher.request("pc-key"));
    expect(heading()).toBe("Can’t switch to OLD-PC");
    expect(container.querySelector("p")?.textContent).toBe("Can’t reach OLD-PC. Make sure it is on.");
    await act(async () => button("Try again").click());
    expect(use).toHaveBeenCalledTimes(2);
    expect(use).toHaveBeenLastCalledWith("pc-key", expect.any(String));
    act(() => button("Back to old-linux").click());
    expect(container.textContent).toBe("Task");
  });

  it("draws a refused switch to this phone as the app and the phone, and leads to Connection settings", async () => {
    const use = vi.fn(async (): Promise<ComputerSwitchResult> => { throw new Error("Your local workspace could not start. Try again, or check this phone in Connection settings."); });
    const onOpenSettings = vi.fn();
    const { switcher } = render(use, { onOpenSettings });
    await act(async () => switcher.request(undefined));
    expect(heading()).toBe("Can’t switch to this phone");
    expect([...container.querySelectorAll(".connection-end-label")].map((end) => end.textContent)).toEqual(["This app", "This phone"]);
    act(() => button("Connection settings").click());
    expect(onOpenSettings).toHaveBeenCalledOnce();
    expect(container.textContent).toBe("Task");
  });

  it("offers the other places on the connection-problem page", async () => {
    const use = vi.fn(async (): Promise<ComputerSwitchResult> => "unchanged");
    render(use, { appServerError: "App Server WebSocket link ended: open_timeout" });
    expect(heading()).toBe("Can’t connect to old-linux");
    await act(async () => button("OLD-PC").click());
    expect(use).toHaveBeenCalledWith("pc-key", expect.any(String));
    expect(button("This phone")).toBeTruthy();
  });
});

describe("connectionSurfaceTitle", () => {
  it("names the cover instead of the Task it hides", () => {
    expect(connectionSurfaceTitle({ cancellable: true, pending: "pc-key" }, undefined)).toBe("Switching computers");
    expect(connectionSurfaceTitle({ cancellable: false, failed: { id: "pc-key", message: "Can’t reach OLD-PC." } }, "refused")).toBe("Switching computers");
    expect(connectionSurfaceTitle({ cancellable: false }, "refused")).toBe("Not connected");
    expect(connectionSurfaceTitle({ cancellable: false }, undefined)).toBeUndefined();
  });
});

describe("connectionSurfaceTaskListError", () => {
  it("leaves the reason to the connection page while it covers the Task", () => {
    expect(connectionSurfaceTaskListError("Update OpenAIDE on your computer", "Update OpenAIDE on your computer")).toBe("Not connected");
    expect(connectionSurfaceTaskListError(undefined, "Unable to load tasks from App Server")).toBe("Unable to load tasks from App Server");
    expect(connectionSurfaceTaskListError(undefined, undefined)).toBeUndefined();
  });
});
