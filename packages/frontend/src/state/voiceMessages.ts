import type { PreSendAttachment } from "@openaide/app-server-client";
import type { Attachment, StoredAudioAttachmentPayload } from "@openaide/app-shell-contracts";
import type { ComposerAttachment } from "./composerOptions";

/** The label App Server gives a voice message (ADR-0090), and the one its draft row shows. */
export const VOICE_MESSAGE_LABEL = "Voice message";

/**
 * What the Composer knows about one finished recording. The draft tile plays the recorded
 * bytes, so its waveform and duration come from the recorder rather than from App Server.
 */
export type VoiceRecordingSummary = {
  /**
   * The draft row's `local_id`, chosen when the recording finished, so the tile keeps its
   * identity (and its player) from upload to Send.
   */
  localId: string;
  /** Object URL of the recorded bytes the tile already plays; reused so playback continues. */
  url?: string;
  durationMs: number;
  /** Loudness from 0 to 1 across the recording, oldest first. */
  peaks: number[];
};

/** `ComposerAttachment.payload` of an uploaded voice message; Frontend-only presentation. */
export type VoiceDraftPayload = {
  mimeType: string;
  durationMs: number;
  peaks: number[];
};

/**
 * A recorded voice message App Server now holds through the upload route. Send carries only
 * its handle; the tile plays the recording through an object URL of the recorded bytes.
 */
// TODO: Revoke the object URL when the row leaves the draft, together with the one
// `uploadedImageAttachment` keeps; removal spans several draft owners today.
export function uploadedVoiceAttachment(
  attachment: PreSendAttachment,
  file: File,
  recording: VoiceRecordingSummary,
): ComposerAttachment {
  return {
    kind: "audio",
    label: VOICE_MESSAGE_LABEL,
    local_id: recording.localId,
    app_server_handle_id: attachment.handleId,
    preview_url: recording.url
      ?? (typeof URL.createObjectURL === "function" ? URL.createObjectURL(file) : undefined),
    payload: {
      mimeType: file.type,
      durationMs: recording.durationMs,
      peaks: recording.peaks,
    } satisfies VoiceDraftPayload,
  };
}

/** The recorder's data of a draft voice message, or nothing for a row restored without it. */
export function voiceDraftPayload(attachment: Attachment): VoiceDraftPayload | undefined {
  if (attachment.kind !== "audio" || !attachment.payload || typeof attachment.payload !== "object") return undefined;
  const payload = attachment.payload as Partial<VoiceDraftPayload>;
  if (typeof payload.durationMs !== "number" || !Array.isArray(payload.peaks)) return undefined;
  return {
    mimeType: typeof payload.mimeType === "string" ? payload.mimeType : "",
    durationMs: payload.durationMs,
    peaks: payload.peaks,
  };
}

/** The stored recording a sent voice message names (ADR-0090), when it names one. */
export function storedAudioReference(attachment: Attachment): StoredAudioAttachmentPayload | undefined {
  if (attachment.kind !== "audio" || !attachment.payload || typeof attachment.payload !== "object") return undefined;
  const payload = attachment.payload as Partial<StoredAudioAttachmentPayload>;
  if (typeof payload.audioId !== "string" || !payload.audioId || typeof payload.mimeType !== "string") return undefined;
  return {
    audioId: payload.audioId,
    mimeType: payload.mimeType,
    sizeBytes: typeof payload.sizeBytes === "number" ? payload.sizeBytes : 0,
  };
}
