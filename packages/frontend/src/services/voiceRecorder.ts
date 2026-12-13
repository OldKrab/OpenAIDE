import type { ClientDiagnosticFields } from "../intents/clientDiagnosticsIntents";
import { VOICE_PEAK_INTERVAL_MS, voiceLoudness } from "./voiceAudio";

/** A recording finishes by itself here and is kept as if Stop had been pressed. */
export const VOICE_RECORDING_MAX_MS = 10 * 60_000;
/** Speech stays clear at this rate; ten minutes come to about 2.4 MB. */
export const VOICE_RECORDING_BITS_PER_SECOND = 32_000;

export type VoiceRecorderPhase = "idle" | "starting" | "recording" | "finishing" | "finished" | "cancelled" | "failed";

/** Why a recording could not start or went wrong; also the logged `error_kind`. */
export type VoiceRecordingFailure =
  | "permission_denied"
  | "no_device"
  | "device_busy"
  | "unsupported"
  | "recorder_error"
  | "empty_recording";

/** How a kept recording ended: the user's Stop, the length cap, or the microphone going away. */
export type VoiceRecordingEnd = "stopped" | "capped" | "interrupted";

export type VoiceRecordingCancelReason = "user" | "task_switch" | "unmount";

export type VoiceRecording = {
  blob: Blob;
  mimeType: string;
  durationMs: number;
  /** Loudness from 0 to 1 per {@link VOICE_PEAK_INTERVAL_MS}, oldest first. */
  peaks: number[];
  end: VoiceRecordingEnd;
};

export type VoiceRecorderEvent =
  | "voice_recording_started"
  | "voice_recording_finished"
  | "voice_recording_cancelled"
  | "voice_recording_failed";

/** Receives metadata only: durations, sizes, the container, and classified errors. */
export type VoiceRecorderLog = (event: VoiceRecorderEvent, fields: ClientDiagnosticFields) => void;

/** The browser capabilities a recording uses; tests pass fakes. */
export type VoiceRecorderPlatform = {
  getUserMedia(constraints: MediaStreamConstraints): Promise<MediaStream>;
  createRecorder(stream: MediaStream, options: MediaRecorderOptions): MediaRecorder;
  /** Absent where Web Audio is missing: the recording works, the level stays flat. */
  createAudioContext?(): AudioContext;
  now(): number;
  setTimer(callback: () => void, ms: number): () => void;
};

/** Whether this page can record from a microphone at all (a secure context with MediaRecorder). */
export function voiceCaptureSupported() {
  return typeof navigator !== "undefined"
    && typeof navigator.mediaDevices?.getUserMedia === "function"
    && typeof MediaRecorder === "function";
}

export function browserVoiceRecorderPlatform(): VoiceRecorderPlatform | undefined {
  if (!voiceCaptureSupported()) return undefined;
  const scope = globalThis as typeof globalThis & { webkitAudioContext?: typeof AudioContext };
  const Context = scope.AudioContext ?? scope.webkitAudioContext;
  return {
    getUserMedia: (constraints) => navigator.mediaDevices.getUserMedia(constraints),
    createRecorder: (stream, options) => new MediaRecorder(stream, options),
    createAudioContext: typeof Context === "function" ? () => new Context() : undefined,
    now: () => performance.now(),
    setTimer: (callback, ms) => {
      const timer = globalThis.setTimeout(callback, ms);
      return () => globalThis.clearTimeout(timer);
    },
  };
}

/** Maps a `getUserMedia` or `MediaRecorder` rejection onto the reasons the Composer explains. */
export function classifyVoiceRecordingError(error: unknown): VoiceRecordingFailure {
  switch (errorName(error)) {
    case "NotAllowedError":
    case "SecurityError":
      return "permission_denied";
    case "NotFoundError":
    case "OverconstrainedError":
      return "no_device";
    case "NotReadableError":
    case "AbortError":
      return "device_busy";
    case "NotSupportedError":
    case "TypeError":
      return "unsupported";
    default:
      return "recorder_error";
  }
}

export function voiceRecordingFailureMessage(failure: VoiceRecordingFailure) {
  switch (failure) {
    case "permission_denied":
      return "Microphone access is blocked. Allow it, then record again.";
    case "no_device":
      return "No microphone found.";
    case "device_busy":
      return "The microphone is unavailable. Another app may be using it.";
    case "unsupported":
      return "Voice recording isn’t supported here.";
    case "empty_recording":
      return "Nothing was recorded. Try again.";
    default:
      return "Recording stopped because of an error.";
  }
}

/**
 * One recording from the microphone: asks for it, records it with the browser's default
 * container, meters its level, and hands over the bytes on Stop. Every way out (Stop, the cap,
 * Cancel, a failure) releases the microphone; the owner cancels it when its Composer goes away.
 * Each recording logs one `voice_recording_started` at most and exactly one terminal event.
 */
