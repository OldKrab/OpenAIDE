import { withComputerPreferences } from "../../../packages/frontend/src/shells/computerPreferences";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";
import {
  isPermissionGranted,
  onAction,
  removeActive,
  requestPermission,
  sendNotification,
} from "@tauri-apps/plugin-notification";
import { openUrl } from "@tauri-apps/plugin-opener";
import { mapProtocolTaskSummary } from "../../../packages/frontend/src/state/appServerProtocolMapping";
import { CLIENT_DETACH, type AppServerSession, type TaskSummary } from "@openaide/app-server-client";
import type { HostToWebviewMessage, SettingsIntent, SettingsTabId } from "@openaide/app-shell-contracts";
import type { FrontendShell } from "../../../packages/frontend/src/services/frontendShell";
import { computerSwitch } from "../../../packages/frontend/src/services/computerSwitch";
import { reportUserActivity } from "../../../packages/frontend/src/services/clientActivity";
import { createShellAppearance } from "../../../packages/frontend/src/services/shellAppearance";
import type { PostHostMessage } from "../../../packages/frontend/src/state/postHostMessage";
import type { WebviewBootstrap } from "../../../packages/frontend/src/state/surfaceTypes";
import { quitDesktop } from "./desktopQuitLifecycle";
import { createDesktopProjectPicker } from "./desktopProjectPicker";
import { createDesktopServerRecovery } from "./desktopServerRecovery";
import { createDesktopComputers } from "./desktopComputers";
import { createDesktopUpdates } from "./desktopUpdates";
import { localHttpRouteUrl, type DesktopBootstrap, type LocalHttpConnection } from "./desktopBootstrap";
import { desktopCommandForKeyboardEvent, type DesktopCommand, type DesktopSurfaceCommand } from "./desktopCommands";
import { createDesktopSupportExports } from "./desktopSupportExports";
import { createDesktopFileViewerContent, desktopPdfRendererDocumentUrl } from "./desktopFileViewer";
import { createDesktopFileUploads } from "./desktopFileUploads";
import { createDesktopSecretMessageHandler } from "./desktopSecrets";
import { createDesktopTaskNotifications, type DesktopNotificationHost } from "./desktopTaskNotifications";
import {
  takeThisComputerTask,
  THIS_COMPUTER_ATTENTION_EVENT,
  THIS_COMPUTER_ATTENTION_SNAPSHOT,
  watchThisComputerAttention,
} from "./desktopThisComputerAttention";

type DesktopRoute =
  | { surface: "nativeSession"; agentId: string; nativeSessionId: string; projectId?: string }
  | { surface: "settings"; projectId?: string; settingsAgentId?: string; settingsTab?: SettingsTabId; settingsIntent?: SettingsIntent; returnToNewTask?: boolean }
  | { surface: "task"; projectId?: string; taskId?: string; projectFiles?: boolean };

