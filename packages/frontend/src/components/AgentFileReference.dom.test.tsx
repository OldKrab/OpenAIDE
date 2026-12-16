// @vitest-environment jsdom

import { act, type ReactElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, it, onTestFinished, vi } from "vitest";
import type { FileReferenceMatch, FileReferenceResolution } from "@openaide/app-server-client";
import { AgentMarkdown } from "./AgentMarkdown";
import { AgentFileOpenContext } from "./agentFileOpen";
import { FileReferenceResolver, FileReferenceResolverContext, fileReferenceResolverFor } from "./fileReferenceResolver";

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(() => {
  document.body.replaceChildren();
  delete document.body.dataset.shell;
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

type Names = Record<string, { matches: Array<string | FileReferenceMatch>; total?: number }>;

/** A resolver whose App Server answers from `names`; any other reference names nothing. */
function resolverAnswering(names: Names) {
  const resolve = vi.fn(async (references: string[]): Promise<FileReferenceResolution[]> => references.map((reference) => {
    const named = names[reference];
    const matches = (named?.matches ?? []).map((match) => (typeof match === "string" ? { path: match, directory: false } : match));
    return { reference, matches, total: named?.total ?? matches.length };
  }));
  return { resolve, resolver: new FileReferenceResolver(resolve, Date.now, (drain) => queueMicrotask(drain)) };
}

async function render(root: Root, element: ReactElement) {
  await act(async () => root.render(element));
  // Lets the queued request run and its answer render.
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
}

function mount() {
  const container = document.createElement("div");
  document.body.append(container);
  return createRoot(container);
}

function inTask(resolver: FileReferenceResolver | null | undefined, openFile: (path: string, line?: number) => void, markdown: ReactElement) {
  return (
    <AgentFileOpenContext.Provider value={openFile}>
      <FileReferenceResolverContext.Provider value={resolver}>{markdown}</FileReferenceResolverContext.Provider>
    </AgentFileOpenContext.Provider>
  );
}

const texts = (elements: Iterable<Element>) => [...elements].map((element) => element.textContent);

it("links inline code to the one file it names and leaves the rest copyable", async () => {
  const { resolve, resolver } = resolverAnswering({ "resume.pdf": { matches: ["cv/resume.pdf"] } });
  const openFile = vi.fn();
  await render(mount(), inTask(resolver, openFile, (
    <AgentMarkdown text={"See `resume.pdf:3`, `src/missing.ts` and `/api/me`."} />
  )));

  expect(resolve).toHaveBeenCalledWith(["resume.pdf", "src/missing.ts", "/api/me"]);
  const links = document.querySelectorAll('[role="link"]');
  expect(texts(links)).toEqual(["resume.pdf:3"]);
  // An absolute path that names nothing is code to copy, not a link.
  expect(texts(document.querySelectorAll('code[title="Copy"]'))).toEqual(["src/missing.ts", "/api/me"]);

  await act(async () => (links[0] as HTMLElement).click());
  expect(openFile).toHaveBeenCalledWith("cv/resume.pdf", 3);
});

it("offers the files a name matches and opens the one chosen", async () => {
  const { resolver } = resolverAnswering({
    "index.html": {
      matches: [
        { path: "site/new/index.html", directory: false, modifiedAtMs: Date.now() - 2 * 3_600_000 },
        { path: "a/index.html", directory: false },
      ],
      total: 23,
    },
  });
  const openFile = vi.fn();
  await render(mount(), inTask(resolver, openFile, <AgentMarkdown text={"Open `index.html:4`."} />));

  expect(document.querySelector('[role="link"]')).toBeNull();
  const trigger = document.querySelector<HTMLButtonElement>('[aria-label="Files matching index.html"]')!;
  expect(trigger.textContent).toBe("index.html:4");
  await act(async () => trigger.click());

  const menu = document.querySelector<HTMLElement>('[role="menu"]')!;
  const rows = menu.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not([aria-disabled="true"])');
  expect(texts(rows)).toEqual(["index.htmlsite/new2h ago", "index.htmla"]);
  // The count of the rest is not a choice.
  expect(texts(menu.querySelectorAll('[role="menuitem"][aria-disabled="true"]'))).toEqual(["21 more files match"]);

  await act(async () => rows[1]!.click());
  expect(openFile).toHaveBeenCalledWith("a/index.html", 4);
});

it("offers the matches in a bottom sheet on a phone", async () => {
  document.body.dataset.shell = "web";
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: true, media: query, addEventListener() {}, removeEventListener() {} }));
  // jsdom has no modal dialogs; the sheet only needs `open` to follow them.
  const dialog = HTMLDialogElement.prototype as Partial<HTMLDialogElement>;
  dialog.showModal = function (this: HTMLDialogElement) { this.setAttribute("open", ""); };
  dialog.close = function (this: HTMLDialogElement) { this.removeAttribute("open"); };
  onTestFinished(() => {
    delete dialog.showModal;
    delete dialog.close;
  });
  const { resolver } = resolverAnswering({ ".env": { matches: ["api/.env", "web/.env"] } });
  const openFile = vi.fn();
  await render(mount(), inTask(resolver, openFile, <AgentMarkdown text={"Set it in `.env`."} />));

  await act(async () => document.querySelector<HTMLButtonElement>('[aria-label="Files matching .env"]')!.click());
  const sheet = document.querySelector<HTMLDialogElement>("dialog.bottom-sheet")!;
  expect(sheet.open).toBe(true);
  expect(sheet.querySelector("h2")?.textContent).toBe(".env");
  await act(async () => sheet.querySelectorAll<HTMLButtonElement>(".bottom-sheet-row")[1]!.click());
  expect(openFile).toHaveBeenCalledWith("web/.env", undefined);
});

