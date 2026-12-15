import {
  Fragment,
  createContext,
  isValidElement,
  memo,
  useContext,
  useEffect,
  useRef,
  useState,
  type ComponentProps,
  type ReactNode,
} from "react";
import { Check, CircleAlert, Copy, WrapText } from "lucide-react";
import Markdown, { defaultUrlTransform, type Components, type ExtraProps } from "react-markdown";
import remarkGfm from "remark-gfm";
import {
  chatMarkdownFileLocation,
  inlineFileReferenceCandidate,
  markdownFileLocation,
  pathLikeFileLocation,
  relativeMarkdownHref,
} from "../state/fileViewerReferences";
import { useFileReferencesResolvable } from "./fileReferenceResolver";
import { AgentFileReference } from "./AgentFileReference";
import { PROSE_LINE_PROPERTY, PROSE_REFERENCE_PROPERTY, remarkProseFileReferences } from "./agentProseFileReferences";
import { activateAgentFileReference, useAgentFileOpen, type OpenAgentFileReference } from "./agentFileOpen";
import { copyText } from "./clipboard";
import { MermaidDiagram } from "./MermaidDiagram";
import { currentFrontendShell } from "../services/frontendShell";

type AgentMarkdownProps = {
  className?: string;
  /**
   * Links paths named in plain Agent text, not only in inline code, once the text is complete.
   * For Chat replies and thoughts, whose paths are relative to the Task Workspace.
   */
  linkProseFiles?: boolean;
  /** Chat owns the shared image inspection dialog and its dismissal lifecycle. */
  onOpenImage?: (image: { label: string; url: string }) => void;
  /** Resolves relative hrefs from an already-open File Tab without sending a raw path. */
  onOpenRelativeHref?: (href: string) => void;
  quoteSource?: "agent";
  renderDiagrams?: boolean;
  streaming?: boolean;
  text: string;
};

const MarkdownLinkBehaviorContext = createContext<{
  onOpenImage?: AgentMarkdownProps["onOpenImage"];
  onOpenRelativeHref?: (href: string) => void;
  openFile?: OpenAgentFileReference;
}>({});

// Unrelated Task and composer updates must not re-enter the synchronous Markdown parser.
export const AgentMarkdown = memo(function AgentMarkdown({
  className,
  linkProseFiles = false,
  onOpenImage,
  onOpenRelativeHref,
  quoteSource,
  renderDiagrams = false,
  streaming = false,
  text,
}: AgentMarkdownProps) {
  const openFile = useAgentFileOpen();
  const parts = splitDataImageMarkdown(text);
  return (
    <MarkdownLinkBehaviorContext.Provider value={{ onOpenImage, onOpenRelativeHref, openFile }}>
      <div className={className} data-quote-source={quoteSource}>
        {parts.map((part, index) => (
          <Fragment key={index}>
            {part.kind === "image" ? (
              <>
                <AgentMarkdownImage label={part.label} url={part.url} />
                {streaming && index === parts.length - 1 ? <StreamingCaret /> : null}
              </>
            ) : (
              <MarkdownRenderer
                linkProseFiles={linkProseFiles}
                renderDiagrams={renderDiagrams}
                streaming={streaming && index === parts.length - 1}
                text={part.text}
              />
            )}
          </Fragment>
        ))}
      </div>
    </MarkdownLinkBehaviorContext.Provider>
  );
});

function MarkdownRenderer({ linkProseFiles, renderDiagrams, streaming, text }: {
  linkProseFiles: boolean;
  renderDiagrams: boolean;
  streaming: boolean;
  text: string;
}) {
  // Prose words are asked about only once streaming ends, so a growing reply sends no requests,
  // and only where App Server can answer, since prose never links on shape alone.
  const proseLinks = useFileReferencesResolvable() && linkProseFiles && !streaming;
  if (!text) return streaming ? <StreamingCaret /> : null;
  return (
    <MarkdownSourceContext.Provider value={{ renderDiagrams, source: text, streaming }}>
      <Markdown
        rehypePlugins={streaming ? [appendStreamingCaret] : []}
        remarkPlugins={proseLinks ? proseRemarkPlugins : plainRemarkPlugins}
        skipHtml
        urlTransform={safeMarkdownUrl}
        components={agentMarkdownComponents}
      >
        {text}
      </Markdown>
    </MarkdownSourceContext.Provider>
  );
}

