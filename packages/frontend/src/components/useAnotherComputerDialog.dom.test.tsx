// @vitest-environment jsdom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { ComputersCapability } from "../services/computers";
import { buttons, click, dialog, settle } from "./settings/settingsTestSupport";
import { useAnotherComputerDialog } from "./useAnotherComputerDialog";

let container: HTMLDivElement;
let root: Root;
let open: () => void;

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

function Switcher({ capability }: { capability: ComputersCapability }) {
  const another = useAnotherComputerDialog({ capability, device: "computer", devices: undefined, openSettings: () => undefined });
  open = another.open;
  return <>{another.dialog}</>;
}

function capability(withSsh: boolean): ComputersCapability {
  return {
    snapshot: () => ({ device: "computer", computers: [] }),
    subscribe: () => () => undefined,
    pair: vi.fn().mockResolvedValue(undefined),
    use: vi.fn(),
    forget: vi.fn(),
    ssh: withSsh
      ? { hosts: vi.fn().mockResolvedValue([]), add: vi.fn(), status: vi.fn(), update: vi.fn(), stop: vi.fn() }
      : undefined,
  } as unknown as ComputersCapability;
}

it("leads from the switcher's Use another computer to the SSH form when the shell can use SSH", async () => {
  act(() => root.render(<Switcher capability={capability(true)} />));
  act(() => open());
  expect(dialog("Use another computer")).toBeTruthy();

  await click("Use a computer over SSH instead");
  await settle();
  expect(dialog("Use another computer")).toBeFalsy();
  expect(dialog("Use a computer over SSH")).toBeTruthy();
});

it("offers no SSH from the switcher when the shell cannot use SSH", () => {
  act(() => root.render(<Switcher capability={capability(false)} />));
  act(() => open());
  expect(dialog("Use another computer")).toBeTruthy();
  expect(buttons("Use a computer over SSH instead")).toHaveLength(0);
});
