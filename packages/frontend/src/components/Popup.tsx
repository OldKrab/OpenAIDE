import {
  FloatingFocusManager,
  FloatingOverlay,
  FloatingPortal,
  autoUpdate,
  flip,
  offset,
  shift,
  size,
  useClick,
  useDismiss,
  useFloating,
  useInteractions,
  useRole,
  useTransitionStyles,
  type Placement,
  type UseTransitionStylesProps,
} from "@floating-ui/react";
import {
  useEffect,
  useId,
  useLayoutEffect,
  useState,
  type ButtonHTMLAttributes,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEventHandler,
  type ReactNode,
  type RefCallback,
  type RefObject,
} from "react";
import { useBackNavigation } from "./useBackNavigation";

export type PopupMotion = "pop" | "shrink-out";

export type PopupTriggerProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  "data-oa-popup-trigger"?: true;
  ref: RefCallback<HTMLElement>;
};

type AnchoredPopupProps = {
  anchorRef?: RefObject<HTMLElement | null>;
  children: ReactNode;
  className?: string;
  label: string;
  /** Set while the surface shows an inner view: the platform Back action returns from it instead of closing. */
  onBack?: () => void;
  onOpenChange: (open: boolean) => void;
  open: boolean;
  placement?: Placement;
  /**
   * `pop` is the shared motion of the desktop menus and Composer popups: the surface grows out
   * of the corner touching its opener (`.oa-popup-pop` in CSS, which reads `data-placement`) and
   * leaves the same way, shrinking back toward it while it fades, a little faster than it came.
   * `shrink-out` is only that exit, without the translation, for a surface whose own CSS sets its
   * opening and transform origin (the phone Composer's send options). Without either the surface
   * fades in and out almost at once.
   */
  motion?: PopupMotion;
  trigger: (props: PopupTriggerProps) => ReactNode;
};

/** Keeps top/bottom popups on their chosen side of the trigger. */
export function anchoredPopupMaxHeight({
  availableHeight,
  placement,
  referenceBottom,
  referenceTop,
  viewportHeight,
}: {
  availableHeight: number;
  placement: Placement;
  referenceBottom: number;
  referenceTop: number;
  viewportHeight: number;
}) {
  const viewportPadding = 8;
  const triggerGap = 4;
  const side = placement.split("-")[0];
  const sideHeight = side === "top"
    ? referenceTop - viewportPadding - triggerGap
    : side === "bottom"
      ? viewportHeight - referenceBottom - viewportPadding - triggerGap
      : availableHeight;
  return Math.max(0, Math.min(availableHeight, sideHeight));
}

/** Anchored action surface with one owner for placement, dismissal, and focus return. */
export function PopupMenu({
  ...props
}: AnchoredPopupProps) {
  useBackNavigation(props.open, () => (props.onBack ? props.onBack() : props.onOpenChange(false)));
  const browser = typeof document !== "undefined"
    && Boolean(document.body)
    && typeof Element !== "undefined";
  return browser
    ? <BrowserAnchoredPopup {...props} surfaceRole="menu" />
    : <FallbackAnchoredPopup {...props} surfaceRole="menu" />;
}

/** Anchored composite surface for forms or controls that cannot use menu semantics. */
export function PopupPanel({ ...props }: AnchoredPopupProps) {
  useBackNavigation(props.open, () => (props.onBack ? props.onBack() : props.onOpenChange(false)));
  const browser = typeof document !== "undefined"
    && Boolean(document.body)
    && typeof Element !== "undefined";
  return browser
    ? <BrowserAnchoredPopup {...props} surfaceRole="dialog" />
    : <FallbackAnchoredPopup {...props} surfaceRole="dialog" />;
}

type EditorListboxProps = {
  /** The box the list opens beside, usually the whole Composer; the list renders inside it. */
  anchorRef: RefObject<HTMLElement | null>;
  children: ReactNode;
  className?: string;
  id: string;
  label: string;
};

/**
 * Completion listbox whose editor keeps DOM focus and owns selection state.
 *
 * It opens above its anchor unless it fits only below (or, fitting on neither side, has more room
 * below), and caps its height at the room on its side. On a phone that room ends at the page
 * header and at the keyboard, which shrinks the page when it opens.
 */