const MarkdownSourceContext = createContext({ renderDiagrams: false, source: "", streaming: false });
const plainRemarkPlugins = [remarkGfm];
const proseRemarkPlugins = [remarkGfm, remarkProseFileReferences];

// Stable component identities keep native pointer gestures alive across streamed Markdown updates.
const agentMarkdownComponents: Components = {
  a: AgentMarkdownAnchor,
  img: MarkdownImage,
  code: AgentMarkdownCode,
  pre: MarkdownPreBlock,
  blockquote: MarkdownQuoteBlock,
  span: AgentMarkdownSpan,
};

/** A word `remarkProseFileReferences` marked as a path; other spans, such as the streaming caret, pass through. */
function AgentMarkdownSpan({ children, node, ...props }: ComponentProps<"span"> & ExtraProps) {
  const reference = node?.properties?.[PROSE_REFERENCE_PROPERTY];
  if (typeof reference !== "string") return <span {...props}>{children}</span>;
  const line = Number(node?.properties?.[PROSE_LINE_PROPERTY]) || undefined;
  return (
    <AgentFileReference element="span" location={{ path: reference, line }} plain={children}>
      {children}
    </AgentFileReference>
  );
}

function AgentMarkdownAnchor({ children, href, node: _node, ...props }: ComponentProps<"a"> & ExtraProps) {
  const { onOpenRelativeHref, openFile } = useContext(MarkdownLinkBehaviorContext);
  const label = plainText(children) || "Image";
  if (isSafeDataImageUrl(href)) {
    return <AgentMarkdownImage label={label} url={href} />;
  }
  const relativeHref = relativeMarkdownHref(href);
  if (onOpenRelativeHref && relativeHref) {
    return (
      <a
        {...props}
        href={href}
        onClick={(event) => {
          event.preventDefault();
          onOpenRelativeHref(relativeHref);
        }}
      >
        {children}
      </a>
    );
  }
  const fileLocation = chatMarkdownFileLocation(href, Boolean(currentFrontendShell()?.fileViewerDownloads));
  if (fileLocation) {
    return (
      <a
        {...props}
        href={href}
        onClick={(event) => {
          event.preventDefault();
          activateAgentFileReference(openFile, fileLocation.path, fileLocation.line);
        }}
      >
        {children}
      </a>
    );
  }
  return href ? (
    <a {...props} href={href} rel="noreferrer" target="_blank">
      {children}
    </a>
  ) : (
    <span>{children}</span>
  );
}

// Code blocks render their `code` inside this context; their copy action is on the block.
const MarkdownPreContext = createContext(false);

function AgentMarkdownCode({ children, className, node: _node, ...props }: ComponentProps<"code"> & ExtraProps) {
  const fenced = useContext(MarkdownPreContext)
    || className?.split(/\s+/).some((token) => token.startsWith("language-"));
  const text = plainText(children);
  if (fenced) {
    return <code {...props} className={className}>{children}</code>;
  }
  const copyable = <CopyableInlineCode {...props} className={className} text={text}>{children}</CopyableInlineCode>;
  const candidate = inlineFileReferenceCandidate(text);
  if (!candidate) return copyable;
  // Without a Task Workspace to ask, an absolute path links as written and a relative one only
  // on a known extension; a `~/` path needs App Server to know the home folder.
  const fallback = candidate.absolute
    ? candidate.location
    : text.trim().startsWith("~") ? undefined : pathLikeFileLocation(text);
  return (
    <AgentFileReference {...props} className={className} element="code" fallback={fallback} location={candidate.location} plain={copyable}>
      {children}
    </AgentFileReference>
  );
}

