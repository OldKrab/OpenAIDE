import {
  Braces,
  CircleAlert,
  Code2,
  Database,
  File,
  FileArchive,
  FileCog,
  FileImage,
  FileSpreadsheet,
  FileText,
  FileType2,
  LoaderCircle,
  Presentation,
} from "lucide-react";
import { useEffect, useId, useState, type RefObject } from "react";
import type { TaskFileBrowserCallbacks } from "./appControllerCallbackTypes";
import { EditorListbox } from "./Popup";

export type FileMentionToken = {
  end: number;
  query: string;
  start: number;
};

export type FileMentionPickerState = {
  activeIndex: number;
  error?: string;
  loading: boolean;
  ownerKey: string;
  paths: string[];
  token: FileMentionToken;
};

export type FileIconKind =
  | "archive" | "config" | "database" | "document" | "file" | "image" | "javascript"
  | "json" | "markdown" | "pdf" | "presentation" | "python" | "rust" | "spreadsheet"
  | "text" | "typescript" | "web";

/** Finds an active @ token only at prompt boundaries where completion is unambiguous. */
export function fileMentionTokenAtCursor(text: string, cursor: number): FileMentionToken | undefined {
  if (cursor < 0 || cursor > text.length) return undefined;
  let start = cursor;
  while (start > 0 && !/\s/.test(text[start - 1])) start -= 1;
  if (text[start] !== "@" || (start > 0 && !/\s/.test(text[start - 1]))) return undefined;
  const fragment = text.slice(start + 1, cursor);
  if (fragment.startsWith('"')) {
    if (fragment.slice(1).includes('"')) return undefined;
    return { start, end: cursor, query: fragment.slice(1) };
  }
  if (/\s/.test(fragment)) return undefined;
  return { start, end: cursor, query: fragment };
}

export function fileMentionRanges(text: string): Array<{ start: number; end: number }> {
  const ranges: Array<{ start: number; end: number }> = [];
  const pattern = /(^|\s)(@"[^"\n]+"|@[^\s@]+)/g;
  for (const match of text.matchAll(pattern)) {
    const prefix = match[1].length;
    const start = (match.index ?? 0) + prefix;
    ranges.push({ start, end: start + match[2].length });
  }
  return ranges;
}

export function fileMentionPath(mention: string) {
  if (mention.startsWith('@"') && mention.endsWith('"')) return mention.slice(2, -1);
  return mention.startsWith("@") ? mention.slice(1) : mention;
}

export function replaceFileMention(text: string, token: FileMentionToken, path: string) {
  const mention = /\s/.test(path) ? `@"${path}"` : `@${path}`;
  const tail = text.slice(token.end);
  const suffix = tail.length === 0 ? " " : "";
  return {
    text: `${text.slice(0, token.start)}${mention}${suffix}${tail}`,
    cursor: token.start + mention.length + suffix.length,
  };
}

export function fileIconKind(path: string): FileIconKind {
  const name = path.split("/").pop()?.toLowerCase() ?? path.toLowerCase();
  if (["license", "notice", "readme"].includes(name)) return "text";
  if (["dockerfile", "makefile", "cargo.toml"].includes(name)) return "config";
  const extension = name.includes(".") ? name.split(".").pop() ?? "" : "";
  if (["ts", "tsx", "mts", "cts"].includes(extension)) return "typescript";
  if (["js", "jsx", "mjs", "cjs"].includes(extension)) return "javascript";
  if (extension === "rs") return "rust";
  if (["py", "pyi", "pyw"].includes(extension)) return "python";
  if (["html", "htm", "css", "scss", "sass", "less", "vue", "svelte"].includes(extension)) return "web";
  if (["json", "jsonc", "json5"].includes(extension)) return "json";
  if (["md", "mdx", "markdown"].includes(extension)) return "markdown";
  if (extension === "pdf") return "pdf";
  if (["doc", "docx", "odt", "rtf"].includes(extension)) return "document";
  if (["xls", "xlsx", "ods"].includes(extension)) return "spreadsheet";
  if (["ppt", "pptx", "odp"].includes(extension)) return "presentation";
  if (["png", "jpg", "jpeg", "gif", "webp", "svg", "ico", "avif"].includes(extension)) return "image";
  if (["zip", "gz", "tgz", "bz2", "xz", "7z", "rar", "tar", "vsix"].includes(extension)) return "archive";
  if (["sql", "db", "sqlite", "sqlite3"].includes(extension)) return "database";
  if (["toml", "yaml", "yml", "ini", "env", "conf", "config", "xml"].includes(extension)) return "config";
  if (["txt", "log", "csv"].includes(extension)) return "text";
  return "file";
}

