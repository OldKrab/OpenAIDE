type ComposerBlockedStatus = {
  delayed?: boolean;
  label: string;
  placement: "action" | "footer";
  secondary?: string;
};

export function composerBlockedStatus(message: string): ComposerBlockedStatus | undefined {
  const normalized = message.trim().replace(/[.]$/, "");
  if (normalized.startsWith("Disconnected")) {
    return { label: "Disconnected", placement: "footer", secondary: "Draft saved" };
  }
  if (normalized === "Moving queued message to Composer") {
    return { label: "Moving…", placement: "action" };
  }
  if (normalized.startsWith("Reconnecting")) {
    // Most reconnects end before this could be read, so the stylesheet holds it back.
    return { delayed: true, label: "Reconnecting", placement: "footer", secondary: "Draft saved" };
  }
  if (normalized === "Connecting to App Server") {
    return { label: "Connecting…", placement: "footer", secondary: "Draft saved" };
  }
  if (normalized === "Preparing task") {
    return { label: "Preparing task…", placement: "footer" };
  }
  // Context and attachment blockers render at their owning boundary.
  return undefined;
}
