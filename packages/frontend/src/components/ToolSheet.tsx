import { useLayoutEffect, useRef, useState, type ReactNode } from "react";

/** How tall a body may stand in the Chat before the rest waits behind "Show all": twelve lines of output. */
const SHEET_LINES_PX = 12 * 18 + 16;
/** A body only two lines longer is shown whole: hiding two lines behind a button costs more than it saves. */
const SHEET_SLACK_PX = 2 * 18;

/**
 * The one surface every tool body sits on, so a command, a read, a search and an edit open the same way.
 * A long body shows its first lines and the rest on request; a running command shows its newest lines instead,
 * because that is where the output grows. It replaces the small scrolling boxes inside a scrolling Chat.
 */
export function ToolSheet({ children, running = false }: { children: ReactNode; running?: boolean }) {
  const body = useRef<HTMLDivElement>(null);
  const [fullHeight, setFullHeight] = useState(0);
  const [all, setAll] = useState(false);
  useLayoutEffect(() => {
    const element = body.current;
    if (!element) return undefined;
    const measure = () => setFullHeight(element.scrollHeight);
    measure();
    const inner = element.firstElementChild;
    if (typeof ResizeObserver === "undefined" || !inner) return undefined;
    // The body box keeps its clamped height while output grows or arrives, so watch the box inside it.
    const observer = new ResizeObserver(measure);
    observer.observe(inner);
    return () => observer.disconnect();
  }, []);
  const long = fullHeight > SHEET_LINES_PX + SHEET_SLACK_PX;
  const clamped = long && !all;
  return (
    <div className={["tool-sheet", clamped ? "clamped" : "", clamped && running ? "tail" : ""].filter(Boolean).join(" ")}>
      <div className="tool-sheet-body" ref={body} style={long ? { maxHeight: clamped ? SHEET_LINES_PX : fullHeight } : undefined}>
        <div className="tool-sheet-inner">{children}</div>
      </div>
      {long ? (
        <button className="tool-sheet-more" onClick={() => setAll((shown) => !shown)} type="button">
          {all ? "Show less" : "Show all"}
        </button>
      ) : null}
    </div>
  );
}
