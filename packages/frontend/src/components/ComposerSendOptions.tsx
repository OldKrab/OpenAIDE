import { ChevronLeft, Clock, ListPlus, Square } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { IconButton } from "./ComposerPrimitives";
import { ScheduleForm } from "./ComposerSchedule";
import { PopupPanel } from "./Popup";
import { reducedMotion, slideHeight } from "./composerMotion";
import { usePhone } from "./usePhone";

/** Add to queue's keyboard shortcut (`shouldQueueComposerKey`), in the platform's words. */
export const QUEUE_KEYS = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform ?? "") ? "⇧⌘↩" : "Ctrl+Shift+Enter";

/** Names both choices, so the queue icon on the button is not mistaken for one tap that queues. */
const MENU_LABEL = "Add to queue or send later";
const MENU_LABEL_WITH_STOP = "Add to queue, send later or stop";

/**
 * How long Stop ignores presses after the list opens: a double click on the button, or a tap that
 * lands twice, must not stop the Agent. Same guard as the phone's Stop circle.
 */
const STOP_GUARD_MS = 400;

/**
 * How the button is drawn. `phone`: a circle beside Send that grows in with the draft. `dot`: on a
 * computer, a small grey clock set into Send's top-right edge (composer-desktop-send.css); it never
 * holds Stop, because a computer keeps Stop as its own button for the whole run.
 */
export type SendOptionsLook = "phone" | "dot";

/**
 * The ways to send other than now (Add to queue, Send later) wait behind one button, so the row
 * keeps the same pieces whether the Agent works or not and a draft written during a run never
 * squeezes the options label. Send itself is unchanged: it steers a working Agent and starts a turn
 * on an idle one. With only Send later available the button opens the form directly, because a
 * list of one choice is a wasted tap. The mode is taken when the panel opens and kept until it
 * closes, so a turn starting or ending never swaps the form away.
 *
 * On a phone the button is a circle beside Send that wears Add to queue's icon while the Agent
 * works (the choice people look for then) and a clock otherwise. With a draft written during a run
 * the big circle is Send (it steers), so Stop lives here too, reachable without deleting the draft;
 * stopping keeps the draft in the editor. Stop is kept out of the way of the sends: the last row,
 * set apart by a rule and in the danger colour, never the row that takes focus when the list opens,
 * and deaf for STOP_GUARD_MS. On a computer the button is the dot on Send (`look="dot"`).
 *
 * Movement: the button grows in with the draft and shrinks away when the draft is gone
 * (`leaving`), so its neighbours slide instead of jumping. Going from the list to the form, the
 * panel's height travels to the form's and the form comes in from the side it lies on; Back brings
 * the list in from the other side.
 */
