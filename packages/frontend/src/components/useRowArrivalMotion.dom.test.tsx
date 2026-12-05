// @vitest-environment jsdom

import { act, useRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useRowArrivalMotion } from "./useRowArrivalMotion";

function Group({ keys, open }: { keys: string[]; open: boolean }) {
  const list = useRef<HTMLDivElement>(null);
  useRowArrivalMotion(list, keys, open);
  return (
    <div ref={list}>
      {keys.map((key) => <div className="task-row" data-key={key} key={key} />)}
      <button type="button">Show more</button>
    </div>
  );
}

describe("useRowArrivalMotion", () => {
  let container: HTMLDivElement;
  let root: Root;
  let animated: { key: string | undefined; keyframes: Keyframe[] }[];
  let reduced: boolean;

  beforeEach(() => {
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    animated = [];
    reduced = false;
    Object.defineProperty(HTMLElement.prototype, "animate", {
      configurable: true,
      value: vi.fn(function (this: HTMLElement, keyframes: Keyframe[]) {
        animated.push({ key: this.dataset.key, keyframes });
        return {} as Animation;
      }),
    });
    Object.defineProperty(window, "matchMedia", {
      configurable: true,
      value: vi.fn(() => ({ matches: reduced })),
    });
  });

  afterEach(() => {
    act(() => root.unmount());
    container.remove();
    delete (HTMLElement.prototype as Partial<HTMLElement>).animate;
    vi.restoreAllMocks();
  });

  const show = (keys: string[], open = true) => act(() => root.render(<Group keys={keys} open={open} />));

  it("grows in only the rows an open group gains", () => {
    show(["a", "b", "c"]);
    expect(animated).toEqual([]);

    show(["a", "b", "c", "d", "e"]);
    expect(animated.map((entry) => entry.key)).toEqual(["d", "e"]);
    expect(animated[0].keyframes[0]).toMatchObject({ height: "0px", opacity: 0 });
  });

  it("keeps still when a row replaces another, while closed, and on reopening", () => {
    show(["a", "b", "c"]);
    show(["z", "a", "b"]);
    show(["z", "a", "b", "c"], false);
    show(["z", "a", "b", "c"], true);

    expect(animated).toEqual([]);
  });

  it("only fades rows in when the user asks for reduced motion", () => {
    reduced = true;
    show(["a"]);
    show(["a", "b"]);

    expect(animated).toEqual([{ key: "b", keyframes: [{ opacity: 0 }, { opacity: 1 }] }]);
  });
});
