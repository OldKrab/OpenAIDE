import { describe, expect, it, vi } from "vitest";
import { AppServerProtocolError, TASK_AUDIO, type BackendConnection } from "@openaide/app-server-client";
import { requestChatAudio, type ChatAudioLoadLog } from "./chatAudioIntents";

function clock(...readings: number[]) {
  // timing: mocked — each read returns the next fixed reading.
  return () => readings.shift() ?? 0;
}

describe("requestChatAudio", () => {
  it("requests one voice message, decodes it once, and logs sizes and durations without the bytes", async () => {
    const request = vi.fn(async () => ({ data: "aGVsbG8=" }));
    const decode = vi.fn(async () => ({ durationMs: 3_200, peaks: [0.3, 0.6] }));
    const log = vi.fn<ChatAudioLoadLog>();

    const loaded = await requestChatAudio(
      { request: request as unknown as BackendConnection["request"] },
      "task_1",
      "audio_1",
      { decode, log, now: clock(100, 142) },
    );

    expect(loaded).toEqual({ data: "aGVsbG8=", durationMs: 3_200, peaks: [0.3, 0.6] });
    expect(request).toHaveBeenCalledWith(TASK_AUDIO, { taskId: "task_1", audioId: "audio_1" });
    expect(decode).toHaveBeenCalledWith("aGVsbG8=");
    expect(log.mock.calls).toEqual([
      ["chat_audio_load_started", { task_id: "task_1", audio_id: "audio_1" }],
      ["chat_audio_load_finished", {
        task_id: "task_1",
        audio_id: "audio_1",
        outcome: "loaded",
        duration_ms: 42,
        size_bytes: 5,
        audio_duration_ms: 3_200,
        decode_error_kind: undefined,
      }],
    ]);
  });

  it("still plays a recording this browser cannot decode, without its waveform", async () => {
    const request = vi.fn(async () => ({ data: "aGk=" }));
    const log = vi.fn<ChatAudioLoadLog>();

    const loaded = await requestChatAudio(
      { request: request as unknown as BackendConnection["request"] },
      "task_1",
      "audio_1",
      { decode: () => Promise.reject(Object.assign(new Error("bad"), { name: "EncodingError" })), log, now: clock(0, 1) },
    );

    expect(loaded).toEqual({ data: "aGk=", peaks: [] });
    expect(log).toHaveBeenLastCalledWith("chat_audio_load_finished", expect.objectContaining({
      outcome: "loaded_undecoded",
      decode_error_kind: "EncodingError",
      audio_duration_ms: undefined,
    }));
  });

  it("logs a failed request with its classified error and rejects", async () => {
    const failure = new AppServerProtocolError({
      error: { code: "notFound", message: "Voice message /secret/path missing" },
    } as ConstructorParameters<typeof AppServerProtocolError>[0]);
    const request = vi.fn(async () => { throw failure; });
    const decode = vi.fn();
    const log = vi.fn<ChatAudioLoadLog>();

    await expect(requestChatAudio(
      { request: request as unknown as BackendConnection["request"] },
      "task_1",
      "audio_1",
      { decode, log, now: clock(10, 25) },
    )).rejects.toBe(failure);

    expect(decode).not.toHaveBeenCalled();
    expect(log).toHaveBeenLastCalledWith("chat_audio_load_failed", {
      task_id: "task_1",
      audio_id: "audio_1",
      outcome: "failed",
      duration_ms: 15,
      error_name: failure.name,
      error_code: "notFound",
    });
    expect(JSON.stringify(log.mock.calls)).not.toContain("/secret/path");
  });
});
