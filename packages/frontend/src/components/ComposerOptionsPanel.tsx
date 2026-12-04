import { Check, ChevronDown, ChevronRight, CircleAlert, LoaderCircle } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { RollingText } from "./RollingText";
import { reducedMotion, scrollIntoNearest, slideHeight, spring } from "./composerMotion";

/** One Agent option as the phone panel draws it, whatever the Agent calls it and however many there are. */
export type PanelOption =
  | {
    key: string;
    kind: "select";
    label: string;
    description?: string;
    disabled: boolean;
    values: { id: string; label: string; description?: string; group?: string }[];
    /** The value the Agent confirmed. */
    current?: string;
    /** A value asked for and not yet confirmed: chosen in the control, named next to the confirmed one. */
    pending?: string;
    choose: (id: string) => void;
  }
  | {
    key: string;
    kind: "boolean";
    label: string;
    description?: string;
    disabled: boolean;
    current: boolean;
    pending?: boolean;
    toggle: () => void;
  };

export type SelectOption = Extract<PanelOption, { kind: "select" }>;
type BooleanOption = Extract<PanelOption, { kind: "boolean" }>;

/** How long a picked value stays in sight, with its check, before its list folds back into the row. */
const FOLD_AFTER_PICK_MS = 200;

/**
 * A few short values with no descriptions read best side by side (Apple and Material both stop
 * segments at about five). Decided from the values themselves, never from what the option is, because
 * every Agent names and shapes its options differently. The row still measures itself once drawn and
 * turns into a list when a label does not fit its segment (see SegmentRow).
 */
export function fitsSegments(values: { label: string; description?: string; group?: string }[]) {
  // Up to six: Codex's reasoning runs Low to Ultra and Claude's Effort Default to Max. Descriptions
  // do not force a list; the chosen value's description shows under the track instead.
  if (values.length < 2 || values.length > 6) return false;
  if (values.some((value) => value.group)) return false;
  const longest = Math.max(...values.map((value) => value.label.length));
  const total = values.reduce((sum, value) => sum + value.label.length, 0);
  return longest <= 12 && total <= 36;
}

/**
 * The phone's Options panel for any Agent. Each option is one row in the Agent's order:
 * a switch flips in place; a few short values sit in the row as segments whose lifted thumb travels
 * to the pick; anything longer shows its value on the right and opens its list under itself, one
 * list at a time, the way Claude's phone app opens Effort under the model list. A pick marks the
 * value, the list folds back, and only the changed value rolls in the row and on the chip. A long
 * list scrolls inside its own row, so twenty models never push the other options out of reach.
 *
 * While the Agent confirms a change, the changed control names both values (`Medium → High`) with a
 * spinner and every control is locked, as the Task Chat flow asks. Locked controls stay focusable
 * (`aria-disabled`), so the control just pressed keeps focus instead of dropping it to the page.
 */
export function ComposerOptionsPanel({ error, onOpenList, options, status }: {
  error?: string;
  /**
   * Set by the sheet: a list option then opens its values on a page of their own instead of under
   * its row, so a long list gets the whole sheet and never scrolls inside a scrolling panel.
   */
  onOpenList?: (key: string) => void;
  options: PanelOption[];
  status?: string;
}) {
  const [openKey, setOpenKey] = useState<string>();
  // Option keys whose segments were measured too narrow for their labels on this screen.
  const [listed, setListed] = useState<ReadonlySet<string>>(() => new Set());
  const pending = options.some((option) => option.pending !== undefined);
  return (
    // Nothing greys out while a change is pending: a flash of grey on each pick would read as an error.
    <div className="composer-options-panel" data-pending={pending || undefined}>
      {options.map((option) => {
        if (option.kind === "boolean") return <SwitchRow key={option.key} option={option} />;
        if (option.values.length <= 1) return <FixedRow key={option.key} option={option} />;
        if (fitsSegments(option.values) && !listed.has(option.key)) {
          return (
            <SegmentRow
              key={option.key}
              onTooNarrow={() => setListed((keys) => new Set(keys).add(option.key))}
              option={option}
            />
          );
        }
        if (onOpenList) return <NavRow key={option.key} onOpen={onOpenList} option={option} />;
        return (
          <ListRow
            key={option.key}
            onPicked={() => setOpenKey((key) => key === option.key ? undefined : key)}
            onToggle={() => setOpenKey((key) => key === option.key ? undefined : option.key)}
            open={openKey === option.key}
            option={option}
          />
        );
      })}
      {error ? (
        <p className="composer-options-error" role="alert">
          <CircleAlert aria-hidden="true" size={15} />
          <span>{error}</span>
        </p>
      ) : status ? <p className="composer-options-status-line" role="status">{status}</p> : null}
    </div>
  );
}

