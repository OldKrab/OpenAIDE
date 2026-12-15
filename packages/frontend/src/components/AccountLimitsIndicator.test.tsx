// @vitest-environment jsdom
// timing-file: mocked — reset labels read a clock pinned by Vitest fake timers.

import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentAccountLimits } from "@openaide/app-server-client";
import type { TaskContextUsage } from "@openaide/app-shell-contracts";
import { ComposerContextUsageControl, ComposerWithContextUsage } from "./ContextUsageIndicator";

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const NOON = Date.parse("2026-10-09T12:00:00");
const CONTEXT: TaskContextUsage = { used_tokens: 40_000, capacity_tokens: 100_000 };

let container: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
let media: EventTarget & { matches: boolean };

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOON);
  // A computer window wider than a phone unless a test narrows it.
  media = Object.assign(new EventTarget(), { matches: false });
  vi.stubGlobal("matchMedia", () => media);
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  delete document.body.dataset.shell;
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

function limits(fiveHour: number, overrides: Partial<AgentAccountLimits["windows"][number]> = {}): AgentAccountLimits {
  return {
    planLabel: "Max",
    windows: [
      { kind: "fiveHour", usedPercent: fiveHour, resetsAtMs: Date.parse("2026-10-09T14:30:00"), status: "ok", ...overrides },
      { kind: "weekly", usedPercent: 22, resetsAtMs: Date.parse("2026-10-12T09:00:00"), status: "ok" },
      { kind: "weeklyModel", modelLabel: "Opus", usedPercent: 17, resetsAtMs: Date.parse("2026-10-12T09:00:00"), status: "ok" },
    ],
  };
}

async function render(accountLimits?: AgentAccountLimits, usage: TaskContextUsage | null = CONTEXT, agentLabel = "Claude") {
  await act(async () => root.render(
    <ComposerWithContextUsage accountLimits={accountLimits} agentLabel={agentLabel} usage={usage ?? undefined}>
      <section className="composer">
        <div className="composer-actions"><ComposerContextUsageControl /></div>
      </section>
    </ComposerWithContextUsage>,
  ));
}

const usageButton = () => container.querySelector<HTMLButtonElement>(".composer-actions .context-usage-compact");
const edge = () => container.querySelector<HTMLButtonElement>(".account-limits-edge");

