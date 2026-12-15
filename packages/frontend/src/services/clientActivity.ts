import { CLIENT_USER_ACTIVITY, type BackendConnection } from "@openaide/app-server-client";

// Scoped to this document. A browser tab must never claim a sibling tab's delivery.
let destination: string | undefined;
export function notificationClientId(): string {
  // HTTP Web Apps have getRandomValues even when randomUUID needs a secure context.
  return destination ??= crypto.randomUUID?.()
    ?? Array.from(crypto.getRandomValues(new Uint8Array(16)), byte => byte.toString(16).padStart(2, "0")).join("");
}

/** A native presenter may supply its own destination for the same logical client. */
export function reportUserActivity(connection: Pick<BackendConnection, "notify">, id = notificationClientId()) {
  connection.notify?.(CLIENT_USER_ACTIVITY, { notificationClientId: id });
}

// Bound traffic while typing or scrolling. No timer keeps an idle window active.
const REPORT_INTERVAL_MS = 5_000;
const INPUT_EVENTS = ["keydown", "pointerdown", "wheel"] as const;

/** One listener set for the selected Computer, independent of Task and notification permission. */
export function observeClientActivity(
  send: () => void,
  onFailure: () => void,
) {
  let nextReport = 0;
  function report(event: Event) {
    if (document.visibilityState !== "visible" || !document.hasFocus()) return;
    const now = performance.now();
    // A switch back to this window has to win even inside a typing burst.
    if (event.type !== "focus" && event.type !== "pointerdown" && now < nextReport) return;
    nextReport = now + REPORT_INTERVAL_MS;
    try {
      send();
    } catch {
      // A closing transport may reject the notification. Never replay input after recovery.
      onFailure();
    }
  }

  window.addEventListener("focus", report);
  for (const type of INPUT_EVENTS) {
    window.addEventListener(type, report, { capture: true, passive: true });
  }
  return () => {
    window.removeEventListener("focus", report);
    for (const type of INPUT_EVENTS) window.removeEventListener(type, report, true);
  };
}