export function EditorListbox(props: EditorListboxProps) {
  const browser = typeof document !== "undefined"
    && Boolean(document.body)
    && typeof Element !== "undefined";
  if (browser) return <BrowserEditorListbox {...props} />;
  return (
    <div aria-label={props.label} className={editorListboxClassName(props.className)} id={props.id} role="listbox">
      {props.children}
    </div>
  );
}

type EditorListboxSide = "bottom-start" | "top-start";

/**
 * The gap between the list and its anchor's outer edge, as the Composer's CSS places it
 * (6 px from inside its 1 px border). Floating UI needs it to measure the room on each side.
 */
const EDITOR_LISTBOX_GAP = 5;

/**
 * Floating UI only chooses the side and measures the room there; CSS pins the list's edge to the
 * anchor on that side (`data-placement`). So when typing changes the number of results, the list
 * grows and shrinks away from the anchor in the same frame, with no frame at a stale position.
 */
function BrowserEditorListbox({ anchorRef, children, className, id, label }: EditorListboxProps) {
  // The side the list opened on stays preferred while it is open, so a list that shrinks as you
  // type does not jump across the anchor; it changes side only when it no longer fits.
  const [side, setSide] = useState<EditorListboxSide>("top-start");
  const { placement, refs } = useFloating({
    middleware: [
      offset(EDITOR_LISTBOX_GAP),
      // When neither side has room for the whole list, the default best-fit takes the side with more.
      flip({
        crossAxis: false,
        fallbackPlacements: [side === "top-start" ? "bottom-start" : "top-start"],
        padding: 8,
      }),
      size({
        padding: 8,
        apply({ availableHeight, elements }) {
          // Whole pixels leave a little spare room: a list capped to fractional room can measure
          // a hair too tall on the next pass, and flip would move it across for nothing.
          elements.floating.style.setProperty("--oa-popup-available-height", `${Math.max(0, Math.floor(availableHeight))}px`);
        },
      }),
    ],
    placement: side,
    // No portal and no fixed position: a list inside its anchor's scrolling ancestors measures
    // the room inside them, below the page header, instead of in the whole window.
    strategy: "absolute",
    whileElementsMounted: autoUpdate,
  });
  useLayoutEffect(() => {
    if (placement === "top-start" || placement === "bottom-start") setSide(placement);
  }, [placement]);
  useLayoutEffect(() => {
    refs.setReference(anchorRef.current);
    return () => refs.setReference(null);
  }, [anchorRef, refs]);
  return (
    <div
      aria-label={label}
      className={editorListboxClassName(className)}
      data-placement={placement}
      id={id}
      ref={refs.setFloating}
      role="listbox"
    >
      {children}
    </div>
  );
}

function editorListboxClassName(className: string | undefined) {
  return ["oa-popup-surface", "oa-popup-listbox", className].filter(Boolean).join(" ");
}

type HoverSurfaceProps = {
  anchor: HTMLElement;
  children: ReactNode;
  className?: string;
  containerRef?: RefObject<HTMLDivElement | null>;
  dataKind?: string;
  label?: string;
  onPointerEnter?: () => void;
  onPointerLeave?: PointerEventHandler<HTMLDivElement>;
  placement?: Placement;
  semanticRole: "dialog" | "tooltip";
  sideOffset?: number;
};

/** Portal-positioned hover surface; its caller owns hover intent and content state. */
export function PopupHoverSurface(props: HoverSurfaceProps) {
  const browser = typeof document !== "undefined"
    && Boolean(document.body)
    && typeof Element !== "undefined";
  if (!browser) {
    return (
      <div
        aria-label={props.label}
        className={["oa-popup-surface", "oa-popup-hover", props.className].filter(Boolean).join(" ")}
        data-reference-kind={props.dataKind}
        onPointerEnter={props.onPointerEnter}
        onPointerLeave={props.onPointerLeave}
        ref={props.containerRef}
        role={props.semanticRole}
      >
        {props.children}
      </div>
    );
  }
  return <BrowserHoverSurface {...props} />;
}

