// @vitest-environment jsdom

import { afterEach, expect, it, vi } from "vitest";
import { computerName, type ComputersSnapshot } from "../services/computers";
import { withComputerPreferences } from "./computerPreferences";

afterEach(() => window.localStorage.clear());

it("keeps local display names across reloads, isolated by id, and clears them on forget", async () => {
  const snapshot: ComputersSnapshot = {
    device: "computer",
    computers: ["one", "two"].map(id => ({ id, current: false, name: "Studio" })),
  };
  const source = {
    snapshot: () => snapshot,
    subscribe: () => () => undefined,
    use: vi.fn(),
    forget: vi.fn(async () => undefined),
  };
  const computers = withComputerPreferences(source, window);
  const changed = vi.fn();
  const unsubscribe = computers.subscribe(changed);
  expect(computers.snapshot()).toBe(computers.snapshot());
  await computers.rename!("one", "Laptop");
  await computers.rememberVersion!("one", "1.1.0");
  expect(changed).toHaveBeenCalledTimes(2);
  expect(snapshot.computers.map(computerName)).toEqual(["Studio", "Studio"]);
  const reload = withComputerPreferences(source, window);
  expect(reload.snapshot()?.computers.map(computerName)).toEqual(["Laptop", "Studio"]);
  expect(reload.snapshot()?.computers[0].lastVersion).toBe("1.1.0");
  await reload.forget("one");
  expect(reload.snapshot()).toEqual(snapshot);
  await expect(reload.rename!("unknown", "Laptop")).rejects.toThrow();
  unsubscribe();
});
