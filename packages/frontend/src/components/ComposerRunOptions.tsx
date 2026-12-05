import { Brain, CircleAlert, Code2, Cpu, LoaderCircle, Shield, SlidersHorizontal } from "lucide-react";
import type { ConfigOption, ConfigOptionCurrentValue, ConfigOptionsCatalog, IsolationKind } from "@openaide/app-shell-contracts";
import { useEffect, useId, useRef, useState, type Dispatch, type SetStateAction } from "react";
import { isolationOptions, type ComposerSelection } from "../state/composerOptions";
import { Selector } from "./ComposerPrimitives";
import { PopupMenu } from "./Popup";
import { useComposerOptionPacking } from "./useComposerOptionPacking";
import { ComposerPhoneOptions } from "./ComposerPhoneOptions";
import { ComposerOptionMenu, ComposerOptionsPanel, type PanelOption, type SelectOption } from "./ComposerOptionsPanel";
import { usePhone } from "./usePhone";

export type ComposerRunMenu = "options" | "isolation" | `config:${string}`;
type ComposerMenu = "add" | "agent" | ComposerRunMenu;

type RunControl =
  | { kind: "config"; option: ConfigOption }
  | { kind: "isolation" };

type ComposerRunOptionsProps = {
  configChangeLabel?: string;
  optionError?: string;
  configLocked: boolean;
  configOptions?: ConfigOptionsCatalog;
  loadingLabel?: string;
  controlsLocked: boolean;
  disabled: boolean;
  onSelectConfigOption?: (configId: string, value: ConfigOptionCurrentValue) => void;
  onRetryConfigOptions?: () => void;
  onSelectIsolation?: (isolation: IsolationKind) => void;
  openMenu?: ComposerMenu;
  selectAndClose: (select: () => void) => void;
  selection: ComposerSelection;
  setOpenMenu: Dispatch<SetStateAction<ComposerMenu | undefined>>;
  showIsolationSelector: boolean;
  toggleMenu: (menu: ComposerMenu) => void;
};

