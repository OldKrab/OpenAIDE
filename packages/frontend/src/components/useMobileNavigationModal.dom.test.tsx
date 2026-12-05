// @vitest-environment jsdom

import { act, useRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useMobileNavigationModal } from "./useMobileNavigationModal";

describe("useMobileNavigationModal", () => {
  let container: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
  });

  afterEach(() => {
    act(() => root.unmount());
    container.remove();
  });

  function Drawer({ close }: { close: () => void }) {
    const main = useRef<HTMLElement>(null);
    const trap = useMobileNavigationModal(true, close, main);
    return (
      <div className="web-workbench-shell" onKeyDown={trap}>
        <aside className="sidebar">
          <button type="button">Settings</button>
          <dialog open>
            <button type="button">Close computers</button>
          </dialog>
        </aside>
        <section ref={main}>Task</section>
      </div>
    );
  }
  const button = (text: string) => [...container.querySelectorAll("button")].find((candidate) => candidate.textContent === text)!;
  const press = (target: Element, key: string) => {
    const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key });
    act(() => { target.dispatchEvent(event); });
    return event;
  };

  it("hides the page behind the drawer and closes on Escape", () => {
    const close = vi.fn();
    act(() => root.render(<Drawer close={close} />));
    expect(container.querySelector("section")?.getAttribute("aria-hidden")).toBe("true");
    expect(container.querySelector("section")?.hasAttribute("inert")).toBe(true);
    press(button("Settings"), "Escape");
    expect(close).toHaveBeenCalledOnce();
  });

  it("leaves Escape and Tab to a dialog opened from the drawer", () => {
    const close = vi.fn();
    act(() => root.render(<Drawer close={close} />));
    const inDialog = button("Close computers");
    inDialog.focus();
    expect(press(inDialog, "Escape").defaultPrevented).toBe(false);
    expect(close).not.toHaveBeenCalled();
    // jsdom lays nothing out; every control counts as shown, so the drawer's trap sees them all.
    const offsetParent = vi.spyOn(HTMLElement.prototype, "offsetParent", "get").mockImplementation(function shown(this: HTMLElement) { return this.parentElement; });
    // Close computers is the drawer's last control: without the dialog's own focus, Tab would wrap.
    expect(press(inDialog, "Tab").defaultPrevented).toBe(false);
    offsetParent.mockRestore();
  });

  it("keeps Tab inside the drawer", () => {
    act(() => root.render(<Drawer close={vi.fn()} />));
    const offsetParent = vi.spyOn(HTMLElement.prototype, "offsetParent", "get").mockImplementation(function shown(this: HTMLElement) { return this.parentElement; });
    const settings = button("Settings");
    settings.focus();
    // Settings is the first control and Close computers the last; Shift+Tab from the first wraps.
    const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "Tab", shiftKey: true });
    act(() => { settings.dispatchEvent(event); });
    expect(event.defaultPrevented).toBe(true);
    offsetParent.mockRestore();
  });
});
