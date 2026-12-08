const FILE_EXTENSIONS = new Set([
  "c", "cc", "cpp", "cs", "css", "env", "ex", "exs", "go", "h", "hpp", "html", "java", "js", "json",
  "jsonc", "jsx", "kt", "lock", "lua", "md", "markdown", "mjs", "php", "proto", "py", "rb", "rs",
  "gif", "jpeg", "jpg", "png", "webp", "scss", "sh", "sql", "svg", "swift", "toml", "ts", "tsx", "txt", "xml", "yaml", "yml", "zig",
]);

export type AgentFileLocation = { path: string; line?: number };

export function markdownFileLocation(href: string | undefined): AgentFileLocation | undefined {
  if (!href) return undefined;
  let decoded: string;
  try {
    // Agent-authored local URIs are references, not browser resource URLs. Resolve
    // only on user activation through the existing App Server File Viewer boundary.
    let path = href;
    if (/^(?:file|sandbox):/i.test(href)) {
      const uri = new URL(href);
      if (uri.hostname || uri.search || uri.hash || !uri.pathname.startsWith("/")) return undefined;
      path = uri.pathname;
      if (uri.protocol === "file:" && /^\/[a-z]:\//i.test(path)) path = path.slice(1);
    }
    decoded = decodeURIComponent(path);
  } catch {
    return undefined;
  }
  const { path, line } = splitLineSuffix(decoded);
  return isAbsoluteFilePath(path) ? { path, line } : undefined;
}

export function pathLikeFileLocation(value: string): AgentFileLocation | undefined {
  const trimmed = value.trim();
  if (!trimmed || /\s/.test(trimmed)) return undefined;
  const { path, line } = splitLineSuffix(trimmed);
  if (!path || path === "." || path === "..") return undefined;
  if (isAbsoluteFilePath(path)) return { path, line };
  if (path.includes("/") || path.includes("\\")) {
    const basename = path.split(/[/\\]/).pop() ?? "";
    return hasKnownFileExtension(basename) ? { path, line } : undefined;
  }
  return hasKnownFileExtension(path) ? { path, line } : undefined;
}

/**
 * Inline code that may name a file or folder. It is only a candidate: Chat sends `location.path`
 * as a reference to App Server, which answers what it names (`fileViewer/resolveReferences`).
 * So any file type qualifies and a name that merely looks like a path does not. `absolute`
 * marks a path Chat may link without that answer, where no Task Workspace can be asked.
 * A trailing `/` stays in the reference: it asks for a folder only.
 */
export function inlineFileReferenceCandidate(
  value: string,
): { location: AgentFileLocation; absolute: boolean } | undefined {
  const trimmed = value.trim();
  if (!trimmed || trimmed.length > 1024 || /\s/.test(trimmed)) return undefined;
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(trimmed)) return undefined;
  const { path, line } = splitLineSuffix(trimmed);
  if (!path || /^\.{1,2}[/\\]?$/.test(path)) return undefined;
  if (isAbsoluteFilePath(path)) return { location: { path, line }, absolute: true };
  // A bare word is an identifier far more often than a file.
  if (!/[./\\]/.test(path)) return undefined;
  const relative = path.replace(/^(?:\.[/\\])+/, "");
  if (!relative || /^[/\\]+$/.test(relative)) return undefined;
  return { location: { path: relative, line }, absolute: false };
}

/** A path-shaped word in plain Agent text, by its place in that text. */
export type ProseFileReference = { start: number; end: number; location: AgentFileLocation };

const LEADING_PUNCTUATION = /^[("'`«“‘<[]+/;
const TRAILING_PUNCTUATION = /[)"'`»”’>\].,;:!?]+$/;
/** A short extension with at least one letter, so `1.5` and `v0.12` are not file names. */
const FILE_EXTENSION = /\.(?=[A-Za-z0-9]{1,10}$)[A-Za-z0-9]*[A-Za-z][A-Za-z0-9]*$/;

/**
 * Words in plain text that may name a file or folder: they contain a `/` or end in a short
 * extension. Surrounding punctuation is dropped, so the period ending a sentence is not part of
 * `docs/web.md.`. Like inline code, each is only a candidate for App Server to resolve; prose
 * never links on shape alone, because ordinary words such as `and/or` share it.
 */
export function proseFileReferences(text: string): ProseFileReference[] {
  const found: ProseFileReference[] = [];
  for (const word of text.matchAll(/\S+/g)) {
    const lead = LEADING_PUNCTUATION.exec(word[0])?.[0].length ?? 0;
    const core = word[0].slice(lead).replace(TRAILING_PUNCTUATION, "");
    if (!core || core.length > 1024 || /^[a-z][a-z0-9+.-]*:\/\//i.test(core) || /^(?:www\.|mailto:|data:)/i.test(core)) continue;
    // An address such as `user@example.com` has the shape of a file name.
    if (core.includes("@") && !/[/\\]/.test(core)) continue;
    const { path, line } = splitLineSuffix(core);
    if (!path || path.startsWith("//") || /^[\d/\\.:,-]+$/.test(path)) continue;
    if (!/[/\\]/.test(path) && !FILE_EXTENSION.test(path)) continue;
    const reference = isAbsoluteFilePath(path) ? path : path.replace(/^(?:\.[/\\])+/, "");
    if (!reference || /^[/\\]+$/.test(reference)) continue;
    const start = (word.index ?? 0) + lead;
    found.push({ start, end: start + core.length, location: { path: reference, line } });
  }
  return found;
}

export function relativeMarkdownHref(href: string | undefined): string | undefined {
  if (!href || markdownFileLocation(href)) return undefined;
  if (/^[a-z][a-z0-9+-]*:/i.test(href)) return undefined;
  return href;
}

/** Chat markdown file links: absolute paths or workspace-relative hrefs, not URLs or fragments. */
export function chatMarkdownFileLocation(href: string | undefined, allFileTypes = false): AgentFileLocation | undefined {
  if (allFileTypes && href?.startsWith("//")) return undefined;
  const absolute = markdownFileLocation(href);
  if (absolute) return absolute;
  const relative = relativeMarkdownHref(href);
  if (!relative || relative.startsWith("#")) return undefined;
  // Explicit Web links are user-selected paths, not extension-based guesses as inline code is.
  if (allFileTypes) {
    try {
      const location = splitLineSuffix(decodeURIComponent(relative));
      return location.path ? location : undefined;
    } catch {
      return undefined;
    }
  }
  return pathLikeFileLocation(relative);
}

/** Splits a `:N` line or `:N-M` range suffix; a range opens at its first line. */
function splitLineSuffix(value: string): { path: string; line?: number } {
  const match = value.match(/^(.*):([1-9]\d*)(?:-[1-9]\d*)?$/);
  if (match?.[1]) return { path: match[1], line: Number(match[2]) };
  return { path: value };
}

function hasKnownFileExtension(fileName: string) {
  const dot = fileName.lastIndexOf(".");
  if (dot <= 0 || dot === fileName.length - 1) return false;
  return FILE_EXTENSIONS.has(fileName.slice(dot + 1).toLowerCase());
}

function isAbsoluteFilePath(value: string) {
  return value.startsWith("/") || /^[a-z]:[\\/]/i.test(value);
}
