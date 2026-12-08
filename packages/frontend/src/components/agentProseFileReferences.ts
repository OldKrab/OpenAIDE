import { proseFileReferences } from "../state/fileViewerReferences";

/** The hast property names the marked words carry to the `span` renderer. */
export const PROSE_REFERENCE_PROPERTY = "dataFileReference";
export const PROSE_LINE_PROPERTY = "dataFileLine";

type MarkdownNode = {
  type: string;
  value?: string;
  children?: MarkdownNode[];
  data?: { hName?: string; hProperties?: Record<string, unknown> };
};

/** Text under these is already a link or code, or is not shown as text. */
const SKIPPED = new Set(["code", "definition", "html", "image", "imageReference", "inlineCode", "link", "linkReference"]);

/**
 * Remark plugin for finished Agent text: wraps each path-shaped word of plain text in a
 * `span` that names the reference, which the `span` renderer resolves through App Server. Words
 * inside links and code are left alone, as GFM has already turned web addresses into links.
 */
export function remarkProseFileReferences() {
  return (tree: MarkdownNode) => {
    markReferences(tree);
  };
}

function markReferences(parent: MarkdownNode) {
  if (!parent.children) return;
  const children: MarkdownNode[] = [];
  for (const child of parent.children) {
    if (child.type === "text" && child.value) {
      children.push(...splitText(child.value, child));
      continue;
    }
    if (!SKIPPED.has(child.type)) markReferences(child);
    children.push(child);
  }
  parent.children = children;
}

function splitText(text: string, original: MarkdownNode): MarkdownNode[] {
  const found = proseFileReferences(text);
  if (found.length === 0) return [original];
  const parts: MarkdownNode[] = [];
  let at = 0;
  for (const reference of found) {
    if (reference.start > at) parts.push({ type: "text", value: text.slice(at, reference.start) });
    parts.push({
      type: "agentFileReference",
      data: {
        hName: "span",
        hProperties: { [PROSE_REFERENCE_PROPERTY]: reference.location.path, [PROSE_LINE_PROPERTY]: reference.location.line },
      },
      children: [{ type: "text", value: text.slice(reference.start, reference.end) }],
    });
    at = reference.end;
  }
  if (at < text.length) parts.push({ type: "text", value: text.slice(at) });
  return parts;
}
