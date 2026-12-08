// @vitest-environment jsdom

import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { SettingsGroupView } from "./settingsKit";
import type { SettingsRow } from "./settingsModel";
import { mount, unmount } from "./settingsTestSupport";

type Animated = { element: HTMLElement; keyframes: Keyframe[]; animation: { onfinish: (() => void) | null; oncancel: (() => void) | null } };
let animated: Animated[] = [];

beforeEach(() => {
  animated = [];
  HTMLElement.prototype.animate = vi.fn(function (this: HTMLElement, keyframes: Keyframe[]) {
    const animation = { onfinish: null, oncancel: null };
    animated.push({ element: this, keyframes, animation });
    return animation as unknown as Animation;
  }) as unknown as HTMLElement["animate"];
});

afterEach(() => {
  unmount();
  delete (HTMLElement.prototype as Partial<HTMLElement>).animate;
});

const rows = (...names: string[]): SettingsRow[] => names.map((name) => ({ id: name, label: name }));
const shown = () => [...document.querySelectorAll<HTMLElement>("li")].map((row) => `${row.dataset.rowKey}${row.dataset.leaving === undefined ? "" : " leaving"}`);
const group = (names: string[], { title = "Devices", needle = "" } = {}) => (
  <SettingsGroupView group={{ id: "devices", title, empty: "Loading…", rows: rows(...names) }} needle={needle} />
);

it("keeps the first render and the first data still", async () => {
  await mount(group([]));
  await mount(group(["phone", "add"]));

  expect(animated).toHaveLength(0);
});

it("grows in a row the list gains", async () => {
  await mount(group(["phone", "add"]));
  await mount(group(["phone", "tablet", "add"]));

  expect(animated.map((entry) => entry.element.dataset.rowKey)).toEqual(["tablet"]);
  expect(animated[0]!.keyframes[0]).toMatchObject({ height: "0px", opacity: 0 });
});

it("shrinks away a row the list loses, in its old place, and drops it when the exit ends", async () => {
  await mount(group(["phone", "tablet", "add"]));
  await mount(group(["phone", "add"]));

  expect(shown()).toEqual(["phone", "tablet leaving", "add"]);
  const leaving = document.querySelector<HTMLElement>('[data-row-key="tablet"]')!;
  expect(leaving.inert).toBe(true);
  expect(leaving.getAttribute("aria-hidden")).toBe("true");
  expect(animated.map((entry) => entry.keyframes.at(-1))).toEqual([expect.objectContaining({ height: "0px", opacity: 0 })]);

  animated[0]!.animation.onfinish?.();
  expect(shown()).toEqual(["phone", "add"]);
});

it("keeps several leaving rows in their order", async () => {
  await mount(group(["a", "b", "c", "add"]));
  await mount(group(["a", "add"]));

  expect(shown()).toEqual(["a", "b leaving", "c leaving", "add"]);
});

it("replaces the list without motion when a search or its subject changes", async () => {
  await mount(group(["phone", "tablet", "add"]));
  await mount(group(["phone"], { needle: "pho" }));
  await mount(group(["laptop", "add"], { title: "Devices using studio", needle: "pho" }));

  expect(animated).toHaveLength(0);
  expect(shown()).toEqual(["laptop", "add"]);
});
