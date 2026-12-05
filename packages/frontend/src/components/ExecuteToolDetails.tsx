import type { ActivityStep, ActivityToolDetails } from "@openaide/app-shell-contracts";
import { executeDetailInfo } from "../state/toolDetailsViewModel";

export function ExecuteToolDetails({
  details,
  fallbackPreview,
  showEmptyOutput = false,
  step,
}: {
  details: ActivityToolDetails;
  fallbackPreview?: string;
  showEmptyOutput?: boolean;
  step: Extract<ActivityStep, { kind: "tool" }>;
}) {
  const info = executeDetailInfo(details, step, fallbackPreview);
  // The command heads the sheet as a prompt line and its output follows; only a failure earns a closing
  // line, because the row already says the command ran.
  return (
    <div className={`activity-tool-details activity-tool-execute-detail ${info.mode}`}>
      <code className="execute-command-chip">{info.command}</code>
      {info.outputText ? (
        <section className={`execute-output ${info.outputTone}`}>
          {info.outputTone === "stderr" ? <span>{info.outputLabel}</span> : null}
          <pre>{info.outputText}</pre>
        </section>
      ) : showEmptyOutput && info.mode !== "running" ? <p className="activity-tool-muted">No output returned.</p> : null}
      {info.mode !== "running" && info.failed ? (
        <p className="execute-result failed">
          {info.exitCode !== undefined ? <code>exit {info.exitCode}</code> : <span>Failed</span>}
        </p>
      ) : null}
    </div>
  );
}