/** Renders the Agent-owned controls directly until their trailing suffix no longer fits. */
export function ComposerRunOptions({
  configChangeLabel,
  optionError,
  configLocked,
  configOptions,
  loadingLabel,
  controlsLocked,
  disabled,
  onSelectConfigOption,
  onRetryConfigOptions,
  onSelectIsolation,
  openMenu,
  selectAndClose,
  selection,
  setOpenMenu,
  showIsolationSelector,
  toggleMenu,
}: ComposerRunOptionsProps) {
  const [optionHoverActive, setOptionHoverActive] = useState(false);
  // A phone puts every option behind one chip (ComposerPhoneOptions).
  const phone = usePhone();
  const options = configOptions?.options ?? [];
  const pendingChange = configOptions?.pending_change;
  const catalogLoading = configOptions?.status === "loading";
  const catalogFailed = configOptions?.status === "failed";
  const catalogUnavailable = catalogLoading || catalogFailed || configOptions?.status === "stale";
  const controls: RunControl[] = [
    ...options.map((option): RunControl => ({ kind: "config", option })),
    ...(showIsolationSelector ? [{ kind: "isolation" } satisfies RunControl] : []),
  ];
  const measurementKey = [
    configOptions?.status ?? "missing",
    ...controls.map((control) => controlMeasurementKey(control, pendingChange, selection)),
  ].join("|");
  const packing = useComposerOptionPacking(controls.length, measurementKey);
  const visibleControls = controls.slice(0, packing.visibleCount);
  const hiddenControls = controls.slice(packing.visibleCount);
  const overflowLocked = hiddenControls.length > 0 && hiddenControls.every((control) =>
    control.kind === "config" ? configLocked : controlsLocked);

  if (catalogUnavailable) {
    return (
      <div className="composer-adaptive-options is-unavailable">
        <span
          aria-busy={catalogLoading || undefined}
          className={`composer-options-status${catalogFailed ? " error" : ""}`}
          role={catalogFailed ? "alert" : "status"}
        >
          {catalogLoading ? <LoaderCircle aria-hidden size={12} /> : catalogFailed ? <CircleAlert aria-hidden size={12} /> : null}
          <span className="composer-options-status-label">
            {catalogLoading ? loadingLabel ?? "Loading options…" : catalogFailed ? "Couldn’t load options" : "Options unavailable"}
          </span>
          {onRetryConfigOptions && (catalogFailed || configOptions?.status === "stale") ? (
            <button onClick={onRetryConfigOptions} type="button">
              {catalogFailed ? "Retry" : "Reload options"}
            </button>
          ) : null}
        </span>
      </div>
    );
  }

  if (controls.length === 0) return null;

  // The phone panel and the computer's menus draw the same rows from these.
  const toPanel = (control: RunControl) => panelOption(control, {
    configLocked, controlsLocked, onSelectConfigOption, onSelectIsolation, pendingChange, selection,
  });

  if (phone) {
    const panelOptions = controls.map(toPanel);
    const allLocked = controls.every((control) => control.kind === "config" ? configLocked : controlsLocked);
    return (
      <div className={`composer-adaptive-options composer-phone-options${pendingChange ? " mutation-pending" : ""}`}>
        <ComposerPhoneOptions
          disabled={disabled}
          count={controls.length}
          error={optionError}
          onOpenChange={(nextOpen) => setOpenMenu(nextOpen ? "options" : undefined)}
          open={openMenu === "options"}
          options={panelOptions}
          parts={phoneChipParts(controls)}
          pending={Boolean(pendingChange)}
          status={pendingChange ? configChangeLabel : allLocked ? "Locked after task start" : undefined}
        />
      </div>
    );
  }

  return (
    <div
      className={`composer-adaptive-options${pendingChange ? " mutation-pending" : ""}`}
      onPointerDownCapture={() => setOptionHoverActive(false)}
      onPointerLeave={() => setOptionHoverActive(false)}
      ref={packing.containerRef}
    >
      {visibleControls.map((control) => (
        <DirectRunControl
          configChangeLabel={configChangeLabel}
          configLocked={configLocked}
          control={control}
          controlsLocked={controlsLocked}
          key={controlKey(control)}
          hoverSequenceActive={optionHoverActive}
          menuOption={toPanel(control)}
          onHoverSequenceActivate={() => setOptionHoverActive(true)}
          onHoverSequenceReset={() => setOptionHoverActive(false)}
          onSelectConfigOption={onSelectConfigOption}
          openMenu={openMenu}
          pendingChange={pendingChange}
          selectAndClose={selectAndClose}
          selection={selection}
          toggleMenu={toggleMenu}
        />
      ))}
      {hiddenControls.length > 0 ? (
        <div className="composer-option-anchor composer-overflow-options-anchor">
          {/* Every option the row has no room for, as the phone panel's rows. */}
          <PopupMenu
            className={`composer-popover composer-overflow-menu composer-options-popup composer-desktop-popup${pendingChange ? " mutation-pending" : ""}`}
            motion="pop"
            label={visibleControls.length ? "More options" : "Options"}
            onOpenChange={(nextOpen) => setOpenMenu(nextOpen ? "options" : undefined)}
            open={openMenu === "options"}
            placement="top-start"
            trigger={(popupTrigger) => (
              <Selector
                className="composer-overflow-options-control"
                disabled={disabled || overflowLocked}
                icon={<SlidersHorizontal size={12} />}
                label={overflowTriggerLabel(controls, hiddenControls.length)}
                locked={overflowLocked}
                menuOpen={openMenu === "options"}
                pending={hiddenControls.some((control) =>
                  control.kind === "config" && pendingChange?.option_id === control.option.id)}
                popupTrigger={popupTrigger}
              />
            )}
          >
            <ComposerOptionsPanel
              error={optionError}
              options={hiddenControls.map(toPanel)}
              status={pendingChange ? configChangeLabel : undefined}
            />
          </PopupMenu>
        </div>
      ) : null}
      {packing.measurementAvailable ? (
        <MeasurementSurface
          configLocked={configLocked}
          controls={controls}
          controlsLocked={controlsLocked}
          pendingChange={pendingChange}
          selection={selection}
          {...packing}
        />
      ) : null}
    </div>
  );
}