describe("Composer account limits", () => {
  it("draws nothing until the Agent has reported limits", async () => {
    await render(undefined, null);
    expect(usageButton()).toBeNull();
    expect(edge()).toBeNull();
  });

  it("keeps the 5-hour and weekly limits in view after the context on a computer", async () => {
    await render(limits(38));
    expect(usageButton()?.getAttribute("aria-label"))
      .toBe("Context usage: 40% used. 5-hour limit: 62% left. Weekly limit: 78% left. Show details");
    expect(container.querySelectorAll(".usage-limit-gauge")).toHaveLength(2);
    // Healthy windows show as gauges alone, with their words in the hover tip.
    expect(container.querySelector(".usage-limit-figure")).toBeNull();
    expect(container.querySelector(".usage-tip")?.textContent).toContain("5-hour limit62% left");
    // The per-model window stays in the details panel.
    expect(container.textContent).not.toContain("Opus");
    expect(edge()).toBeNull();
  });

  it("shows a weekly-only Codex reading before the first turn", async () => {
    await render({
      windows: [{ kind: "weekly", usedPercent: 22, status: "ok", resetsAtMs: Date.parse("2026-10-12T09:00:00") }],
    }, null, "Codex");
    expect(usageButton()?.getAttribute("aria-label")).toBe("Weekly limit: 78% left. Show details");
    await act(async () => usageButton()!.click());
    const details = document.querySelector('[role="dialog"]')?.textContent;
    expect(details).toContain("Codex limits");
    expect(details).toContain("78% left");
    expect(details).not.toContain("5-hour");
  });

  it("adds the figure of the window that is reached", async () => {
    const value = limits(40);
    value.windows[1] = { ...value.windows[1]!, status: "reached", usedPercent: 100 };
    await render(value);
    const figure = container.querySelector(".usage-limit-figure");
    expect(figure?.textContent).toBe("0%");
    expect(figure?.classList.contains("account-limits-reached")).toBe(true);
    expect(usageButton()?.getAttribute("aria-label")).toContain("Weekly limit: used up");
  });

  it("speaks about the limits on a phone only when the Agent warns", async () => {
    document.body.dataset.shell = "web";
    media.matches = true;
    await render(limits(38));
    expect(usageButton()?.textContent).toBe("40%");
    expect(usageButton()?.querySelector(".context-usage-ring")).not.toBeNull();

    await render(limits(91, { status: "warning" }));
    // Spaces in the rolling figure are no-break spaces, so the words never split.
    expect(usageButton()?.textContent?.replaceAll("\u00a0", " ")).toBe("5h: 9% left");
    expect(usageButton()?.querySelector(".context-usage-ring")).toBeNull();
    expect(usageButton()?.classList.contains("account-limits-warning")).toBe(true);
    expect(usageButton()?.getAttribute("aria-label")).toBe("Context usage: 40% used. 5-hour limit: 9% left. Show details");
  });

  it("opens the context and every limit window with its reset in one panel", async () => {
    await render(limits(38));
    await act(async () => usageButton()!.click());
    const dialog = document.querySelector('[role="dialog"]');
    expect(dialog?.querySelector(".context-usage-panel")?.textContent).toContain("40% used");
    const panel = dialog?.querySelector(".account-limits-panel");
    expect(panel?.textContent).toContain("Claude limits");
    expect(panel?.textContent).toContain("Max");
    expect(panel?.textContent).toContain("62% left");
    expect(panel?.querySelector<HTMLElement>(".account-limits-meter-track span")?.style.width).toBe("62%");
    expect(panel?.textContent).toContain("resets in 2 h 30 min");
    expect(panel?.textContent).toContain("Week · Opus");
    expect(panel?.textContent).toMatch(/resets \w+,? \d/);
  });

  it("colours a window that drains faster than its time runs out", async () => {
    // At noon the 5-hour window is half over, so half of it should still be left.
    await render(limits(52));
    const fiveHour = () => container.querySelector(".usage-limit-gauge");
    expect(fiveHour()?.classList.contains("account-limits-ok")).toBe(true);

    await render(limits(70));
    expect(fiveHour()?.classList.contains("account-limits-fast")).toBe(true);
  });

  it("keeps both windows on the border of a narrow computer window", async () => {
    media.matches = true;
    const value = limits(24);
    value.windows[1] = { ...value.windows[1]!, status: "warning", usedPercent: 91 };
    await render(value);
    expect(edge()?.dataset.compact).toBe("true");
    const segments = container.querySelectorAll(".account-limits-segment");
    expect(segments).toHaveLength(2);
    expect(segments[1]?.classList.contains("account-limits-warning")).toBe(true);
    expect(edge()?.getAttribute("aria-label")).toBe("Claude weekly limit: 9% left. Show limits");
  });

  it("closes the context details when the limits open, and the reverse, in a narrow computer window", async () => {
    media.matches = true;
    await render(limits(38));
    // A closing panel stays mounted for its exit, so the triggers say what is open.
    const contextOpen = () => usageButton()!.getAttribute("aria-expanded") === "true";
    const limitsOpen = () => edge()!.getAttribute("aria-expanded") === "true";

    await act(async () => usageButton()!.click());
    expect(contextOpen()).toBe(true);
    await act(async () => edge()!.click());
    expect(limitsOpen()).toBe(true);
    expect(contextOpen()).toBe(false);
    await act(async () => usageButton()!.click());
    expect(contextOpen()).toBe(true);
    expect(limitsOpen()).toBe(false);
  });
});
