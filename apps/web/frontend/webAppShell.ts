import { withComputerPreferences } from "../../../packages/frontend/src/shells/computerPreferences";
import {
  settingsTabFromValue,
  type HostToWebviewMessage,
  type SettingsTabId,
} from "@openaide/app-shell-contracts";
import type { FrontendShell } from "../../../packages/frontend/src/services/frontendShell";
import { androidConnectionSettings } from "./androidConnectionSettings";
import openAideIconUrl from "../../vscode-extension/media/openaide.png";
import {
  createWebTaskNotificationManager,
  type WebTaskNotificationEnvironment,
} from "../../../packages/frontend/src/shells/webTaskNotifications";
import type { WebviewBootstrap } from "../../../packages/frontend/src/state/surfaceTypes";
import {
  appServerConnection,
  shellPreferences,
  subscribeWindowMessages,
} from "../../../packages/frontend/src/shells/domBootstrap";
import type { HostChannelMessage } from "../../../packages/frontend/src/state/postHostMessage";
import { clientInstanceIdForBootstrap } from "../../../packages/frontend/src/services/backendInitialization";
import { uploadFileOverHttp } from "../../../packages/frontend/src/services/fileUploadHttp";
import { readFileViewerContentOverHttp } from "../../../packages/frontend/src/services/fileViewerContentHttp";
import { reportUserActivity } from "../../../packages/frontend/src/services/clientActivity";
import { createShellAppearance } from "../../../packages/frontend/src/services/shellAppearance";
import {
  createRuntimeLogger,
  safeWebviewTelemetryFields,
} from "../src/runtime-logger.mjs";
import { writeBrowserClipboardText } from "../../../packages/frontend/src/shells/browserClipboard";
import { createWebSecretStore } from "./webSecretVault";
import { createWebSecretMessageHandler } from "./webSecrets";
import { createWebComputers } from "./webComputers";
import { COMPUTER_PARAMETER, OWN_COMPUTER, addressOn } from "../src/page-computer-address.mjs";

const WEB_ROUTE_EVENT = "openaide:webRoute";
const logger = createRuntimeLogger("openaide-webview");

/**
 * A path of this page's App Server. It sits beside the endpoint the server gave the
 * page: this computer's, or the paired computer's the page opened on (ADR-0082).
 */
function appServerPath(route: string): string {
  const connection = appServerConnection();
  const endpoint = connection?.kind === "webProxy" ? connection.endpointUrl : "/__openaide-app-server/probe";
  return `${endpoint.replace(/\/probe$/, "")}/${route}`;
}
function openWebExternal(url: string) {
  usableExternalWindow(window.open(url, "_blank", "noopener,noreferrer"));
}

function usableExternalWindow(opened: Window | null): Window | null {
  if (!opened || opened.closed || opened === window) return null;
  try {
    if (opened.location.origin === window.location.origin && !opened.location.href.startsWith("about:")) {
      return null;
    }
  } catch {
    // Cross-origin windows are fine; we only need to navigate them later.
  }
  return opened;
}

