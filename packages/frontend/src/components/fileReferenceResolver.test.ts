import { describe, expect, it, vi } from "vitest";
import type { FileReferenceResolution } from "@openaide/app-server-client";
import { FileReferenceResolver, fileReferenceResolverFor } from "./fileReferenceResolver";

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const drainNow = (drain: () => void) => queueMicrotask(drain);

/** App Server's answer: each reference names the paths `names` gives it, or nothing. */
function answering(names: Record<string, string[]>) {
  return (references: string[]): FileReferenceResolution[] => references.map((reference) => {
    const paths = names[reference] ?? [];
    return { reference, matches: paths.map((path) => ({ path, directory: false })), total: paths.length };
  });
}

describe("fileReferenceResolverFor", () => {
  it("keeps answers when a Task view mounts again on the same connection", () => {
    const connection = { request: vi.fn() };
    const first = fileReferenceResolverFor(connection, "task-1");

    expect(fileReferenceResolverFor(connection, "task-1")).toBe(first);
    expect(fileReferenceResolverFor(connection, "task-2")).not.toBe(first);
    expect(fileReferenceResolverFor({ request: vi.fn() }, "task-1")).not.toBe(first);
  });
});

describe("FileReferenceResolver", () => {
  it("asks about the references of one tick together and remembers what they name", async () => {
    const resolve = vi.fn(async (references: string[]) => answering({
      "resume.pdf": ["cv/resume.pdf"],
      "index.html": ["web/index.html", "index.html"],
    })(references));
    const resolver = new FileReferenceResolver(resolve, Date.now, drainNow);
    const changed = vi.fn();
    resolver.subscribe(changed);

    resolver.request("resume.pdf");
    resolver.request("index.html");
    resolver.request("tool.openPath");
    resolver.request("resume.pdf");
    expect(resolver.state("resume.pdf")).toEqual({ kind: "pending" });
    await settle();

    expect(resolve).toHaveBeenCalledOnce();
    expect(resolve).toHaveBeenCalledWith(["resume.pdf", "index.html", "tool.openPath"]);
    expect(resolver.state("resume.pdf")).toEqual({
      kind: "found",
      matches: [{ path: "cv/resume.pdf", directory: false }],
      total: 1,
    });
    expect(resolver.state("index.html")).toMatchObject({ kind: "found", total: 2 });
    expect(resolver.state("tool.openPath")).toEqual({ kind: "none" });
    expect(changed).toHaveBeenCalled();
    // A snapshot read twice without a change is the same object, as useSyncExternalStore needs.
    expect(resolver.state("index.html")).toBe(resolver.state("index.html"));

    resolver.request("resume.pdf");
    resolver.request("tool.openPath");
    await settle();
    expect(resolve).toHaveBeenCalledOnce();
  });

  it("asks about a reference that named nothing again later, since the Agent may create it", async () => {
    let now = 1_000;
    const resolve = vi.fn(async (references: string[]) => answering({})(references));
    const resolver = new FileReferenceResolver(resolve, () => now, drainNow);

    resolver.request("out/report.md");
    await settle();
    now += 16_000;
    resolve.mockResolvedValueOnce(answering({ "out/report.md": ["out/report.md"] })(["out/report.md"]));
    resolver.request("out/report.md");
    await settle();

    expect(resolve).toHaveBeenCalledTimes(2);
    expect(resolver.state("out/report.md")).toMatchObject({ kind: "found", total: 1 });
  });

  it("lets references from later ticks share one request until the window closes", async () => {
    const resolve = vi.fn(async (references: string[]) => answering({})(references));
    let closeWindow: (() => void) | undefined;
    const resolver = new FileReferenceResolver(resolve, Date.now, (drain) => {
      closeWindow = drain;
    });

    resolver.request("row/one.md");
    await settle();
    resolver.request("row/two.md");
    await settle();
    expect(resolve).not.toHaveBeenCalled();

    closeWindow?.();
    await settle();

    expect(resolve).toHaveBeenCalledOnce();
    expect(resolve).toHaveBeenCalledWith(["row/one.md", "row/two.md"]);
  });

  it("sends one request at a time and groups what arrives meanwhile", async () => {
    const answers: ((resolutions: FileReferenceResolution[]) => void)[] = [];
    const resolve = vi.fn((_references: string[]) => new Promise<FileReferenceResolution[]>((done) => answers.push(done)));
    const resolver = new FileReferenceResolver(resolve, Date.now, drainNow);

    resolver.request("a.md");
    await settle();
    resolver.request("b.md");
    resolver.request("c.md");
    await settle();
    expect(resolve).toHaveBeenCalledOnce();

    answers[0](answering({})(["a.md"]));
    await settle();

    expect(resolve).toHaveBeenCalledTimes(2);
    expect(resolve).toHaveBeenLastCalledWith(["b.md", "c.md"]);
    answers[1](answering({ "c.md": ["docs/c.md"] })(["b.md", "c.md"]));
    await settle();
    expect(resolver.state("c.md")).toMatchObject({ kind: "found" });

    resolver.request("d.md");
    await settle();
    expect(resolve).toHaveBeenCalledTimes(3);
  });

  it("waits between the requests of a long backlog", async () => {
    const resolve = vi.fn(async (references: string[]) => answering({})(references));
    const windows: Array<() => void> = [];
    const resolver = new FileReferenceResolver(resolve, Date.now, (drain) => windows.push(drain));

    for (let index = 0; index < 150; index += 1) resolver.request(`file-${index}.md`);
    windows.shift()?.();
    await settle();
    expect(resolve).toHaveBeenCalledOnce();
    expect(resolve.mock.calls[0]?.[0]).toHaveLength(100);
    expect(windows).toHaveLength(1);

    // References from the wait join the request it ends in.
    resolver.request("late.md");
    windows.shift()?.();
    await settle();
    expect(resolve).toHaveBeenCalledTimes(2);
    expect(resolve.mock.calls[1]?.[0]).toHaveLength(51);
    expect(windows).toHaveLength(0);

    // The queue is empty, so the next reference opens a new window.
    resolver.request("later.md");
    expect(windows).toHaveLength(1);
  });

  it("drops queued references instead of retrying through a failure", async () => {
    let reject: ((error: Error) => void) | undefined;
    const resolve = vi.fn((_references: string[]) => new Promise<FileReferenceResolution[]>((_done, fail) => {
      reject = fail;
    }));
    const resolver = new FileReferenceResolver(resolve, () => 1_000, drainNow);

    resolver.request("a.md");
    await settle();
    resolver.request("b.md");
    reject?.(new Error("unavailable"));
    await settle();

    expect(resolve).toHaveBeenCalledOnce();
    expect(resolver.state("b.md")).toEqual({ kind: "none" });
  });

  it("leaves references unlinked for a while after a failed request", async () => {
    let now = 1_000;
    const resolve = vi.fn(async (_references: string[]): Promise<FileReferenceResolution[]> => {
      throw new Error("unavailable");
    });
    const resolver = new FileReferenceResolver(resolve, () => now, drainNow);

    resolver.request("a.md");
    await settle();
    resolver.request("b.md");
    await settle();

    expect(resolve).toHaveBeenCalledOnce();
    expect(resolver.state("b.md")).toEqual({ kind: "none" });
    now += 61_000;
    expect(resolver.state("b.md")).toEqual({ kind: "pending" });
  });
});
