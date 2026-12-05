import { useContext, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { Check, CheckCheck, ChevronDown, ChevronUp, LoaderCircle, ShieldCheck, ShieldX, X } from "lucide-react";
import type { ActivityStep, ActivityToolDetails, NormalizedMessage, PermissionOption } from "@openaide/app-shell-contracts";
import { toolDetailCacheKey } from "../state/store";
import { executeDescription } from "../state/activityLabels";
import type { EditDetailLine } from "../state/toolEditViewModel";
import { ChatContentSizeChangeContext, ChatPauseFollowingContext } from "./ChatActivityView";
import { slide } from "./heightSlide";
import { AgentMarkdown } from "./AgentMarkdown";
import { permissionAnswers, permissionSections, visibleText, type PermissionSection } from "./permissionSubject";
import { RequestWait } from "./timeMarks";
import { markAnswered, settled } from "./answerGuard";

/** Fewest lines a closed body keeps, even when the screen is too short for the whole card. */
const MIN_LINES = 4;
/** Room the "N more lines" button takes under a closed body. */
const CLOSED_EXTRA = 48;
const LOAD_MS = 5_000;
const LINE_HEIGHT = 20;

/** A pending permission on the phone: what is asked, the exact thing, the answers. */
export function PhonePermissionAsk({ answer, canAnswer, onAnswer, onSubscribeToolDetail, permission, queued, relatedTool, response, taskId, toolDetails }: {
  answer?: PermissionOption;
  canAnswer: (option: PermissionOption) => boolean;
  onAnswer: (option: PermissionOption, button: HTMLButtonElement) => void;
  onSubscribeToolDetail?: (artifactId: string) => () => void;
  permission: Extract<NormalizedMessage, { kind: "permission" }>;
  queued: number;
  relatedTool?: Extract<ActivityStep, { kind: "tool" }>;
  response?: { responding: boolean; error?: string };
  taskId?: string;
  toolDetails?: Record<string, { loading: boolean; details?: ActivityToolDetails; error?: string }>;
}) {
  const artifactId = relatedTool?.detail_artifact_id;
  const ids = useId();
  const subscribeRef = useRef(onSubscribeToolDetail);
  subscribeRef.current = onSubscribeToolDetail;
  const [attempt, setAttempt] = useState(0);
  const [late, setLate] = useState(false);
  const shownAt = useRef(performance.now());
  useEffect(() => { shownAt.current = performance.now(); }, [permission.request_id]);
  useEffect(() => (artifactId ? subscribeRef.current?.(artifactId) : undefined), [artifactId, attempt]);
  const loaded = taskId && artifactId ? toolDetails?.[toolDetailCacheKey(taskId, artifactId)] : undefined;
  const details = loaded?.details ?? relatedTool?.details;
  const outside = permission.tool_call.title.trim().toLowerCase() === "external_directory";
  const known = Boolean(details) || (outside && Boolean(permission.scope));
  const waiting = !known && Boolean(artifactId && onSubscribeToolDetail) && !loaded?.error && !late;
  useEffect(() => {
    setLate(false);
    if (!artifactId || known) return undefined;
    const timer = setTimeout(() => setLate(true), LOAD_MS);
    return () => clearTimeout(timer);
  }, [artifactId, attempt, known]);

  const purpose = (relatedTool && executeDescription(relatedTool)) || permission.description?.trim() || undefined;
  const sections = permissionSections(permission, details, relatedTool, purpose);
  // The Tool's own name stays in sight: arguments alone don't say what they are given to.
  const name = permission.tool_call.title.trim();
  const named = !outside && name.toLowerCase() !== "tool call" && !sections.some((section) => (section.kind === "file" ? section.path : section.text) === name)
    && !(sections[0].kind === "command" && permission.tool_call.kind === "execute");
  const title = purpose ?? (named ? name : undefined);
  const { primary, reject, rest } = permissionAnswers(permission.options, known || waiting);
  const responding = response?.responding ?? false;
  const showScope = Boolean(permission.scope) && !sections.some((section) => section.kind !== "file" && section.text === permission.scope);
  const allows = (option: PermissionOption) => option.kind === "allow_once" || option.kind === "allow_always";
  const hiddenPart = sections.some((section) => section.kind === "command" && section.text.includes("[redacted]"));
  const cut = sections.some((section) => section.kind === "file" && section.left > 0);

  const button = (option: PermissionOption, role: "primary" | "quiet" | "row") => {
    const sending = responding && answer?.id === option.id;
    const Icon = option.kind === "allow_once" ? Check : option.kind === "allow_always" ? CheckCheck : option.kind === "reject_once" ? X : option.kind === "reject_always" ? ShieldX : undefined;
    return (
      <button
        className={`permission-option permission-ask-${role}`}
        data-reject={option.kind?.startsWith("reject") || undefined}
        data-sending={sending || undefined}
        disabled={responding || !canAnswer(option) || (waiting && allows(option))}
        key={option.id}
        onClick={(event) => {
          if (!settled(shownAt.current)) return;
          markAnswered();
          onAnswer(option, event.currentTarget);
        }}
        type="button"
      >
        {role === "row" && Icon ? <Icon aria-hidden="true" className="permission-ask-mark" size={16} /> : null}
        <span><OptionLabel label={visibleText(option.label)} /></span>
        {sending ? <LoaderCircle aria-hidden="true" size={16} /> : null}
      </button>
    );
  };

  return (
    <div className="permission-ask">
      <header className="permission-ask-head">
        <ShieldCheck aria-hidden="true" size={16} />
        <span aria-atomic="true" aria-live="polite" className="permission-ask-kind" id={`${ids}k`} role="status">
          {responding ? "Sending response" : kindLine(permission, sections)}
        </span>
        {responding ? null : <RequestWait since={permission.requested_at} />}
        {queued > 0 ? <small className="permission-queue">{queued} more pending</small> : null}
      </header>
      {title ? <h3 className="permission-ask-title">{visibleText(title)}</h3> : null}
      {purpose && named ? <div className="permission-ask-tool">{visibleText(name)}</div> : null}
      <Subject key={permission.request_id} sections={sections} waiting={waiting} />
      {!known && !waiting ? (
        <div className="permission-ask-note">
          <span>{artifactId ? "The details could not be loaded." : "The Agent sent no details, only this."}</span>
          {artifactId ? <button onClick={() => { setLate(false); setAttempt(attempt + 1); }} type="button">Retry</button> : null}
        </div>
      ) : null}
      {hiddenPart ? <div className="permission-ask-note"><span>Part of this command is hidden.</span></div> : null}
      {cut ? <div className="permission-ask-note"><span>The change is too long to show whole.</span></div> : null}
      {showScope || permission.risk ? (
        <dl className="permission-ask-facts">
          {showScope ? <div><dt>Scope</dt><dd>{visibleText(permission.scope!)}</dd></div> : null}
          {permission.risk ? <div><dt>Risk</dt><dd>{permission.risk}</dd></div> : null}
        </dl>
      ) : null}
      {response?.error ? <p className="permission-error" role="alert">{response.error}</p> : null}
      <div aria-label="Permission options" className="permission-ask-answers" role="group">
        {primary ? (
          <div className="permission-ask-pair">
            {reject ? button(reject, "quiet") : null}
            {button(primary, "primary")}
          </div>
        ) : null}
        {rest.map((option) => button(option, "row"))}
      </div>
    </div>
  );
}

/** Everything that will run or change, whole when short. A long one says how much is not on the screen. */
function Subject({ sections, waiting }: { sections: PermissionSection[]; waiting: boolean }) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const [hidden, setHidden] = useState(0);
  const body = useRef<HTMLDivElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const changed = useContext(ChatContentSizeChangeContext);
  const pauseFollowing = useContext(ChatPauseFollowingContext);
  const command = sections.length === 1 && sections[0].kind === "command" ? sections[0] : undefined;
  const [limit, setLimit] = useState(8);
  const files = sections.filter((section) => section.kind === "file");
  useLayoutEffect(() => {
    const element = body.current;
    if (!element) return undefined;
    const subject = root.current!;
    const card = subject.closest(".permission-card") as HTMLElement | null;
    const chat = subject.closest(".message-list") as HTMLElement | null;
    // The whole card fits the visible Chat, so its answers are on the screen with what they approve.
    const measure = () => {
      const lines = Math.round(element.scrollHeight / LINE_HEIGHT);
      if (!card || !chat) { setLimit(8); setHidden(lines > 10 ? lines - 8 : 0); return; }
      const height = (selector: string) => (subject.querySelector(selector) as HTMLElement | null)?.offsetHeight ?? 0;
      const around = card.offsetHeight - subject.offsetHeight + height(".permission-ask-cwd") + height(".permission-ask-list");
      // Chat keeps space under its last row (the progress line, its padding), and the card sits above it.
      const content = chat.firstElementChild as HTMLElement | null;
      const below = (content ? content.getBoundingClientRect().bottom - card.getBoundingClientRect().bottom : 0) + parseFloat(getComputedStyle(chat).paddingBottom || "0");
      const room = chat.clientHeight - below - 12 - around;
      if (lines * LINE_HEIGHT + 20 <= room) { setLimit(Math.max(8, lines)); setHidden(0); return; }
      const fit = Math.max(MIN_LINES, Math.floor((room - 10 - CLOSED_EXTRA) / LINE_HEIGHT));
      // On a screen too short for any of it, closing a short command would only add a button.
      if (lines <= fit + 1) { setLimit(Math.max(8, lines)); setHidden(0); return; }
      setLimit(fit);
      setHidden(lines - fit);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    for (const child of element.children) observer.observe(child);
    if (card) observer.observe(card);
    if (chat) observer.observe(chat);
    return () => observer.disconnect();
  }, [sections.length, waiting]);
  const closed = hidden > 0 && !open;
  // Opening or closing keeps the lines already read where they are: Chat would otherwise hold its bottom
  // and push the start of the command up off the screen.
  const anchor = useRef<number | undefined>(undefined);
  // The box grows from the height it had, so the new lines come out from under the fade.
  const grownFrom = useRef<number | undefined>(undefined);
  const toggle = () => {
    const element = body.current;
    anchor.current = root.current?.getBoundingClientRect().top;
    pauseFollowing?.();
    if (!element || matchMedia("(prefers-reduced-motion: reduce)").matches) { setOpen(!open); return; }
    if (!open) {
      grownFrom.current = element.offsetHeight;
      setOpen(true);
      return;
    }
    slide(element, element.offsetHeight, limit * LINE_HEIGHT + 10, () => setOpen(false));
  };
  useLayoutEffect(() => {
    const element = body.current;
    if (!open || grownFrom.current === undefined || !element) return;
    slide(element, grownFrom.current, element.offsetHeight);
    grownFrom.current = undefined;
  }, [open]);
  useLayoutEffect(() => {
    if (root.current) changed?.(root.current);
    const chat = root.current?.closest(".message-list");
    if (anchor.current === undefined || !chat || !root.current) return;
    chat.scrollTop += root.current.getBoundingClientRect().top - anchor.current;
    anchor.current = undefined;
  }, [changed, hidden, open, waiting]);
  return (
    <div className="permission-ask-subject" dir="ltr" ref={root}>
      {files.length > 1 && !waiting ? <div className="permission-ask-list">{files.map((file, index) => <FileHead file={file} key={index} />)}</div> : null}
      {command?.cwd && !waiting ? <div className="permission-ask-cwd">in <code>{visibleText(command.cwd)}</code></div> : null}
      <div className="permission-ask-body" data-closed={closed || undefined} id={id} ref={body} style={open ? undefined : { overflow: "hidden", maxHeight: closed ? limit * LINE_HEIGHT + 10 : (limit + 2) * LINE_HEIGHT + 20 }}>
        {sections.map((section, index) => <Section file={files.length < 2} key={index} section={section} waiting={waiting} withCwd={!command} />)}
      </div>
      {waiting ? <div className="permission-ask-loading">Loading the details…</div> : null}
      {hidden > 0 ? (
        <button aria-controls={id} aria-expanded={open} className="permission-ask-more" onClick={toggle} type="button">
          {open ? <ChevronUp aria-hidden="true" size={16} /> : <ChevronDown aria-hidden="true" size={16} />}
          {open ? "Show less" : `${hidden} more ${hidden === 1 ? "line" : "lines"}`}
        </button>
      ) : null}
    </div>
  );
}

function FileHead({ file }: { file: Extract<PermissionSection, { kind: "file" }> }) {
  return <div className="permission-ask-path"><code>{visibleText(file.path)}</code><span>{file.state ? <em>{file.state}</em> : null}{file.added ? <ins>+{file.added}</ins> : null}{file.removed ? <del>−{file.removed}</del> : null}</span></div>;
}

function Section({ section, waiting, withCwd }: { file: boolean; section: PermissionSection; waiting: boolean; withCwd: boolean }) {
  if (section.kind === "command") return <div className="permission-ask-part"><code className="permission-ask-command"><Words text={visibleText(section.text)} /></code>{withCwd && section.cwd && !waiting ? <div className="permission-ask-inside">in <code>{visibleText(section.cwd)}</code></div> : null}</div>;
  if (section.kind === "plan") return <div className="permission-ask-part permission-ask-plan"><AgentMarkdown text={section.text} /></div>;
  if (section.kind === "field") return <div className="permission-ask-part">{section.name ? <div className="permission-ask-name">{visibleText(section.name)}</div> : null}<code className="permission-ask-value">{visibleText(section.text)}</code></div>;
  return (
    <div className="permission-ask-part">
      <FileHead file={section} />
      {nearChanges(section.lines).map((line, at) => line === "gap" || line.kind === "hunk" || line.kind === "omitted"
        ? <div className="permission-ask-line" key={at}><span /><span>⋯</span></div>
        : <div className="permission-ask-line" data-kind={line.kind} key={at}><span aria-hidden="true">{line.kind === "add" ? "+" : line.kind === "remove" ? "−" : ""}</span><span>{line.kind === "context" ? null : <span className="permission-ask-heard">{line.kind === "add" ? "added " : "removed "}</span>}{visibleText(line.text) || " "}</span></div>)}
    </div>
  );
}

function kindLine(permission: Extract<NormalizedMessage, { kind: "permission" }>, sections: PermissionSection[]) {
  if (permission.tool_call.title.trim().toLowerCase() === "external_directory") return "Approve outside access";
  const files = sections.filter((section) => section.kind === "file").length;
  if (permission.tool_call.kind === "edit") return files > 1 ? `Approve changes to ${files} files` : "Approve a file change";
  const kinds: Record<string, string> = { execute: "Approve a command", read: "Approve reading", delete: "Approve deleting", move: "Approve moving", search: "Approve a search", fetch: "Approve opening a page", switch_mode: "Approve the plan" };
  return kinds[permission.tool_call.kind ?? ""] ?? "Approval required";
}

/** A word moves to the next line whole, so a flag such as `--env` never falls apart at its dashes. */
function Words({ text }: { text: string }) {
  return text.split(/(\s+)/).map((part, index) => /\S/.test(part) ? <span key={index}>{part}</span> : part);
}

/** One unchanged line around each change says where it is; "gap" stands for the ones left out. */
function nearChanges(lines: EditDetailLine[]): (EditDetailLine | "gap")[] {
  const changed = (line?: EditDetailLine) => line?.kind === "add" || line?.kind === "remove";
  const kept: (EditDetailLine | "gap")[] = [];
  let skipped = false;
  lines.forEach((line, at) => {
    if (line.kind === "hunk" || (line.kind === "context" && !changed(lines[at - 1]) && !changed(lines[at + 1]))) { skipped = true; return; }
    if (skipped && kept.length) kept.push("gap");
    skipped = false;
    kept.push(line);
  });
  return kept;
}

function OptionLabel({ label }: { label: string }) {
  return label.split(/(`[^`]+`)/g).filter(Boolean).map((part, index) => part.startsWith("`") && part.endsWith("`")
    ? <code key={index}>{part.slice(1, -1)}</code>
    : <span key={index}>{part}</span>);
}