function MarkdownPreBlock({ children, node: _node, ...props }: ComponentProps<"pre"> & ExtraProps) {
  const context = useContext(MarkdownSourceContext);
  const text = plainText(children).replace(/\n$/, "");
  if (context.renderDiagrams && !context.streaming && isMermaidCode(children)) {
    return <MermaidDiagram source={text} />;
  }
  return (
    <MarkdownCopyBlock kind="code" text={text}>
      <MarkdownPreContext.Provider value>
        <pre {...props}>{children}</pre>
      </MarkdownPreContext.Provider>
    </MarkdownCopyBlock>
  );
}

function MarkdownQuoteBlock({ children, node, ...props }: ComponentProps<"blockquote"> & ExtraProps) {
  const { source } = useContext(MarkdownSourceContext);
  const start = node?.position?.start.offset;
  const end = node?.position?.end.offset;
  // Rendered children have already lost Markdown markers, so copy from the source span and remove only this quote level.
  const text = typeof start === "number" && typeof end === "number"
    ? source.slice(start, end).replace(/^ {0,3}> ?/gm, "").trim()
    : markdownPlainText(children);
  return (
    <MarkdownCopyBlock kind="quote" text={text}>
      <blockquote {...props}>{children}</blockquote>
    </MarkdownCopyBlock>
  );
}

function isMermaidCode(children: ReactNode) {
  if (!isValidElement<{ className?: string }>(children)) return false;
  return children.props.className?.split(/\s+/).includes("language-mermaid") === true;
}

type CopyState = "idle" | "copied" | "failed";

/**
 * Code blocks keep their source lines by default, so a column-aligned scheme stays intact. Whether a
 * block reads better wrapped, such as text to paste, is the reader's call, per block: the content
 * alone cannot tell a scheme from prose. The choice is presentation state and lasts while the block
 * stays mounted.
 */
function MarkdownCopyBlock({ children, kind, text }: { children: ReactNode; kind: "code" | "quote"; text: string }) {
  const [copyState, setCopyState] = useState<CopyState>("idle");
  const [wrapped, setWrapped] = useState(false);
  const resetTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(resetTimer.current), []);
  const capitalizedKind = kind === "code" ? "Code" : "Quote";
  const feedback = copyState === "copied"
    ? { label: `${capitalizedKind} copied`, text: "Copied", title: "Copied" }
    : copyState === "failed"
      ? { label: `Copy ${kind} failed`, text: "Copy failed", title: "Copy failed" }
      : { label: `Copy ${kind}`, text: "", title: `Copy ${kind}` };
  const Icon = copyState === "copied" ? Check : copyState === "failed" ? CircleAlert : Copy;
  const copyButton = (
    <button
      aria-label={feedback.label}
      className={`agent-markdown-copy agent-markdown-${kind}-copy`}
      onClick={async () => {
        clearTimeout(resetTimer.current);
        try {
          await copyText(text);
          setCopyState("copied");
        } catch (error) {
          console.warn(`Failed to copy a Markdown ${kind} block.`, {
            error_kind: error instanceof Error && error.name ? error.name : typeof error,
          });
          setCopyState("failed");
        }
        resetTimer.current = setTimeout(() => setCopyState("idle"), 1_400);
      }}
      title={feedback.title}
      type="button"
    >
      <Icon aria-hidden="true" size={13} />
      {feedback.text ? <span aria-live="polite">{feedback.text}</span> : null}
    </button>
  );

  return (
    <div
      className={`agent-markdown-copy-block agent-markdown-${kind}-block`}
      data-copy-state={copyState}
      data-wrap={kind === "code" ? String(wrapped) : undefined}
    >
      {kind === "code" ? (
        <div className="agent-markdown-code-actions">
          <button
            aria-label="Wrap lines"
            aria-pressed={wrapped}
            className="agent-markdown-wrap"
            onClick={() => setWrapped((current) => !current)}
            title="Wrap lines"
            type="button"
          >
            <WrapText aria-hidden="true" size={13} />
          </button>
          {copyButton}
        </div>
      ) : copyButton}
      {children}
    </div>
  );
}

