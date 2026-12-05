// @vitest-environment jsdom

import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ConfigOptionsCatalog, TaskContextUsage } from "@openaide/app-shell-contracts";
import { ComposerContextUsageControl, ComposerWithContextUsage } from "./ContextUsageIndicator";

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: ReturnType<typeof createRoot>;

beforeEach(() => {
  // A computer window wider than a phone.
  vi.stubGlobal("matchMedia", () => Object.assign(new EventTarget(), { matches: false }));
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
});

async function render(usage: TaskContextUsage, configOptions?: ConfigOptionsCatalog) {
  await act(async () => root.render(
    <ComposerWithContextUsage configOptions={configOptions} usage={usage}>
      <section className="composer">
        <div className="composer-actions"><ComposerContextUsageControl /></div>
      </section>
    </ComposerWithContextUsage>,
  ));
}

const button = () => container.querySelector<HTMLButtonElement>(".composer-actions .context-usage-compact");

describe("Composer context usage", () => {
  it("keeps the context in one button in the Composer row and opens its details above it", async () => {
    await render({
      used_tokens: 31_000,
      capacity_tokens: 258_400,
      cost: { amount: "0.42", currency: "USD" },
      last_turn: {
        total_tokens: 168_500,
        input_tokens: 1_700,
        output_tokens: 118,
        reasoning_tokens: 14,
        cached_read_tokens: 166_700,
        cached_write_tokens: 86,
      },
    }, modelOptions);

    expect(button()?.textContent).toBe("12%");
    expect(button()?.getAttribute("aria-label")).toBe("Context usage: 12% used. Show details");
    expect(button()?.querySelector(".context-usage-ring-fill")?.getAttribute("stroke-dasharray")).toBe("12 100");
    expect(button()?.getAttribute("aria-expanded")).toBe("false");
    expect(document.querySelector('[role="dialog"]')).toBeNull();

    await act(async () => button()!.click());

    expect(button()?.getAttribute("aria-expanded")).toBe("true");
    const panel = document.querySelector('[role="dialog"]');
    expect(panel?.classList.contains("composer-desktop-popup")).toBe(true);
    expect(panel?.textContent).toContain("12% used");
    expect(panel?.textContent).toContain("GPT-5.6-Sol");
    expect(panel?.textContent).toContain("Cache read");
    expect(panel?.textContent).toContain("Cache write");
    expect(panel?.textContent).toContain("Session cost");
  });

  it("draws nothing while the context capacity is unknown", async () => {
    await render({ used_tokens: 3_000, capacity_tokens: 0 });
    expect(button()).toBeNull();
  });
});

const modelOptions: ConfigOptionsCatalog = {
  agent_id: "codex",
  status: "ready",
  options: [{
    id: "model",
    label: "Model",
    category: "model",
    kind: "select",
    current_value: { type: "id", value: "gpt-5.6-sol" },
    values: [{ id: "gpt-5.6-sol", label: "GPT-5.6-Sol" }],
  }],
};