/** Browser-history adapter owned by the Web App composition boundary. */
export function createWebAppShell(): FrontendShell {
  const handleSecretMessage = createWebSecretMessageHandler(
    createWebSecretStore(),
    (event, fields) => logger.info(event, fields),
  );
  const themeStorageKey = "openaide.web.theme";
  const appearance = createShellAppearance({
    body: document.body,
    storage: window.localStorage,
    storageKey: themeStorageKey,
    systemTheme: window.matchMedia?.("(prefers-color-scheme: dark)"),
    subscribeStoredTheme(listener) {
      window.addEventListener("storage", (event) => {
        if (event.key === themeStorageKey) listener(event.newValue);
      });
    },
  });
  const bootstrap = () => webBootstrapForLocation();
  const connectionSettings = androidConnectionSettings(window);
  // The paired computer this page opened on; undefined on the Web App's own (ADR-0082).
  const pinned = document.body.dataset.computerId || undefined;
  // In a browser every address this page moves to names its computer, so reloading the tab
  // stays on it. The Android App keeps its computer natively, so its addresses stay plain.
  const pageAddress = connectionSettings ? (route: string) => route : (route: string) => addressOn(route, pinned);
  if (!connectionSettings) nameComputerInAddress(pageAddress, pinned);
  const post = (message: HostChannelMessage) => {
    switch (message.type) {
      case "webview.telemetry":
        logger.info("webview_telemetry", safeWebviewTelemetryFields(message.payload));
        return;
      case "secret.transaction.apply":
      case "secret.transaction.commit":
      case "secret.transaction.rollback":
      case "secret.keys.request":
      case "appServer.serverRequest":
        void handleSecretMessage(message).then((result) => {
          if (result) postMessage(result);
        });
        return;
      default:
        return;
    }
  };
  // `returnState` marks an entry that its close action leaves with Back, as Settings does.
  // `replace` takes the current entry's place. Moving between New Task routes (the start page
  // included) always does, so Back never steps through New Task twice.
  const navigate = (route: string, returnState: Record<string, true> | null = null, replace = false) => {
    const path = pageAddress(route);
    if (window.location.pathname + window.location.search === path) return;
    const enteringSettings = route.startsWith("/settings") && window.location.pathname !== "/settings";
    if (route.startsWith("/settings") && isSettingsPath(window.location.pathname)) window.history.replaceState(window.history.state, "", path);
    else if (replace || (isNewTaskPath(route) && isNewTaskLocation())) window.history.replaceState(returnState, "", path);
    else window.history.pushState(enteringSettings ? { openaideSettingsReturn: true } : returnState, "", path);
    publishRoute();
  };
  const publishRoute = () => {
    window.dispatchEvent(new CustomEvent(WEB_ROUTE_EVENT, { detail: bootstrap() }));
  };
  // The Android App's WebView has no Notification API and pauses while hidden, so the
  // app's background service presents Task Attention Events natively instead.
  const taskNotifications = connectionSettings ? undefined : createWebTaskNotificationManager(
    webTaskNotificationEnvironment((taskId) => navigate(`/task/${encodeURIComponent(taskId)}`)),
  );
  // The Android App keeps its computers natively; in a browser the Web App's server keeps them (ADR-0082).
  const computers = connectionSettings?.computers ?? withComputerPreferences(createWebComputers({
    pinned,
    fetch: (input, init) => window.fetch(input, init),
    // Replaces this history entry, as the reload it stands for did.
    open: (computer) => window.location.replace(addressOn(window.location.pathname + window.location.search, computer)),
    log: (level, event, fields) => logger[level](event, fields),
  }), window);
  return {
    appearance,
    connectionSettings,
    computers,
    bootstrap,
    clipboard: { writeText: writeBrowserClipboardText },
    // The Android App opens its camera for a capture input; browsers vary, and Chrome already offers one.
    ...(connectionSettings ? { photoCapture: true as const } : {}),
    // TODO: rename desktopUpdates to appUpdates across the shell contract; the Android App provides it too.
    ...(connectionSettings ? { desktopUpdates: connectionSettings.appUpdates } : {}),
    sentFiles: {
      sentFileAction: "download",
      openSentFile({ attachmentIndex, label, messageId, taskId }) {
        const search = new URLSearchParams({
          attachmentIndex: String(attachmentIndex),
          clientInstanceId: clientInstanceIdForBootstrap(bootstrap()),
          messageId,
          taskId,
        });
        const link = document.createElement("a");
        link.href = `${appServerPath("download")}?${search}`;
        link.download = label;
        link.click();
      },
    },
    supportExports: {
      async save({ fileHandleId, label }) {
        const search = new URLSearchParams({
          clientInstanceId: clientInstanceIdForBootstrap(bootstrap()),
          fileHandleId,
        });
        const link = document.createElement("a");
        link.href = `${appServerPath("download")}?${search}`;
        link.download = label;
        link.click();
        return "saved";
      },
    },
    files: {
      kind: "webUpload",
      upload: (taskId, file, onProgress, signal, options) =>
        uploadFileOverHttp({
          target: { url: appServerPath("upload") },
          taskId,
          file,
          kind: options?.kind,
          clientInstanceId: clientInstanceIdForBootstrap(bootstrap()),
          onProgress,
          signal,
          log: (level, event, fields) => logger[level](event, fields),
        }),
    },
    messages: { post, subscribe: subscribeWindowMessages },
    navigation: {
      openNewTask: (projectId) => navigate(newTaskPath(projectId)),
      openNativeSession: (agentId, nativeSessionId) => navigate(nativeSessionPath(agentId, nativeSessionId)),
      openSettings: (agentId, returnToNewTask, projectId, settingsTab, settingsIntent) =>
        navigate(settingsPath(agentId, returnToNewTask, projectId, settingsTab, settingsIntent)),
      openTask: (taskId, _title, _agentId, options) => navigate(`/task/${encodeURIComponent(taskId)}`, null, options?.replace),
      openProjectFiles: (projectId) => navigate(projectFilesPath(projectId), { openaideProjectFilesReturn: true }),
      closeProjectFiles(projectId) {
        if (window.history.state?.openaideProjectFilesReturn) window.history.back();
        else {
          // Reached by reload or a link, so there is no entry of ours behind it to go back to.
          window.history.replaceState(null, "", pageAddress(newTaskPath(projectId)));
          publishRoute();
        }
      },
      closeSettings(taskId, projectId) {
        if (window.history.state?.openaideSettingsReturn) window.history.back();
        else {
          window.history.replaceState(null, "", pageAddress(taskId ? `/task/${encodeURIComponent(taskId)}` : newTaskPath(projectId)));
          publishRoute();
        }
      },
      replaceSettingsTab(tab) {
        replaceSettingsSearch(publishRoute, pageAddress, (search) => {
          search.set("tab", tab);
          if (tab !== "agents") search.delete("agentId");
        });
      },
      replaceSettingsAgent(agentId) {
        replaceSettingsSearch(publishRoute, pageAddress, (search) => {
          if (!search.get("tab")) search.set("tab", "agents");
          if (agentId) search.set("agentId", agentId);
          else search.delete("agentId");
        });
      },
      subscribe(listener) {
        const onRoute = (event: Event) => {
          const detail = event instanceof CustomEvent ? event.detail : undefined;
          listener(isWebviewBootstrap(detail) ? detail : bootstrap());
        };
        const onPopState = () => listener(bootstrap());
        window.addEventListener(WEB_ROUTE_EVENT, onRoute);
        window.addEventListener("popstate", onPopState);
        return () => {
          window.removeEventListener(WEB_ROUTE_EVENT, onRoute);
          window.removeEventListener("popstate", onPopState);
        };
      },
    },
    recovery: {
      openExternal: openWebExternal,
      reload: () => window.location.reload(),
    },
    terminals: {
      socketUrl() {
        const url = new URL(appServerPath("terminal"), window.location.href);
        url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
        return url.toString();
      },
    },
    fileViewer: true,
    fileViewerDownloads: {
      async save({ handle, label, operationId }, signal) {
        const search = new URLSearchParams({
          clientInstanceId: clientInstanceIdForBootstrap(bootstrap()),
          fileViewerHandle: handle,
          operationId,
        });
        const url = `${appServerPath("download")}?${search}`;
        // Only a metadata check uses fetch: file bytes stream directly to the browser's
        // download manager, without buffering a potentially large artifact in the renderer.
        const ready = await fetch(`${url}&check=1`, {
          credentials: "same-origin",
          cache: "no-store",
          signal: AbortSignal.any([signal, AbortSignal.timeout(15_000)]),
        });
        if (ready.status !== 204) {
          switch (ready.status) {
            case 400: return "notAFile";
            case 401:
            case 403: return "permissionDenied";
            case 404: return "notFound";
            default: return "unavailable";
          }
        }
        signal.throwIfAborted();
        const link = document.createElement("a");
        link.href = url;
        link.download = label;
        link.click();
        return "started";
      },
    },
    fileViewerContent: {
      async read({ handle, maxBytes, operationId }, signal) {
        const search = new URLSearchParams({
          clientInstanceId: clientInstanceIdForBootstrap(bootstrap()),
          fileViewerHandle: handle,
          operationId,
          preview: "1",
        });
        return readFileViewerContentOverHttp(
          `${appServerPath("download")}?${search}`,
          { credentials: "same-origin" },
          maxBytes,
          signal,
        );
      },
    },
    reportUserActivity: connectionSettings
      ? (connection) => {
          const id = connectionSettings.notificationClientId();
          if (id) reportUserActivity(connection, id);
        }
      : reportUserActivity,
    taskNotifications,
  };
}

