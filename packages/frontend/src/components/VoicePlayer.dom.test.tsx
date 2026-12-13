// @vitest-environment jsdom

import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { VoiceWaveform, voiceSeekTarget } from "./VoicePlayer";

describe("voice message seek slider", () => {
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

  function Slider({ durationMs }: { durationMs: number }) {
    const [progress, setProgress] = useState(0);
    return <VoiceWaveform count={20} durationMs={durationMs} onSeek={(fraction) => setProgress(Math.min(Math.max(fraction, 0), 1))} peaks={[0.2, 0.8]} progress={progress} />;
  }

  it("steps a second with arrows, five with Page keys, jumps with Home and End, and keeps those keys from the Composer", () => {
    const composerKeys = vi.fn();
    act(() => root.render(<div onKeyDown={(event) => composerKeys(event.key)}><Slider durationMs={20_000} /></div>));
    const slider = container.querySelector<HTMLElement>("[role='slider']")!;
    const press = (key: string) => {
      const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
      act(() => { slider.dispatchEvent(event); });
      return event;
    };

    expect(slider.getAttribute("aria-valuenow")).toBe("0");
    expect(press("ArrowRight").defaultPrevented).toBe(true);
    expect(slider.getAttribute("aria-valuenow")).toBe("1");
    press("PageUp");
    expect(slider.getAttribute("aria-valuenow")).toBe("6");
    press("ArrowLeft");
    expect(slider.getAttribute("aria-valuetext")).toBe("0:05 of 0:20");
    press("End");
    expect(slider.getAttribute("aria-valuenow")).toBe("20");
    press("PageDown");
    expect(slider.getAttribute("aria-valuenow")).toBe("15");
    press("Home");
    expect(slider.getAttribute("aria-valuenow")).toBe("0");
    expect(composerKeys).not.toHaveBeenCalled();

    // Keys the slider does not use still reach the Composer.
    expect(press("Enter").defaultPrevented).toBe(false);
    expect(composerKeys).toHaveBeenCalledWith("Enter");
  });

  it("names the target of each handled key and leaves other keys alone", () => {
    expect(voiceSeekTarget("ArrowUp", 0.5, 10_000)).toBeCloseTo(0.6);
    expect(voiceSeekTarget("ArrowDown", 0.5, 10_000)).toBeCloseTo(0.4);
    expect(voiceSeekTarget("PageUp", 0, 10_000)).toBeCloseTo(0.5);
    expect(voiceSeekTarget("Home", 0.7, 10_000)).toBe(0);
    expect(voiceSeekTarget("End", 0.2, 10_000)).toBe(1);
    expect(voiceSeekTarget("Tab", 0.2, 10_000)).toBeUndefined();
  });
});
