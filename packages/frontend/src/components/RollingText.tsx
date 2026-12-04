import { useEffect, useState } from "react";

/** How long the old words stay after a change: their slide out (160 ms) and the new words' delayed slide in are over by then. */
const LEAVE_MS = 400;

/**
 * Text that changes in place, such as a live step count or what the Agent is doing now: the old
 * words slide up and fade while the new ones come in from below, so a change reads as the same
 * line moving on rather than a flicker. Reduced motion shows the new text at once (see CSS).
 */
export function RollingText({ text }: { text: string | undefined }) {
  const [shown, setShown] = useState<{ now?: string; was?: string; turn: number }>({ now: text, turn: 0 });
  // Derived during render, so the new text is never painted before the old one starts leaving.
  if (shown.now !== text) setShown({ now: text, was: shown.now, turn: shown.turn + 1 });
  const { now, was, turn } = shown.now === text ? shown : { now: text, was: shown.now, turn: shown.turn + 1 };
  // A timer, not the animation's end, removes the old words: with reduced motion no animation runs to end.
  useEffect(() => {
    if (!was) return undefined;
    const timer = setTimeout(() => setShown((current) => (current.turn === turn ? { ...current, was: undefined } : current)), LEAVE_MS);
    return () => clearTimeout(timer);
  }, [turn, was]);
  return (
    <span className="rolling-text">
      {was ? <span aria-hidden="true" className="rolling-text-was" key={`was-${turn}`}>{was}</span> : null}
      {now ? <span className="rolling-text-now" data-rolled={turn > 0 || undefined} key={`now-${turn}`}>{now}</span> : null}
    </span>
  );
}
