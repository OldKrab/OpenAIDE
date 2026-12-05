import type { ActivityStep, ActivityToolDetails, ActivityToolValue, NormalizedMessage, PermissionOption } from "@openaide/app-shell-contracts";
import { displayCommand } from "../state/toolCommandViewModel";
import { editDiffLines, type EditDetailLine } from "../state/toolEditViewModel";
import { splitToolLines } from "../state/toolCommandViewModel";

type Permission = Extract<NormalizedMessage, { kind: "permission" }>;
type ToolStep = Extract<ActivityStep, { kind: "tool" }>;

/** Everything the Tool will use, in reading order. Nothing is chosen over something else. */
export type PermissionSection =
  | { kind: "command"; text: string; cwd?: string }
  | { kind: "file"; path: string; state?: string; lines: EditDetailLine[]; added?: number; removed?: number; left: number }
  | { kind: "plan"; text: string }
  | { kind: "field"; name?: string; text: string };

/**
 * A person decides from this text. The Tool's details are its best source, but the App Server has
 * already collapsed whitespace in a command and hidden words after secret-looking names.
 */
export function permissionSections(permission: Permission, details: ActivityToolDetails | undefined, tool: ToolStep | undefined, title: string | undefined): PermissionSection[] {
  const sections: PermissionSection[] = [];
  const input = details?.input;
  const command = displayCommand(input?.command);
  if (command) sections.push({ kind: "command", text: command, cwd: input?.cwd });
  const planTool = permission.tool_call.kind === "switch_mode";
  const said = new Set<string>();
  for (const part of details?.content ?? []) {
    if (part.kind === "diff") {
      said.add(part.path);
      sections.push(fileSection(part));
    }
  }
  const field = (name: string | undefined, text: string | undefined) => {
    if (!text || said.has(text)) return;
    said.add(text);
    sections.push({ kind: "field", name, text });
  };
  field("Address", input?.url);
  field("Path", input?.path);
  field("Search", input?.query);
  for (const query of input?.queries ?? []) field("Search", query);
  for (const { name, value } of input?.fields ?? []) {
    const text = valueText(value);
    if (text === title || (name === "command" && text === command)) continue;
    if (planTool && name === "plan") sections.push({ kind: "plan", text });
    else sections.push({ kind: "field", name, text });
  }
  for (const { path, line } of details?.locations ?? []) if (!said.has(path)) { said.add(path); sections.push({ kind: "field", name: "Path", text: line ? `${path}:${line}` : path }); }
  if (!command && input?.cwd && sections.length) sections.push({ kind: "field", name: "Folder", text: input.cwd });
  for (const part of details?.content ?? []) {
    if (part.kind === "text") { if (planTool) sections.push({ kind: "plan", text: part.text }); else field(undefined, part.text); }
    else if (part.kind === "resource") { field("Resource", part.uri); field(undefined, part.text); }
    else if (part.kind === "unsupported") field("Attachment", part.uri ?? part.content_type);
    else if (part.kind === "image" || part.kind === "audio") field("Attachment", part.media_type);
  }
  if (sections.length) return sections;
  const raw = permission.tool_call.title.trim();
  const option = permission.options.map((candidate) => candidate.label.match(/`([^`]+)`/)?.[1]).find(Boolean);
  const generic = raw.toLowerCase() === "tool call" || raw.toLowerCase() === "external_directory";
  return [{ kind: "command", text: (generic ? permission.scope ?? option ?? "" : raw) || tool?.input_summary || permission.title, cwd: input?.cwd }];
}

function fileSection(diff: { path: string; old_text?: string; new_text: string }): PermissionSection {
  const before = diff.old_text ? splitToolLines(diff.old_text) : [], after = diff.new_text ? splitToolLines(diff.new_text) : [];
  const base = { kind: "file" as const, path: diff.path, state: diff.old_text === undefined || diff.old_text === null ? "New file" : !diff.new_text ? "Emptied" : diff.old_text === diff.new_text ? "No text change" : undefined };
  // The shared diff reads an empty text as one empty line.
  if (!before.length || !after.length) {
    const kind = after.length ? "add" as const : "remove" as const, lines = after.length ? after : before;
    return { ...base, left: 0, added: after.length, removed: before.length, lines: lines.map((text) => ({ kind, prefix: "", text })) };
  }
  const rows = editDiffLines({ ...diff, kind: "diff" });
  const cut = rows.find((row) => row.kind === "omitted");
  const lines = rows.filter((row) => row.kind !== "omitted");
  // A diff that was cut has no honest count.
  return { ...base, lines, left: cut?.kind === "omitted" ? cut.count : 0, ...(cut ? {} : { added: lines.filter((line) => line.kind === "add").length, removed: lines.filter((line) => line.kind === "remove").length }) };
}

function valueText(value: ActivityToolValue): string {
  if (value.kind === "redacted") return "[redacted]";
  if (value.kind === "null") return "null";
  if (value.kind === "array") return `[${value.items.map(valueText).join(", ")}]`;
  if (value.kind === "object") return `{ ${value.fields.map((field) => `${field.name}: ${valueText(field.value)}`).join(", ")} }`;
  return String(value.value);
}

/** Text that cannot be seen, or that turns other text around, is written out. */
export function visibleText(text: string) {
  return text
    .replace(/\r\n/g, "\n")
    .replace(/(?! )[\p{Cc}\p{Cf}\p{Z}\p{Default_Ignorable_Code_Point}]/gu, (char) => char === "\n" || char === "\t" ? char : `⟨U+${char.codePointAt(0)!.toString(16).toUpperCase().padStart(4, "0")}⟩`)
    .replace(/(\S)([ \t]{9,})/g, (_all, last: string, spaces: string) => `${last} ⟨${spaces.length} spaces⟩ `)
    .replace(/(?:[ \t]*\n){3,}/g, (all) => `\n⟨${all.split("\n").length - 2} empty lines⟩\n`);
}

/** One filled answer only when the Agent offers exactly one way to allow just this. */
export function permissionAnswers(options: PermissionOption[], known: boolean): { primary?: PermissionOption; reject?: PermissionOption; rest: PermissionOption[] } {
  const once = options.filter((option) => option.kind === "allow_once");
  if (once.length !== 1 || !known) return { rest: options };
  const rejects = options.filter((option) => option.kind === "reject_once" || option.kind === "reject_always");
  const reject = rejects.length === 1 && rejects[0].kind === "reject_once" ? rejects[0] : undefined;
  return { primary: once[0], reject, rest: options.filter((option) => option !== once[0] && option !== reject) };
}
