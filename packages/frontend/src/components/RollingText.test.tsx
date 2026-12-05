import { act, create } from "react-test-renderer";
import { afterEach, describe, expect, it, vi } from "vitest";
import { RollingText } from "./RollingText";

describe("RollingText", () => {
  afterEach(() => vi.useRealTimers());

  it("shows the new words at once and drops the old ones after their exit, even when no animation runs", () => {
    vi.useFakeTimers();
    let tree: ReturnType<typeof create>;
    act(() => {
      tree = create(<RollingText text="Reading files" />);
    });
    act(() => {
      tree!.update(<RollingText text="History updated" />);
    });
    let json = JSON.stringify(tree!.toJSON());
    expect(json).toContain("History updated");
    expect(json).toContain("Reading files");

    act(() => {
      vi.advanceTimersByTime(400); // timing: mocked — the old words' exit time on a fake clock.
    });
    json = JSON.stringify(tree!.toJSON());
    expect(json).toContain("History updated");
    expect(json).not.toContain("Reading files");
  });

  it("keeps the old words of a later change when an earlier timer would fire", () => {
    vi.useFakeTimers();
    let tree: ReturnType<typeof create>;
    act(() => {
      tree = create(<RollingText text="one" />);
    });
    act(() => {
      tree!.update(<RollingText text="two" />);
    });
    act(() => {
      vi.advanceTimersByTime(300); // timing: mocked — part of the first exit on a fake clock.
      tree!.update(<RollingText text="three" />);
      vi.advanceTimersByTime(150); // timing: mocked — past the first exit, inside the second.
    });
    const json = JSON.stringify(tree!.toJSON());
    expect(json).toContain("two");
    expect(json).toContain("three");
  });
});
