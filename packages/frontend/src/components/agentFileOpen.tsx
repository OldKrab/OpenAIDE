import { createContext, useContext } from "react";
import { postHostMessage } from "../services/hostBridge";

export type OpenAgentFileReference = (path: string, line?: number) => void;

export const AgentFileOpenContext = createContext<OpenAgentFileReference | undefined>(undefined);

export function useAgentFileOpen(): OpenAgentFileReference | undefined {
  return useContext(AgentFileOpenContext);
}

/** Opens a path Chat named in the Task's file panel, or asks the App Shell host when there is none. */
export function activateAgentFileReference(openFile: OpenAgentFileReference | undefined, path: string, line?: number) {
  if (openFile) {
    openFile(path, line);
    return;
  }
  postHostMessage({ type: "tool.openPath", payload: { path, line } });
}