export class VoiceRecorder {
  phase: VoiceRecorderPhase = "idle";
  failure?: VoiceRecordingFailure;
  private stream?: MediaStream;
  private recorder?: MediaRecorder;
  private chunks: Blob[] = [];
  private context?: AudioContext;
  private source?: MediaStreamAudioSourceNode;
  private analyser?: AnalyserNode;
  private samples?: Uint8Array<ArrayBuffer>;
  private peaks: number[] = [];
  private startedAt = 0;
  private stoppedAt = 0;
  private clearCap?: () => void;
  private stopWaiter?: () => void;
  private finishing?: Promise<VoiceRecording | undefined>;

  constructor(
    private readonly platform: VoiceRecorderPlatform,
    private readonly options: {
      log: VoiceRecorderLog;
      maxDurationMs?: number;
      /** Each phase change, so a view can redraw. */
      onChange?: () => void;
      /** The cap or a lost microphone ended the recording; it is kept. */
      onAutoFinish?: (recording: VoiceRecording) => void;
      onFailed?: (failure: VoiceRecordingFailure) => void;
    },
  ) {}

  /** Asks for the microphone and starts recording; settles once recording or failed. */
  async start() {
    if (this.phase !== "idle") return;
    this.setPhase("starting");
    const requestedAt = this.platform.now();
    // Created before any await, inside the user's tap: a context created later may stay
    // suspended under autoplay rules, and a suspended analyser reads silence.
    try {
      this.context = this.platform.createAudioContext?.();
      void this.context?.resume().catch(() => undefined);
    } catch {
      this.context = undefined;
    }
    let stream: MediaStream;
    try {
      stream = await this.platform.getUserMedia({ audio: true });
    } catch (error) {
      this.fail(classifyVoiceRecordingError(error), error);
      return;
    }
    // Cancelled while the browser asked for the microphone.
    if (!this.inPhase("starting")) {
      stopTracks(stream);
      return;
    }
    this.stream = stream;
    let recorder: MediaRecorder;
    try {
      recorder = this.platform.createRecorder(stream, { audioBitsPerSecond: VOICE_RECORDING_BITS_PER_SECOND });
      recorder.ondataavailable = (event) => {
        if (event.data.size > 0) this.chunks.push(event.data);
      };
      recorder.onerror = (event) => this.fail("recorder_error", (event as Event & { error?: unknown }).error);
      recorder.onstop = () => this.recorderStopped();
      this.recorder = recorder;
      recorder.start();
    } catch (error) {
      this.fail(classifyVoiceRecordingError(error) === "unsupported" ? "unsupported" : "recorder_error", error);
      return;
    }
    this.connectMeter(stream);
    this.startedAt = this.platform.now();
    this.clearCap = this.platform.setTimer(() => void this.autoFinish("capped"), this.options.maxDurationMs ?? VOICE_RECORDING_MAX_MS);
    this.setPhase("recording");
    this.options.log("voice_recording_started", {
      mime_type: logMimeType(recorder.mimeType),
      codecs: logCodecs(recorder.mimeType),
      permission_wait_ms: this.startedAt - requestedAt,
      level_meter: this.analyser !== undefined,
    });
  }

  /** The current level from 0 to 1; also records the waveform, so a view calls it each frame. */
  level() {
    if (this.phase !== "recording") return 0;
    let level = 0;
    if (this.analyser && this.samples) {
      this.analyser.getByteTimeDomainData(this.samples);
      let sum = 0;
      for (const value of this.samples) sum += ((value - 128) / 128) ** 2;
      level = voiceLoudness(Math.sqrt(sum / this.samples.length));
    }
    // A hidden page stops the frames; the gap keeps the last level so the waveform keeps time.
    const due = Math.floor(this.elapsedMs() / VOICE_PEAK_INTERVAL_MS);
    while (this.peaks.length < due) this.peaks.push(level);
    return level;
  }

  elapsedMs() {
    return this.startedAt === 0 ? 0 : (this.stoppedAt || this.platform.now()) - this.startedAt;
  }

  /**
   * Stops and hands over the recording. A Stop before the microphone answered cancels; a
   * second Stop shares the first one's result.
   */
  finish(): Promise<VoiceRecording | undefined> {
    if (this.phase === "starting") {
      this.cancel("user");
      return Promise.resolve(undefined);
    }
    if (this.phase === "recording") this.finishing = this.complete("stopped");
    return this.finishing ?? Promise.resolve(undefined);
  }

  /** Discards the recording, also one that is still starting or handing over its bytes. */
  cancel(reason: VoiceRecordingCancelReason) {
    if (this.phase === "idle" || this.terminal()) return;
    const started = this.startedAt > 0;
    const durationMs = this.elapsedMs();
    this.setPhase("cancelled");
    this.release();
    this.options.log("voice_recording_cancelled", {
      outcome: "cancelled",
      reason,
      started,
      duration_ms: durationMs,
    });
  }

