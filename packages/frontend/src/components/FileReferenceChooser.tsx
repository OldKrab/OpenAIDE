import { useRef, useState, type ReactNode } from "react";
import { FileText, Folder } from "lucide-react";
import type { FileReferenceMatch } from "@openaide/app-server-client";
import { BottomSheet } from "./BottomSheet";
import { PopupMenu } from "./Popup";
import { relativeTime } from "./taskSurfaceHelpers";
import { usePhone } from "./usePhone";

/**
 * The files one Agent File Reference names when there are several, as App Server ordered them:
 * the most recently changed first. Tapping the reference opens them at the reference as a menu,
 * or on a phone as a bottom sheet; a row opens that file. App Server sends a bounded list with the
 * total, and the rest are counted in a last line that is not a choice.
 */
export function FileReferenceChooser({ children, matches, onChoose, reference, total }: {
  children: ReactNode;
  matches: FileReferenceMatch[];
  onChoose: (match: FileReferenceMatch) => void;
  reference: string;
  total: number;
}) {
  const phone = usePhone();
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement | null>(null);
  const label = `Files matching ${reference}`;
  const changeOpen = (next: boolean) => {
    if (next) console.info(`file_reference_chooser_opened match_count=${matches.length} total=${total} surface=${phone ? "sheet" : "menu"}`);
    setOpen(next);
  };
  const choose = (match: FileReferenceMatch, rank: number) => {
    console.info(`file_reference_chosen rank=${rank} match_count=${matches.length} directory=${match.directory}`);
    setOpen(false);
    onChoose(match);
  };
  const rest = total - matches.length;
  const more = rest > 0 ? `${rest} more ${rest === 1 ? "file matches" : "files match"}` : undefined;

  if (phone) {
    return (
      <>
        <button
          aria-haspopup="dialog"
          aria-label={label}
          className="agent-file-ref-choice"
          onClick={() => changeOpen(true)}
          ref={trigger}
          type="button"
        >
          {children}
        </button>
        <BottomSheet
          className="file-reference-sheet"
          closeLabel="Close matching files"
          onClose={() => setOpen(false)}
          open={open}
          returnFocus={() => trigger.current?.focus()}
          title={baseName(reference) || reference}
        >
          {matches.map((match, index) => (
            <button className="bottom-sheet-row" key={match.path} onClick={() => choose(match, index)} type="button">
              <span className="bottom-sheet-icon"><MatchIcon match={match} size={20} /></span>
              <span className="bottom-sheet-copy">
                <span className="bottom-sheet-name">{baseName(match.path)}</span>
                <MatchDetail match={match} />
              </span>
            </button>
          ))}
          {more ? <p className="file-reference-more">{more}</p> : null}
        </BottomSheet>
      </>
    );
  }
  return (
    <PopupMenu
      className="file-reference-menu"
      label={label}
      motion="pop"
      onOpenChange={changeOpen}
      open={open}
      trigger={(props) => (
        <button {...props} aria-label={label} className="agent-file-ref-choice" type="button">
          {children}
        </button>
      )}
    >
      {matches.map((match, index) => (
        <button className="file-reference-choice" key={match.path} onClick={() => choose(match, index)} role="menuitem" type="button">
          <MatchIcon match={match} size={14} />
          <span className="file-reference-choice-copy">
            <span className="file-reference-choice-name">{baseName(match.path)}</span>
            <MatchDetail match={match} />
          </span>
        </button>
      ))}
      {/* A menu holds only items, so the count is one that cannot be chosen; arrow keys skip it. */}
      {more ? <div aria-disabled="true" className="file-reference-more" role="menuitem">{more}</div> : null}
    </PopupMenu>
  );
}

function MatchIcon({ match, size }: { match: FileReferenceMatch; size: number }) {
  return match.directory ? <Folder aria-hidden="true" size={size} /> : <FileText aria-hidden="true" size={size} />;
}

/** The match's folder, which tells same-named files apart, and how long ago it changed. */
function MatchDetail({ match }: { match: FileReferenceMatch }) {
  const folder = folderOf(match.path);
  const changed = match.modifiedAtMs === undefined ? "" : relativeTime(String(match.modifiedAtMs));
  return (
    <small className="file-reference-detail">
      <span className="file-reference-folder">{folder || "Task folder"}</span>
      {changed ? (
        <time dateTime={new Date(match.modifiedAtMs!).toISOString()} title={new Date(match.modifiedAtMs!).toLocaleString()}>
          {changed === "now" ? "just now" : `${changed} ago`}
        </time>
      ) : null}
    </small>
  );
}

function baseName(path: string) {
  return path.replace(/[/\\]+$/, "").split(/[/\\]/).at(-1) ?? path;
}

function folderOf(path: string) {
  const trimmed = path.replace(/[/\\]+$/, "");
  const cut = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  return cut > 0 ? trimmed.slice(0, cut) : cut === 0 ? "/" : "";
}
