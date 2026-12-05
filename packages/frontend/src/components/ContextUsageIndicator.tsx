import { X } from "lucide-react";
import {
  type ReactNode,
  createContext,
  useContext,
  useEffect,
  useId,
  useRef,
  useState,
} from "react";
import type {
  ConfigOptionsCatalog,
  TaskContextUsage,
} from "@openaide/app-shell-contracts";
import type { AgentAccountLimits } from "@openaide/app-server-client";
import { AccountLimitsDetails, AccountLimitsIndicator, LimitsGlance, limitsAlert, limitsGlanceLabel, limitsGlanceLines, useMinuteClock } from "./AccountLimitsIndicator";
import { PopupPanel } from "./Popup";
import { RollingDigits } from "./RollingDigits";
import { usePhone } from "./usePhone";

type UsageTone = "normal" | "high" | "critical";
const ContextUsageControl = createContext<ReactNode>(null);

export function ComposerContextUsageControl() {
  return useContext(ContextUsageControl);
}

function useCompactContextUsage() {
  const [compact, setCompact] = useState(() => typeof window !== "undefined"
    && typeof window.matchMedia === "function" && window.matchMedia("(max-width: 760px)").matches);
  useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const media = window.matchMedia("(max-width: 760px)");
    const update = () => setCompact(media.matches);
    update();
    media.addEventListener("change", update);
    return () => media.removeEventListener("change", update);
  }, []);
  return compact;
}