function DirectRunControl({
  configChangeLabel,
  configLocked,
  control,
  controlsLocked,
  hoverSequenceActive,
  menuOption,
  onHoverSequenceActivate,
  onHoverSequenceReset,
  onSelectConfigOption,
  openMenu,
  pendingChange,
  selectAndClose,
  selection,
  toggleMenu,
}: {
  configChangeLabel?: string;
  configLocked: boolean;
  control: RunControl;
  controlsLocked: boolean;
  hoverSequenceActive: boolean;
  menuOption: PanelOption;
  onHoverSequenceActivate: () => void;
  onHoverSequenceReset: () => void;
  onSelectConfigOption?: (configId: string, value: ConfigOptionCurrentValue) => void;
  openMenu?: ComposerMenu;
  pendingChange?: NonNullable<ConfigOptionsCatalog["pending_change"]>;
  selectAndClose: (select: () => void) => void;
  selection: ComposerSelection;
  toggleMenu: (menu: ComposerMenu) => void;
}) {
  const infoId = useId();
  const [pointerHoverArmed, setPointerHoverArmed] = useState(false);
  const hoverActivationTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(hoverActivationTimer.current), []);
  const clearHoverActivation = () => {
    clearTimeout(hoverActivationTimer.current);
    hoverActivationTimer.current = undefined;
  };
  const hoverOwnerProps = {
    "data-hover-armed": pointerHoverArmed || undefined,
    "data-hover-quick": hoverSequenceActive || undefined,
    onPointerDown: () => {
      clearHoverActivation();
      setPointerHoverArmed(false);
      onHoverSequenceReset();
    },
    onPointerLeave: clearHoverActivation,
    onPointerMove: () => {
      setPointerHoverArmed(true);
      if (hoverSequenceActive || hoverActivationTimer.current) return;
      hoverActivationTimer.current = setTimeout(() => {
        hoverActivationTimer.current = undefined;
        onHoverSequenceActivate();
      }, 600);
    },
  };
  const optionInfo = control.kind === "config" ? {
    description: control.option.description,
    label: control.option.label.trim() || controlLabel(control),
  } : undefined;
  const mutationTarget = control.kind === "config"
    && pendingChange?.option_id === control.option.id;
  const mutationSibling = control.kind === "config" && pendingChange && !mutationTarget;
  if (control.kind === "config" && control.option.kind === "boolean") {
    return (
      <div
        className={`composer-option-anchor composer-config-control-anchor${mutationTarget ? " is-mutation-target" : mutationSibling ? " is-mutation-locked" : ""}`}
        {...hoverOwnerProps}
      >
        <BooleanConfigControl
          compact
          describedBy={infoId}
          disabled={configLocked}
          lockedTitle={mutationTarget
            ? "Changing Agent option"
            : mutationSibling ? "Wait for the current option to finish changing" : undefined}
          onToggle={() => onSelectConfigOption?.(
            control.option.id,
            { type: "boolean", value: !displayedBooleanValue(control.option, pendingChange) },
          )}
          option={control.option}
          pendingValue={pendingBooleanValue(control.option, pendingChange)}
        />
        <OptionInfoTooltip
          description={control.option.description}
          hidden={openMenu !== undefined || pendingChange !== undefined}
          id={infoId}
          label={control.option.label.trim() || controlLabel(control)}
        />
        {mutationTarget && configChangeLabel ? (
          <span aria-live="polite" className="composer-option-change-status" role="status">
            {configChangeLabel}
          </span>
        ) : null}
      </div>
    );
  }
  const menu = menuForControl(control);
  const locked = control.kind === "config" ? configLocked : controlsLocked;
  const pending = control.kind === "config" && pendingChange?.option_id === control.option.id;
  return (
    <div
      className={`composer-option-anchor ${control.kind === "config" ? `composer-config-control-anchor${mutationTarget ? " is-mutation-target" : mutationSibling ? " is-mutation-locked" : ""}` : "composer-isolation-control-anchor"}`}
      {...hoverOwnerProps}
    >
      {menu && menuOption.kind === "select" ? (
        <PopupMenu
          className="composer-popover composer-options-popup composer-desktop-popup composer-option-menu-popup"
          motion="pop"
          label={controlLabel(control)}
          onOpenChange={(nextOpen) => {
            if ((openMenu === menu) !== nextOpen) toggleMenu(menu);
          }}
          open={openMenu === menu}
          placement="top-start"
          trigger={(popupTrigger) => (
            <Selector
              className={control.kind === "config" ? "composer-config-control" : "composer-isolation-control"}
              describedBy={optionInfo ? infoId : undefined}
              disabled={locked}
              icon={control.kind === "config" ? undefined : controlIcon(control)}
              label={controlDirectLabel(control, pending ? pendingChange?.requested_value : undefined, selection)}
              locked={locked}
              lockedTitle={pending
                ? "Changing Agent option"
                : mutationSibling ? "Wait for the current option to finish changing" : undefined}
              menuOpen={openMenu === menu}
              pending={pending}
              popupTrigger={popupTrigger}
            />
          )}
        >
          <ComposerOptionMenu onDone={() => selectAndClose(() => undefined)} option={menuOption} />
        </PopupMenu>
      ) : null}
      {optionInfo ? (
        <OptionInfoTooltip
          description={optionInfo.description}
          hidden={openMenu !== undefined || pendingChange !== undefined}
          id={infoId}
          label={optionInfo.label}
        />
      ) : null}
      {mutationTarget && configChangeLabel ? (
        <span aria-live="polite" className="composer-option-change-status" role="status">
          {configChangeLabel}
        </span>
      ) : null}
    </div>
  );
}

