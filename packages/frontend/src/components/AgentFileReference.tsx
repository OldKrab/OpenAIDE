import type { ComponentProps, ReactNode } from "react";
import type { AgentFileLocation } from "../state/fileViewerReferences";
import { activateAgentFileReference, useAgentFileOpen } from "./agentFileOpen";
import { FileReferenceChooser } from "./FileReferenceChooser";
import { useFileReferenceState } from "./fileReferenceResolver";

/**
 * A path the Agent wrote, in inline code or in plain text, rendered by what App Server says it
 * names in the Task Workspace: one file or folder becomes a link, several become a chooser, and
 * nothing leaves `plain`. Until the answer arrives the reference shows as `plain`, so a path
 * that names nothing never flashes as a link. `fallback` is linked instead when there is no
 * Task Workspace to ask (`unchecked`), as outside a Task.
 */
export function AgentFileReference({ children, className, element, fallback, location, plain, ...props }: {
  children: ReactNode;
  element: "code" | "span";
  fallback?: AgentFileLocation;
  location: AgentFileLocation;
  plain: ReactNode;
} & Omit<ComponentProps<"code">, "children" | "onClick" | "onKeyDown">) {
  const openFile = useAgentFileOpen();
  const state = useFileReferenceState(location.path);
  const linked = (target: AgentFileLocation) => (
    <FileLink {...props} className={className} element={element} onOpen={() => activateAgentFileReference(openFile, target.path, target.line)}>
      {children}
    </FileLink>
  );
  if (state.kind === "unchecked") return fallback ? linked(fallback) : <>{plain}</>;
  if (state.kind !== "found") return <>{plain}</>;
  const [only] = state.matches;
  // A folder has no lines; it opens in the file tree.
  const target = (path: string, directory: boolean) => ({ path, line: directory ? undefined : location.line });
  if (only && state.matches.length === 1 && state.total === 1) return linked(target(only.path, only.directory));
  const Element = element;
  return (
    <FileReferenceChooser
      matches={state.matches}
      onChoose={(match) => {
        const chosen = target(match.path, match.directory);
        activateAgentFileReference(openFile, chosen.path, chosen.line);
      }}
      reference={location.path}
      total={state.total}
    >
      <Element {...props} className={["agent-file-ref", className].filter(Boolean).join(" ")}>{children}</Element>
    </FileReferenceChooser>
  );
}

function FileLink({ children, className, element: Element, onOpen, ...props }: {
  children: ReactNode;
  element: "code" | "span";
  onOpen: () => void;
} & Omit<ComponentProps<"code">, "children" | "onClick" | "onKeyDown">) {
  return (
    <Element
      {...props}
      className={["agent-file-ref", className].filter(Boolean).join(" ")}
      onClick={(event) => {
        event.preventDefault();
        onOpen();
      }}
      onKeyDown={(event) => {
        if (event.key !== "Enter" && event.key !== " ") return;
        event.preventDefault();
        onOpen();
      }}
      role="link"
      tabIndex={0}
    >
      {children}
    </Element>
  );
}