/** Adapts the native Desktop host to the shared Frontend shell seam. */
export function createDesktopShell(
  host: DesktopBootstrap,
  session: AppServerSession,
  /** The App Server endpoint in use now; it changes when Desktop replaces the App Server. */
  connection: () => LocalHttpConnection,
): FrontendShell {
  document.body.dataset.platform = host.platform;
  const nativeWindow = getCurrentWindow();
  const nativeWebview = getCurrentWebview();
  // Desktop always runs this computer's App Server, even while the window uses a
  // paired computer's (ADR-0070), so return-to-app restores it here. The
  // subscription lives as long as the WebView. Native focus is the reliable
  // machine-resume signal on macOS, and re-broadcasting it as `openaide:resume`
  // also wakes the shared transport and restarts suspended animations.
  // This computer's App Server, and an SSH Computer's forward and App Server,
  // are this shell's to restore; a paired computer's gateway reopens on its own.
  const remote = Boolean(host.remoteComputer);
  createDesktopServerRecovery({ invoke });
  void nativeWindow.onFocusChanged(({ payload: focused }) => {
    if (focused) window.dispatchEvent(new Event("openaide:resume"));
  });
  let backgroundSyncSequence = 0;
  let nativeZoomSequence = 0;
  let nativeZoomInFlight = false;
  let quitAttempt: { operationId: string; startedAt: number } | undefined;
  const commandListeners = new Set<(command: DesktopSurfaceCommand) => void>();
  let unzoomedViewport: ViewportSize | undefined;
  const syncNativeBackground = (theme: "light" | "dark") => {
    const operationId = `desktop-background-${++backgroundSyncSequence}`;
    const startedAt = performance.now();
    const color = theme === "dark" ? "#1f1f1f" : "#f8fafc";
    console.info(`desktop_window_background_sync_started operation_id=${operationId} theme=${theme}`);
    void Promise.all([
      nativeWindow.setBackgroundColor(color),
      nativeWebview.setBackgroundColor(color),
    ]).then(() => {
      console.info(
        `desktop_window_background_sync_completed operation_id=${operationId} outcome=success duration_ms=${Math.round(performance.now() - startedAt)}`,
      );
    }).catch(() => {
      console.warn(
        `desktop_window_background_sync_completed operation_id=${operationId} outcome=failure error_kind=native_background_sync duration_ms=${Math.round(performance.now() - startedAt)}`,
      );
    });
  };
  const appearance = createShellAppearance({
    body: document.body,
    onResolvedThemeChange: syncNativeBackground,
    storage: window.localStorage,
    storageKey: "dev.openaide.desktop-development.theme",
    systemTheme: window.matchMedia("(prefers-color-scheme: dark)"),
  });
  const desktopUpdates = createDesktopUpdates({
    invoke,
    listen,
    openReleaseNotes: async (version) => {
      const operationId = `desktop-release-notes-${crypto.randomUUID()}`;
      const startedAt = performance.now();
      console.info(`desktop_release_notes_open_started operation_id=${operationId} attempt_count=1`);
      try {
        if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(version)) {
          throw new Error("Desktop release version is invalid.");
        }
        await openUrl(`https://github.com/OldKrab/OpenAIDE/releases/tag/v${version}`);
        console.info(
          `desktop_release_notes_open_completed operation_id=${operationId} outcome=success duration_ms=${Math.round(performance.now() - startedAt)} attempt_count=1`,
        );
      } catch (error) {
        console.warn(
          `desktop_release_notes_open_completed operation_id=${operationId} outcome=failure error_kind=external_url_open duration_ms=${Math.round(performance.now() - startedAt)} attempt_count=1`,
        );
        throw error;
      }
    },
    ownsAppServer: !remote,
    reload: () => window.location.reload(),
    session,
  });
  // A click on this computer's notification switched here to open its Task.
  const arrivedTaskId = remote ? undefined : takeThisComputerTask(window.sessionStorage, Date.now());
  let route: DesktopRoute = arrivedTaskId ? { surface: "task", taskId: arrivedTaskId } : { surface: "task" };
  const routeListeners = new Set<(bootstrap: WebviewBootstrap) => void>();
  const messageListeners = new Set<(message: HostToWebviewMessage) => void>();
  const handleSecretMessage = createDesktopSecretMessageHandler(invoke);
  const publishRoute = () => {
    const next = routeBootstrap(route, host.clientInstanceId);
    for (const listener of routeListeners) listener(next);
  };
  const navigate = (next: DesktopRoute) => {
    route = next;
    publishRoute();
  };
  // Where closing the Project files page returns; Desktop has no history to go back through.
  let projectFilesReturn: DesktopRoute | undefined;

  const handleDesktopCommand = (payload: DesktopCommand) => {
    if (payload === "quit") {
      if (quitAttempt) {
        // A repeated Quit press is an explicit force request: a hung detach or
        // session close must never leave the native app running.
        console.warn(
          `desktop_quit_forced operation_id=${quitAttempt.operationId} outcome=force_exit duration_ms=${Math.round(performance.now() - quitAttempt.startedAt)}`,
        );
        void invoke("complete_desktop_quit");
        return;
      }
      const attempt = {
        operationId: `desktop-quit-${crypto.randomUUID()}`,
        startedAt: performance.now(),
      };
      quitAttempt = attempt;
      console.info(`desktop_quit_started operation_id=${attempt.operationId}`);
      void quitDesktop({
        requestDetach: () => session.request(CLIENT_DETACH, {}),
        closeSession: () => session.close(),
        beforeExit: (detachOutcome) => {
          console.info(
            `desktop_quit_completed operation_id=${attempt.operationId} outcome=success detach_outcome=${detachOutcome} duration_ms=${Math.round(performance.now() - attempt.startedAt)}`,
          );
        },
        exitApp: () => invoke("complete_desktop_quit"),
      });
      return;
    }
    for (const listener of commandListeners) listener(payload);
  };
  void listen<DesktopCommand>("desktop-command", ({ payload }) => {
    handleDesktopCommand(payload);
  }).then(() => {
    void invoke<boolean>("desktop_take_pending_quit")
      .then((pending) => {
        if (pending) handleDesktopCommand("quit");
      })
      .catch(() => undefined);
  }).catch(() => undefined);
  window.addEventListener("keydown", (event) => {
    const command = desktopCommandForKeyboardEvent(event);
    if (!command) return;
    event.preventDefault();
    for (const listener of commandListeners) listener(command);
  });

  const post: PostHostMessage = (message) => {
    if (message.type === "webview.telemetry") {
      void invoke("record_desktop_telemetry", { payload: message.payload });
      return;
    }
    if (message.type === "secret.transaction.apply"
      || message.type === "secret.transaction.commit"
      || message.type === "secret.transaction.rollback"
      || message.type === "secret.keys.request"
      || message.type === "appServer.serverRequest") {
      void handleSecretMessage(message).then((result) => {
        if (!result) return;
        for (const listener of messageListeners) listener(result);
      });
    }
  };

  const pickProjectFolder = createDesktopProjectPicker({
    confirm: (message) => window.confirm(message),
    invoke,
    openDirectory: () => open({ directory: true, multiple: false }),
  });
  const toggleMaximize = async () => {
    if (host.platform !== "macos") {
      await nativeWindow.toggleMaximize();
      return;
    }
    if (nativeZoomInFlight) return;
    nativeZoomInFlight = true;
    const operationId = `desktop-native-zoom-${++nativeZoomSequence}`;
    const startedAt = performance.now();
    console.info(`desktop_native_zoom_started operation_id=${operationId}`);
    let presentation: Animation | undefined;
    try {
      const before = viewportSize();
      await invoke("prepare_desktop_native_zoom");
      const prepared = viewportSize();
      const expanding = prepared.width !== before.width || prepared.height !== before.height;
      if (expanding) unzoomedViewport = before;
      const target = expanding ? prepared : unzoomedViewport;

      // AppKit blocks WebKit's viewport updates during `zoom:`. Keep the real
      // native window animation, but let its already-composited root layer
      // visually follow the frame while WebKit is unable to run layout.
      presentation = target
        ? createNativeZoomPresentation(before, target, expanding)
        : undefined;
      await nextAnimationFrame();
      await nextAnimationFrame();
      presentation?.play();
      await invoke("perform_desktop_native_zoom");
      await nextAnimationFrame();
      presentation?.cancel();
      console.info(
        `desktop_native_zoom_completed operation_id=${operationId} outcome=success duration_ms=${Math.round(performance.now() - startedAt)}`,
      );
    } catch {
      presentation?.cancel();
      console.warn(
        `desktop_native_zoom_completed operation_id=${operationId} outcome=failure error_kind=native_zoom duration_ms=${Math.round(performance.now() - startedAt)}`,
      );
    } finally {
      nativeZoomInFlight = false;
    }
  };

  const notificationHost: DesktopNotificationHost = {
    storage: window.localStorage,
    isPermissionGranted,
    requestPermission,
    sendNotification,
    removeActive,
    onAction,
    initiallyFocused: () => document.hasFocus(),
    isFocused: () => nativeWindow.isFocused(),
    onFocusChanged: (listener) => nativeWindow.onFocusChanged(({ payload }) => listener(payload)),
    focusedTaskId: () => route.surface === "task" ? route.taskId : undefined,
    async focusWindow() {
      await nativeWindow.unminimize();
      await nativeWindow.show();
      await nativeWindow.setFocus();
    },
    openTask: (taskId) => navigate({ surface: "task", taskId }),
    now: () => Date.now(),
    record: (event, fields) => {
      void invoke("record_desktop_webview_log", { event, fields }).catch(() => undefined);
    },
  };
  const computers = withComputerPreferences(createDesktopComputers(invoke, () => leaveForAnotherComputer(session)), window);
  if (remote) {
    watchThisComputerAttention({
      notifications: (storage, openTask) => createDesktopTaskNotifications({
        ...notificationHost,
        storage,
        openTask,
        // None of this computer's Tasks is in the window, so none is in sight.
        focusedTaskId: () => undefined,
        source: "thisComputer",
        idBase: THIS_COMPUTER_NOTIFICATION_ID_BASE,
      }),
      storage: window.localStorage,
      session: window.sessionStorage,
      snapshot: async () => (await invoke<TaskSummary[] | null>(THIS_COMPUTER_ATTENTION_SNAPSHOT))
        ?.map(task => mapProtocolTaskSummary(task)) ?? null,
      listen: (handler) => listen<{ tasks: TaskSummary[] }>(THIS_COMPUTER_ATTENTION_EVENT, ({ payload }) => {
        handler(payload.tasks.map(task => mapProtocolTaskSummary(task)));
      }),
      switcher: computerSwitch(computers),
      now: () => Date.now(),
    });
  }
  return {
    appearance,
    backendConnection: () => session,
    desktopWindow: {
      platform: host.platform,
      close: () => nativeWindow.close(),
      minimize: () => nativeWindow.minimize(),
      startDragging: () => nativeWindow.startDragging(),
      toggleMaximize,
    },
    // The environment belongs to this computer, so it is offered only while this computer is in use.
    desktopRuntime: host.platform === "windows" && !remote ? {
      snapshot: () => ({
        active: host.runtimeEnvironment,
        wslDistros: host.runtimeOptions.wslDistros,
      }),
      select: (environment) => invoke("set_desktop_runtime_environment", { environment }),
    } : undefined,
    computers,
    desktopUpdates,
    desktopCommands: {
      subscribe(listener) {
        commandListeners.add(listener);
        return () => commandListeners.delete(listener);
      },
    },
    bootstrap: () => routeBootstrap(route, host.clientInstanceId),
    messages: {
      post,
      subscribe(listener) {
        messageListeners.add(listener);
        return () => messageListeners.delete(listener);
      },
    },
    supportExports: createDesktopSupportExports(invoke),
    // TODO: add `sentFiles` so a sent file can be saved from Desktop. It needs a native save
    // that streams to disk; the support-export save holds the whole file in memory.
    files: createDesktopFileUploads(connection, host.clientInstanceId),
    navigation: {
      openNewTask: (projectId) => navigate({ surface: "task", projectId }),
      openNativeSession: (agentId, nativeSessionId, projectId) => navigate({
        surface: "nativeSession",
        agentId,
        nativeSessionId,
        projectId,
      }),
      openSettings: (settingsAgentId, returnToNewTask, projectId, settingsTab, settingsIntent) => navigate({
        surface: "settings",
        projectId,
        returnToNewTask,
        settingsAgentId,
        settingsTab,
        settingsIntent,
      }),
      openTask: (taskId) => navigate({ surface: "task", taskId }),
      openProjectFiles(projectId) {
        if (!(route.surface === "task" && route.projectFiles)) projectFilesReturn = route;
        navigate({ surface: "task", projectId, projectFiles: true });
      },
      closeProjectFiles(projectId) {
        if (!(route.surface === "task" && route.projectFiles && route.projectId === projectId)) return;
        navigate(projectFilesReturn ?? { surface: "task", projectId });
        projectFilesReturn = undefined;
      },
      replaceSettingsTab(settingsTab) {
        if (route.surface !== "settings") return;
        navigate({
          ...route,
          settingsTab,
          settingsAgentId: settingsTab === "agents" ? route.settingsAgentId : undefined,
        });
      },
      replaceSettingsAgent(settingsAgentId) {
        if (route.surface !== "settings") return;
        navigate({
          ...route,
          settingsTab: route.settingsTab ?? "agents",
          settingsAgentId,
        });
      },
      subscribe(listener) {
        routeListeners.add(listener);
        return () => routeListeners.delete(listener);
      },
    },
    // The native picker lists this computer's folders, which a paired computer cannot open.
    projects: remote ? undefined : { pickFolder: pickProjectFolder },
    recovery: {
      openExternal: (url) => { void openUrl(url); },
      reload: () => window.location.reload(),
    },
    terminals: {
      socketUrl() {
        const url = localHttpRouteUrl(connection().endpointUrl, "terminal");
        if (!url) throw new Error("The App Server endpoint has no Terminal route.");
        url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
        return url.toString();
      },
      // The native Quit asks before closing Terminals, from this count (`desktop_quit.rs`).
      openCountChanged(count) {
        void invoke("desktop_set_open_terminals", { count }).catch(() => undefined);
      },
    },
    fileViewer: true,
    fileViewerContent: createDesktopFileViewerContent(connection, host.clientInstanceId),
    pdfRendererDocumentUrl: desktopPdfRendererDocumentUrl(host.platform),
    reportUserActivity,
    taskNotifications: createDesktopTaskNotifications(notificationHost),
  };
}

