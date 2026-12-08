import { describe, expect, it } from "vitest";
import {
  chatMarkdownFileLocation,
  inlineFileReferenceCandidate,
  proseFileReferences,
  markdownFileLocation,
  pathLikeFileLocation,
  relativeMarkdownHref,
} from "./fileViewerReferences";

describe("path-like Agent File References", () => {
  it("opens relative source paths and line suffixes that agents write in inline code", () => {
    expect(pathLikeFileLocation("deploy/local-web.sh")).toEqual({ path: "deploy/local-web.sh" });
    expect(pathLikeFileLocation("tool_details.rs:134")).toEqual({ path: "tool_details.rs", line: 134 });
    expect(pathLikeFileLocation("/home/user/docs")).toEqual({ path: "/home/user/docs" });
  });

  it("does not treat commands, ports, dotted identifiers, or protocol methods as files", () => {
    expect(pathLikeFileLocation("npm run web:dev")).toBeUndefined();
    expect(pathLikeFileLocation("5474")).toBeUndefined();
    expect(pathLikeFileLocation("OPENAIDE_WEB_PORT")).toBeUndefined();
    expect(pathLikeFileLocation("server.listen")).toBeUndefined();
    expect(pathLikeFileLocation(".com")).toBeUndefined();
    expect(pathLikeFileLocation("fileViewer/open")).toBeUndefined();
    expect(pathLikeFileLocation("tool.openPath")).toBeUndefined();
  });
});

describe("markdown file locations", () => {
  it("keeps absolute markdown hrefs including Windows paths", () => {
    expect(markdownFileLocation("/home/dev/app/README.md:12")).toEqual({
      path: "/home/dev/app/README.md",
      line: 12,
    });
    expect(markdownFileLocation("C:/Users/example/project/src/main.ts")).toEqual({
      path: "C:/Users/example/project/src/main.ts",
    });
  });

  it("leaves relative and https hrefs for the File Viewer handle path", () => {
    expect(markdownFileLocation("notes.md")).toBeUndefined();
    expect(relativeMarkdownHref("notes.md")).toBe("notes.md");
    expect(relativeMarkdownHref("https://example.com")).toBeUndefined();
  });

  it("opens Chat markdown links that are workspace-relative file hrefs", () => {
    expect(chatMarkdownFileLocation("deploy/local-web.sh")).toEqual({ path: "deploy/local-web.sh" });
    expect(chatMarkdownFileLocation("README.md:12")).toEqual({ path: "README.md", line: 12 });
    expect(chatMarkdownFileLocation("#L12")).toBeUndefined();
    expect(chatMarkdownFileLocation("https://example.com")).toBeUndefined();
  });
});

describe("inline file reference candidates", () => {
  it("offers any file type for App Server to resolve and marks absolute paths", () => {
    expect(inlineFileReferenceCandidate("cv/resume_v2.pdf")).toEqual({ location: { path: "cv/resume_v2.pdf" }, absolute: false });
    expect(inlineFileReferenceCandidate("./notes.typ:3")).toEqual({ location: { path: "notes.typ", line: 3 }, absolute: false });
    expect(inlineFileReferenceCandidate("Composer.tsx")).toEqual({ location: { path: "Composer.tsx" }, absolute: false });
    expect(inlineFileReferenceCandidate("/srv/app/run.log")).toEqual({ location: { path: "/srv/app/run.log" }, absolute: true });
  });

  it("opens a line range at its first line", () => {
    expect(inlineFileReferenceCandidate("package.json:8-15")).toEqual({ location: { path: "package.json", line: 8 }, absolute: false });
    expect(inlineFileReferenceCandidate("/srv/app/main.rs:27-74")).toEqual({ location: { path: "/srv/app/main.rs", line: 27 }, absolute: true });
    expect(chatMarkdownFileLocation("README.md:12-20")).toEqual({ path: "README.md", line: 12 });
  });

  it("keeps folders and home paths for App Server, which knows both", () => {
    expect(inlineFileReferenceCandidate("docs/")).toEqual({ location: { path: "docs/" }, absolute: false });
    expect(inlineFileReferenceCandidate("~/.ssh/config")).toEqual({ location: { path: "~/.ssh/config" }, absolute: false });
  });

  it("skips words, commands, URLs and the current or parent folder", () => {
    expect(inlineFileReferenceCandidate("useState")).toBeUndefined();
    expect(inlineFileReferenceCandidate("npm run build")).toBeUndefined();
    expect(inlineFileReferenceCandidate("https://example.com/a.pdf")).toBeUndefined();
    expect(inlineFileReferenceCandidate(".")).toBeUndefined();
    expect(inlineFileReferenceCandidate("..")).toBeUndefined();
    expect(inlineFileReferenceCandidate("../")).toBeUndefined();
  });
});

describe("prose file references", () => {
  const words = (text: string) => proseFileReferences(text).map(({ start, end, location }) => ({ word: text.slice(start, end), location }));

  it("finds words with a slash or a short extension, without the punctuation around them", () => {
    expect(words("Edit docs/web.md. Then run (scripts/check.sh) on index.html:12, and \"README.md\"!")).toEqual([
      { word: "docs/web.md", location: { path: "docs/web.md" } },
      { word: "scripts/check.sh", location: { path: "scripts/check.sh" } },
      { word: "index.html:12", location: { path: "index.html", line: 12 } },
      { word: "README.md", location: { path: "README.md" } },
    ]);
  });

  it("keeps folders, home and absolute paths, and drops a leading ./", () => {
    expect(words("See prototypes/ and ~/notes.txt or /etc/hosts and ./src/main.ts")).toEqual([
      { word: "prototypes/", location: { path: "prototypes/" } },
      { word: "~/notes.txt", location: { path: "~/notes.txt" } },
      { word: "/etc/hosts", location: { path: "/etc/hosts" } },
      { word: "./src/main.ts", location: { path: "src/main.ts" } },
    ]);
  });

  it("skips web addresses, email addresses, numbers, versions and plain words", () => {
    expect(words("Visit https://example.com/a.md or www.example.com, mail me@example.com about v0.12 and 1.5 and 3/4 or // and done.")).toEqual([]);
  });
});