/** Modal layer with shared focus trapping, scroll locking, and top-layer dismissal. */
export function PopupDialog({
  backdropClassName,
  children,
  className,
  label,
  onOpenChange,
  open,
}: {
  backdropClassName?: string;
  children: ReactNode;
  className?: string;
  label: string;
  onOpenChange: (open: boolean) => void;
  open: boolean;
}) {
  useBackNavigation(open, () => onOpenChange(false));
  const browser = typeof document !== "undefined"
    && Boolean(document.body)
    && typeof Element !== "undefined";
  if (!open) return null;
  if (!browser) {
    return (
      <div className={["oa-popup-backdrop", backdropClassName].filter(Boolean).join(" ")}>
        <div aria-label={label} aria-modal="true" className={className} role="dialog">{children}</div>
      </div>
    );
  }
  return (
    <BrowserPopupDialog
      backdropClassName={backdropClassName}
      className={className}
      label={label}
      onOpenChange={onOpenChange}
    >
      {children}
    </BrowserPopupDialog>
  );
}

function BrowserPopupDialog({
  backdropClassName,
  children,
  className,
  label,
  onOpenChange,
}: {
  backdropClassName?: string;
  children: ReactNode;
  className?: string;
  label: string;
  onOpenChange: (open: boolean) => void;
}) {
  const { context, refs } = useFloating({ onOpenChange, open: true });
  const dismiss = useDismiss(context, {
    outsidePress: (event) => {
      const target = event.target;
      return !(target instanceof Element && target.closest("[data-oa-popup-trigger]"));
    },
    outsidePressEvent: "pointerdown",
  });
  const role = useRole(context, { role: "dialog" });
  const { getFloatingProps } = useInteractions([dismiss, role]);
  return (
    <FloatingPortal id="openaide-popup-layer">
      <FloatingOverlay className={["oa-popup-backdrop", backdropClassName].filter(Boolean).join(" ")} lockScroll>
        <FloatingFocusManager context={context} modal returnFocus>
          <div
            {...getFloatingProps({
              "aria-label": label,
              "aria-modal": true,
              className: ["oa-popup-dialog", className].filter(Boolean).join(" "),
              ref: refs.setFloating,
            })}
          >
            {children}
          </div>
        </FloatingFocusManager>
      </FloatingOverlay>
    </FloatingPortal>
  );
}

function BrowserHoverSurface({
  anchor,
  children,
  className,
  containerRef,
  dataKind,
  label,
  onPointerEnter,
  onPointerLeave,
  placement = "right-start",
  semanticRole,
  sideOffset = 8,
}: HoverSurfaceProps) {
  const { floatingStyles, refs } = useFloating({
    middleware: [
      offset(sideOffset),
      flip({ padding: 8 }),
      shift({ padding: 8 }),
      size({
        padding: 8,
        apply({ availableHeight, elements }) {
          // Short editor panes keep the surface reachable instead of clipping it.
          elements.floating.style.maxHeight = `${Math.max(80, availableHeight)}px`;
        },
      }),
    ],
    placement,
    strategy: "fixed",
    whileElementsMounted: autoUpdate,
  });
  useLayoutEffect(() => {
    refs.setReference(anchor);
    return () => refs.setReference(null);
  }, [anchor, refs]);
  return (
    <FloatingPortal id="openaide-popup-layer">
      <div
        aria-label={label}
        className={["oa-popup-surface", "oa-popup-hover", className].filter(Boolean).join(" ")}
        data-reference-kind={dataKind}
        onPointerEnter={onPointerEnter}
        onPointerLeave={onPointerLeave}
        ref={(node) => {
          refs.setFloating(node);
          if (containerRef) containerRef.current = node;
        }}
        role={semanticRole}
        style={floatingStyles}
      >
        {children}
      </div>
    </FloatingPortal>
  );
}

/** Longest wait for the click that follows a dismissing touch before giving up on it. */
const TOUCH_DISMISS_CLICK_WINDOW_MS = 800;

/**
 * A touch outside an open menu only closes it, as Android's own popups do: the click
 * that the same tap fires afterwards is swallowed so it does not also open the row
 * or press the button underneath. Mouse and pen presses keep their ordinary meaning.
 */