/**
 * Inline code copies its text when tapped, the way a chat app copies a monospace span.
 * A tap that ends a text selection inside it, or one on code inside a link, keeps its
 * usual meaning.
 */
function CopyableInlineCode({
  children,
  className,
  text,
  ...props
}: Omit<ComponentProps<"code">, "onClick" | "onKeyDown"> & { text: string }) {
  const [copyState, setCopyState] = useState<CopyState>("idle");
  const resetTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(resetTimer.current), []);
  const copy = async () => {
    clearTimeout(resetTimer.current);
    try {
      await copyText(text);
      setCopyState("copied");
    } catch (error) {
      console.warn("Failed to copy Markdown inline code.", {
        error_kind: error instanceof Error && error.name ? error.name : typeof error,
      });
      setCopyState("failed");
    }
    resetTimer.current = setTimeout(() => setCopyState("idle"), 1_400);
  };
  return (
    <>
      <code
        {...props}
        className={["agent-inline-code-copy", className].filter(Boolean).join(" ")}
        data-copy-state={copyState}
        onClick={(event) => {
          const code = event.currentTarget;
          if (code.closest("a")) return;
          const selection = code.ownerDocument.getSelection();
          if (selection && !selection.isCollapsed && selection.containsNode(code, true)) return;
          void copy();
        }}
        onKeyDown={(event) => {
          if (event.key !== "Enter" && event.key !== " ") return;
          event.preventDefault();
          void copy();
        }}
        role="button"
        tabIndex={0}
        title="Copy"
      >
        {children}
      </code>
      {copyState === "idle" ? null : (
        <span aria-live="polite" className="visually-hidden">
          {copyState === "copied" ? "Copied" : "Copy failed"}
        </span>
      )}
    </>
  );
}

type MarkdownTreeNode = {
  children?: MarkdownTreeNode[];
  properties?: Record<string, unknown>;
  tagName?: string;
  type: string;
  value?: string;
};

const atomicInlineTags = new Set(["a", "code", "del", "em", "img", "strong"]);

// Keep the caret at the visual end without inheriting the final inline element's styling.
function appendStreamingCaret() {
  return (tree: MarkdownTreeNode) => {
    const insertion = finalCaretInsertion(tree);
    if (!insertion) return;
    insertion.parent.children?.splice(insertion.index, 0, streamingCaretNode());
  };
}

function finalCaretInsertion(parent: MarkdownTreeNode): { parent: MarkdownTreeNode; index: number } | undefined {
  const children = parent.children ?? [];
  for (let index = children.length - 1; index >= 0; index -= 1) {
    const child = children[index];
    if (!child || !hasVisibleContent(child)) continue;
    if (child.type === "text" || (child.type === "element" && child.tagName && atomicInlineTags.has(child.tagName))) {
      return { parent, index: index + 1 };
    }
    const nested = finalCaretInsertion(child);
    if (nested) return nested;
    return { parent, index: index + 1 };
  }
  return undefined;
}

function hasVisibleContent(node: MarkdownTreeNode): boolean {
  if (node.type === "text") return Boolean(node.value?.trim());
  if (node.type === "element" && node.tagName === "img") return true;
  return node.children?.some(hasVisibleContent) ?? false;
}

function streamingCaretNode(): MarkdownTreeNode {
  return {
    type: "element",
    tagName: "span",
    properties: { ariaHidden: "true", className: ["chat-streaming-caret"] },
    children: [],
  };
}

function StreamingCaret() {
  return <span aria-hidden="true" className="chat-streaming-caret" />;
}

function AgentMarkdownImage({ label, url }: { label: string; url: string }) {
  return (
    <MarkdownImageAction label={label} url={url}>
      <span className="agent-markdown-image-link">
        <img alt={label} src={url} />
        <span>{label}</span>
      </span>
    </MarkdownImageAction>
  );
}

