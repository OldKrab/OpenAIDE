import { ChevronDown, LoaderCircle } from "lucide-react";
import { Fragment, useLayoutEffect, useRef, useState } from "react";
import type { PanelOption } from "./ComposerOptionsPanel";
import { ComposerOptionsSheet } from "./ComposerOptionsSheet";
import { RollingText } from "./RollingText";

/**
 * The chip names both values only while the first keeps most of itself: "GPT-5.2 …" no longer says
 * which model, so then the chip names the model alone. Short names keep at least this many pixels.
 */
const MIN_FIRST_PART_PX = 72;
const MIN_FIRST_PART_SHARE = 0.8;

/**
 * On a phone every Agent option lives behind one chip beside Add, whatever the Agent
 * offers. As the Task Chat flow names the grouped trigger, the chip says the model, then the
 * reasoning level when the Agent has one (`GPT-5.2 Codex · High`); an Agent without a model option
 * gets the count (`Options · 3`). Each value rolls on its own when the Agent confirms a change, so
 * "High" becoming "Medium" leaves the model's name still. The chip shows confirmed values only; a
 * change that takes longer than a moment adds a spinner beside them.
 *
 * The chip opens the options sheet (ComposerOptionsSheet). Locked options still open it: the sheet
 * shows every value and says why they cannot change.
 */
export function ComposerPhoneOptions({ count, disabled, error, onOpenChange, open, options, parts, pending, status }: {
  count: number;
  disabled: boolean;
  error?: string;
  onOpenChange: (open: boolean) => void;
  open: boolean;
  options: PanelOption[];
  parts: { key: string; text: string }[];
  pending: boolean;
  status?: string;
}) {
  const label = parts.length ? parts.map((part) => part.text).join(" · ") : `Options · ${count}`;
  // Values alone do not say what the chip opens; the count already does. A pending change is
  // named the way the computer's controls name it, because the spinner alone says nothing.
  const name = parts.length ? `Options: ${label}` : label;
  const holder = useRef<HTMLSpanElement>(null);
  const tight = useTightChip(holder, parts.map((part) => part.text).join("\u0000"));
  const chipContent = (
    <>
      <span className="composer-pill-label composer-chip-parts" data-tight={tight || undefined} ref={holder}>
        {parts.length ? parts.map((part, index) => (
          <Fragment key={part.key}>
            {index > 0 ? <span aria-hidden="true" className="composer-chip-dot">·</span> : null}
            <RollingText text={part.text} />
          </Fragment>
        )) : <RollingText text={label} />}
      </span>
      <span aria-hidden="true" className="composer-chip-icon" data-pending={pending || undefined}>
        <ChevronDown className="composer-chip-chevron" size={13} />
        {pending ? <LoaderCircle className="composer-chip-spinner" size={13} /> : null}
      </span>
    </>
  );
  return (
    <div className="composer-option-anchor composer-options-chip-anchor">
      <button
        aria-busy={pending || undefined}
        aria-expanded={open}
        aria-haspopup="dialog"
        aria-label={pending ? `${name}, updating Agent option` : name}
        className="composer-pill composer-options-chip"
        disabled={disabled}
        onClick={() => onOpenChange(!open)}
        type="button"
      >
        {chipContent}
      </button>
      <ComposerOptionsSheet error={error} onOpenChange={onOpenChange} open={open} options={options} status={status} />
    </div>
  );
}

/**
 * Whether the chip should name only the first value: true when naming both would cut the first
 * below MIN_FIRST_PART_SHARE of its width (and below MIN_FIRST_PART_PX). Decided from the room the row gives the chip and the parts' natural widths,
 * never from the chip's current width, so dropping the second value cannot flip the decision back.
 */
function useTightChip(holder: React.RefObject<HTMLSpanElement | null>, key: string) {
  const [tight, setTight] = useState(false);
  useLayoutEffect(() => {
    const element = holder.current;
    const anchor = element?.closest<HTMLElement>(".composer-options-chip-anchor");
    if (!element || !anchor) return undefined;
    const measure = () => {
      const [first, ...rest] = [...element.children] as HTMLElement[];
      if (!first || rest.length === 0) return setTight(false);
      const chip = element.parentElement as HTMLElement;
      const chrome = chip.offsetWidth - element.offsetWidth;
      const restWidth = rest.reduce((sum, part) => sum + naturalWidth(part), 0);
      const wanted = naturalWidth(first);
      const keep = Math.min(wanted, Math.max(MIN_FIRST_PART_PX, wanted * MIN_FIRST_PART_SHARE));
      setTight(anchor.clientWidth - chrome - restWidth < keep);
    };
    measure();
    if (typeof ResizeObserver === "undefined") return undefined;
    const observer = new ResizeObserver(measure);
    observer.observe(anchor);
    return () => observer.disconnect();
  }, [holder, key]);
  return tight;
}

/** The width a part wants, whether or not it is cut now; a part set aside stays measurable (see CSS). */
function naturalWidth(element: HTMLElement) {
  const text = element.querySelector<HTMLElement>(".rolling-text-now") ?? element;
  return Math.max(text.scrollWidth, text.offsetWidth);
}