export function swallowTouchDismissClick(event: Event) {
  if (!(event instanceof PointerEvent) || event.pointerType !== "touch") return;
  const owner = (event.target instanceof Node ? event.target.ownerDocument : null) ?? document;
  const view = owner.defaultView ?? window;
  const swallow = (click: Event) => {
    click.preventDefault();
    click.stopPropagation();
    stop();
  };
  const stop = () => {
    view.clearTimeout(timeout);
    owner.removeEventListener("click", swallow, true);
  };
  owner.addEventListener("click", swallow, true);
  // A tap that becomes a scroll fires no click; release the guard so a later tap works.
  const timeout = view.setTimeout(stop, TOUCH_DISMISS_CLICK_WINDOW_MS);
}

function BrowserAnchoredPopup({
  anchorRef,
  children,
  className,
  label,
  motion,
  onOpenChange,
  open,
  placement = "bottom-end",
  surfaceRole,
  trigger,
}: AnchoredPopupProps & { surfaceRole: "dialog" | "menu" }) {
  const floatingId = useId();
  const { context, floatingStyles, placement: resolvedPlacement, refs } = useFloating({
    middleware: [
      offset(4),
      // Preserve the trigger's alignment while changing sides; shift only the
      // distance required to keep a wider detail panel inside the viewport.
      flip({ flipAlignment: false, padding: 8 }),
      shift({ crossAxis: true, padding: 8 }),
      size({
        padding: 8,
        apply({ availableHeight, elements, placement: resolvedPlacement, rects }) {
          elements.floating.style.setProperty("--oa-popup-available-height", `${anchoredPopupMaxHeight({
            availableHeight,
            placement: resolvedPlacement,
            referenceBottom: rects.reference.y + rects.reference.height,
            referenceTop: rects.reference.y,
            viewportHeight: window.innerHeight,
          })}px`);
        },
      }),
    ],
    onOpenChange,
    open,
    placement,
    strategy: "fixed",
    whileElementsMounted: autoUpdate,
  });
  // Only a caller-supplied anchor becomes the position reference. Floating UI
  // freezes a position reference, so pinning the trigger here would leave the
  // popup measuring a detached node when the trigger element is replaced.
  useLayoutEffect(() => {
    if (anchorRef) refs.setPositionReference(anchorRef.current);
  }, [anchorRef, open, refs]);
  const click = useClick(context);
  const dismiss = useDismiss(context, {
    outsidePress: (event) => {
      // Floating UI asks before it checks the target, so a press on this popup's own trigger
      // arrives here too. Leave it alone: its click must reach the trigger, which then closes
      // the popup. Swallowing it left the popup open on every second tap of its button.
      const trigger = refs.domReference.current;
      if (trigger && event.target instanceof Node && trigger.contains(event.target)) return false;
      swallowTouchDismissClick(event);
      return true;
    },
    outsidePressEvent: "pointerdown",
  });
  const role = useRole(context, { role: surfaceRole });
  const { getFloatingProps, getReferenceProps } = useInteractions([click, dismiss, role]);
  const transition = useTransitionStyles(context, popupTransition(motion, prefersReducedMotion()));
  const referenceProps = {
    ...getReferenceProps({
    "aria-controls": open ? floatingId : undefined,
    "aria-expanded": open,
    }),
    "data-oa-popup-trigger": true as const,
  } as ButtonHTMLAttributes<HTMLButtonElement> & { "data-oa-popup-trigger": true };
  const surface = (
    <div
      {...getFloatingProps({
        "aria-label": label,
        className: surfaceClassName(surfaceRole, className, motion),
        id: floatingId,
        ref: refs.setFloating,
        style: { ...floatingStyles, ...transition.styles },
      })}
      aria-labelledby={undefined}
      // The side Floating UI settled on after flipping, so CSS can grow the surface out of its opener.
      data-placement={resolvedPlacement}
      onKeyDown={surfaceRole === "menu" ? moveMenuFocus : undefined}
    >
      {children}
    </div>
  );
  return (
    <>
      {trigger({
        ...referenceProps,
        ref: refs.setReference as RefCallback<HTMLElement>,
      })}
      {transition.isMounted ? (
        <FloatingPortal id="openaide-popup-layer">
          <FloatingFocusManager context={context} modal={false}>
            {surface}
          </FloatingFocusManager>
        </FloatingPortal>
      ) : null}
    </>
  );
}