/** Adapts browser-profile storage, focus, permissions, and cross-tab messaging. */
function webTaskNotificationEnvironment(openTask: (taskId: string) => void): WebTaskNotificationEnvironment {
  const coordination = crossTabNotificationCoordination();
  return {
    storage: window.localStorage,
    notificationIconUrl: openAideIconUrl,
    now: () => Date.now(),
    isFocused: () => document.visibilityState === "visible"
      && typeof document.hasFocus === "function"
      && document.hasFocus(),
    notificationsSupported: () => typeof window.Notification === "function",
    notificationPermission: () => window.Notification?.permission ?? "default",
    requestNotificationPermission: () => window.Notification.requestPermission(),
    showNotification(title, options, onClick) {
      try {
        const notification = new window.Notification(title, options);
        notification.addEventListener("click", onClick);
        return { close: () => notification.close() };
      } catch (error) {
        logger.warn("desktop_notification_failed", {
          error_name: error instanceof Error ? error.name : "Error",
        });
        return { close: () => undefined };
      }
    },
    focusWindow: () => window.focus(),
    openTask: (taskId) => openTask(taskId),
    subscribeFocus(listener) {
      const heartbeat = typeof window.setInterval === "function"
        ? window.setInterval(listener, 10_000)
        : undefined;
      window.addEventListener("focus", listener);
      window.addEventListener("blur", listener);
      window.addEventListener("pagehide", listener);
      document.addEventListener?.("visibilitychange", listener);
      return () => {
        if (heartbeat !== undefined) window.clearInterval(heartbeat);
        window.removeEventListener("focus", listener);
        window.removeEventListener("blur", listener);
        window.removeEventListener("pagehide", listener);
        document.removeEventListener?.("visibilitychange", listener);
      };
    },
    publish: coordination.publish,
    subscribeMessages: coordination.subscribe,
  };
}

