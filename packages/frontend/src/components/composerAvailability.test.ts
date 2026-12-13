import { describe, expect, it } from "vitest";

import type { ComposerAttachment } from "../state/composerOptions";
import { composerAttachmentReadiness, composerAvailability, composerCanSubmit } from "./composerAvailability";

describe("composer availability", () => {
  it("allows a ready Task to send text or valid attachments, but never an empty message", () => {
    const base = {
      connectionStatus: "ready" as const,
      contextReady: true,
      sendCapability: { state: "ready" as const },
      attachmentsReady: true,
      allowEditingWhileSendBlocked: true,
      readyPlaceholder: "Send follow-up",
    };

    const availability = composerAvailability(base);
    expect(composerCanSubmit(availability, "Hello", 0)).toBe(true);
    expect(composerCanSubmit(availability, "", 1)).toBe(true);
    expect(composerCanSubmit(availability, "", 0)).toBe(false);
  });

  it("uses authoritative readiness and rejects unresolved attachments", () => {
    const base = {
      connectionStatus: "ready" as const,
      contextReady: true,
      allowEditingWhileSendBlocked: false,
      readyPlaceholder: "Describe the task.",
    };

    expect(composerAvailability({
      ...base,
      attachmentsReady: true,
      sendCapability: { state: "loading" as const },
    })).toMatchObject({ canEdit: false, submissionAllowed: false });
    expect(composerAvailability({
      ...base,
      attachmentsReady: false,
      attachmentsBlockedMessage: "This Agent does not accept images.",
      sendCapability: { state: "ready" as const },
    })).toMatchObject({
      submissionAllowed: false,
      submissionBlockedMessage: "This Agent does not accept images.",
    });
  });

  it("keeps an existing Task draft editable while authoritative sending is blocked", () => {
    expect(composerAvailability({
      allowEditingWhileSendBlocked: true,
      attachmentsReady: true,
      blockedPlaceholder: "Send a follow-up",
      connectionStatus: "ready",
      contextReady: true,
      readyPlaceholder: "Send follow-up",
      sendCapability: { state: "blocked" },
    })).toMatchObject({
      canEdit: true,
      submissionAllowed: false,
      placeholder: "Send follow-up",
      submissionBlockedMessage: "Send a follow-up",
    });
  });

  it("keeps connection recovery in status while the prompt still describes drafting", () => {
    expect(composerAvailability({
      allowEditingWhileSendBlocked: true,
      attachmentsReady: true,
      connectionStatus: "connecting",
      contextReady: true,
      readyPlaceholder: "Send follow-up",
      sendCapability: { state: "ready" },
    })).toMatchObject({
      canEdit: true,
      placeholder: "Send follow-up",
      submissionAllowed: false,
      submissionBlockedMessage: "Connecting to App Server.",
    });
  });

  it("disables archived Tasks even when their send capability is otherwise present", () => {
    const base = {
      allowEditingWhileSendBlocked: true,
      attachmentsReady: true,
      connectionStatus: "ready" as const,
      contextReady: true,
      readyPlaceholder: "Send follow-up",
      sendCapability: { state: "blocked" as const },
    };

    expect(composerAvailability({ ...base, archived: true })).toMatchObject({
      canEdit: false,
      submissionAllowed: false,
      placeholder: "Restore task to send follow-up.",
    });
  });

  it("blocks Send on a voice message the selected model cannot hear, naming the model", () => {
    const voice: ComposerAttachment = {
      kind: "audio",
      label: "Voice message",
      local_id: "voice-1",
      app_server_handle_id: "attachment-voice" as never,
      payload: { mimeType: "audio/webm", durationMs: 4_000, peaks: [0.4] },
    };
    const ready = {
      allowEditingWhileSendBlocked: true,
      connectionStatus: "ready" as const,
      contextReady: true,
      readyPlaceholder: "Send follow-up",
      sendCapability: { state: "ready" as const },
    };

    const hears = composerAttachmentReadiness([voice], { imagesAllowed: true, modelLabel: "GPT-5", voiceAllowed: true });
    expect(hears.attachmentsReady).toBe(true);
    expect(composerCanSubmit(composerAvailability({ ...ready, ...hears }), "", 1)).toBe(true);

    const deaf = composerAttachmentReadiness([voice], { imagesAllowed: true, modelLabel: "GPT-5", voiceAllowed: false });
    expect(deaf).toEqual({
      attachmentsReady: false,
      attachmentsBlockedMessage: "GPT-5 can’t hear voice. Switch the model or remove it.",
    });
    expect(composerAvailability({ ...ready, ...deaf })).toMatchObject({
      submissionAllowed: false,
      submissionBlockedMessage: "GPT-5 can’t hear voice. Switch the model or remove it.",
    });
    // Without a voice message in the draft, a model that cannot hear blocks nothing.
    expect(composerAttachmentReadiness([], { imagesAllowed: true, voiceAllowed: false }).attachmentsReady).toBe(true);
  });
});