function MarkdownImage({ alt, src, node: _node, ...props }: ComponentProps<"img"> & ExtraProps) {
  const { openFile, onOpenRelativeHref } = useContext(MarkdownLinkBehaviorContext);
  const href = typeof src === "string" ? src : undefined;
  const relative = relativeMarkdownHref(href);
  const location = chatMarkdownFileLocation(href, true);
  if (location) {
    // Local Markdown images cannot be fetched by a remote browser. Keep the
    // explicit file-open action; Agent text must not trigger automatic disk reads.
    return <a href={href} onClick={(event) => {
      event.preventDefault();
      if (relative && onOpenRelativeHref) onOpenRelativeHref(relative);
      else activateAgentFileReference(openFile, location.path, location.line);
    }}>{alt || "Open image"}</a>;
  }
  const image = <img {...props} alt={alt} src={src} />;
  return typeof src === "string" && src ? (
    <MarkdownImageAction label={alt || "Image"} url={src}>{image}</MarkdownImageAction>
  ) : image;
}

function MarkdownImageAction({ children, label, url }: { children: ReactNode; label: string; url: string }) {
  const { onOpenImage } = useContext(MarkdownLinkBehaviorContext);
  if (!onOpenImage) return <>{children}</>;
  return (
    <button
      aria-label={`Open image preview for ${label}`}
      className="agent-markdown-image-preview"
      onClick={(event) => {
        event.preventDefault();
        event.stopPropagation();
        onOpenImage({ label, url });
      }}
      type="button"
    >
      {children}
    </button>
  );
}

export type MarkdownPart = { kind: "markdown"; text: string } | { kind: "image"; label: string; url: string };

export function splitDataImageMarkdown(text: string): MarkdownPart[] {
  const parts: MarkdownPart[] = [];
  const imageLinkPattern = /\[([^\]\n]{1,120})\]\((data:image\/[a-z0-9.+-]+;base64,[a-z0-9+/=\s]+)\)/gi;
  let lastIndex = 0;
  for (const match of text.matchAll(imageLinkPattern)) {
    const index = match.index ?? 0;
    const label = match[1]?.trim() || "Image";
    const url = match[2]?.replace(/\s/g, "");
    if (!url || !isSafeDataImageUrl(url)) continue;
    if (index > lastIndex) parts.push({ kind: "markdown", text: text.slice(lastIndex, index) });
    parts.push({ kind: "image", label, url });
    lastIndex = index + match[0].length;
  }
  if (lastIndex < text.length) parts.push({ kind: "markdown", text: text.slice(lastIndex) });
  return parts.length ? parts : [{ kind: "markdown", text }];
}

function safeMarkdownUrl(value: string) {
  return isSafeDataImageUrl(value) || markdownFileLocation(value) || relativeMarkdownHref(value)
    ? value
    : defaultUrlTransform(value);
}

function isSafeDataImageUrl(value: unknown): value is string {
  return typeof value === "string" && /^data:image\/[a-z0-9.+-]+;base64,[a-z0-9+/=\s]+$/i.test(value);
}

function plainText(children: ReactNode): string {
  if (typeof children === "string" || typeof children === "number") return String(children);
  if (Array.isArray(children)) return children.map(plainText).join("");
  if (isValidElement<{ children?: ReactNode }>(children)) return plainText(children.props.children);
  return "";
}

const markdownBlockTags = new Set(["blockquote", "li", "ol", "p", "pre", "ul"]);

function markdownPlainText(children: ReactNode): string {
  return markdownTextWithBreaks(children).replace(/\n{3,}/g, "\n\n").trim();
}

function markdownTextWithBreaks(children: ReactNode): string {
  if (typeof children === "string" || typeof children === "number") return String(children);
  if (Array.isArray(children)) return children.map(markdownTextWithBreaks).join("");
  if (!isValidElement<{ children?: ReactNode }>(children)) return "";
  const text = markdownTextWithBreaks(children.props.children);
  return typeof children.type === "string" && markdownBlockTags.has(children.type) ? `${text}\n\n` : text;
}
