import { CircleX } from "lucide-react";
import type { ReactNode } from "react";
import type { ActivityStep, ActivityToolDetails } from "@openaide/app-shell-contracts";
import { cleanShellError, searchDetailInfo } from "../state/toolDetailsViewModel";
import { ToolPath } from "./ChatToolBlocks";

export function SearchToolDetails({
  details,
  fallbackPreview,
  step,
}: {
  details: ActivityToolDetails;
  fallbackPreview?: string;
  step: Extract<ActivityStep, { kind: "tool" }>;
}) {
  const info = searchDetailInfo(details, step, fallbackPreview);
  const failed = step.status === "error" || info.exitCode === 127 || Boolean(details.output?.stderr && !info.output);
  const noMatches = !failed && info.matchCount === 0;
  return (
    <div className={`activity-tool-details activity-tool-search-detail ${failed ? "failed" : noMatches ? "empty" : "matched"}`}>
      {failed ? (
        <div className="search-tool-failure">
          {info.command ? <code>{info.command}</code> : null}
          <p>
            <CircleX size={14} aria-hidden="true" />
            {cleanShellError(details.output?.stderr ?? info.output) || fallbackPreview || "Search failed."}
          </p>
        </div>
      ) : noMatches ? (
        <p className="search-tool-empty">
          {info.mode === "files" ? `No files matching ${info.query}` : `No matches in ${info.path}`}
        </p>
      ) : info.matches.length ? (
        // Matches gather under their file, named once, the way a search tool prints them.
        <div className="search-tool-results">
          {groupByFile(info.matches).map(([path, matches]) => (
            <section className="search-tool-result" key={path}>
              <ToolPath className="search-tool-file" label={matches[0]!.displayPath} path={path} />
              <pre className="search-tool-code">
                {matches.map((match, index) => (
                  <span className="search-tool-code-line" key={`${match.lineNumber}-${index}`}>
                    <span className="search-tool-line-number">{match.lineNumber}</span>
                    <span className="search-tool-line-text">{highlightSearchText(match.text, info.query)}</span>
                  </span>
                ))}
              </pre>
            </section>
          ))}
        </div>
      ) : (
        <div className="search-tool-files">
          {info.fileResults.map((result) => (
            <ToolPath
              className="search-tool-file search-tool-file-row"
              key={result.path}
              label={result.displayPath}
              path={result.path}
            />
          ))}
        </div>
      )}
    </div>
  );
}

function highlightSearchText(text: string, query: string): ReactNode[] {
  if (!query) return [text];
  const index = text.toLowerCase().indexOf(query.toLowerCase());
  if (index < 0) return [text];
  return [
    text.slice(0, index),
    <mark key="match">{text.slice(index, index + query.length)}</mark>,
    text.slice(index + query.length),
  ];
}

function groupByFile<T extends { path: string }>(matches: T[]): [string, T[]][] {
  const groups = new Map<string, T[]>();
  for (const match of matches) groups.set(match.path, [...(groups.get(match.path) ?? []), match]);
  return [...groups];
}