/** Clear of the window manager's ids, which count up from 1 for the life of the page. */
const THIS_COMPUTER_NOTIFICATION_ID_BASE = 1_000_000;
const SWITCH_DETACH_TIMEOUT_MS = 1_000;
const SWITCH_DETACH_ATTEMPTS = 2;

/**
 * Detaches from the App Server the window leaves, so this computer's App Server
 * does not keep a client for a window that moved on (a lingering one would also
 * refuse a Desktop Update until it expires), then reloads onto the one now in
 * use. A detach that did not answer is tried once more. A paired computer's link
 * is already closed, so its detach fails at once and changes nothing.
 */
async function leaveForAnotherComputer(session: AppServerSession) {
  const startedAt = performance.now();
  let outcome = "detachFailed";
  let attempt = 0;
  while (attempt < SWITCH_DETACH_ATTEMPTS && outcome !== "detached") {
    attempt += 1;
    outcome = await detachWithin(session, SWITCH_DETACH_TIMEOUT_MS);
  }
  console.info(`desktop_computer_switch_window_reload outcome=${outcome} attempt_count=${attempt} duration_ms=${Math.round(performance.now() - startedAt)}`);
  window.location.reload();
}

async function detachWithin(session: AppServerSession, timeoutMs: number) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const outcome = await Promise.race([
    session.request(CLIENT_DETACH, {}).then(() => "detached", () => "detachFailed"),
    new Promise<string>((resolve) => { timer = setTimeout(() => resolve("detachTimeout"), timeoutMs); }),
  ]);
  clearTimeout(timer);
  return outcome;
}

