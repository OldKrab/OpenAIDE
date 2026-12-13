import { describe, expect, it, vi } from "vitest";
import { decodeVoiceAudio, formatVoiceTime, voiceBars, voicePeaksFromSamples } from "./voiceAudio";

describe("voice audio", () => {
  it("decodes a recording once into its length and one loudness value per 100 ms", async () => {
    const close = vi.fn(async () => undefined);
    const samples = new Float32Array(1_000).fill(0.5);
    samples.fill(0, 500);
    const decodeAudioData = vi.fn(async () => ({
      duration: 1,
      numberOfChannels: 1,
      sampleRate: 1_000,
      getChannelData: () => samples,
    }) as unknown as AudioBuffer);

    const decoded = await decodeVoiceAudio(btoa("voice"), () => ({ decodeAudioData, close }) as never);

    expect(decoded.durationMs).toBe(1_000);
    expect(decoded.peaks).toHaveLength(10);
    // Speech fills the first half of the waveform; silence reads as nothing.
    expect(decoded.peaks.slice(0, 5).every((peak) => peak > 0.5)).toBe(true);
    expect(decoded.peaks.slice(5)).toEqual([0, 0, 0, 0, 0]);
    expect(close).toHaveBeenCalledTimes(1);
  });

  it("rejects where the page has no decoder, so the player shows no waveform", async () => {
    await expect(decodeVoiceAudio("dm9pY2U=", undefined)).rejects.toMatchObject({ name: "VoiceDecodeUnavailableError" });
  });

  it("spreads loudness over a fixed number of bars and formats lengths as m:ss", () => {
    expect(voiceBars([], 3)).toEqual([0.1, 0.1, 0.1]);
    expect(voiceBars([0.2, 0.9, 0.4, 0.6], 2)).toEqual([0.9, 0.6]);
    expect(voicePeaksFromSamples(new Float32Array(0), 48_000)).toEqual([]);
    expect(formatVoiceTime(65_400)).toBe("1:05");
    expect(formatVoiceTime(-5)).toBe("0:00");
  });
});