function FallbackAnchoredPopup({
  children,
  className,
  label,
  motion,
  onOpenChange,
  open,
  surfaceRole,
  trigger,
}: AnchoredPopupProps & { surfaceRole: "dialog" | "menu" }) {
  const floatingId = useId();
  useEffect(() => {
    if (!open || typeof document === "undefined") return;
    const onPointerDown = (event: globalThis.PointerEvent) => {
      const target = event.target as { closest?: (selector: string) => Element | null } | null;
      if (target?.closest?.(
        ".oa-popup-surface, .composer-menu-anchor, .composer-option-anchor, .new-task-context-anchor",
      )) return;
      onOpenChange(false);
    };
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") onOpenChange(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [onOpenChange, open]);
  return (
    <>
      {trigger({
        "aria-controls": open ? floatingId : undefined,
        "aria-expanded": open,
        "aria-haspopup": surfaceRole,
        "data-oa-popup-trigger": true,
        onClick: () => onOpenChange(!open),
        ref: () => undefined,
      })}
      {open ? (
        <div
          aria-label={label}
          className={surfaceClassName(surfaceRole, className, motion)}
          id={floatingId}
          role={surfaceRole}
        >
          {children}
        </div>
      ) : null}
    </>
  );
}

function moveMenuFocus(event: ReactKeyboardEvent<HTMLDivElement>) {
  if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
  const items = Array.from(
    event.currentTarget.querySelectorAll<HTMLElement>(
      '[role^="menuitem"]:not([disabled]):not([aria-disabled="true"])',
    ),
  );
  if (!items.length) return;
  event.preventDefault();
  event.stopPropagation();
  const currentIndex = items.indexOf(document.activeElement as HTMLElement);
  if (event.key === "Home") {
    items[0].focus();
    return;
  }
  if (event.key === "End") {
    items[items.length - 1].focus();
    return;
  }
  const direction = event.key === "ArrowDown" ? 1 : -1;
  const fallbackIndex = direction === 1 ? -1 : 0;
  items[(currentIndex === -1 ? fallbackIndex : currentIndex + direction + items.length) % items.length].focus();
}

/** Shorter than the 160 ms pop opening: a closing surface should not hold up what comes next. */
const SHRINK_CLOSE_MS = 130;
/** Reduced motion fades a pop surface out as long as popup.css fades it in. */
const POP_REDUCED_CLOSE_MS = 120;
const QUICK_FADE_MS = 45;

/** Inline enter and exit styles; the pop opening itself is the CSS animation `oa-popup-pop`. */
function popupTransition(motion: PopupMotion | undefined, reducedMotion: boolean): UseTransitionStylesProps {
  const fade = { initial: { opacity: 0 }, open: { opacity: 1 } };
  if (motion === "pop") {
    return reducedMotion
      ? { ...fade, close: { opacity: 0 }, duration: { close: POP_REDUCED_CLOSE_MS, open: QUICK_FADE_MS } }
      : {
        ...fade,
        // The pop opening reversed: back toward the opener along `--oa-popup-pop-y`. A plain
        // ease-out keeps the fade visible; the opening's steeper curve hid it within ~40 ms.
        close: { opacity: 0, scale: "0.96", translate: "0 var(--oa-popup-pop-y)" },
        common: { transitionTimingFunction: "ease-out" },
        duration: { close: SHRINK_CLOSE_MS, open: QUICK_FADE_MS },
      };
  }
  if (motion === "shrink-out") {
    return {
      ...fade,
      close: reducedMotion ? { opacity: 0 } : { opacity: 0, scale: "0.96" },
      duration: { close: SHRINK_CLOSE_MS, open: QUICK_FADE_MS },
    };
  }
  return { ...fade, close: { opacity: 0 }, duration: { close: QUICK_FADE_MS, open: QUICK_FADE_MS } };
}

function surfaceClassName(surfaceRole: "dialog" | "menu", className: string | undefined, motion: PopupMotion | undefined) {
  return [
    "oa-popup-surface",
    surfaceRole === "menu" ? "oa-popup-menu" : "oa-popup-panel",
    motion === "pop" ? "oa-popup-pop" : undefined,
    className,
  ].filter(Boolean).join(" ");
}

function prefersReducedMotion() {
  return typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true;
}