/**
 * One option's menu on a computer, opened from that option's own chip and drawn like its
 * row in the phone panel: a few short values as segments with the travelling thumb, anything longer
 * as the list with the travelling marker under the option's name. A pick lets the mark arrive, then
 * closes the menu, so the person sees the choice land before it goes; the chip then rolls to it.
 */
export function ComposerOptionMenu({ onDone, option }: { onDone: () => void; option: SelectOption }) {
  const id = useId();
  const descriptionId = useId();
  const listId = useId();
  const [listed, setListed] = useState(false);
  const closeTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(closeTimer.current), []);
  const chosen = option.pending ?? option.current;
  const closeSoon = (delay: number) => {
    clearTimeout(closeTimer.current);
    closeTimer.current = setTimeout(onDone, delay);
  };
  const picking: SelectOption = {
    ...option,
    choose: (valueId) => {
      option.choose(valueId);
      closeSoon(FOLD_AFTER_PICK_MS);
    },
  };
  const label = (valueId?: string) => option.values.find((value) => value.id === valueId)?.label ?? valueId ?? "Not set";
  const pending = option.pending !== undefined;
  if (fitsSegments(option.values) && !listed) {
    return (
      <div className="composer-options-panel composer-option-menu" data-pending={pending || undefined}>
        <SegmentRow onTooNarrow={() => setListed(true)} option={picking} />
      </div>
    );
  }
  return (
    <div className="composer-options-panel composer-option-menu" data-pending={pending || undefined}>
      <span className="composer-option-menu-head">
        <OptionLabel description={option.description} descriptionId={descriptionId} id={id} label={option.label} showDescription />
        {pending ? <PendingChange from={label(option.current)} to={label(option.pending)} /> : null}
      </span>
      <ValueList
        chosen={chosen}
        disabled={option.disabled}
        id={listId}
        labelledBy={id}
        onPick={(valueId) => {
          if (valueId === chosen) closeSoon(0);
          else picking.choose(valueId);
        }}
        pending={option.pending}
        values={option.values}
      />
    </div>
  );
}

function OptionLabel({ id, descriptionId, label, description, showDescription }: {
  id: string;
  descriptionId: string;
  label: string;
  description?: string;
  showDescription: boolean;
}) {
  return (
    <span className="composer-option-label">
      <span id={id}>{label}</span>
      {/* Kept in the tree when folded so the row can still point screen readers at it. */}
      {description ? <small className={showDescription ? undefined : "visually-hidden"} id={descriptionId}>{description}</small> : null}
    </span>
  );
}

/** The confirmed value and the one asked for, side by side while the Agent answers. */
function PendingChange({ from, to }: { from: string; to: string }) {
  return (
    <span className="composer-option-pending">
      <LoaderCircle aria-hidden="true" className="composer-option-spinner" size={14} />
      <span>{from}</span>
      <span aria-hidden="true">→</span>
      <span>{to}</span>
    </span>
  );
}

