import { beforeEach, describe, expect, it, vi } from "vitest";

describe("host bridge", () => {
  beforeEach(() => {
    vi.resetModules();
    vi.unstubAllGlobals();
  });

  it("uses an App Shell-owned session instead of creating a browser transport", async () => {
    const session = { initialize: vi.fn() };
    const [{ installFrontendShell }, { getBackendConnection }] = await Promise.all([
      import("./frontendShell"),
      import("./hostBridge"),
    ]);
    installFrontendShell({
      backendConnection: () => session,
      bootstrap: () => ({ surface: "invalid" }),
    } as never);

    expect(getBackendConnection()).toBe(session);
  });

  it("adapts the VS Code message bridge as the Frontend AppServerSession", async () => {
    const posted: unknown[] = [];
    const listeners = new Map<string, (event: { data: unknown }) => void>();
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "vscodeExtension",
          navigationMode: "currentProject",
          surface: "navigation",
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: () => ({ postMessage: (message: unknown) => posted.push(message) }),
      addEventListener: (type: string, listener: (event: { data: unknown }) => void) => listeners.set(type, listener),
      removeEventListener: (type: string) => listeners.delete(type),
    });
    const [{ installFrontendShell }, { createVsCodeShell }, { getBackendConnection }] = await Promise.all([
      import("./frontendShell"),
      import("../../../../apps/vscode-extension/frontend/vsCodeShell"),
      import("./hostBridge"),
    ]);
    installFrontendShell(createVsCodeShell());

    const initialized = getBackendConnection()?.initialize({
      clientInstanceId: "renderer-id" as never,
      shell: { kind: "vscodeExtension" },
      requestedSurface: { kind: "home" },
    });
    expect(posted).toContainEqual(expect.objectContaining({
      type: "appServer.session.initialize",
      requestId: "request-1",
    }));
    listeners.get("message")?.({
      data: {
        type: "appServer.session.response",
        requestId: "request-1",
        result: initializeResult(),
      },
    });

    await expect(initialized).resolves.toEqual(initializeResult());
    expect(vi.isMockFunction(globalThis.fetch)).toBe(false);
  });

  it("exposes the VS Code folder-opening capability through the shell boundary", async () => {
    const posted: unknown[] = [];
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "vscodeExtension",
          navigationMode: "currentProject",
          surface: "navigation",
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: () => ({ postMessage: (message: unknown) => posted.push(message) }),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });
    const [{ installFrontendShell }, { createVsCodeShell }, { getWorkspaceCapability }] = await Promise.all([
      import("./frontendShell"),
      import("../../../../apps/vscode-extension/frontend/vsCodeShell"),
      import("./hostBridge"),
    ]);
    installFrontendShell(createVsCodeShell());

    getWorkspaceCapability()?.openFolder();

    expect(posted).toContainEqual({ type: "workspace.openFolder" });
  });

  it("correlates VS Code clipboard requests with host acknowledgments", async () => {
    const posted: unknown[] = [];
    const messageListeners: Array<(event: { data: unknown }) => void> = [];
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "vscodeExtension",
          navigationMode: "currentProject",
          surface: "navigation",
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: () => ({ postMessage: (message: unknown) => posted.push(message) }),
      addEventListener: (type: string, listener: (event: { data: unknown }) => void) => {
        if (type === "message") messageListeners.push(listener);
      },
      removeEventListener: vi.fn(),
    });
    const { createVsCodeShell } = await import("../../../../apps/vscode-extension/frontend/vsCodeShell");
    const shell = createVsCodeShell();

    const writing = shell.clipboard?.writeText("copy me");
    expect(posted).toContainEqual({
      type: "shell.clipboard.writeText",
      payload: { requestId: "clipboard-write-1", text: "copy me" },
    });

    for (const listener of messageListeners) {
      listener({
        data: {
          type: "shell.clipboard.writeText.result",
          payload: { requestId: "clipboard-write-1", ok: true },
        },
      });
    }
    await expect(writing).resolves.toBeUndefined();
  });

  it("passes a requested Settings tab through the VS Code shell boundary", async () => {
    const posted: unknown[] = [];
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "vscodeExtension",
          navigationMode: "currentProject",
          surface: "navigation",
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: () => ({ postMessage: (message: unknown) => posted.push(message) }),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });
    const [{ installFrontendShell }, { createVsCodeShell }, { openSettingsSurface }] = await Promise.all([
      import("./frontendShell"),
      import("../../../../apps/vscode-extension/frontend/vsCodeShell"),
      import("./hostBridge"),
    ]);
    installFrontendShell(createVsCodeShell());

    openSettingsSurface(undefined, undefined, "project_1", "troubleshooting", {
      kind: "openSupportExport",
      requestId: "diagnostics-1",
    });

    expect(posted).toContainEqual({
      type: "surface.openSettings",
      payload: {
        project_id: "project_1",
        settings_tab: "troubleshooting",
        settings_intent: { kind: "openSupportExport", requestId: "diagnostics-1" },
      },
    });
  });

  it("creates a direct LocalHttp BackendConnection from bootstrap endpoint info", async () => {
    const fetch = reliableFetch();
    vi.stubGlobal("fetch", fetch);
    vi.stubGlobal("crypto", { randomUUID: () => "client-local" });
    vi.stubGlobal("sessionStorage", memoryStorage());
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "vscodeExtension",
          navigationMode: "currentProject",
          surface: "navigation",
          appServerConnection: JSON.stringify({
            kind: "localHttp",
            endpointUrl: "http://127.0.0.1:4321/probe",
            authToken: "token-1",
          }),
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      location: { pathname: "/" },
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const { getBackendConnection } = await installedHostBridge();
    const connection = getBackendConnection();

    await connection?.initialize({
      clientInstanceId: "client-local" as never,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
    });

    expect(fetch).toHaveBeenCalledWith(
      "http://127.0.0.1:4321/probe",
      expect.objectContaining({
        headers: expect.objectContaining({
          Authorization: "Bearer token-1",
          "X-OpenAIDE-Connection-Id": "frontend-connection-client-local",
        }),
      }),
    );
  });

  it("keeps LocalHttp connection identities distinct for task webviews sharing session storage", async () => {
    const fetch = reliableFetch();
    const sharedStorage = memoryStorage();
    sharedStorage.setItem("openaide.clientInstanceId", "shared-origin-client");
    const dataset: Record<string, string> = {
      shell: "vscodeExtension",
      navigationMode: "currentProject",
      surface: "task",
      clientInstanceId: "task-panel-1",
      appServerConnection: JSON.stringify({
        kind: "localHttp",
        endpointUrl: "http://127.0.0.1:4321/probe",
        authToken: "token-1",
      }),
    };
    vi.stubGlobal("fetch", fetch);
    vi.stubGlobal("sessionStorage", sharedStorage);
    vi.stubGlobal("document", { body: { dataset } });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      location: { pathname: "/" },
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const { getBackendConnection, getBootstrap } = await installedHostBridge();
    const { initializeParamsForBootstrap } = await import("./backendInitialization");
    const firstBootstrap = getBootstrap();
    const first = getBackendConnection();
    await first?.initialize(initializeParamsForBootstrap(firstBootstrap));
    first?.close();
    dataset.clientInstanceId = "task-panel-2";
    const secondBootstrap = getBootstrap();
    const second = getBackendConnection();
    await second?.initialize(initializeParamsForBootstrap(secondBootstrap));

    expect(initializeParamsForBootstrap(firstBootstrap).clientInstanceId).toBe("task-panel-1");
    expect(initializeParamsForBootstrap(secondBootstrap).clientInstanceId).toBe("task-panel-2");
    const connectionIds = fetch.mock.calls.map(([, init]) =>
      (init as { headers: Record<string, string> }).headers["X-OpenAIDE-Connection-Id"]
    );
    expect(new Set(connectionIds).size).toBe(2);
    expect(connectionIds).not.toContain("task-panel-1");
    expect(connectionIds).not.toContain("task-panel-2");
    expect(connectionIds).not.toContain("shared-origin-client");
  });

  it("turns a VS Code task adoption message into an in-place bootstrap route", async () => {
    const listeners = new Map<string, (event: { data?: unknown }) => void>();
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "vscodeExtension",
          navigationMode: "currentProject",
          surface: "task",
          clientInstanceId: "task-panel-1",
          appServerConnection: JSON.stringify({
            kind: "localHttp",
            endpointUrl: "http://127.0.0.1:4321/probe",
            authToken: "token-1",
          }),
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: () => ({ postMessage: vi.fn() }),
      location: { pathname: "/" },
      addEventListener: vi.fn((type: string, listener: (event: { data?: unknown }) => void) => {
        listeners.set(type, listener);
      }),
      removeEventListener: vi.fn(),
    });

    const { subscribeSurfaceRouteChanges } = await installedHostBridge();
    const routed = vi.fn();
    subscribeSurfaceRouteChanges(routed);
    listeners.get("message")?.({
      data: {
        type: "surface.routeChanged",
        payload: { surface: "task", task_id: "created_task" },
      },
    });

    expect(routed).toHaveBeenCalledWith(expect.objectContaining({
      surface: "task",
      taskId: "created_task",
      clientInstanceId: "task-panel-1",
      appServerConnection: expect.objectContaining({ kind: "localHttp" }),
    }));
  });

  it("updates the live VS Code bootstrap when workspace Projects change", async () => {
    const listeners = new Map<string, (event: { data?: unknown }) => void>();
    vi.stubGlobal("document", {
      body: { dataset: { shell: "vscodeExtension", navigationMode: "currentProject", surface: "navigation" } },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: () => ({ postMessage: vi.fn() }),
      addEventListener: vi.fn((type: string, listener: (event: { data?: unknown }) => void) => {
        listeners.set(type, listener);
      }),
      removeEventListener: vi.fn(),
    });

    const { subscribeSurfaceRouteChanges } = await installedHostBridge();
    const routed = vi.fn();
    subscribeSurfaceRouteChanges(routed);
    listeners.get("message")?.({
      data: {
        type: "surface.workspaceChanged",
        payload: { project_ids: ["project-new"] },
      },
    });

    expect(routed).toHaveBeenCalledWith(expect.objectContaining({ projectIds: ["project-new"] }));
  });

  it("changes an existing VS Code New Task route to an explicit Project", async () => {
    const listeners = new Map<string, (event: { data?: unknown }) => void>();
    vi.stubGlobal("document", {
      body: { dataset: { shell: "vscodeExtension", navigationMode: "currentProject", surface: "task" } },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: () => ({ postMessage: vi.fn() }),
      addEventListener: vi.fn((type: string, listener: (event: { data?: unknown }) => void) => {
        listeners.set(type, listener);
      }),
      removeEventListener: vi.fn(),
    });

    const { subscribeSurfaceRouteChanges } = await installedHostBridge();
    const routed = vi.fn();
    subscribeSurfaceRouteChanges(routed);
    listeners.get("message")?.({
      data: {
        type: "surface.newTaskChanged",
        payload: { project_id: "project-new" },
      },
    });

    expect(routed).toHaveBeenCalledWith(expect.objectContaining({
      surface: "task",
      taskId: undefined,
      projectId: "project-new",
    }));
  });

  it.each([
    ["Desktop browser", false, true],
    ["Mobile browser", true, true],
    ["Mozilla/5.0 OpenAIDE-Android/1", false, false],
  ] as const)("reports browser activity regardless of pointer type and waits for the native Android destination (%s)", async (userAgent, touch, expected) => {
    vi.stubGlobal("document", { body: { dataset: { shell: "web" } } });
    vi.stubGlobal("window", {
      ...webPage("/"),
      navigator: { userAgent },
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      matchMedia: (query: string) => ({ matches: touch && query.includes("pointer: coarse"), addEventListener: vi.fn() }),
    });
    const { createBrowserShell } = await import("../../../../apps/browser/frontend/browserShell");
    const notify = vi.fn();
    createBrowserShell().reportUserActivity?.({ notify });
    expect(notify).toHaveBeenCalledTimes(expected ? 1 : 0);
  });

  it("creates a tokenless WebProxy BackendConnection from bootstrap endpoint info", async () => {
    const fetch = reliableFetch();
    vi.stubGlobal("fetch", fetch);
    vi.stubGlobal("crypto", { randomUUID: () => "client-web" });
    vi.stubGlobal("sessionStorage", memoryStorage());
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "web",
          navigationMode: "project",
          surface: "navigation",
          appServerConnection: JSON.stringify({
            kind: "webProxy",
            endpointUrl: "/__openaide-app-server/probe",
          }),
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...webPage("/"),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const { getBackendConnection } = await installedHostBridge();
    const connection = getBackendConnection();

    await connection?.initialize({
      clientInstanceId: "client-web" as never,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
    });

    expect(fetch).toHaveBeenCalledWith(
      "/__openaide-app-server/probe",
      expect.objectContaining({
        headers: {
          "Content-Type": "application/json",
          "X-OpenAIDE-Connection-Id": "frontend-connection-client-web",
        },
      }),
    );
  });

  it("opens a same-origin WebSocket when the shell bootstrap selects that transport", async () => {
    const socketUrls: string[] = [];
    vi.stubGlobal("WebSocket", class {
      constructor(url: string) {
        socketUrls.push(url);
      }
      close() {}
      send() {}
    });
    vi.stubGlobal("fetch", vi.fn());
    vi.stubGlobal("location", { href: "https://openaide.example/task/task-1" });
    vi.stubGlobal("crypto", { randomUUID: () => "client-web" });
    vi.stubGlobal("sessionStorage", memoryStorage());
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "web",
          navigationMode: "project",
          surface: "navigation",
          appServerConnection: JSON.stringify({
            kind: "webProxy",
            endpointUrl: "/__openaide-app-server/probe",
            transport: "webSocket",
          }),
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...webPage("/"),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const { getBackendConnection } = await installedHostBridge();
    const connection = getBackendConnection();

    expect(socketUrls).toHaveLength(1);
    expect(socketUrls[0]).toMatch(
      /^wss:\/\/openaide\.example\/__openaide-app-server\/probe\?connectionId=[\w-]+$/,
    );
    expect(fetch).not.toHaveBeenCalled();
    await connection?.close();
  });

  it.each(["visibility", "native"])("replays queued events after %s resume", async (resume) => {
    const documentListeners = new Map<string, Array<() => void>>();
    const windowListeners = new Map<string, Array<() => void>>();
    const listen = (listeners: Map<string, Array<() => void>>) =>
      vi.fn((type: string, listener: () => void) => {
        listeners.set(type, [...(listeners.get(type) ?? []), listener]);
      });
    const transport = wakeableReliableFetch();
    const documentState = {
      visibilityState: "visible",
      body: {
        dataset: {
          shell: "web",
          navigationMode: "project",
          surface: "navigation",
          appServerConnection: JSON.stringify({
            kind: "webProxy",
            endpointUrl: "/__openaide-app-server/probe",
          }),
        },
      },
      addEventListener: listen(documentListeners),
      removeEventListener: vi.fn(),
    };
    vi.stubGlobal("fetch", transport.fetch);
    vi.stubGlobal("crypto", { randomUUID: () => "client-web" });
    vi.stubGlobal("sessionStorage", memoryStorage());
    vi.stubGlobal("document", documentState);
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...webPage("/"),
      addEventListener: listen(windowListeners),
      removeEventListener: vi.fn(),
    });
    const { getBackendConnection } = await installedHostBridge();
    const connection = getBackendConnection();
    const onEvent = vi.fn();
    connection?.handleNotification("app/event", onEvent);
    await connection?.initialize({
      clientInstanceId: "client-web" as never,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
    });
    transport.freezeNextPoll();
    await vi.waitFor(() => expect(transport.frozenPolls()).toBe(1));
    transport.enqueue({
      jsonrpc: "2.0",
      method: "app/event",
      params: { cursor: "cursor-2" },
    });

    const fire = (listeners: Map<string, Array<() => void>>, type: string) =>
      listeners.get(type)?.forEach((listener) => listener());
    documentState.visibilityState = "hidden";
    fire(documentListeners, "visibilitychange");
    documentState.visibilityState = "visible";
    if (resume === "native") fire(windowListeners, "openaide:resume");
    else fire(documentListeners, "visibilitychange");

    await vi.waitFor(() => expect(onEvent).toHaveBeenCalledWith({ cursor: "cursor-2" }));
    expect(windowListeners.has("pageshow")).toBe(true);
    connection?.close();
  });

  it("routes web shell surface navigation through browser history without reloading", async () => {
    const page = webPage("/new-task");
    const reload = vi.fn();
    Object.assign(page.location, { reload });
    const dispatchEvent = vi.fn();
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "web",
          navigationMode: "project",
          surface: "task",
          appServerConnection: JSON.stringify({
            kind: "webProxy",
            endpointUrl: "/__openaide-app-server/probe",
          }),
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...page,
      addEventListener: vi.fn(),
      dispatchEvent,
      removeEventListener: vi.fn(),
    });

    const { openTaskSurface } = await installedHostBridge();
    openTaskSurface("task/1");

    expect(page.history.pushState).toHaveBeenCalledWith(null, "", "/task/task%2F1?computer=local");
    expect(reload).not.toHaveBeenCalled();
    expect(dispatchEvent).toHaveBeenCalledWith(expect.objectContaining({ type: "openaide:webRoute" }));
  });

  it("routes web shell project-scoped new task navigation through browser history", async () => {
    const page = webPage("/task/task_1");
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "web",
          navigationMode: "project",
          surface: "task",
          appServerConnection: JSON.stringify({
            kind: "webProxy",
            endpointUrl: "/__openaide-app-server/probe",
          }),
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...page,
      addEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const { openNewTaskSurface } = await installedHostBridge();
    openNewTaskSurface("project/1");

    expect(page.history.pushState).toHaveBeenCalledWith(null, "", "/new-task?projectId=project%2F1&computer=local");
  });

  it("routes Native Session opening through encoded browser history identity", async () => {
    const page = webPage("/new-task");
    vi.stubGlobal("document", {
      body: { dataset: { shell: "web", navigationMode: "project", surface: "task" } },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...page,
      addEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const { getBootstrap, openNativeSessionSurface } = await installedHostBridge();
    openNativeSessionSurface("agent/one", "session/two");

    expect(page.history.pushState).toHaveBeenCalledWith(null, "", "/session/agent%2Fone/session%2Ftwo?computer=local");
    expect(getBootstrap()).toMatchObject({
      surface: "nativeSession",
      agentId: "agent/one",
      nativeSessionId: "session/two",
    });
  });

  it("reads archive navigation from browser history", async () => {
    const page = webPage("/new-task");
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "web",
          navigationMode: "project",
          surface: "task",
          appServerConnection: JSON.stringify({
            kind: "webProxy",
            endpointUrl: "/__openaide-app-server/probe",
          }),
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...page,
      addEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const { getBootstrap } = await installedHostBridge();
    window.history.pushState(null, "", "/archive");

    expect(page.history.pushState).toHaveBeenCalledWith(null, "", "/archive");
    expect(getBootstrap()).toMatchObject({ archived: true });
  });

  it("prefers web shell path routing over injected data-surface metadata", async () => {
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "web",
          navigationMode: "project",
          surface: "task",
          archived: "true",
          appServerConnection: JSON.stringify({
            kind: "webProxy",
            endpointUrl: "/__openaide-app-server/probe",
          }),
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...webPage("/archive"),
      addEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const { getBootstrap } = await installedHostBridge();

    expect(getBootstrap()).toMatchObject({
      surface: "navigation",
      archived: true,
      appServerConnection: { kind: "webProxy" },
    });
  });

  it("reads the selected settings tab from the web settings route", async () => {
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "web",
          navigationMode: "project",
          surface: "settings",
          appServerConnection: JSON.stringify({
            kind: "webProxy",
            endpointUrl: "/__openaide-app-server/probe",
          }),
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...webPage("/settings", "?tab=skills"),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const { getBootstrap } = await installedHostBridge();

    expect(getBootstrap()).toMatchObject({
      surface: "settings",
      settingsTab: "skills",
    });
  });

  it("ignores invalid settings tab route values", async () => {
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "web",
          navigationMode: "project",
          surface: "settings",
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...webPage("/settings", "?tab=unknown"),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const { getBootstrap } = await installedHostBridge();

    const bootstrap = getBootstrap();
    expect(bootstrap.surface).toBe("settings");
    if (bootstrap.surface === "settings") {
      expect(bootstrap.settingsTab).toBeUndefined();
    }
  });

  it("replaces the web settings route when a tab is selected", async () => {
    const page = webPage("/settings");
    const dispatchEvent = vi.fn();
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "web",
          navigationMode: "project",
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...page,
      addEventListener: vi.fn(),
      dispatchEvent,
      removeEventListener: vi.fn(),
    });

    const { replaceSettingsTabRoute } = await installedHostBridge();
    replaceSettingsTabRoute("skills");

    expect(page.history.replaceState).toHaveBeenLastCalledWith(null, "", "/settings?tab=skills&computer=local");
    expect(dispatchEvent).toHaveBeenCalledWith(expect.objectContaining({ type: "openaide:webRoute" }));
  });

  it("carries a diagnostics wizard intent through web Settings navigation", async () => {
    const page = webPage("/");
    vi.stubGlobal("document", {
      body: { dataset: { shell: "web", navigationMode: "project" } },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...page,
      addEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const { openSettingsSurface } = await installedHostBridge();
    openSettingsSurface(undefined, undefined, undefined, "troubleshooting", {
      kind: "openSupportExport",
      requestId: "diagnostics-1",
    });

    expect(page.history.pushState).toHaveBeenCalledWith(
      { openaideSettingsReturn: true },
      "",
      "/settings?tab=troubleshooting&intent=openSupportExport&intentRequestId=diagnostics-1&computer=local",
    );
  });

  it("opens an Agent's settings on the Agents tab", async () => {
    const page = webPage("/");
    vi.stubGlobal("document", {
      body: { dataset: { shell: "web", navigationMode: "project" } },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...page,
      addEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const { openSettingsSurface } = await installedHostBridge();
    openSettingsSurface("claude-code", true);

    expect(page.history.pushState).toHaveBeenCalledWith(
      { openaideSettingsReturn: true },
      "",
      "/settings?tab=agents&agentId=claude-code&returnToNewTask=true&computer=local",
    );
  });

  it("writes the open Agent into the web settings route", async () => {
    const page = webPage("/settings", "?tab=agents");
    const dispatchEvent = vi.fn();
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "web",
          navigationMode: "project",
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...page,
      addEventListener: vi.fn(),
      dispatchEvent,
      removeEventListener: vi.fn(),
    });

    const { replaceSettingsAgentRoute } = await installedHostBridge();
    replaceSettingsAgentRoute("codex");

    expect(page.history.replaceState).toHaveBeenLastCalledWith(null, "", "/settings?tab=agents&agentId=codex&computer=local");
    expect(dispatchEvent).toHaveBeenCalledWith(expect.objectContaining({ type: "openaide:webRoute" }));
  });

  it("reads the open Agent from the web settings route", async () => {
    vi.stubGlobal("document", {
      body: {
        dataset: {
          shell: "web",
          navigationMode: "project",
          surface: "settings",
        },
      },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...webPage("/settings", "?tab=agents&agentId=codex"),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const { getBootstrap } = await installedHostBridge();

    expect(getBootstrap()).toMatchObject({
      surface: "settings",
      settingsTab: "agents",
      settingsAgentId: "codex",
    });
  });

  it("names the page's computer in its address on load and keeps it on every route", async () => {
    const desk = "d".repeat(64);
    const page = webPage("/task/task_1");
    vi.stubGlobal("document", {
      body: { dataset: { shell: "web", navigationMode: "project", surface: "task", computerId: desk } },
    });
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      ...page,
      addEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const { getBootstrap, openSettingsSurface, openTaskSurface } = await installedHostBridge();
    // A reload then asks the server for this computer, whatever another tab chose since (ADR-0082).
    expect(page.history.replaceState).toHaveBeenCalledWith(null, "", `/task/task_1?computer=${desk}`);
    expect(getBootstrap()).toMatchObject({ surface: "task", taskId: "task_1" });

    openTaskSurface("task_2");
    expect(page.history.pushState).toHaveBeenLastCalledWith(null, "", `/task/task_2?computer=${desk}`);
    openSettingsSurface(undefined, undefined, undefined, "remote");
    expect(page.history.pushState).toHaveBeenLastCalledWith({ openaideSettingsReturn: true }, "", `/settings?tab=remote&computer=${desk}`);
  });
});

/**
 * A browser page's address and history, as the web shell sees them. Each history call
 * moves the address, as a browser's does.
 */
function webPage(pathname: string, search = "") {
  const location = { pathname, search, hash: "" };
  const move = (_state: unknown, _title: string, path: string) => {
    const next = new URL(path, "http://localhost");
    location.pathname = next.pathname;
    location.search = next.search;
    location.hash = next.hash;
  };
  return { location, history: { state: null, pushState: vi.fn(move), replaceState: vi.fn(move) } };
}

async function installedHostBridge() {
  Object.assign(window, { navigator: { userAgent: "Browser test" } });
  if (window.history && window.history.state === undefined) Object.assign(window.history, { state: null });
  const [{ installFrontendShell }, { createBrowserShell }, hostBridge] = await Promise.all([
    import("./frontendShell"),
    import("../../../../apps/browser/frontend/browserShell"),
    import("./hostBridge"),
  ]);
  installFrontendShell(createBrowserShell());
  return hostBridge;
}

function initializeResult() {
  return {
    snapshot: {
      cursor: "cursor-1",
      server: { serverId: "server-1", protocolVersion: { major: 1, minor: 0 } },
      stateRoot: { stateRootId: "root-1" },
      client: {
        clientInstanceId: "client-local",
        shellKind: "web",
        surface: { kind: "home" },
      },
    },
  };
}

function reliableFetch() {
  const queued: unknown[] = [];
  return vi.fn(async (_input: string, init?: { method?: string; body?: string }) => {
    if (init?.method === "GET") {
      const frames = queued.splice(0).map((message, index) => ({
        sequence: index + 1,
        message,
      }));
      return response(frames.length === 0 ? 204 : 200, frames.length === 0 ? "" : JSON.stringify({ frames }));
    }
    const body = init?.body ? JSON.parse(init.body) as Record<string, unknown> : {};
    if (body.transport === "open") {
      return response(200, JSON.stringify({
        transportVersion: 1,
        sessionId: "session-1",
        serverId: "server-1",
      }));
    }
    const message = body.message as { id?: string; method?: string } | undefined;
    if (message?.id && message.method === "client/initialize") {
      queued.push({
        jsonrpc: "2.0",
        id: message.id,
        result: { result: initializeResult() },
      });
    }
    return response(204, "");
  });
}

function wakeableReliableFetch() {
  const queued: unknown[] = [];
  let freezeNext = false;
  let frozen = 0;
  return {
    fetch: vi.fn(async (_input: string, init?: {
      method?: string;
      body?: string;
      headers?: Record<string, string>;
      signal?: AbortSignal;
    }) => {
      if (init?.method === "GET") {
        if (freezeNext) {
          freezeNext = false;
          frozen += 1;
          return new Promise((_resolve, reject) => {
            init.signal?.addEventListener("abort", () => reject(abortError()), { once: true });
          });
        }
        const after = Number(init.headers?.["X-OpenAIDE-After"] ?? "0");
        const frames = queued
          .map((message, index) => ({ sequence: index + 1, message }))
          .filter((frame) => frame.sequence > after);
        return response(frames.length === 0 ? 204 : 200, frames.length === 0 ? "" : JSON.stringify({ frames }));
      }
      const body = init?.body ? JSON.parse(init.body) as Record<string, unknown> : {};
      if (body.transport === "open") {
        return response(200, JSON.stringify({
          transportVersion: 1,
          sessionId: "session-1",
          serverId: "server-1",
        }));
      }
      const message = body.message as { id?: string; method?: string } | undefined;
      if (message?.id && message.method === "client/initialize") {
        queued.push({
          jsonrpc: "2.0",
          id: message.id,
          result: { result: initializeResult() },
        });
      }
      return response(204, "");
    }),
    enqueue(message: unknown) {
      queued.push(message);
    },
    freezeNextPoll() {
      freezeNext = true;
    },
    frozenPolls: () => frozen,
  };
}

function response(status: number, body: string) {
  return {
    ok: status >= 200 && status < 300,
    status,
    async text() { return body; },
  };
}

function abortError() {
  const error = new Error("aborted");
  error.name = "AbortError";
  return error;
}

function memoryStorage(): Storage {
  const items = new Map<string, string>();
  return {
    get length() {
      return items.size;
    },
    clear: () => items.clear(),
    getItem: (key) => items.get(key) ?? null,
    key: (index) => Array.from(items.keys())[index] ?? null,
    removeItem: (key) => items.delete(key),
    setItem: (key, value) => items.set(key, value),
  };
}