  private async autoFinish(end: VoiceRecordingEnd) {
    if (this.phase !== "recording") return;
    this.finishing = this.complete(end);
    const recording = await this.finishing;
    if (recording) this.options.onAutoFinish?.(recording);
  }

  private async complete(end: VoiceRecordingEnd): Promise<VoiceRecording | undefined> {
    this.level();
    this.stoppedAt = this.platform.now();
    this.setPhase("finishing");
    this.clearCap?.();
    const recorder = this.recorder;
    if (recorder && recorder.state !== "inactive") {
      const stopped = new Promise<void>((resolve) => { this.stopWaiter = resolve; });
      recorder.stop();
      await stopped;
    }
    // Cancel or a recorder error may have ended it while the last bytes arrived.
    if (!this.inPhase("finishing")) return undefined;
    const mimeType = recorder?.mimeType || this.chunks[0]?.type || "";
    const blob = new Blob(this.chunks, mimeType ? { type: mimeType } : undefined);
    const durationMs = this.elapsedMs();
    if (blob.size === 0) {
      this.fail("empty_recording");
      return undefined;
    }
    this.setPhase("finished");
    this.release();
    this.options.log("voice_recording_finished", {
      outcome: end,
      duration_ms: durationMs,
      size_bytes: blob.size,
      mime_type: logMimeType(mimeType),
      codecs: logCodecs(mimeType),
    });
    return { blob, mimeType, durationMs, peaks: this.peaks.slice(), end };
  }

  private recorderStopped() {
    // The browser stops a recorder whose microphone went away; what was recorded is kept.
    if (this.phase === "recording") {
      void this.autoFinish("interrupted");
      this.stopWaiter?.();
      return;
    }
    this.stopWaiter?.();
  }

  private fail(failure: VoiceRecordingFailure, error?: unknown) {
    if (this.terminal()) return;
    const durationMs = this.elapsedMs();
    this.failure = failure;
    this.setPhase("failed");
    this.release();
    this.options.log("voice_recording_failed", {
      outcome: "failed",
      error_name: failure,
      error_code: safeWord(errorName(error)),
      duration_ms: durationMs,
    });
    this.options.onFailed?.(failure);
  }

  private connectMeter(stream: MediaStream) {
    if (!this.context) return;
    try {
      this.analyser = this.context.createAnalyser();
      this.analyser.fftSize = 1024;
      this.source = this.context.createMediaStreamSource(stream);
      this.source.connect(this.analyser);
      this.samples = new Uint8Array(this.analyser.fftSize);
    } catch {
      // The level is decoration; the recording goes on without it.
      this.analyser = undefined;
      this.samples = undefined;
    }
  }

  /** Lets go of the microphone and the meter; safe to call more than once. */
  private release() {
    this.clearCap?.();
    this.clearCap = undefined;
    if (this.recorder && this.recorder.state !== "inactive") {
      try {
        this.recorder.stop();
      } catch {
        // Already stopping; the tracks below end it either way.
      }
    }
    this.stopWaiter?.();
    if (this.stream) stopTracks(this.stream);
    this.source?.disconnect();
    this.source = undefined;
    void this.context?.close().catch(() => undefined);
    this.context = undefined;
    this.analyser = undefined;
  }

  /** Reads the phase afresh; an await may have changed it since the last check. */
  private inPhase(phase: VoiceRecorderPhase) {
    return this.phase === phase;
  }

  private terminal() {
    return this.phase === "finished" || this.phase === "cancelled" || this.phase === "failed";
  }

  private setPhase(phase: VoiceRecorderPhase) {
    this.phase = phase;
    this.options.onChange?.();
  }
}

function stopTracks(stream: MediaStream) {
  for (const track of stream.getTracks()) track.stop();
}

function errorName(error: unknown) {
  return typeof error === "object" && error !== null && typeof (error as { name?: unknown }).name === "string"
    ? (error as { name: string }).name
    : undefined;
}

/** Diagnostics take only identifier-like words, so `audio/webm;codecs=opus` logs as `audio_webm`. */
function logMimeType(mimeType: string) {
  return safeWord(mimeType.split(";")[0]?.trim().toLowerCase().replace("/", "_")) ?? "unknown";
}

function logCodecs(mimeType: string) {
  const match = /codecs\s*=\s*"?([^";]+)"?/i.exec(mimeType);
  return safeWord(match?.[1]?.trim().toLowerCase().replace(/[\s,]+/g, "."));
}

function safeWord(value: string | undefined) {
  return value && /^[A-Za-z0-9_.:-]{1,64}$/.test(value) ? value : undefined;
}
