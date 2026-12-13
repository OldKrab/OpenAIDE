import { hasComposerContent } from "./composerDraftPolicy";
import { composerMessageContent, type ComposerAttachment } from "../state/composerOptions";

type SendCapability = {
  state: "loading" | "ready" | "blocked" | "failed";
  blockers?: Array<{ message: string }>;
};

/** Complete render policy consumed by every Task Composer surface. */
export type ComposerAvailability = {
  canEdit: boolean;
  submissionAllowed: boolean;
  submissionBlockedMessage?: string;
  placeholder: string;
  submitting: boolean;
  submitActionLabel: string;
  submitPendingLabel: string;
};

/** Combines authoritative Task readiness with client-local connection and attachment facts. */
export function composerAvailability({
  allowEditingWhileSendBlocked,
  archived = false,
  attachmentsReady,
  attachmentsBlockedMessage,
  blockedPlaceholder,
  connectionStatus,
  contextPlaceholder = "Preparing task.",
  contextReady,
  readyPlaceholder,
  sendCapability,
  submitActionLabel = "Send message",
  submitPendingLabel = "Sending message",
  submitting = false,
}: {
  allowEditingWhileSendBlocked: boolean;
  archived?: boolean;
  attachmentsReady: boolean;
  attachmentsBlockedMessage?: string;
  blockedPlaceholder?: string;
  connectionStatus: "connecting" | "ready" | "reconnecting" | "unavailable";
  contextPlaceholder?: string;
  contextReady: boolean;
  readyPlaceholder: string;
  sendCapability?: SendCapability;
  submitActionLabel?: string;
  submitPendingLabel?: string;
  submitting?: boolean;
}): ComposerAvailability {
  if (archived) {
    return unavailable("Restore task to send follow-up.");
  }
  if (submitting) {
    return {
      ...unavailable("Sending."),
      submitting: true,
      submitActionLabel,
      submitPendingLabel,
    };
  }
  if (!contextReady) {
    return unavailable(contextPlaceholder, allowEditingWhileSendBlocked);
  }
  if (connectionStatus !== "ready") {
    const canEdit = allowEditingWhileSendBlocked;
    return {
      ...unavailable(
        connectionStatus === "unavailable"
          ? "Disconnected. Draft is saved here."
          : connectionStatus === "reconnecting"
            ? "Reconnecting. Draft is saved here."
            : "Connecting to App Server.",
        canEdit,
      ),
    };
  }
  if (sendCapability?.state !== "ready") {
    return unavailable(
      blockedPlaceholder
        ?? sendCapability?.blockers?.[0]?.message
        ?? "Preparing task.",
      allowEditingWhileSendBlocked,
    );
  }

  return {
    canEdit: true,
    submissionAllowed: attachmentsReady,
    submissionBlockedMessage: attachmentsReady ? undefined : attachmentsBlockedMessage,
    placeholder: readyPlaceholder,
    submitting: false,
    submitActionLabel,
    submitPendingLabel,
  };

  function unavailable(message: string, canEdit = false): ComposerAvailability {
    return {
      canEdit,
      submissionAllowed: false,
      submissionBlockedMessage: message,
      placeholder: canEdit ? readyPlaceholder : message,
      submitting: false,
      submitActionLabel,
      submitPendingLabel,
    };
  }
}

/** Applies the live editor contents to the already-resolved availability model. */
export function composerCanSubmit(
  availability: ComposerAvailability,
  prompt: string,
  attachmentCount: number,
) {
  return availability.submissionAllowed && hasComposerContent(prompt, attachmentCount);
}

/** The notice a draft voice message shows, and Send's reason, while the model cannot hear it. */
export function voiceBlockedMessage(modelLabel?: string) {
  return `${modelLabel?.trim() || "This model"} can’t hear voice. Switch the model or remove it.`;
}

/**
 * Whether the draft's rows can go with Send as they are: every row sendable, and each Image
 * and voice message accepted by the Task's Agent and selected model (ADR-0090). Feeds
 * {@link composerAvailability}; the blocked rows show the reason themselves.
 */
export function composerAttachmentReadiness(
  attachments: ComposerAttachment[],
  { imagesAllowed, modelLabel, voiceAllowed }: { imagesAllowed: boolean; modelLabel?: string; voiceAllowed: boolean },
): { attachmentsReady: boolean; attachmentsBlockedMessage: string } {
  const imagesBlocked = !imagesAllowed && attachments.some((attachment) => attachment.kind === "image");
  const voiceBlocked = !voiceAllowed && attachments.some((attachment) => attachment.kind === "audio");
  return {
    attachmentsReady: composerMessageContent(attachments) !== undefined && !imagesBlocked && !voiceBlocked,
    attachmentsBlockedMessage: imagesBlocked
      ? "This Agent does not accept images."
      : voiceBlocked ? voiceBlockedMessage(modelLabel) : "Attached context is not ready to send.",
  };
}