function nextAnimationFrame() {
  return new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
}

type ViewportSize = { height: number; width: number };

function viewportSize(): ViewportSize {
  return { height: window.innerHeight, width: window.innerWidth };
}

function createNativeZoomPresentation(
  current: ViewportSize,
  target: ViewportSize,
  expanding: boolean,
) {
  const root = document.getElementById("root");
  if (!root || target.width <= 0 || target.height <= 0) return undefined;
  const compact = expanding ? current : target;
  const expanded = expanding ? target : current;
  const compactTransform = `scale(${compact.width / expanded.width}, ${compact.height / expanded.height})`;
  const compactFrame = { transform: compactTransform, transformOrigin: "top left" };
  const expandedFrame = { transform: "scale(1, 1)", transformOrigin: "top left" };
  const animation = root.animate(
    expanding
      ? [compactFrame, expandedFrame]
      : [expandedFrame, compactFrame],
    {
      duration: 260,
      easing: "cubic-bezier(0.42, 0, 0.58, 1)",
      fill: "both",
    },
  );
  animation.pause();
  animation.currentTime = 0;
  return animation;
}

function routeBootstrap(
  route: DesktopRoute,
  clientInstanceId: string,
): WebviewBootstrap {
  return {
    ...route,
    clientInstanceId,
    preferences: { composer_submit_shortcut: "mod_enter" },
    shell: { kind: "desktop", navigationMode: "project" },
  };
}
