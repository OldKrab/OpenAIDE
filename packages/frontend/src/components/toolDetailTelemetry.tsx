import { createContext, useContext, useEffect, useMemo, type ReactNode } from "react";
import type { ActivityStep, ActivityToolDetails } from "@openaide/app-shell-contracts";
import { hasToolOutputBody } from "../state/toolDetailsShared";

/** Which Chat a Tool step belongs to; the only scope a diagnostic carries. */
export type ToolDetailScope = "main" | "subagent";

export type ToolDetailUnavailableEvent = {
  /** A bounded Tool kind, never the Tool's own name, which can be free text. */
  toolKind: string;
  scope: ToolDetailScope;
};

type ToolDetailTelemetry = {
  scope: ToolDetailScope;
  onUnavailable?: (event: ToolDetailUnavailableEvent) => void;
};

const ToolDetailTelemetryContext = createContext<ToolDetailTelemetry | undefined>(undefined);

/** Names the Chat whose Tool rows report an expanded step that has nothing to show. */
export function ToolDetailTelemetryProvider({
  children,
  onUnavailable,
  scope,
}: ToolDetailTelemetry & { children: ReactNode }) {
  const value = useMemo(() => ({ onUnavailable, scope }), [onUnavailable, scope]);
  return <ToolDetailTelemetryContext.Provider value={value}>{children}</ToolDetailTelemetryContext.Provider>;
}

const TOOL_KINDS = new Set([
  "read", "edit", "delete", "move", "search", "execute", "think", "fetch", "switch_mode", "other",
]);

/**
 * Whether an expanded, finished Tool step has no artifact to load and no inline output to show,
 * so its disclosure can only say "No output returned." without any request behind it.
 */
export function toolDetailUnavailable(
  step: Extract<ActivityStep, { kind: "tool" }>,
  details: ActivityToolDetails | undefined,
) {
  if (step.detail_artifact_id || step.status === "running") return false;
  if (step.output_preview) return false;
  if (!details) return true;
  return !(
    (details.output !== undefined && hasToolOutputBody(details.output))
    || (details.content?.length ?? 0) > 0
    || (details.terminal_outputs?.length ?? 0) > 0
  );
}

/** Reports once per expansion when the opened Tool step has nothing to show (metadata only). */
export function useToolDetailUnavailableReport(
  open: boolean,
  step: Extract<ActivityStep, { kind: "tool" }>,
  details: ActivityToolDetails | undefined,
) {
  const telemetry = useContext(ToolDetailTelemetryContext);
  const unavailable = open && toolDetailUnavailable(step, details);
  const toolKind = TOOL_KINDS.has(step.name) ? step.name : "other";
  useEffect(() => {
    if (!unavailable || !telemetry?.onUnavailable) return;
    telemetry.onUnavailable({ toolKind, scope: telemetry.scope });
  }, [telemetry, toolKind, unavailable]);
}
