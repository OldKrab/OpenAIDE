import type { AppPreferencesRecord } from "./preferences.js";
import type { SettingsTabId } from "./preferences.js";

export type WebviewSurfaceKind = "navigation" | "nativeSession" | "task" | "settings";

export type AppShellBootstrap = {
  kind: "desktop" | "web" | "vscodeExtension";
  /** Selects Project Navigation or current-Project Task Navigation independently of transport. */
  navigationMode: "project" | "currentProject";
};

/** The carrier a shell offers for the App Server session; absent means HTTP. */
export type WebviewAppServerTransport = "http" | "webSocket";

export type WebviewAppServerConnection = {
  kind: "localHttp";
  endpointUrl: string;
  authToken: string;
  transport?: WebviewAppServerTransport;
} | {
  kind: "webProxy";
  endpointUrl: string;
  transport?: WebviewAppServerTransport;
};

/** One-shot presentation request carried by any App Shell into Settings. */
export type SettingsIntent = {
  kind: "openSupportExport";
  requestId: string;
};

export type WebviewBootstrap = {
  surface: WebviewSurfaceKind;
  /** App Shell-owned presentation and protocol identity. */
  shell: AppShellBootstrap;
  /** Host-issued identity unique to this webview instance. */
  clientInstanceId?: string;
  /** App Shell-owned editor focus used only to highlight Task Navigation. */
  focusedTaskId?: string | null;
  taskId?: string;
  agentId?: string;
  nativeSessionId?: string;
  /** The shell explicitly routed to New Task rather than the generic start page. */
  newTaskRoute?: boolean;
  projectId?: string;
  /**
   * With `surface: "task"` and `projectId` but no `taskId`: that Project's files page, shown over
   * its New Task. Only shells that implement `openProjectFiles` route to it.
   */
  projectFiles?: boolean;
  /** Ordered Project Contexts visible in a multi-root App Shell navigation surface. */
  projectIds?: string[];
  settingsTab?: SettingsTabId;
  settingsIntent?: SettingsIntent;
  /** Agent detail and return intent supplied by a recovery entry point. */
  settingsAgentId?: string;
  returnToNewTask?: boolean;
  preferences?: AppPreferencesRecord;
  appServerConnection?: WebviewAppServerConnection;
};