function SwitchRow({ option }: { option: BooleanOption }) {
  const id = useId();
  const descriptionId = useId();
  const on = option.pending ?? option.current;
  return (
    <button
      aria-busy={option.pending !== undefined || undefined}
      aria-checked={on}
      aria-describedby={option.description ? descriptionId : undefined}
      aria-disabled={option.disabled || undefined}
      aria-labelledby={id}
      className="composer-option-row composer-option-switch"
      onClick={() => { if (!option.disabled) option.toggle(); }}
      role="menuitemcheckbox"
      type="button"
    >
      <OptionLabel description={option.description} descriptionId={descriptionId} id={id} label={option.label} showDescription />
      {option.pending !== undefined ? <PendingChange from={option.current ? "On" : "Off"} to={option.pending ? "On" : "Off"} /> : <span />}
      <span aria-hidden="true" className="composer-switch" data-on={on || undefined}><span /></span>
    </button>
  );
}

/** An option with one value or none has nothing to choose: it reads as a fact, not a control. */
function FixedRow({ option }: { option: SelectOption }) {
  const id = useId();
  const descriptionId = useId();
  const value = option.values.find((candidate) => candidate.id === option.current)?.label ?? option.values[0]?.label ?? "Not set";
  return (
    <div aria-describedby={option.description ? descriptionId : undefined} aria-disabled="true" aria-labelledby={id}
      className="composer-option-row composer-option-fixed" role="menuitem">
      <OptionLabel description={option.description} descriptionId={descriptionId} id={id} label={option.label} showDescription />
      <span className="composer-option-value"><span>{value}</span></span>
    </div>
  );
}

