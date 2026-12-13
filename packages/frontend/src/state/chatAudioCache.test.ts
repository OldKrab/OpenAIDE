import { describe, expect, it } from "vitest";
import type { LoadedChatAudio } from "../intents/chatAudioIntents";
import { createChatAudioCache } from "./chatAudioCache";

const audio = (data: string): LoadedChatAudio => ({ data, durationMs: 1_000, peaks: [0.5] });

describe("chatAudioCache", () => {
  it("keeps decoded voice messages within its byte bound, evicting the least recently shown", async () => {
    const cache = createChatAudioCache({ maxBytes: 10 });
    await cache.load("task", "a", async () => audio("aaaa"));
    await cache.load("task", "b", async () => audio("bbbb"));
    // Showing `a` again makes `b` the least recently shown.
    expect(cache.get("a")?.data).toBe("aaaa");

    await cache.load("task", "c", async () => audio("cccc"));

    expect(cache.heldBytes()).toBe(8);
    expect(cache.get("b")).toBeUndefined();
    expect(cache.get("a")?.data).toBe("aaaa");
    expect(cache.get("c")?.data).toBe("cccc");
  });

  it("decodes a shown voice message once, however many rows show it", async () => {
    const cache = createChatAudioCache();
    let loads = 0;
    const fetch = async () => {
      loads += 1;
      return audio("voice");
    };

    await Promise.all([cache.load("task", "a", fetch), cache.load("task", "a", fetch)]);
    await cache.load("task", "a", fetch);

    expect(loads).toBe(1);
  });
});