function MeasurementSurface({
  configLocked,
  controls,
  controlsLocked,
  measurementSurfaceRef,
  pendingChange,
  selection,
  setOptionMeasureRef,
  setOverflowMeasureRef,
}: {
  configLocked: boolean;
  controls: RunControl[];
  controlsLocked: boolean;
  measurementSurfaceRef: React.RefObject<HTMLDivElement | null>;
  pendingChange?: NonNullable<ConfigOptionsCatalog["pending_change"]>;
  selection: ComposerSelection;
  setOptionMeasureRef: (index: number, node: HTMLDivElement | null) => void;
  setOverflowMeasureRef: (hiddenCount: number, node: HTMLDivElement | null) => void;
}) {
  return (
    <div aria-hidden="true" className="composer-options-measurement" inert ref={measurementSurfaceRef}>
      {controls.map((control, index) => {
        const pending = control.kind === "config" && pendingChange?.option_id === control.option.id;
        const locked = control.kind === "config" ? configLocked : controlsLocked;
        return (
          <div className={`composer-option-anchor ${control.kind === "config" ? "composer-config-control-anchor" : ""}`} key={controlKey(control)} ref={(node) => setOptionMeasureRef(index, node)}>
            {control.kind === "config" && control.option.kind === "boolean" ? (
              <BooleanConfigControl
                compact
                disabled={locked}
                onToggle={() => {}}
                option={control.option}
                pendingValue={pendingBooleanValue(control.option, pendingChange)}
              />
            ) : (
              <Selector
                disabled={locked}
                icon={control.kind === "config" ? undefined : controlIcon(control)}
                label={controlDirectLabel(control, pending ? pendingChange?.requested_value : undefined, selection)}
                locked={locked}
                menuOpen={false}
                onClick={() => {}}
                pending={pending}
              />
            )}
          </div>
        );
      })}
      {controls.map((_, index) => {
        const hiddenCount = index + 1;
        return (
          <div className="composer-option-anchor" key={hiddenCount} ref={(node) => setOverflowMeasureRef(hiddenCount, node)}>
            <Selector
              disabled={false}
              icon={<SlidersHorizontal size={12} />}
              label={overflowTriggerLabel(controls, hiddenCount)}
              locked={false}
              menuOpen={false}
              onClick={() => {}}
            />
          </div>
        );
      })}
    </div>
  );
}

/** One control as the phone panel and the computer's option menus draw it. */
function panelOption(control: RunControl, context: {
  configLocked: boolean;
  controlsLocked: boolean;
  onSelectConfigOption?: (configId: string, value: ConfigOptionCurrentValue) => void;
  onSelectIsolation?: (isolation: IsolationKind) => void;
  pendingChange?: ConfigOptionsCatalog["pending_change"];
  selection: ComposerSelection;
}): PanelOption {
  const { configLocked, controlsLocked, onSelectConfigOption, onSelectIsolation, pendingChange, selection } = context;
  if (control.kind === "isolation") {
    return {
      key: "isolation", kind: "select", label: "Isolation", disabled: controlsLocked, current: selection.isolation,
      values: isolationOptions.map((option) => ({ id: option.id, label: option.label, description: option.description })),
      choose: (id) => onSelectIsolation?.(id as IsolationKind),
    };
  }
  const option = control.option;
  const requested = pendingChange?.option_id === option.id ? pendingChange.requested_value : undefined;
  if (option.kind === "boolean") {
    return {
      key: option.id, kind: "boolean", label: controlLabel(control), description: option.description, disabled: configLocked,
      current: option.current_value.type === "boolean" ? option.current_value.value : false,
      pending: requested?.type === "boolean" ? requested.value : undefined,
      toggle: () => onSelectConfigOption?.(option.id, { type: "boolean", value: !displayedBooleanValue(option, pendingChange) }),
    };
  }
  return {
    key: option.id, kind: "select", label: controlLabel(control), description: option.description, disabled: configLocked,
    current: currentId(option), pending: requested?.type === "id" ? requested.value : undefined,
    values: option.values.map((value) => ({
      id: value.id, label: normalizedConfigValueLabel(value.label) ?? value.id, description: value.description, group: value.group_label,
    })),
    choose: (id) => onSelectConfigOption?.(option.id, { type: "id", value: id }),
  } satisfies SelectOption;
}

