import { describe, expect, it } from "vitest";
import { fitsSegments } from "./ComposerOptionsPanel";

describe("fitsSegments", () => {
  it("puts a few short values without descriptions side by side", () => {
    expect(fitsSegments([{ label: "Low" }, { label: "Medium" }, { label: "High" }])).toBe(true);
  });

  it("lists values that carry descriptions, so each can be read before picking it", () => {
    expect(fitsSegments([
      { label: "Default", description: "Standard agent" },
      { label: "Junior", description: "Mechanical jobs with a clear instruction" },
      { label: "Middle" },
    ])).toBe(false);
  });
});
