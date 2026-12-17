import type { ReactNode } from "react";
import { ComposerSendButton, usePresence, type SendButtonMode } from "./ComposerSendButton";
import { ComposerSendOptions } from "./ComposerSendOptions";
import { ComposerStopButton } from "./ComposerStopButton";
import { keepTextEntryFocusOnTap } from "./mobileComposerBehavior";

/**
 * The right end of the Composer's control row: Stop, Send and the rarely used ways to send (Add to
 * queue, Send later). The Composer owns the draft and decides what Send does; this row only decides
 * which buttons are on screen and how they come and go.
 *
 * A phone has one primary circle that turns into Stop while the Agent works and nothing is written,
 * and a second circle beside it that grows in with the draft and holds Add to queue, Send later and
 * Stop. A computer never turns Send into Stop: Stop is its own button for the whole run, left of Send,
 * and the other ways to send sit behind a small dot on Send's shoulder that comes with the draft, so
 * typing only fills Send and nothing moves under the pointer.
 */
export function ComposerSendRow({
  beforeSend,
  cancelLabel,
  canQueue,
  hasDraft,
  onAddToQueue,
  onCancel,
  onCancelWaiting,
  onSchedule,
  onSend,
  phone,
  sendable,
  sendLabel,
  sendingLabel,
  submitting,
  preparing,
  waiting,
}: {
  /** Sits directly left of Send, such as the voice mic. */
  beforeSend?: ReactNode;
  cancelLabel: string;
  /** Whether the draft can be queued or scheduled right now. */
  canQueue: boolean;
  hasDraft: boolean;
  onAddToQueue?: () => void;
  onCancel?: () => void;
  /** Cancels a Send that is held until uploads finish. */
  onCancelWaiting: () => void;
  onSchedule?: (notBefore: string) => void;
  /** The user's Send: immediate when ready, otherwise held until uploads finish. */
  onSend: () => void;
  phone: boolean;
  /** Send would go out now, or once uploads finish. */
  sendable: boolean;
  sendLabel: string;
  sendingLabel: string;
  submitting: boolean;
  /** Send was pressed while files upload; the message goes when they finish. */
  preparing?: boolean;
  waiting: boolean;
}) {
  const mode: SendButtonMode = waiting ? "waiting" : submitting ? "sending" : phone && onCancel && !sendable ? "stop" : "send";
  const optionsReady = hasDraft && !submitting && !waiting;
  const stop = usePresence(Boolean(!phone && onCancel));
  const phoneOptions = usePresence(phone && Boolean(onAddToQueue || onSchedule || onCancel) && optionsReady);
  // The dot belongs to a Send that is ready; on an empty grey Send it was only noise.
  const dot = usePresence(!phone && optionsReady && Boolean(onAddToQueue || onSchedule), 140);
  return (
    <>
      {stop.mounted && onCancel ? <ComposerStopButton label={cancelLabel} leaving={stop.leaving} onStop={onCancel} /> : null}
      {phoneOptions.mounted ? (
        <ComposerSendOptions canQueue={canQueue} leaving={phoneOptions.leaving} onAddToQueue={onAddToQueue} onSchedule={onSchedule}
          onStop={onCancel} stopLabel={cancelLabel} />
      ) : null}
      {beforeSend}
      {/* On a computer, the box the dot is placed against (composer-desktop-send.css). */}
      <span className="composer-send-anchor">
        <ComposerSendButton
          disabled={mode === "sending" || (mode === "send" && !sendable)}
          preparing={preparing}
          label={mode === "waiting" ? (preparing ? "Cancel sending when ready" : "Cancel sending after upload") : mode === "sending" ? sendingLabel : mode === "stop" ? cancelLabel : sendLabel}
          mode={mode}
          onMouseDown={mode === "stop" || mode === "waiting" ? keepTextEntryFocusOnTap : undefined}
          onPress={mode === "waiting" ? onCancelWaiting : mode === "stop" ? () => onCancel?.() : onSend}
        />
        {dot.mounted ? (
          <ComposerSendOptions canQueue={canQueue} leaving={dot.leaving} look="dot" onAddToQueue={onAddToQueue} onSchedule={onSchedule} />
        ) : null}
      </span>
    </>
  );
}
