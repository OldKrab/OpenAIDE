import { ArrowRight, ChevronDown, X } from "lucide-react";
import { useRef, useState, type ReactNode } from "react";
import Markdown from "react-markdown";
import { PopupDialog } from "../Popup";
import { SettingsButton } from "./settingsKit";

/** Keep the focus trap through the exit. A changed offer unmounts the review and cancels consent. */
export function UpdateReview({ title, installed, target, size, children, confirmLabel, disabled, onClose, onConfirm }: {
  title: string;
  installed: string;
  target?: string;
  size?: string;
  children: ReactNode;
  confirmLabel: string;
  disabled?: boolean;
  onClose(): void;
  onConfirm(): void;
}) {
  const header = useRef<HTMLElement>(null);
  const close = (confirm = false) => {
    const panel = header.current?.closest<HTMLElement>(".settings-confirm");
    if (panel?.dataset.closing) return;
    const finish = () => {
      onClose();
      if (confirm) onConfirm();
    };
    if (!panel?.animate) return finish();
    panel.dataset.closing = "true";
    const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
    const phone = matchMedia("(max-width: 760px)").matches;
    const options: KeyframeAnimationOptions = { duration: reduced ? 120 : 130, easing: "ease-out", fill: "forwards" };
    panel.parentElement?.animate({ backgroundColor: "transparent" }, options);
    const exit = panel.animate({ opacity: 0, transform: reduced ? "none" : phone ? "translateY(20px)" : "translateY(4px) scale(.97)" }, options);
    exit.onfinish = () => { if (header.current) finish(); };
  };
  return (
    <PopupDialog open className="settings-confirm update-review" label={title} onOpenChange={(open) => { if (!open) close(); }}>
      <header ref={header}>
        <h2>{title}</h2>
        <button aria-label="Close" type="button" onClick={() => close()}><X size={18} /></button>
      </header>
      <div className="update-versions">
        {installed && <span>{installed}</span>}
        {installed && target && <ArrowRight aria-label="to" size={15} />}
        {target && <strong>{target}</strong>}
        {size && <span>· {size}</span>}
      </div>
      {children}
      <footer>
        <SettingsButton onClick={() => close()}>Cancel</SettingsButton>
        <SettingsButton disabled={disabled} variant="primary" onClick={() => close(true)}>{confirmLabel}</SettingsButton>
      </footer>
    </PopupDialog>
  );
}

/** Keep hidden release content out of keyboard navigation during collapse. */
export function ReleaseNotes({ notes }: { notes: string }) {
  const [expanded, setExpanded] = useState(false);
  return (
    <div className="settings-release-notes">
      <button aria-expanded={expanded} onClick={() => setExpanded(!expanded)} type="button">
        Release notes <ChevronDown size={15} aria-hidden="true" />
      </button>
      <div inert={!expanded}>
        <div>
          <NotesContent notes={notes} />
        </div>
      </div>
    </div>
  );
}

export function NotesContent({ notes }: { notes: string }) {
  return (
    <Markdown
      allowedElements={["p", "h1", "h2", "h3", "ul", "ol", "li", "pre", "code", "strong", "em"]}
      skipHtml
      unwrapDisallowed
    >
      {notes || "No release notes were provided."}
    </Markdown>
  );
}
