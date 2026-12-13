import { describe, expect, it, vi } from "vitest";
import {
  VOICE_RECORDING_BITS_PER_SECOND,
  VOICE_RECORDING_MAX_MS,
  VoiceRecorder,
  type VoiceRecorderEvent,
  type VoiceRecorderPlatform,
  type VoiceRecording,
} from "./voiceRecorder";
import type { ClientDiagnosticFields } from "../intents/clientDiagnosticsIntents";

/** A MediaRecorder that hands over one chunk when stopped, as browsers do without a timeslice. */
class FakeMediaRecorder {
  state: RecordingState = "inactive";
  mimeType = "audio/webm;codecs=opus";
  ondataavailable: ((event: { data: Blob }) => void) | null = null;
  onstop: (() => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  chunk = new Blob(["voice bytes"], { type: "audio/webm;codecs=opus" });

  constructor(readonly options: MediaRecorderOptions) {}

  start() {
    this.state = "recording";
  }

  stop() {
    if (this.state === "inactive") return;
    this.state = "inactive";
    queueMicrotask(() => {
      this.ondataavailable?.({ data: this.chunk });
      this.onstop?.();
    });
  }

  /** The browser stops a recorder whose microphone went away. */
  loseDevice() {
    this.stop();
  }
}

function harness({ getUserMedia }: { getUserMedia?: () => Promise<MediaStream> } = {}) {
  let clock = 1_000;
  const track = { stop: vi.fn() };
  const stream = { getTracks: () => [track] } as unknown as MediaStream;
  const recorders: FakeMediaRecorder[] = [];
  const timers: Array<{ callback: () => void; ms: number; cleared: boolean }> = [];
  const events: Array<{ event: VoiceRecorderEvent; fields: ClientDiagnosticFields }> = [];
  const platform: VoiceRecorderPlatform = {
    getUserMedia: vi.fn(getUserMedia ?? (async () => stream)),
    createRecorder: (_stream, options) => {
      const recorder = new FakeMediaRecorder(options);
      recorders.push(recorder);
      return recorder as unknown as MediaRecorder;
    },
    now: () => clock,
    setTimer: (callback, ms) => {
      const timer = { callback, ms, cleared: false };
      timers.push(timer);
      return () => { timer.cleared = true; };
    },
  };
  const failures: string[] = [];
  let autoFinish!: (recording: VoiceRecording) => void;
  const autoFinished = new Promise<VoiceRecording>((resolve) => { autoFinish = resolve; });
  const recorder = new VoiceRecorder(platform, {
    log: (event, fields) => events.push({ event, fields }),
    onAutoFinish: (recording) => autoFinish(recording),
    onFailed: (failure) => failures.push(failure),
  });
  return {
    advance: (ms: number) => { clock += ms; },
    autoFinished,
    events,
    failures,
    platform,
    recorder,
    recorders,
    stream,
    timers,
    track,
  };
}

describe("voice recorder", () => {
  it("records at the voice bit rate, keeps the recording on Stop, and lets go of the microphone", async () => {
    const run = harness();
    await run.recorder.start();

    expect(run.recorder.phase).toBe("recording");
    expect(run.recorders[0].options).toEqual({ audioBitsPerSecond: VOICE_RECORDING_BITS_PER_SECOND });
    expect(run.events).toEqual([{
      event: "voice_recording_started",
      fields: { mime_type: "audio_webm", codecs: "opus", permission_wait_ms: 0, level_meter: false },
    }]);

    run.advance(2_500);
    const recording = await run.recorder.finish();

    expect(recording).toMatchObject({ mimeType: "audio/webm;codecs=opus", durationMs: 2_500, end: "stopped" });
    expect(recording?.blob.size).toBe(run.recorders[0].chunk.size);
    // One loudness value per 100 ms of the recording.
    expect(recording?.peaks).toHaveLength(25);
    expect(run.track.stop).toHaveBeenCalledTimes(1);
    expect(run.timers[0].cleared).toBe(true);
    expect(run.events.at(-1)).toEqual({
      event: "voice_recording_finished",
      fields: { outcome: "stopped", duration_ms: 2_500, size_bytes: recording?.blob.size, mime_type: "audio_webm", codecs: "opus" },
    });
    expect(run.events.map((entry) => entry.event)).toEqual(["voice_recording_started", "voice_recording_finished"]);
  });

  it("discards a cancelled recording and releases the microphone once", async () => {
    const run = harness();
    await run.recorder.start();
    run.advance(800);

    run.recorder.cancel("user");
    run.recorder.cancel("unmount");

    expect(run.recorder.phase).toBe("cancelled");
    expect(run.track.stop).toHaveBeenCalledTimes(1);
    expect(await run.recorder.finish()).toBeUndefined();
    expect(run.events.at(-1)).toEqual({
      event: "voice_recording_cancelled",
      fields: { outcome: "cancelled", reason: "user", started: true, duration_ms: 800 },
    });
    expect(run.events.filter((entry) => entry.event !== "voice_recording_started")).toHaveLength(1);
  });

  it("finishes by itself at the length cap and keeps what was recorded", async () => {
    const run = harness();
    await run.recorder.start();
    expect(run.timers[0].ms).toBe(VOICE_RECORDING_MAX_MS);

    run.advance(VOICE_RECORDING_MAX_MS);
    run.timers[0].callback();

    expect(await run.autoFinished).toMatchObject({ durationMs: VOICE_RECORDING_MAX_MS, end: "capped" });
    expect(run.track.stop).toHaveBeenCalledTimes(1);
    expect(run.events.at(-1)?.fields).toMatchObject({ outcome: "capped", duration_ms: VOICE_RECORDING_MAX_MS });
  });

  it("keeps the recording when the microphone goes away mid-recording", async () => {
    const run = harness();
    await run.recorder.start();
    run.advance(1_200);

    run.recorders[0].loseDevice();

    expect(await run.autoFinished).toMatchObject({ durationMs: 1_200, end: "interrupted" });
    expect(run.track.stop).toHaveBeenCalledTimes(1);
  });

  it("reports a blocked microphone with its classified reason only", async () => {
    const denied = Object.assign(new Error("Permission denied by the user at some URL"), { name: "NotAllowedError" });
    const run = harness({ getUserMedia: () => Promise.reject(denied) });

    await run.recorder.start();

    expect(run.recorder.phase).toBe("failed");
    expect(run.failures).toEqual(["permission_denied"]);
    expect(run.events).toEqual([{
      event: "voice_recording_failed",
      fields: { outcome: "failed", error_name: "permission_denied", error_code: "NotAllowedError", duration_ms: 0 },
    }]);
    expect(JSON.stringify(run.events)).not.toContain("Permission denied");
  });

  it("reports a missing microphone", async () => {
    const run = harness({ getUserMedia: () => Promise.reject(Object.assign(new Error("none"), { name: "NotFoundError" })) });

    await run.recorder.start();

    expect(run.failures).toEqual(["no_device"]);
  });

  it("fails on a recorder error and still releases the microphone", async () => {
    const run = harness();
    await run.recorder.start();

    run.recorders[0].onerror?.(Object.assign(new Event("error"), { error: { name: "UnknownError" } }));

    expect(run.recorder.phase).toBe("failed");
    expect(run.failures).toEqual(["recorder_error"]);
    expect(run.track.stop).toHaveBeenCalledTimes(1);
    expect(run.events.at(-1)?.fields).toMatchObject({ error_name: "recorder_error", error_code: "UnknownError" });
  });

  it("stops the microphone it was granted after the recording was cancelled while asking", async () => {
    let grant!: (stream: MediaStream) => void;
    const run = harness({ getUserMedia: () => new Promise<MediaStream>((resolve) => { grant = resolve; }) });
    const starting = run.recorder.start();
    expect(run.recorder.phase).toBe("starting");

    // Stop before the browser answered discards the recording.
    expect(await run.recorder.finish()).toBeUndefined();
    grant(run.stream);
    await starting;

    expect(run.recorder.phase).toBe("cancelled");
    expect(run.recorders).toHaveLength(0);
    expect(run.track.stop).toHaveBeenCalledTimes(1);
    expect(run.events).toEqual([{
      event: "voice_recording_cancelled",
      fields: { outcome: "cancelled", reason: "user", started: false, duration_ms: 0 },
    }]);
  });
});