export function fileReferenceDetails(path: string) {
  const segments = path.split("/");
  const name = segments.at(-1) ?? path;
  const extension = name.includes(".") ? name.split(".").at(-1)?.toLowerCase() : undefined;
  const kind = fileIconKind(path);
  const extensionTypes: Record<string, string> = {
    css: "CSS",
    js: "JavaScript",
    json: "JSON",
    jsx: "JavaScript React",
    md: "Markdown",
    ppt: "PowerPoint",
    pptx: "PowerPoint",
    py: "Python",
    rs: "Rust",
    ts: "TypeScript",
    tsx: "TypeScript React",
    yaml: "YAML",
    yml: "YAML",
  };
  const kindTypes: Record<FileIconKind, string> = {
    archive: "Archive",
    config: "Configuration",
    database: "Database",
    document: "Document",
    file: "File",
    image: "Image",
    javascript: "JavaScript",
    json: "JSON",
    markdown: "Markdown",
    pdf: "PDF",
    presentation: "Presentation",
    python: "Python",
    rust: "Rust",
    spreadsheet: "Spreadsheet",
    text: "Text",
    typescript: "TypeScript",
    web: "Web source",
  };
  return {
    kind,
    location: segments.length === 1 ? "Workspace root" : segments.slice(0, -1).join("/"),
    name,
    path,
    type: extension ? extensionTypes[extension] ?? kindTypes[kind] : kindTypes[kind],
  };
}

export function useFileMentionPicker(
  browser: TaskFileBrowserCallbacks | undefined,
  token: FileMentionToken | undefined,
) {
  const [state, setState] = useState<FileMentionPickerState | undefined>();
  useEffect(() => {
    if (!browser || !token) {
      setState(undefined);
      return undefined;
    }
    let current = true;
    setState((previous) => {
      const reusePreviousResults = previous?.ownerKey === browser.ownerKey && previous.paths.length > 0;
      return {
        activeIndex: 0,
        loading: !reusePreviousResults,
        ownerKey: browser.ownerKey,
        paths: reusePreviousResults ? previous.paths : [],
        token,
      };
    });
    const timer = globalThis.setTimeout(() => {
      void browser.searchFiles(token.query).then((result) => {
        if (!current) return;
        setState({
          activeIndex: 0,
          error: result.state === "unavailable"
            ? result.notice ?? "Workspace files are unavailable."
            : undefined,
          loading: false,
          ownerKey: browser.ownerKey,
          paths: result.paths,
          token,
        });
      }, (error: unknown) => {
        if (!current) return;
        setState((previous) => ({
          activeIndex: 0,
          error: previous?.paths.length
            ? undefined
            : error instanceof Error ? error.message : "Workspace files are unavailable.",
          loading: false,
          ownerKey: browser.ownerKey,
          paths: previous?.ownerKey === browser.ownerKey ? previous.paths : [],
          token,
        }));
      });
    }, 40);
    return () => {
      current = false;
      globalThis.clearTimeout(timer);
    };
  }, [browser?.ownerKey, token?.start, token?.end, token?.query]);
  // Effects clear stale search state after paint. Mask it synchronously so a
  // picker can never flash after the caret leaves @ or its workspace changes.
  const visibleState = browser && token && state?.ownerKey === browser.ownerKey ? state : undefined;
  return [visibleState, setState] as const;
}

export function FileMentionPicker({ anchorRef, id, state, onSelect }: {
  /** The Composer box the list opens beside. */
  anchorRef: RefObject<HTMLElement | null>;
  id?: string;
  state: FileMentionPickerState;
  onSelect: (path: string) => void;
}) {
  const generatedId = useId();
  const listboxId = id ?? `workspace-files-${generatedId}`;
  return (
    <EditorListbox anchorRef={anchorRef} className="composer-file-popover" id={listboxId} label="Workspace files">
      {state.loading ? (
        <div className="composer-file-status" role="status">
          <LoaderCircle aria-hidden="true" size={13} /> Searching workspace…
        </div>
      ) : state.error ? (
        <div className="composer-file-status composer-file-error" role="alert">
          <CircleAlert aria-hidden="true" size={13} /> File search unavailable
        </div>
      ) : state.paths.length === 0 ? (
        <div className="composer-file-status" role="status">
          {state.token.query ? `No files match “${state.token.query}”` : "No files found"}
        </div>
      ) : state.paths.map((path, index) => (
        <button
          aria-selected={index === state.activeIndex}
          className="composer-file-option"
          id={`${listboxId}-option-${index}`}
          key={path}
          onClick={() => onSelect(path)}
          onMouseDown={(event) => event.preventDefault()}
          role="option"
          type="button"
        >
          <FileKindIcon path={path} />
          <span>{path}</span>
        </button>
      ))}
    </EditorListbox>
  );
}

/** Renders the shared default icon used anywhere a file has no visual thumbnail. */
export function FileKindIcon({
  className = "composer-file-kind-icon",
  path,
  size = 14,
}: {
  className?: string;
  path: string;
  size?: number;
}) {
  const kind = fileIconKind(path);
  const props = { "aria-hidden": true, size } as const;
  const icon = kind === "archive" ? <FileArchive {...props} />
    : kind === "config" ? <FileCog {...props} />
      : kind === "database" ? <Database {...props} />
        : kind === "image" ? <FileImage {...props} />
          : kind === "json" ? <Braces {...props} />
            : kind === "pdf" ? <FileType2 {...props} />
              : kind === "spreadsheet" ? <FileSpreadsheet {...props} />
                : kind === "presentation" ? <Presentation {...props} />
                  : ["document", "markdown", "text"].includes(kind) ? <FileText {...props} />
                    : ["javascript", "python", "rust", "typescript", "web"].includes(kind)
                      ? <Code2 {...props} />
                      : <File {...props} />;
  return <span className={`file-kind-icon ${className}`} data-file-kind={kind}>{icon}</span>;
}
