import {
  AppServerProtocolError,
  TASK_AUDIO,
  type BackendConnection,
  type TaskId,
} from "@openaide/app-server-client";
import type { DecodedVoiceAudio } from "../services/voiceAudio";
import type { ClientDiagnosticFields } from "./clientDiagnosticsIntents";

type ChatAudioConnection = Pick<BackendConnection, "request">;

export type ChatAudioLoadEvent =
  | "chat_audio_load_started"
  | "chat_audio_load_finished"
  | "chat_audio_load_failed";

/**
 * One loaded voice message: the stored bytes as base64, and the length and waveform decoded
 * from them. Both are missing where this browser cannot decode the recording.
 */
export type LoadedChatAudio = { data: string; durationMs?: number; peaks: number[] };

/** Receives metadata only: ids, sizes, durations, and error classes, never bytes or messages. */
export type ChatAudioLoadLog = (event: ChatAudioLoadEvent, fields: ClientDiagnosticFields) => void;

/**
 * Reads one stored voice message of one Task (`task/audio`, ADR-0090) and decodes it once for
 * its length and waveform. Each call is one App Server request; `chatAudioCache` decides when
 * a request is needed, so cache hits never reach this log. A decode failure still loads the
 * message, which then plays without a waveform.
 */
export async function requestChatAudio(
  connection: ChatAudioConnection,
  taskId: string,
  audioId: string,
  {
    decode,
    log,
    now = () => performance.now(),
  }: {
    decode: (data: string) => Promise<DecodedVoiceAudio>;
    log: ChatAudioLoadLog;
    now?: () => number;
  },
): Promise<LoadedChatAudio> {
  const startedAt = now();
  const fields = { task_id: taskId, audio_id: audioId };
  log("chat_audio_load_started", fields);
  let data: string;
  try {
    ({ data } = await connection.request(TASK_AUDIO, { taskId: taskId as TaskId, audioId }));
  } catch (error) {
    log("chat_audio_load_failed", {
      ...fields,
      outcome: "failed",
      duration_ms: now() - startedAt,
      error_name: error instanceof Error ? error.name : typeof error,
      error_code: error instanceof AppServerProtocolError ? error.protocolError.code : undefined,
    });
    throw error;
  }
  const decoded = await decode(data).catch((error: unknown) => ({ error }));
  const decodeFailed = "error" in decoded;
  log("chat_audio_load_finished", {
    ...fields,
    outcome: decodeFailed ? "loaded_undecoded" : "loaded",
    duration_ms: now() - startedAt,
    size_bytes: base64DecodedBytes(data),
    audio_duration_ms: decodeFailed ? undefined : decoded.durationMs,
    decode_error_kind: decodeFailed && decoded.error instanceof Error ? decoded.error.name : undefined,
  });
  return decodeFailed ? { data, peaks: [] } : { data, durationMs: decoded.durationMs, peaks: decoded.peaks };
}

function base64DecodedBytes(data: string) {
  const padding = data.endsWith("==") ? 2 : data.endsWith("=") ? 1 : 0;
  return Math.max(0, Math.floor((data.length * 3) / 4) - padding);
}