it("links the paths in finished plain text that name something, folders without a line", async () => {
  const { resolve, resolver } = resolverAnswering({
    "docs/web.md": { matches: ["docs/web.md"] },
    "prototypes/": { matches: [{ path: "packages/frontend/prototypes", directory: true }] },
  });
  const openFile = vi.fn();
  await render(mount(), inTask(resolver, openFile, (
    <AgentMarkdown linkProseFiles text={"Edit docs/web.md. Then see and/or the prototypes/ folder at https://example.com/a.md."} />
  )));

  // The web address is a link already, so only the words are asked about.
  expect(resolve).toHaveBeenCalledWith(["docs/web.md", "and/or", "prototypes/"]);
  expect(document.querySelector("p")?.textContent).toBe("Edit docs/web.md. Then see and/or the prototypes/ folder at https://example.com/a.md.");
  const links = document.querySelectorAll<HTMLElement>('[role="link"]');
  expect(texts(links)).toEqual(["docs/web.md", "prototypes/"]);

  await act(async () => links[1]!.click());
  expect(openFile).toHaveBeenCalledWith("packages/frontend/prototypes", undefined);
});

it("asks about plain-text paths only once the reply has finished streaming", async () => {
  const { resolve, resolver } = resolverAnswering({ "docs/web.md": { matches: ["docs/web.md"] } });
  const root = mount();
  await render(root, inTask(resolver, vi.fn(), <AgentMarkdown linkProseFiles streaming text="Edit docs/web.md" />));
  expect(resolve).not.toHaveBeenCalled();
  expect(document.querySelector('[role="link"]')).toBeNull();

  await render(root, inTask(resolver, vi.fn(), <AgentMarkdown linkProseFiles text="Edit docs/web.md" />));
  expect(resolve).toHaveBeenCalledWith(["docs/web.md"]);
  expect(texts(document.querySelectorAll('[role="link"]'))).toEqual(["docs/web.md"]);
});

it("leaves plain text alone outside Chat or where no Task Workspace can answer", async () => {
  const { resolve, resolver } = resolverAnswering({ "docs/web.md": { matches: ["docs/web.md"] } });
  await render(mount(), inTask(resolver, vi.fn(), <AgentMarkdown text="Edit docs/web.md" />));
  await render(mount(), inTask(undefined, vi.fn(), <AgentMarkdown linkProseFiles text="Edit docs/web.md" />));

  expect(resolve).not.toHaveBeenCalled();
  expect(document.querySelector('[role="link"]')).toBeNull();
});

it("keeps paths plain when the server cannot resolve references", async () => {
  const connection = { request: vi.fn(), supports: () => false };
  const resolver = fileReferenceResolverFor(connection, "task-1");
  await render(mount(), inTask(resolver, vi.fn(), (
    <AgentMarkdown linkProseFiles text="See src/view.ts and `/api/me`." />
  )));
  expect(document.querySelector("p")?.textContent).toBe("See src/view.ts and /api/me.");
  expect(document.querySelector('[role="link"]')).toBeNull();
  expect(connection.request).not.toHaveBeenCalled();
});