export function ComposerWithContextUsage({
  accountLimits,
  agentLabel,
  children,
  configOptions,
  usage,
}: {
  /** Account-wide Agent limits, drawn in the corner independently of this Task's context. */
  accountLimits?: AgentAccountLimits | null;
  /** Names the account's Agent in the limits corner; without it the corner is not drawn. */
  agentLabel?: string;
  children: ReactNode;
  configOptions?: ConfigOptionsCatalog;
  usage?: TaskContextUsage;
}) {
  // One panel at a time: the context details and the account limits share the space above the
  // Composer, so opening either closes the other.
  const [openPanel, setOpenPanel] = useState<"context" | "limits" | null>(null);
  const detailsOpen = openPanel === "context";
  const setDetailsOpen = (next: boolean | ((open: boolean) => boolean)) =>
    setOpenPanel((panel) => {
      const open = typeof next === "function" ? next(panel === "context") : next;
      return open ? "context" : panel === "context" ? null : panel;
    });
  const compact = useCompactContextUsage();
  const phone = usePhone();
  const merged = phone || !compact;
  const hostRef = useRef<HTMLDivElement>(null);
  const detailsId = useId().replaceAll(":", "");
  const capacity = usage?.capacity_tokens ?? 0;
  const usagePercent = capacity > 0
    ? Math.round(Math.min(100, Math.max(0, ((usage?.used_tokens ?? 0) / capacity) * 100)))
    : 0;
  const tone: UsageTone = usagePercent >= 95
    ? "critical"
    : usagePercent >= 75 ? "high" : "normal";

  const closeDetails = () => {
    setDetailsOpen(false);
  };
  useEffect(() => {
    if (!usage) closeDetails();
  }, [usage]);

  // Crossing the phone width swaps the button that holds the panel, so an open panel closes. Done
  // while rendering, not in an effect, so the panel is never drawn open in the other layout for a
  // frame before it plays its exit.
  const [layout, setLayout] = useState(compact);
  if (layout !== compact) {
    setLayout(compact);
    setOpenPanel(null);
  }

  // One button holds both readings. On a phone the ring is this Task's context, and words replace
  // the ring with an account limit ("5h: 9% left") only when the Agent warns about one. A computer
  // gets the same button at desktop size (composer-desktop.css) with the limits always in view
  // after the context. Its panel shows the context and then the limits. Only a narrow computer
  // window that is not the phone layout keeps the compact ring and the separate limits button.
  const clock = useMinuteClock(Date.now, merged && Boolean(accountLimits));
  const hasContext = Boolean(usage && capacity > 0);
  const hasLimits = Boolean(agentLabel && accountLimits?.windows.length);
  const alert = hasLimits ? limitsAlert(accountLimits, clock) : undefined;
  const mergedControl = merged && (hasContext || hasLimits) ? (
    <PopupPanel
      // A phone opens it over the whole Composer; a computer opens it right above the button.
      anchorRef={phone ? hostRef : undefined}
      className={`context-usage-popup usage-popup${phone ? "" : " composer-desktop-popup"}`}
      motion={phone ? undefined : "pop"}
      label="Usage details"
      onOpenChange={setDetailsOpen}
      open={detailsOpen}
      placement="top-end"
      trigger={(props) => (
        // A computer keeps the limits in view after the context (`LimitsGlance`); the phone shows
        // them only when the Agent warns, in words that replace the ring.
        phone || !hasLimits || !accountLimits ? (
        <button {...props}
          aria-label={[hasContext ? `Context usage: ${usagePercent}% used` : undefined, alert?.label].filter(Boolean).join(". ") + ". Show details"}
          className={`context-usage-compact context-usage-meter-${tone}${alert ? ` usage-alert account-limits-${alert.tone}` : ""}`}
          title="Usage" type="button">
          {hasContext && !alert ? (
            <svg aria-hidden="true" className="context-usage-ring" viewBox="0 0 20 20">
              <circle className="context-usage-ring-track" cx="10" cy="10" r="7" />
              <circle className="context-usage-ring-fill" cx="10" cy="10" r="7" pathLength="100" strokeDasharray={`${usagePercent} 100`} />
            </svg>
          ) : null}
          {/* A busy row drops the window's name and keeps how much is left (composer-phone.css). */}
          {alert ? <span><span className="usage-alert-name">{alert.name}: </span><RollingDigits text={alert.amount} /></span>
            : <span>{hasContext ? <RollingDigits text={`${usagePercent}%`} /> : "Limits"}</span>}
        </button>
        ) : (
        <button {...props}
          aria-label={[hasContext ? `Context usage: ${usagePercent}% used` : undefined, limitsGlanceLabel(accountLimits)].filter(Boolean).join(". ") + ". Show details"}
          className={`context-usage-compact context-usage-meter-${tone} usage-with-limits`}
          title="Usage" type="button">
          {hasContext ? (
            <span className="usage-context">
              <svg aria-hidden="true" className="context-usage-ring" viewBox="0 0 20 20">
                <circle className="context-usage-ring-track" cx="10" cy="10" r="7" />
                <circle className="context-usage-ring-fill" cx="10" cy="10" r="7" pathLength="100" strokeDasharray={`${usagePercent} 100`} />
              </svg>
              <RollingDigits text={`${usagePercent}%`} />
            </span>
          ) : null}
          <LimitsGlance clock={clock} limits={accountLimits} />
          {/* Every value in words on hover or keyboard focus, so finding them takes no click. */}
          {!detailsOpen ? (
            <span aria-hidden="true" className="usage-tip">
              {hasContext ? <span><span>Context</span><b>{usagePercent}% used</b></span> : null}
              {limitsGlanceLines(accountLimits).map((line) => (
                <span data-alert={line.alert || undefined} key={line.key}><span>{line.name}</span><b>{line.value}</b></span>
              ))}
            </span>
          ) : null}
        </button>
        )
      )}
    >
      {hasContext && usage ? (
        <ContextUsageDetails detailsId={detailsId} modelLabel={selectedModelLabel(configOptions)}
          onClose={closeDetails} tone={tone} usage={usage} usagePercent={usagePercent} popup />
      ) : null}
      {hasLimits && accountLimits && agentLabel ? (
        <AccountLimitsDetails agentLabel={agentLabel} clock={clock} limits={accountLimits} onClose={closeDetails} />
      ) : null}
    </PopupPanel>
  ) : null;

  const todaysControl = compact && usage && capacity > 0 ? (
    <PopupPanel
      anchorRef={hostRef}
      className="context-usage-popup"
      label="Context usage details"
      onOpenChange={setDetailsOpen}
      open={detailsOpen}
      placement="top-end"
      trigger={(props) => (
        <button {...props}
          aria-label={`Context usage: ${usagePercent}% used. Show details`}
          className={`context-usage-compact context-usage-meter-${tone}`}
          title="Context usage" type="button">
          <svg aria-hidden="true" className="context-usage-ring" viewBox="0 0 20 20">
            <circle className="context-usage-ring-track" cx="10" cy="10" r="7" />
            <circle className="context-usage-ring-fill" cx="10" cy="10" r="7" pathLength="100" strokeDasharray={`${usagePercent} 100`} />
          </svg>
          <span>{usagePercent}%</span>
        </button>
      )}
    >
      <ContextUsageDetails detailsId={detailsId} modelLabel={selectedModelLabel(configOptions)}
        onClose={closeDetails} tone={tone} usage={usage} usagePercent={usagePercent} popup />
    </PopupPanel>
  ) : null;

  const mobileControl = mergedControl ?? todaysControl;

  return (
    <div className="composer-context-host" ref={hostRef}>
      <ContextUsageControl.Provider value={mobileControl}>{children}</ContextUsageControl.Provider>
      {agentLabel && !merged ? (
        <AccountLimitsIndicator
          agentLabel={agentLabel}
          compact={compact}
          hostRef={hostRef}
          limits={accountLimits}
          onOpenChange={(open) => setOpenPanel((panel) => open ? "limits" : panel === "limits" ? null : panel)}
          open={openPanel === "limits"}
        />
      ) : null}
    </div>
  );
}