function crossTabNotificationCoordination() {
  const channel = typeof window.BroadcastChannel === "function"
    ? new window.BroadcastChannel("openaide.taskNotifications")
    : undefined;
  const storageKey = "openaide.desktopNotifications.message";
  const listeners = new Set<(message: unknown) => void>();
  const onMessage = (event: MessageEvent) => {
    for (const listener of listeners) listener(event.data);
  };
  const onStorage = (event: StorageEvent) => {
    if (event.key !== storageKey || !event.newValue) return;
    try {
      const envelope = JSON.parse(event.newValue) as { message?: unknown };
      for (const listener of listeners) listener(envelope.message);
    } catch {
      logger.warn("desktop_notification_coordination_invalid");
    }
  };
  channel?.addEventListener("message", onMessage);
  if (!channel) window.addEventListener("storage", onStorage);

  return {
    publish(message: unknown) {
      if (channel) {
        channel.postMessage(message);
        return;
      }
      try {
        window.localStorage.setItem(storageKey, JSON.stringify({
          nonce: `${Date.now()}-${Math.random()}`,
          message,
        }));
      } catch (error) {
        logger.warn("desktop_notification_coordination_failed", {
          error_name: error instanceof Error ? error.name : "Error",
        });
      }
    },
    subscribe(listener: (message: unknown) => void) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
        if (listeners.size > 0) return;
        channel?.removeEventListener("message", onMessage);
        channel?.close();
        if (!channel) window.removeEventListener("storage", onStorage);
      };
    },
  };
}

function postMessage(message: HostToWebviewMessage) {
  window.setTimeout(() => window.dispatchEvent(new MessageEvent("message", { data: message })), 0);
}

function webBootstrapForLocation(): WebviewBootstrap {
  const pathname = window.location.pathname;
  const shared = {
    shell: { kind: "web", navigationMode: "project" } as const,
    preferences: shellPreferences(),
    appServerConnection: appServerConnection(),
  };
  if (isSettingsPath(pathname)) {
    const search = new URLSearchParams(window.location.search);
    return {
      surface: "settings",
      settingsTab: settingsTabFromSearch(),
      settingsIntent: settingsIntentFromSearch(search),
      settingsAgentId: search.get("agentId") ?? undefined,
      returnToNewTask: search.get("returnToNewTask") === "true",
      projectId: search.get("projectId") ?? undefined,
      ...shared,
    };
  }
  if (pathname === "/archive" || pathname.startsWith("/archive/")) {
    return { surface: "navigation", archived: true, ...shared };
  }
  const taskMatch = /^\/task\/([^/]+)\/?$/.exec(pathname);
  if (taskMatch) return { surface: "task", taskId: decodeURIComponent(taskMatch[1]), ...shared };
  const nativeSessionMatch = /^\/session\/([^/]+)\/([^/]+)\/?$/.exec(pathname);
  if (nativeSessionMatch) {
    return {
      surface: "nativeSession",
      agentId: decodeURIComponent(nativeSessionMatch[1]),
      nativeSessionId: decodeURIComponent(nativeSessionMatch[2]),
      ...shared,
    };
  }
  if (pathname === "/new-task" || pathname.startsWith("/new-task/")) {
    const search = new URLSearchParams(window.location.search);
    const projectId = search.get("projectId") ?? undefined;
    return {
      surface: "task",
      newTaskRoute: true,
      projectId,
      ...(projectId && search.get("view") === "files" ? { projectFiles: true } : {}),
      ...shared,
    };
  }
  return { surface: "task", ...shared };
}

