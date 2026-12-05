import { Square } from "lucide-react";

/**
 * On a computer, Stop is its own button for the whole time the Agent works, left of Send.
 * Send never turns into Stop and Stop never depends on the draft, so typing a follow-up changes only
 * whether Send is filled: nothing appears, leaves or moves while you type, and a click aimed at Send
 * cannot land on Stop. Stop grows in once when a turn starts (right after a Send, so it grows to the
 * left of where the pointer is) and shrinks away when the turn ends. It is drawn like an empty Send,
 * a quiet grey circle, and turns red only under the pointer. Stopping leaves the draft in the editor.
 * (Antigravity and Claude Code's desktop app keep Stop while you type; Cursor users report losing it.)
 */
export function ComposerStopButton({ label, leaving, onStop }: { label: string; leaving: boolean; onStop: () => void }) {
  return (
    <span className="composer-stop-slot" data-leaving={leaving || undefined}>
      <button
        aria-label={label}
        className="composer-stop-button"
        disabled={leaving}
        onClick={onStop}
        // Keeps the caret in the editor, as the phone's Stop circle does.
        onMouseDown={(event) => event.preventDefault()}
        title={`${label} (your message stays)`}
        type="button"
      >
        <Square aria-hidden="true" size={10} />
      </button>
    </span>
  );
}