function SegmentRow({ onTooNarrow, option }: { onTooNarrow: () => void; option: SelectOption }) {
  const id = useId();
  const descriptionId = useId();
  const chosen = option.pending ?? option.current;
  const track = useRef<HTMLDivElement>(null);
  const thumb = useRef<HTMLSpanElement>(null);
  useMarker(track, thumb, chosen);
  // A label wider than its segment would wrap or cut; the same values then read better as a list.
  // Measured once on first paint: the panel's width does not change while it is open.
  useLayoutEffect(() => {
    const element = track.current;
    const segments = element?.querySelectorAll<HTMLElement>(".composer-segment") ?? [];
    const cut = [...segments].some((segment) => segment.scrollWidth > segment.clientWidth + 1);
    if (cut || (element && element.scrollWidth > element.clientWidth + 1)) onTooNarrow();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const label = (valueId?: string) => option.values.find((value) => value.id === valueId)?.label ?? valueId ?? "Not set";
  // A value without a description of its own (Codex's "Default" collaboration mode) shows the
  // option's, so the line under the track is never empty.
  const captioned = option.values.some((value) => value.description);
  const caption = (value: SelectOption["values"][number]) => value.description ?? option.description ?? "";
  return (
    <div aria-describedby={option.description ? descriptionId : undefined} aria-labelledby={id} className="composer-option-row composer-option-segmented" role="group">
      <span className="composer-option-segmented-head">
        <OptionLabel description={option.description} descriptionId={descriptionId} id={id} label={option.label} showDescription={!captioned} />
        {option.pending !== undefined ? <PendingChange from={label(option.current)} to={label(option.pending)} /> : null}
      </span>
      <div className="composer-segments" ref={track} // Equal shares of the spare room on top of each label's own width, so "Extra high" fits beside "Low".
        style={{ gridTemplateColumns: `repeat(${option.values.length}, minmax(max-content, 1fr))` }}>
        <span aria-hidden="true" className="composer-segment-thumb" ref={thumb} />
        {option.values.map((value) => (
          <button
            aria-busy={option.pending === value.id || undefined}
            aria-checked={chosen === value.id}
            aria-describedby={captioned && caption(value) ? `${descriptionId}-${value.id}` : undefined}
            aria-disabled={option.disabled || undefined}
            className="composer-segment"
            data-marker-target={chosen === value.id || undefined}
            key={value.id}
            onClick={() => { if (!option.disabled && value.id !== chosen) option.choose(value.id); }}
            role="menuitemradio"
            type="button"
          >
            {value.label}
          </button>
        ))}
      </div>
      {captioned ? (
        // Every description sits in one grid cell, so the row keeps the tallest one's height and a pick
        // cross-fades the text without moving the panel. Hidden from reading order: each segment
        // points at its own description instead.
        <span aria-hidden="true" className="composer-segment-captions">
          {option.values.map((value) => (
            <span data-shown={chosen === value.id || undefined} id={`${descriptionId}-${value.id}`} key={value.id}>
              {caption(value)}
            </span>
          ))}
        </span>
      ) : null}
    </div>
  );
}

function ListRow({ onPicked, onToggle, open, option }: {
  onPicked: () => void;
  onToggle: () => void;
  open: boolean;
  option: SelectOption;
}) {
  const id = useId();
  const valueId = useId();
  const descriptionId = useId();
  const listId = useId();
  const chosen = option.pending ?? option.current;
  const label = (valueId?: string) => option.values.find((value) => value.id === valueId)?.label ?? valueId;
  const confirmedLabel = label(option.current) ?? "Not set";
  const row = useRef<HTMLDivElement>(null);
  const summary = useRef<HTMLButtonElement>(null);
  const foldTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(foldTimer.current), []);
  return (
    <div className="composer-option-row composer-option-list-row" data-open={open || undefined} ref={row}>
      <button
        aria-controls={open ? listId : undefined}
        aria-describedby={option.description ? descriptionId : undefined}
        aria-disabled={option.disabled || undefined}
        aria-expanded={open}
        aria-labelledby={`${id} ${valueId}`}
        className="composer-option-summary"
        // Opens even while locked: the values stay readable, only choosing them is locked.
        onClick={onToggle}
        ref={summary}
        role="menuitem"
        type="button"
      >
        <OptionLabel description={option.description} descriptionId={descriptionId} id={id} label={option.label} showDescription={open} />
        <span className="composer-option-value" id={valueId}>
          {/* The confirmed value rolls only once the Agent confirms; until then the target sits beside it. */}
          <RollingText text={confirmedLabel} />
          {option.pending !== undefined ? (
            <span className="composer-option-pending composer-option-pending-target">
              <span aria-hidden="true">→</span>
              <span>{label(option.pending)}</span>
              <LoaderCircle aria-hidden="true" className="composer-option-spinner" size={14} />
            </span>
          ) : null}
        </span>
        <ChevronDown aria-hidden="true" className="composer-option-chevron" size={16} />
      </button>
      <Unfold onOpened={() => { if (row.current) scrollIntoNearest(row.current); }} open={open}>
        <ValueList
          chosen={chosen}
          disabled={option.disabled}
          id={listId}
          labelledBy={id}
          onPick={(valueId) => {
            if (valueId !== chosen) option.choose(valueId);
            clearTimeout(foldTimer.current);
            foldTimer.current = setTimeout(() => {
              // The value pressed is about to leave the screen: hand focus back to its row first.
              if (row.current?.contains(document.activeElement)) summary.current?.focus({ preventScroll: true });
              onPicked();
            }, valueId === chosen ? 0 : FOLD_AFTER_PICK_MS);
          }}
          pending={option.pending}
          values={option.values}
        />
      </Unfold>
    </div>
  );
}

/** A list option on the sheet: its name and value, and a chevron to the page with its values. */
function NavRow({ onOpen, option }: { onOpen: (key: string) => void; option: SelectOption }) {
  const id = useId();
  const valueId = useId();
  const descriptionId = useId();
  const label = (valueId?: string) => option.values.find((value) => value.id === valueId)?.label ?? valueId;
  return (
    <button
      aria-describedby={option.description ? descriptionId : undefined}
      aria-labelledby={`${id} ${valueId}`}
      className="composer-option-row composer-option-summary composer-option-nav"
      data-option-key={option.key}
      // Opens even while locked: the values stay readable, only choosing them is locked.
      onClick={() => onOpen(option.key)}
      role="menuitem"
      type="button"
    >
      <OptionLabel description={option.description} descriptionId={descriptionId} id={id} label={option.label} showDescription={false} />
      <span className="composer-option-value" id={valueId}>
        <RollingText text={label(option.current) ?? "Not set"} />
        {option.pending !== undefined ? (
          <span className="composer-option-pending composer-option-pending-target">
            <span aria-hidden="true">→</span>
            <span>{label(option.pending)}</span>
            <LoaderCircle aria-hidden="true" className="composer-option-spinner" size={14} />
          </span>
        ) : null}
      </span>
      <ChevronRight aria-hidden="true" className="composer-option-chevron" size={18} />
    </button>
  );
}

export function ValueList({ chosen, disabled, id, labelledBy, onPick, pending, values }: {
  chosen?: string;
  disabled: boolean;
  id: string;
  labelledBy: string;
  onPick: (id: string) => void;
  pending?: string;
  values: SelectOption["values"];
}) {
  const list = useRef<HTMLDivElement>(null);
  const marker = useRef<HTMLSpanElement>(null);
  useMarker(list, marker, chosen);
  // Bring the chosen value into view when a long list opens, so the person starts from where they are.
  useLayoutEffect(() => {
    const element = list.current;
    const target = element?.querySelector<HTMLElement>("[data-marker-target]");
    if (element && target && element.scrollHeight > element.clientHeight) {
      element.scrollTop = Math.max(0, target.offsetTop - element.clientHeight / 2 + target.offsetHeight / 2);
    }
  }, []);
  const groups = groupValues(values);
  const row = (value: SelectOption["values"][number]) => (
    <button
      aria-busy={pending === value.id || undefined}
      aria-checked={chosen === value.id}
      aria-disabled={disabled || undefined}
      className="composer-option-value-row"
      data-marker-target={chosen === value.id || undefined}
      key={value.id}
      onClick={() => { if (!disabled) onPick(value.id); }}
      role="menuitemradio"
      type="button"
    >
      <span className="composer-option-label">
        <span>{value.label}</span>
        {value.description ? <small>{value.description}</small> : null}
      </span>
      <span aria-hidden="true" className="composer-option-check">
        {pending === value.id ? <LoaderCircle className="composer-option-spinner" size={14} /> : chosen === value.id ? <Check size={16} /> : null}
      </span>
    </button>
  );
  return (
    <div aria-labelledby={labelledBy} className="composer-option-values" id={id} ref={list} role="group">
      <span aria-hidden="true" className="composer-option-marker" ref={marker} />
      {groups.map((group, index) => group.name ? (
        <div aria-label={group.name} className="composer-option-value-group" key={`${group.name}-${index}`} role="group">
          <span aria-hidden="true" className="composer-option-group">{group.name}</span>
          {group.values.map(row)}
        </div>
      ) : group.values.map(row))}
    </div>
  );
}

/** Consecutive values with the same group name, in the Agent's order. */
function groupValues(values: SelectOption["values"]) {
  const groups: { name?: string; values: SelectOption["values"] }[] = [];
  for (const value of values) {
    const last = groups.at(-1);
    if (last && last.name === value.group) last.values.push(value);
    else groups.push({ name: value.group, values: [value] });
  }
  return groups;
}

/**
 * A lifted surface that sits under the chosen child (`data-marker-target`) and travels to the next
 * one when the choice changes, instead of one highlight going out and another coming on. It is
 * placed by its box relative to the container, so values of different heights, widths and groups
 * all work.
 */
function useMarker(container: React.RefObject<HTMLElement | null>, marker: React.RefObject<HTMLElement | null>, chosen: string | undefined) {
  const last = useRef<{ x: number; y: number; w: number; h: number } | undefined>(undefined);
  useLayoutEffect(() => {
    const place = (animate: boolean) => {
      const box = container.current;
      const target = box?.querySelector<HTMLElement>("[data-marker-target]");
      const element = marker.current;
      if (!element || !box) return;
      if (!target) {
        element.style.opacity = "0";
        last.current = undefined;
        return;
      }
      const outer = box.getBoundingClientRect();
      const inner = target.getBoundingClientRect();
      // Layout boxes, not painted ones: the popup may still be scaling in.
      const scale = box.offsetWidth ? outer.width / box.offsetWidth : 1;
      const next = {
        x: (inner.left - outer.left) / scale - box.clientLeft,
        y: (inner.top - outer.top) / scale - box.clientTop + box.scrollTop,
        w: target.offsetWidth,
        h: target.offsetHeight,
      };
      Object.assign(element.style, { opacity: "1", width: `${next.w}px`, height: `${next.h}px`, transform: `translate(${next.x}px, ${next.y}px)` });
      const from = last.current;
      last.current = next;
      if (!animate || !from || reducedMotion() || typeof element.animate !== "function") return;
      if (from.x === next.x && from.y === next.y && from.w === next.w && from.h === next.h) return;
      const { duration, easing } = spring(32);
      element.animate([
        { width: `${from.w}px`, height: `${from.h}px`, transform: `translate(${from.x}px, ${from.y}px)` },
        { width: `${next.w}px`, height: `${next.h}px`, transform: `translate(${next.x}px, ${next.y}px)` },
      ], { duration, easing });
    };
    place(true);
    // A width change (the panel settling, a font arriving) moves the targets without a new choice.
    const element = container.current;
    if (!element || typeof ResizeObserver === "undefined") return undefined;
    const observer = new ResizeObserver(() => place(false));
    observer.observe(element);
    return () => observer.disconnect();
  }, [chosen, container, marker]);
}

/**
 * Opens its content under the row by sliding the row's height, and folds it back the same way
 * before taking it out, so the rows below travel instead of jumping. Folding, the values fade out
 * first, so the row being clipped away never shows a value that was not picked. Reduced motion shows
 * and hides it at once.
 */
function Unfold({ children, onOpened, open }: { children: ReactNode; onOpened?: () => void; open: boolean }) {
  const [shown, setShown] = useState(open);
  const box = useRef<HTMLDivElement>(null);
  if (open && !shown) setShown(true);
  useLayoutEffect(() => {
    const element = box.current;
    if (!element) return;
    if (open) {
      const sliding = slideHeight(element, 0, 30);
      if (!reducedMotion() && typeof element.animate === "function") {
        element.firstElementChild?.animate?.([{ opacity: 0, transform: "translateY(-6px)" }, { opacity: 1, transform: "none" }], { duration: 180, easing: "cubic-bezier(0.23, 1, 0.32, 1)" });
      }
      // Scroll once the row has its full height, or the measure would be of the row mid-slide.
      if (sliding) sliding.finished.then(() => onOpened?.(), () => undefined);
      else onOpened?.();
      return;
    }
    if (reducedMotion() || typeof element.animate !== "function") {
      setShown(false);
      return;
    }
    const { duration, easing } = spring(34);
    const height = element.getBoundingClientRect().height;
    const content = element.firstElementChild?.animate?.([{ opacity: 1 }, { opacity: 0 }], { duration: 90, easing: "ease-in", fill: "forwards" });
    const folding = element.animate([{ height: `${height}px` }, { height: "0px" }], { duration, easing, fill: "forwards" });
    folding.onfinish = () => setShown(false);
    return () => {
      folding.cancel();
      content?.cancel();
    };
    // onOpened is a fresh closure each render; only open matters here.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);
  if (!shown) return null;
  return <div className="composer-option-unfold" data-closing={!open || undefined} ref={box}>{children}</div>;
}
