// @vitest-environment jsdom

import { describe, expect, it } from "vitest";
import { navigationGroup, taskRow } from "./navigationTestFixtures";
import { movedPositions } from "./ProjectGroupMotion";
import { fakeTop, sidebarMotionHarness, task } from "./sidebarMotionTestKit";

const idle = (id: string, projectId: string) => taskRow(task({ task_id: id, title: id, project_id: projectId }));
const running = (id: string, projectId: string) => taskRow(task({ task_id: id, title: id, project_id: projectId, status: "active" }), true);

/** Where a slide starts, relative to where the element now is. */
function startOffset(keyframes: Keyframe[]) {
  const match = /^translateY\((-?[\d.]+)px\)$/.exec(String(keyframes[0]?.transform));
  return match ? Number(match[1]) : undefined;
}

describe("ProjectGroupMotion", () => {
  const { harness, show, group, rowOf, playedOn } = sidebarMotionHarness();
  const projectA = (rows = [idle("a1", "A")]) => navigationGroup("A", "Alpha", rows);
  const projectB = (rows = [idle("b1", "B")]) => navigationGroup("B", "Beta", rows);
  const projectC = (rows = [idle("c1", "C")]) => navigationGroup("C", "Gamma", rows);
  const slidesOf = (element: Element) => playedOn(element).filter((entry) => entry.keyframes.some((frame) => "transform" in frame));

  it("slides each Project group from where it was to the place the next frame gives it", () => {
    show([projectA(), projectB(), projectC()]);
    const was = new Map(["A", "B", "C"].map((id) => [id, fakeTop(group(id))]));
    expect(harness.played).toEqual([]);

    // A Task starts in Gamma, at the bottom: App Server moves it to the top.
    show([projectC([running("c2", "C"), idle("c1", "C")]), projectA(), projectB()]);

    for (const id of ["A", "B", "C"]) {
      const [slide] = slidesOf(group(id));
      expect(startOffset(slide!.keyframes), id).toBe(was.get(id)! - fakeTop(group(id)));
      expect(slide!.keyframes.at(-1)).toMatchObject({ transform: "none" });
    }
  });

  it("slides a row that changed place inside its group", () => {
    show([projectA([idle("a1", "A"), idle("a2", "A")]), projectB()]);
    const was = fakeTop(rowOf("a2"));

    show([projectA([idle("a2", "A"), idle("a1", "A")]), projectB()]);

    expect(startOffset(slidesOf(rowOf("a2"))[0]!.keyframes)).toBe(was - fakeTop(rowOf("a2")));
    expect(slidesOf(group("B"))).toEqual([]);
  });

  it("keeps still when a frame moves nothing", () => {
    show([projectA(), projectB()]);
    show([projectA([taskRow(task({ task_id: "a1", title: "Renamed", project_id: "A" }))]), projectB()]);

    expect(harness.played).toEqual([]);
  });

  it("restarts a slide in flight from where the group is", () => {
    show([projectA(), projectB()]);
    show([projectB(), projectA()]);
    const first = slidesOf(group("A"))[0]!;
    let cancelled = false;
    first.animation.oncancel = () => { cancelled = true; };

    show([projectA(), projectB()]);

    expect(cancelled).toBe(true);
    expect(slidesOf(group("A"))).toHaveLength(2);
  });

  it("only fades a moved group in, without travel, when the user asks for reduced motion", () => {
    harness.reduced = true;
    show([projectA(), projectB(), projectC()]);

    show([projectC(), projectA(), projectB()]);

    expect(harness.played.some((entry) => entry.keyframes.some((frame) => "transform" in frame || "height" in frame))).toBe(false);
    expect(harness.played.map((entry) => entry.element)).toEqual([group("C")]);
  });
});

describe("movedPositions", () => {
  it("names the items outside the longest run that kept its order", () => {
    // C moved from last to first; A and B kept their order.
    expect(movedPositions([2, 0, 1])).toEqual(new Set([0]));
    expect(movedPositions([0, 1, 2])).toEqual(new Set());
  });

  it("in a swap, names the preferred item as the one that moved", () => {
    expect(movedPositions([1, 0], new Set([0]))).toEqual(new Set([0]));
    expect(movedPositions([1, 0], new Set([1]))).toEqual(new Set([1]));
  });
});