function isSettingsPath(pathname: string) {
  return pathname === "/settings" || pathname.startsWith("/settings/");
}

function replaceSettingsSearch(
  publishRoute: () => void,
  pageAddress: (route: string) => string,
  mutate: (search: URLSearchParams) => void,
) {
  if (!isSettingsPath(window.location.pathname)) return;
  const search = new URLSearchParams(window.location.search);
  mutate(search);
  const query = search.toString();
  const next = pageAddress(query ? `/settings?${query}` : "/settings");
  if (`${window.location.pathname}${window.location.search}` === next) return;
  window.history.replaceState(window.history.state, "", next);
  publishRoute();
}

/**
 * Makes the address name the computer this page opened on. A new tab's address names
 * none, and an address naming a computer no longer paired opened on the Web App's own,
 * so either is replaced in place before anything reads or reloads it.
 */
function nameComputerInAddress(pageAddress: (route: string) => string, pinned: string | undefined) {
  const current = window.location.pathname + window.location.search;
  const named = pageAddress(current);
  if (named === current) return;
  const previous = new URLSearchParams(window.location.search).get(COMPUTER_PARAMETER);
  window.history.replaceState(window.history.state, "", named + window.location.hash);
  logger.info("web_page_address_named_computer", {
    target: pinned ? "computer" : "this_device",
    previous: previous === null ? "none" : previous === (pinned ?? OWN_COMPUTER) ? "same" : "other",
  });
}

function settingsTabFromSearch() {
  return settingsTabFromValue(new URLSearchParams(window.location.search).get("tab"));
}

/** A New Task route: the start page or `/new-task`, but not the Project files page riding on it. */
function isNewTaskPath(path: string) {
  const url = new URL(path, "http://route.invalid");
  if (url.pathname !== "/" && url.pathname !== "/new-task" && !url.pathname.startsWith("/new-task/")) return false;
  return url.searchParams.get("view") !== "files";
}

function isNewTaskLocation() {
  return isNewTaskPath(window.location.pathname + window.location.search);
}

function newTaskPath(projectId?: string) {
  return projectId ? `/new-task?projectId=${encodeURIComponent(projectId)}` : "/new-task";
}

/** The files page rides on the New Task path, which every Web host already serves. */
function projectFilesPath(projectId: string) {
  return `${newTaskPath(projectId)}&view=files`;
}

function nativeSessionPath(agentId: string, nativeSessionId: string) {
  return `/session/${encodeURIComponent(agentId)}/${encodeURIComponent(nativeSessionId)}`;
}

function settingsPath(
  agentId?: string,
  returnToNewTask?: boolean,
  projectId?: string,
  settingsTab?: SettingsTabId,
  settingsIntent?: import("@openaide/app-shell-contracts").SettingsIntent,
) {
  const search = new URLSearchParams();
  if (settingsTab) search.set("tab", settingsTab);
  if (agentId) search.set("agentId", agentId);
  if (returnToNewTask) search.set("returnToNewTask", "true");
  if (projectId) search.set("projectId", projectId);
  if (settingsIntent?.kind === "openSupportExport") {
    search.set("intent", settingsIntent.kind);
    search.set("intentRequestId", settingsIntent.requestId);
  }
  const query = search.toString();
  return query ? `/settings?${query}` : "/settings";
}

function settingsIntentFromSearch(search: URLSearchParams): import("@openaide/app-shell-contracts").SettingsIntent | undefined {
  const requestId = search.get("intentRequestId");
  return search.get("intent") === "openSupportExport" && requestId
    ? { kind: "openSupportExport", requestId }
    : undefined;
}

function isWebviewBootstrap(value: unknown): value is WebviewBootstrap {
  if (!value || typeof value !== "object") return false;
  const candidate = value as { surface?: unknown; shell?: { kind?: unknown; navigationMode?: unknown } };
  const validSurface = candidate.surface === "navigation"
    || candidate.surface === "nativeSession"
    || candidate.surface === "task"
    || candidate.surface === "settings";
  return validSurface
    && candidate.shell?.kind === "web"
    && candidate.shell.navigationMode === "project";
}
