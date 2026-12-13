import { describe, expect, it } from "vitest";
import type { PreSendAttachment } from "@openaide/app-server-client";
import { composerMessageContent, uploadedComposerAttachment } from "./composerOptions";
import { storedAudioReference, voiceDraftPayload } from "./voiceMessages";

describe("voice message drafts", () => {
  it("turns an uploaded recording into a draft row whose handle Send carries like any upload", () => {
    const handle: PreSendAttachment = { handleId: "attachment-voice" as never, label: "Voice message" };
    const file = new File(["voice"], "voice-message.webm", { type: "audio/webm;codecs=opus" });

    const row = uploadedComposerAttachment(handle, file, {
      kind: "audio",
      voice: { localId: "voice-1", url: "blob:voice-1", durationMs: 4_200, peaks: [0.2, 0.7] },
    });

    expect(row).toMatchObject({
      kind: "audio",
      label: "Voice message",
      local_id: "voice-1",
      app_server_handle_id: "attachment-voice",
      preview_url: "blob:voice-1",
    });
    expect(voiceDraftPayload(row)).toEqual({ mimeType: "audio/webm;codecs=opus", durationMs: 4_200, peaks: [0.2, 0.7] });
    expect(composerMessageContent([row])).toEqual({ images: [], attachments: ["attachment-voice"] });
    // A draft row is not a sent voice message: it names no stored recording.
    expect(storedAudioReference(row)).toBeUndefined();
  });
});