function menuForControl(control: RunControl): ComposerRunMenu | undefined {
  if (control.kind === "config" && control.option.kind === "boolean") return undefined;
  return control.kind === "config" ? `config:${control.option.id}` : "isolation";
}

function controlKey(control: RunControl) {
  return control.kind === "config" ? `config:${control.option.id}` : "isolation";
}

function controlLabel(control: RunControl) {
  return control.kind === "config" ? runOptionLabel(control.option) : "Isolation";
}

function controlDirectLabel(control: RunControl, displayedValue: ConfigOptionCurrentValue | undefined, selection: ComposerSelection) {
  return control.kind === "config"
    ? displayedValue && (displayedValue.type !== control.option.current_value.type || displayedValue.value !== control.option.current_value.value)
      ? `${configOptionLabel(control.option)} → ${configOptionLabel(control.option, displayedValue)}`
      : configOptionLabel(control.option)
    : isolationLabel(selection.isolation);
}

/**
 * Names the grouped trigger. Beside direct controls it counts the rest. With every control grouped
 * it states the values in use instead, the model and then the reasoning level, because a count
 * tells the user nothing about the next message; a catalog without a model keeps the count. It
 * reads confirmed values only: a pending change shows as busy on the trigger and in its row.
 */
function overflowTriggerLabel(controls: RunControl[], hiddenCount: number) {
  if (hiddenCount < controls.length) return `More · ${hiddenCount}`;
  const model = selectedValueLabel(controls, "model");
  if (!model) return `Options · ${hiddenCount}`;
  const reasoning = selectedValueLabel(controls, "thought_level");
  return reasoning ? `${model} · ${reasoning}` : model;
}

/**
 * The phone chip's words: the model, then the reasoning level when the Agent has one. Without a
 * model there are none and the chip counts the options. Confirmed values only; a pending one rolls
 * in when the Agent confirms it.
 */
function phoneChipParts(controls: RunControl[]) {
  const selects = controls.flatMap((control) => control.kind === "config" && control.option.kind === "select" ? [control.option] : []);
  const preferred = [
    selects.find((option) => option.category === "model"),
    selects.find((option) => option.category === "thought_level"),
  ].filter((option): option is ConfigOption => option !== undefined);
  // The spec's naming rule: the model, then the reasoning level; without a model the chip counts (`Options · N`).
  const chosen = preferred[0]?.category === "model" ? preferred : [];
  return chosen.map((option) => ({ key: option.id, text: configOptionLabel(option) }));
}

function selectedValueLabel(controls: RunControl[], category: ConfigOption["category"]) {
  const control = controls.find((candidate) =>
    candidate.kind === "config" && candidate.option.category === category && candidate.option.kind !== "boolean");
  return control?.kind === "config" ? configOptionLabel(control.option) : undefined;
}

function controlIcon(control: RunControl, size = 12) {
  return control.kind === "config" ? configIcon(control.option, size) : <Shield size={size} />;
}

function controlMeasurementKey(
  control: RunControl,
  pendingChange: ConfigOptionsCatalog["pending_change"],
  selection: ComposerSelection,
) {
  return `${controlKey(control)}:${controlDirectLabel(
    control,
    control.kind === "config" && pendingChange?.option_id === control.option.id
      ? pendingChange.requested_value
      : undefined,
    selection,
  )}`;
}

function isolationLabel(isolation: IsolationKind) {
  return isolationOptions.find((option) => option.id === isolation)?.label ?? isolation;
}

function configOptionLabel(option: ConfigOption, displayedValue = option.current_value) {
  if (displayedValue.type === "boolean") return option.label;
  const selected = option.values.find((value) => value.id === displayedValue.value);
  return normalizedConfigValueLabel(selected?.label) ?? humanizeConfigValue(displayedValue.value) ?? option.label;
}