export function ComposerSendOptions({ canQueue, leaving = false, look = "phone", onAddToQueue, onSchedule, onStop, stopLabel = "Stop task" }: {
  canQueue: boolean;
  leaving?: boolean;
  look?: SendOptionsLook;
  onAddToQueue?: () => void;
  onSchedule?: (notBefore: string) => void;
  onStop?: () => void;
  stopLabel?: string;
}) {
  const phone = usePhone();
  const [open, setOpen] = useState(false);
  const [later, setLater] = useState(false);
  const [openedOnlyLater, setOpenedOnlyLater] = useState<boolean>();
  const stage = useRef<HTMLDivElement>(null);
  const before = useRef<{ height: number; forward: boolean } | undefined>(undefined);
  const openedAt = useRef(0);
  const onlyLater = open && openedOnlyLater !== undefined ? openedOnlyLater : !onAddToQueue && !onStop;
  const usable = canQueue || Boolean(onStop);
  const buttonLabel = onlyLater ? "Send later" : onStop ? MENU_LABEL_WITH_STOP : MENU_LABEL;
  const showForm = Boolean(onSchedule) && (later || onlyLater);
  const close = () => {
    setOpen(false);
    setLater(false);
    setOpenedOnlyLater(undefined);
  };
  const go = (toLater: boolean) => {
    before.current = { height: stage.current?.getBoundingClientRect().height ?? 0, forward: toLater };
    setLater(toLater);
  };
  useLayoutEffect(() => {
    const step = before.current;
    before.current = undefined;
    const element = stage.current;
    if (!step || !element) return;
    slideHeight(element, step.height);
    const page = element.firstElementChild as HTMLElement | null;
    if (!page || reducedMotion() || typeof page.animate !== "function") return;
    // The old page is already gone, so the new one comes in at once and the card is never empty.
    page.animate(
      [{ opacity: 0.2, transform: `translateX(${step.forward ? 20 : -20}px)` }, { opacity: 1, transform: "none" }],
      { duration: 200, easing: "cubic-bezier(0.23, 1, 0.32, 1)" },
    );
  }, [showForm]);
  return (
    <PopupPanel
      className={`composer-send-options${showForm ? " composer-schedule" : ""}${phone ? "" : " composer-desktop-popup"}`}
      motion={phone ? "shrink-out" : "pop"}
      label={onlyLater ? "Send later" : onStop ? MENU_LABEL_WITH_STOP : MENU_LABEL}
      // Back from the form returns to the list when the list was where it came from.
      onBack={later && !onlyLater ? () => go(false) : undefined}
      onOpenChange={(next) => {
        if (!next) return close();
        setOpenedOnlyLater(!onAddToQueue && !onStop);
        openedAt.current = performance.now();
        setOpen(true);
      }}
      open={open && usable && !leaving}
      placement="top-end"
      trigger={(popupTrigger) => (
        <span className="composer-send-options-slot" data-leaving={leaving || undefined} data-look={look}>
          <IconButton ariaLabel={buttonLabel} className="composer-send-options-button" disabled={!usable || leaving}
            icon={look === "dot" ? <Clock size={12} strokeWidth={2} /> : onlyLater ? <Clock size={18} /> : <ListPlus size={19} />}
            popupTrigger={popupTrigger} />
          {/* The dot is too small to explain itself, so it says what it holds as soon as the pointer
              rests on it (a native title waits about a second), with the queue shortcut. */}
          {look === "dot" ? (
            <span aria-hidden="true" className="composer-send-dot-tip">
              <strong>{onlyLater ? "Send later" : "Add to queue or send later"}</strong>
              {onlyLater ? null : <small>Add to queue: {QUEUE_KEYS}</small>}
            </span>
          ) : null}
        </span>
      )}
    >
      <div className="composer-send-options-stage" ref={stage}>
        {showForm ? (
          <div className="composer-send-options-page" key="later">
            {!onlyLater ? (
              <button className="composer-send-options-back" onClick={() => go(false)} type="button">
                <ChevronLeft aria-hidden="true" size={18} />
                Back
              </button>
            ) : null}
            <ScheduleForm disabled={!canQueue} onSchedule={(notBefore) => {
              onSchedule?.(notBefore);
              close();
            }} />
          </div>
        ) : (
          <div className="composer-send-options-page composer-send-options-list" key="list">
            {onAddToQueue && !onlyLater ? (
              <button aria-keyshortcuts="Control+Shift+Enter Meta+Shift+Enter" className="composer-send-option"
                onClick={() => { close(); onAddToQueue(); }} type="button">
                <ListPlus aria-hidden="true" size={18} />
                <span><strong>Add to queue</strong><small>Sends when the Agent finishes</small></span>
                {/* A computer shows the shortcut it already has; composer-phone.css hides it on a phone. */}
                <kbd className="composer-send-option-keys">{QUEUE_KEYS}</kbd>
              </button>
            ) : null}
            {onSchedule ? (
              <button className="composer-send-option" onClick={() => go(true)} type="button">
                <Clock aria-hidden="true" size={18} />
                <span><strong>Send later</strong><small>At a day and time you pick</small></span>
              </button>
            ) : null}
            {onStop ? (
              <>
                <span aria-hidden="true" className="composer-send-options-rule" />
                <button
                  className="composer-send-option composer-send-option-stop"
                  onClick={() => {
                    if (performance.now() - openedAt.current < STOP_GUARD_MS) return;
                    close();
                    onStop();
                  }}
                  type="button"
                >
                  <Square aria-hidden="true" size={14} />
                  <span><strong>{stopLabel}</strong><small>Your message stays here</small></span>
                </button>
              </>
            ) : null}
          </div>
        )}
      </div>
    </PopupPanel>
  );
}
