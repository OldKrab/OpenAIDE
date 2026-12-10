// @vitest-environment jsdom

import { act } from "react";
import { describe, expect, it } from "vitest";
import { navigationGroup, taskRow } from "./navigationTestFixtures";
import { sidebarMotionHarness, task } from "./sidebarMotionTestKit";

const idle = (id: string) => taskRow(task({ task_id: id, title: id, project_id: "A" }));
const running = (id: string) => taskRow(task({ task_id: id, title: id, project_id: "A", status: "active" }), true);
const other = navigationGroup("B", "Beta", [taskRow(task({ task_id: "b1", title: "b1", project_id: "B" }))]);

const folds = (keyframes: Keyframe[]) => keyframes[0]?.opacity === 1 && keyframes.at(-1)?.height === "0px" && keyframes.at(-1)?.opacity === 0;
const grows = (keyframes: Keyframe[]) => keyframes[0]?.height === "0px" && keyframes[0]?.opacity === 0;

describe("useRowPresence and RowExit in a Project group", () => {
  const { harness, show, group, visibleTitles, renderedTitles, rowOf, playedOn } = sidebarMotionHarness();
  const alpha = (rows: ReturnType<typeof idle>[], counts: { total?: number; hidden?: number } = {}) =>
    navigationGroup("A", "Alpha", rows, counts);

  it("folds a row that left its group out where it was, then removes it", () => {
    show([alpha([idle("a1"), idle("a2"), idle("a3")]), other]);

    show([alpha([idle("a1"), idle("a3")]), other]);

    // The row the user saw stays in place while it folds, hidden from assistive technology.
    expect(renderedTitles("A")).toEqual(["a1", "a2", "a3"]);
    expect(visibleTitles("A")).toEqual(["a1", "a3"]);
    const [fold] = playedOn(rowOf("a2"));
    expect(folds(fold!.keyframes)).toBe(true);

    act(() => fold!.animation.finish());

    expect(renderedTitles("A")).toEqual(["a1", "a3"]);
  });

  it("grows a row in while the one it replaces folds out", () => {
    show([alpha([idle("a1"), idle("a2"), idle("a3")]), other]);

    show([alpha([idle("a0"), idle("a1"), idle("a2")]), other]);

    expect(grows(playedOn(rowOf("a0"))[0]!.keyframes)).toBe(true);
    expect(folds(playedOn(rowOf("a3"))[0]!.keyframes)).toBe(true);
  });

  it("moving a Project to the top zone folds its idle rows out, grows its live row in and fades the new count in", () => {
    show([other, alpha([idle("a1"), idle("a2"), idle("a3")], { total: 5, hidden: 2 })]);
    const more = () => group("A").querySelector<HTMLButtonElement>("button.project-task-more:not([tabindex='-1'])")!;
    expect(more().textContent).toBe("Show 2 more");

    // A Task starts in Alpha: App Server moves it up and shows only its live row.
    show([alpha([running("a4")], { total: 6, hidden: 5 }), other]);

    expect(visibleTitles("A")).toEqual(["a4"]);
    for (const title of ["a1", "a2", "a3"]) expect(folds(playedOn(rowOf(title))[0]!.keyframes), title).toBe(true);
    expect(grows(playedOn(rowOf("a4"))[0]!.keyframes)).toBe(true);
    expect(more().textContent).toBe("Show 5 more");
    expect(playedOn(more()).map((entry) => entry.keyframes[0]?.opacity)).toContain(0.25);
    const count = group("A").querySelector(".project-task-group-counts")!;
    expect(playedOn(count)).toHaveLength(1);
  });

  it("keeps Show more below the rows folding out above it", () => {
    show([other, alpha([idle("a1"), idle("a2"), idle("a3")])]);

    show([alpha([running("a2")], { total: 3, hidden: 2 }), other]);

    const items = [...group("A").querySelector(".project-task-group-rows-inner")!.children]
      .map((item) => item.querySelector(".task-title")?.textContent ?? item.textContent);
    expect(items).toEqual(["a1", "a2", "a3", "Show 2 more"]);
    // A Show more that just appeared grows in, with no second fade over it.
    const more = group("A").querySelector<HTMLElement>("button.project-task-more:not([tabindex='-1'])")!;
    expect(playedOn(more).map((entry) => grows(entry.keyframes))).toEqual([true]);
  });

  it("lets a row leave at once when the user asks for reduced motion", () => {
    harness.reduced = true;
    show([alpha([idle("a1"), idle("a2")]), other]);

    show([alpha([idle("a1")]), other]);

    expect(renderedTitles("A")).toEqual(["a1"]);
    expect(harness.played.some((entry) => folds(entry.keyframes))).toBe(false);
  });

  it("lets a row leave at once from a collapsed Project", () => {
    show([alpha([idle("a1"), idle("a2")]), other]);
    act(() => group("A").querySelector<HTMLButtonElement>("button[aria-expanded]")!.click());

    show([alpha([idle("a1")]), other]);

    expect(renderedTitles("A")).toEqual(["a1"]);
  });
});