function currentId(option: ConfigOption) {
  return option.current_value.type === "id" ? option.current_value.value : undefined;
}

function pendingBooleanValue(
  option: ConfigOption,
  pendingChange: ConfigOptionsCatalog["pending_change"],
) {
  if (pendingChange?.option_id !== option.id || pendingChange.requested_value.type !== "boolean") {
    return undefined;
  }
  return pendingChange.requested_value.value;
}

function displayedBooleanValue(
  option: ConfigOption,
  pendingChange: ConfigOptionsCatalog["pending_change"],
) {
  return pendingBooleanValue(option, pendingChange)
    ?? (option.current_value.type === "boolean" ? option.current_value.value : false);
}

function BooleanConfigControl({
  compact,
  describedBy,
  disabled,
  lockedTitle,
  onToggle,
  option,
  pendingValue,
}: {
  compact: boolean;
  describedBy?: string;
  disabled: boolean;
  lockedTitle?: string;
  onToggle: () => void;
  option: ConfigOption;
  pendingValue?: boolean;
}) {
  const displayedValue = option.current_value.type === "boolean" ? option.current_value.value : false;
  const valueLabel = `${displayedValue ? "On" : "Off"}${pendingValue !== undefined ? ` → ${pendingValue ? "On" : "Off"}` : ""}`;
  const pending = pendingValue !== undefined;
  return (
    <button
      aria-busy={pending || undefined}
      aria-checked={displayedValue}
      aria-describedby={describedBy}
      aria-label={`${option.label}: ${valueLabel}${pending ? ", updating Agent option" : ""}`}
      className={`${compact ? "composer-boolean-control" : "composer-overflow-boolean-control"}${pending ? " pending" : ""}`}
      disabled={disabled}
      title={lockedTitle}
      onClick={onToggle}
      role="switch"
      type="button"
    >
      {compact ? (
        <span className="composer-boolean-control-content">
          <span className="composer-boolean-label">{option.label}{pending ? `: ${valueLabel}` : ""}</span>
          <span aria-hidden="true" className={`composer-boolean-indicator${displayedValue ? " checked" : ""}`} />
        </span>
      ) : (
        <>
          <span className="composer-boolean-copy">
            <span className="composer-boolean-heading">
              <strong>{option.label}{pending ? `: ${valueLabel}` : ""}</strong>
              <span aria-hidden="true" className={`composer-boolean-indicator${displayedValue ? " checked" : ""}`} />
            </span>
            {option.description ? <small>{option.description}</small> : null}
          </span>
        </>
      )}
    </button>
  );
}

function OptionInfoTooltip({
  description,
  hidden = false,
  id,
  label,
}: {
  description?: string;
  hidden?: boolean;
  id: string;
  label: string;
}) {
  return (
    <div aria-hidden={hidden || undefined} className={`composer-option-info${hidden ? " hidden" : ""}`} id={id} role="tooltip">
      <strong>{label}</strong>
      {description ? <small>{description}</small> : null}
    </div>
  );
}

function runOptionLabel(option: ConfigOption) {
  if (option.category === "model") return "Model";
  if (option.category === "thought_level") return "Reasoning";
  return option.label.trim() || humanizeConfigValue(option.id) || "Option";
}

function normalizedConfigValueLabel(label: string | undefined) {
  if (!label?.trim()) return undefined;
  const trimmed = label.trim();
  return trimmed === trimmed.toLowerCase() ? humanizeConfigValue(trimmed) ?? trimmed : trimmed;
}

function humanizeConfigValue(value: string | undefined) {
  if (!value?.trim()) return undefined;
  const trimmed = value.trim();
  const modelMatch = /^(gpt|o|claude|gemini|llama|mistral|qwen|deepseek)([-_].+)$/i.exec(trimmed);
  if (modelMatch) return `${modelPrefixLabel(modelMatch[1])}${modelMatch[2].replaceAll("_", "-")}`;
  return trimmed
    .split(/[_-]/)
    .filter(Boolean)
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join(" ");
}

function modelPrefixLabel(prefix: string) {
  return prefix.length <= 3 ? prefix.toUpperCase() : prefix.charAt(0).toUpperCase() + prefix.slice(1);
}

function configIcon(option: ConfigOption, size = 12) {
  if (option.category === "model") return <Cpu size={size} />;
  if (option.category === "thought_level") return <Brain size={size} />;
  if (option.category === "mode") return <Code2 size={size} />;
  return <SlidersHorizontal size={size} />;
}