function ContextUsageDetails({
  detailsId,
  modelLabel,
  onClose,
  tone,
  usage,
  usagePercent,
  popup = false,
}: {
  detailsId: string;
  modelLabel?: string;
  onClose: () => void;
  tone: UsageTone;
  usage: TaskContextUsage;
  usagePercent: number;
  popup?: boolean;
}) {
  const remaining = Math.max(0, usage.capacity_tokens - usage.used_tokens);
  const turn = usage.last_turn;
  return (
    <section
      aria-label={popup ? undefined : "Context usage details"}
      className={`context-usage-panel context-usage-panel-${tone} context-usage-panel-anchor`}
      data-placement="anchor"
      id={detailsId}
      role={popup ? undefined : "dialog"}
    >
      <div className="context-usage-panel-header">
        <strong>Context</strong>
        <button aria-label="Close context details" onClick={onClose} type="button">
          <X aria-hidden="true" size={15} />
        </button>
      </div>
      <div className="context-usage-current">
        <div className="context-usage-current-heading">
          <span>{usagePercent}% used</span>
          <span>{formatTokens(remaining)} available</span>
        </div>
        <div aria-hidden="true" className="context-usage-horizontal-track">
          <span style={{ width: `${usagePercent}%` }} />
        </div>
        <div className="context-usage-token-line">
          {formatTokens(usage.used_tokens)} of {formatTokens(usage.capacity_tokens)} tokens
        </div>
      </div>
      {turn ? (
        <div className="context-usage-last-turn">
          <div className="context-usage-section-heading">
            <strong>Last turn</strong>
            {modelLabel ? <span>{modelLabel}</span> : null}
          </div>
          <dl className="context-usage-breakdown">
            <UsageRow label="Processed" value={turn.total_tokens} />
            <UsageRow label="New input" value={turn.input_tokens} />
            {turn.cached_read_tokens !== undefined ? (
              <UsageRow label="Cache read" value={turn.cached_read_tokens} />
            ) : null}
            {turn.cached_write_tokens !== undefined ? (
              <UsageRow label="Cache write" value={turn.cached_write_tokens} />
            ) : null}
            <UsageRow
              detail={turn.reasoning_tokens !== undefined
                ? `${formatTokens(turn.reasoning_tokens)} reasoning`
                : undefined}
              label="Output"
              value={turn.output_tokens}
            />
          </dl>
        </div>
      ) : null}
      {usage.cost ? (
        <div className="context-usage-cost">
          <span>Session cost</span>
          <strong>{formatCost(usage.cost.amount, usage.cost.currency)}</strong>
        </div>
      ) : null}
    </section>
  );
}

function UsageRow({ detail, label, value }: { detail?: string; label: string; value: number }) {
  return (
    <div>
      <dt>{label}</dt>
      <dd>
        {formatTokens(value)}
        {detail ? <small>{detail}</small> : null}
      </dd>
    </div>
  );
}

function formatTokens(tokens: number) {
  if (tokens >= 1_000_000) return `${(tokens / 1_000_000).toFixed(1)}M`;
  if (tokens >= 1_000) return `${(tokens / 1_000).toFixed(1)}K`;
  return tokens.toLocaleString();
}

function formatCost(amount: string, currency: string) {
  const numericAmount = Number(amount);
  if (!Number.isFinite(numericAmount)) return `${amount} ${currency}`;
  try {
    return new Intl.NumberFormat(undefined, {
      style: "currency",
      currency,
      maximumFractionDigits: 4,
    }).format(numericAmount);
  } catch {
    return `${amount} ${currency}`;
  }
}

function selectedModelLabel(configOptions?: ConfigOptionsCatalog) {
  const model = configOptions?.options.find((option) => option.category === "model");
  if (!model || model.current_value.type !== "id") return undefined;
  return model.values.find((value) => value.id === model.current_value.value)?.label
    ?? model.current_value.value;
}
