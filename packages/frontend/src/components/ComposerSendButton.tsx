import { ArrowUp, LoaderCircle, Square, X } from "lucide-react";
import { useEffect, useRef, useState, type MouseEventHandler } from "react";

/** `waiting`: Send was pressed while files upload; the message goes when they finish, a tap cancels. */
export type SendButtonMode = "send" | "stop" | "sending" | "waiting";

/**
 * A press this soon after the circle turned into Stop is the second half of a double tap on Send,
 * or a tap that landed while the keyboard moved the row, not a decision to stop the Agent.
 */
const STOP_GUARD_MS = 400;

/** How long a leaving icon stays in the button: its exit is 120 ms, so the timer only cleans up. */
const ICON_LEAVE_MS = 200;

/**
 * The Composer's one primary button. Send, Stop (phone only) and "Sending…" are one circle that
 * stays where the thumb or pointer expects it, and only what it says changes: the arrow lifts off as
 * the message goes, a spinner holds while it sends, a square means Stop while the Agent works and
 * the draft is empty. Fill follows meaning: the accent while there is something to send, the danger red
 * for Stop, the disabled tone when there is nothing to send. The fill changes with the icon, never
 * through a mix of the two colours.
 *
 * The arrow flies up only when the message really went (a press on Send); a draft emptied by
 * backspace turns the arrow into Stop with the ordinary swap.
 */
export function ComposerSendButton({ disabled, label, mode, onMouseDown, onPress, preparing }: {
  preparing?: boolean;
  disabled: boolean;
  label: string;
  mode: SendButtonMode;
  onMouseDown?: MouseEventHandler<HTMLButtonElement>;
  onPress: () => void;
}) {
  const [shown, setShown] = useState<{ now: SendButtonMode; was?: SendButtonMode; turn: number; changedAt: number }>({ now: mode, turn: 0, changedAt: 0 });
  const sentAt = useRef(0);
  if (shown.now !== mode) setShown({ now: mode, was: shown.now, turn: shown.turn + 1, changedAt: performance.now() });
  const current = shown.now === mode ? shown : { now: mode, was: shown.now, turn: shown.turn + 1, changedAt: performance.now() };
  const leaving = current.was === "send" && performance.now() - sentAt.current < 1000 ? "sent" : current.was;
  useEffect(() => {
    if (!current.was) return undefined;
    const turn = current.turn;
    const timer = setTimeout(() => setShown((value) => value.turn === turn ? { ...value, was: undefined } : value), ICON_LEAVE_MS);
    return () => clearTimeout(timer);
  }, [current.turn, current.was]);
  return (
    <button
      aria-busy={mode === "sending" || mode === "waiting" || undefined}
      aria-label={label}
      className="composer-send-circle"
      data-mode={mode}
      disabled={disabled}
      onClick={() => {
        if (mode === "stop" && current.was && performance.now() - current.changedAt < STOP_GUARD_MS) return;
        if (mode === "send") sentAt.current = performance.now();
        onPress();
      }}
      onMouseDown={onMouseDown}
      // The ring and the cross alone do not say the message is still going to go.
      title={mode === "waiting" ? (preparing ? "Sends when ready. Click to cancel." : "Sends when the upload finishes. Click to cancel.") : undefined}
      type="button"
    >
      {current.was ? (
        <span aria-hidden="true" className="composer-send-circle-icon" data-leaving={leaving} key={`was-${current.turn}`}>
          {icon(current.was)}
        </span>
      ) : null}
      <span aria-hidden="true" className="composer-send-circle-icon" data-entering={current.turn > 0 || undefined} key={`now-${current.turn}`}>
        {icon(current.now)}
      </span>
    </button>
  );
}

function icon(mode: SendButtonMode) {
  if (mode === "stop") return <Square fill="currentColor" size={13} strokeWidth={0} />;
  if (mode === "sending") return <LoaderCircle className="composer-send-circle-spinner" size={18} />;
  if (mode === "waiting") return <X size={17} strokeWidth={2.25} />;
  return <ArrowUp size={19} strokeWidth={2.25} />;
}

/**
 * Keeps something on the screen for a short leave after it stops being wanted, so it can shrink away
 * and its neighbours can slide back instead of jumping. Returns whether to render it and whether it
 * is leaving. Reduced motion is handled in CSS: the leave then has no movement, only the delay.
 */
export function usePresence(wanted: boolean, leaveMs = 160) {
  const [mounted, setMounted] = useState(wanted);
  if (wanted && !mounted) setMounted(true);
  useEffect(() => {
    if (wanted || !mounted) return undefined;
    const timer = setTimeout(() => setMounted(false), leaveMs);
    return () => clearTimeout(timer);
  }, [leaveMs, mounted, wanted]);
  return { mounted: mounted || wanted, leaving: mounted && !wanted };
}
