import { useEffect, useRef, useState } from "react";

/** How long the card marks the Agent's finish before it goes quiet. Matches composer-agent-done. */
const FINISHED_MS = 1000;

/**
 * The Composer card's view of whose turn it is, for its working line
 * (composer-desktop-options.css). "working" while the Agent can be stopped, "finished" for a moment
 * after it stops being so, nothing otherwise. Presentation only: the App Server owns the Task's
 * state, and the card follows the Stop action it already receives.
 */
export function useAgentTurn(working: boolean): "working" | "finished" | undefined {
  const [finished, setFinished] = useState(false);
  const was = useRef(working);
  useEffect(() => {
    const before = was.current;
    was.current = working;
    if (working) {
      setFinished(false);
      return undefined;
    }
    if (!before) return undefined;
    setFinished(true);
    const timer = setTimeout(() => setFinished(false), FINISHED_MS);
    return () => clearTimeout(timer);
  }, [working]);
  return working ? "working" : finished ? "finished" : undefined;
}
