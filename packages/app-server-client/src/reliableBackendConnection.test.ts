import { describe, expect, it, vi } from "vitest";
import type { RpcMessage, RpcMessageChannel } from "./rpcPeer";
import {
  createReliableBackendConnection,
  createReliableLocalHttpBackendConnection,
  createReliableWebProxyBackendConnection,
} from "./reliableBackendConnection";
import type { ReliableHttpFetch } from "./reliableHttpChannel";
import { createInternalReliableBackendConnection } from "./rpcBackendConnection";
import {
  CLIENT_HEARTBEAT,
  CLIENT_INITIALIZE,
  CLIENT_PROBE,
  CLIENT_SECRET_KEYS_CHANGED,
  CLIENT_USER_ACTIVITY,
  DEVICES_UPDATE_INFO,
  FILE_VIEWER_RESOLVE_REFERENCES,
  SECRET_READ,
  STATE_SUBSCRIBE,
  TASK_LIST,
  TASK_SEND,
  type ClientInstanceId,
  type TaskId,
} from "./generated/protocol";

describe("ReliableBackendConnection", () => {
  it("probes an App Server that refused initialize without initializing", async () => {
    const sent: RpcMessage[] = [];
    const listeners = new Set<(message: RpcMessage) => void>();
    const channel: RpcMessageChannel = {
      send: (message) => sent.push(message),
      subscribe: (listener) => {
        listeners.add(listener);
        return () => listeners.delete(listener);
      },
    };
    const receive = (message: RpcMessage) => { for (const listener of listeners) listener(message); };
    const connection = createReliableBackendConnection({ channel });
    const initializing = connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });
    receive({
      jsonrpc: "2.0",
      id: "rpc-1",
      error: { error: { code: "incompatibleProtocol", message: "Update OpenAIDE on your computer", recoverable: false } },
    });
    await expect(initializing).rejects.toMatchObject({ protocolError: { code: "incompatibleProtocol" } });

    const probing = connection.probe!();
    expect(sent.at(-1)).toEqual(expect.objectContaining({ method: CLIENT_PROBE, params: {} }));
    const probe = { stateRootFingerprint: "root-1", protocolVersion: "2.2", appVersion: "0.40.0", lifecycle: "running" };
    receive({ jsonrpc: "2.0", id: (sent.at(-1) as { id: string }).id, result: { result: probe } });
    await expect(probing).resolves.toEqual(probe);
    // The probe does not initialize: other requests are still refused.
    await expect(connection.request(TASK_LIST, {} as never)).rejects.toThrow("not initialized");
    connection.close();
  });

  it("resolves a typed initialization and skips only unsupported notifications", async () => {
    const sent: RpcMessage[] = [];
    const listeners = new Set<(message: RpcMessage) => void>();
    const channel: RpcMessageChannel = {
      send: (message) => sent.push(message),
      subscribe: (listener) => {
        listeners.add(listener);
        return () => listeners.delete(listener);
      },
    };
    const connection = createReliableBackendConnection({ channel });
    const initializing = connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });
    expect(sent[0]).toEqual(expect.objectContaining({
      jsonrpc: "2.0",
      id: "rpc-1",
      method: CLIENT_INITIALIZE,
    }));

    const baseline = initializeResult("cursor-1", "server-1", 0);
    for (const receive of listeners) receive({
      jsonrpc: "2.0",
      id: "rpc-1",
      result: { result: baseline },
    });

    await expect(initializing).resolves.toEqual(baseline);
    // Legacy servers never see a request for update guidance.
    await expect(connection.request(DEVICES_UPDATE_INFO, {})).rejects.toThrow("Update OpenAIDE");
    connection.notify?.(CLIENT_USER_ACTIVITY, { notificationClientId: "notification-1" });
    expect(sent).toHaveLength(1);
    connection.notify?.(CLIENT_SECRET_KEYS_CHANGED, { keyIds: [], unknownHolder: false });
    expect(sent[1]).toMatchObject({ method: CLIENT_SECRET_KEYS_CHANGED });
    connection.close();
  });

  it("fans one App Server event notification out to every registered listener", () => {
    const listeners = new Set<(message: RpcMessage) => void>();
    const channel: RpcMessageChannel = {
      send: vi.fn(),
      subscribe: (listener) => {
        listeners.add(listener);
        return () => listeners.delete(listener);
      },
    };
    const connection = createReliableBackendConnection({ channel });
    const first = vi.fn();
    const second = vi.fn();
    connection.handleNotification("app/event", first);
    connection.handleNotification("app/event", second);
    const event = { payload: { kind: "marker" } } as never;

    for (const receive of listeners) receive({
      jsonrpc: "2.0",
      method: "app/event",
      params: event,
    });

    expect(first).toHaveBeenCalledWith(event);
    expect(second).toHaveBeenCalledWith(event);
    connection.close();
  });

  it("keeps at most one heartbeat request in flight", async () => {
    vi.useFakeTimers();
    try {
      const sent: RpcMessage[] = [];
      const listeners = new Set<(message: RpcMessage) => void>();
      const channel: RpcMessageChannel = {
        send: (message) => sent.push(message),
        subscribe: (listener) => {
          listeners.add(listener);
          return () => listeners.delete(listener);
        },
      };
      const connection = createReliableBackendConnection({
        channel,
        heartbeatIntervalMs: 5,
      });
      const initializing = connection.initialize({
        clientInstanceId: "client-1" as ClientInstanceId,
        shell: { kind: "web" },
        requestedSurface: { kind: "home" },
        capabilities: { protocol: [], shell: [] },
      });
      const initializeRequest = sent[0];
      if (!initializeRequest || !("id" in initializeRequest)) {
        throw new Error("Expected initialize request");
      }
      for (const receive of listeners) receive({
        jsonrpc: "2.0",
        id: initializeRequest.id,
        result: { result: initializeResult() },
      });
      await initializing;

      await vi.advanceTimersByTimeAsync(25);

      expect(sent.filter((message) => (
        "method" in message && message.method === CLIENT_HEARTBEAT
      ))).toHaveLength(1);
      connection.close();
    } finally {
      vi.useRealTimers();
    }
  });

  it("reports silence after two unanswered heartbeat intervals and its end with the answer", async () => {
    vi.useFakeTimers();
    try {
      const sent: RpcMessage[] = [];
      const listeners = new Set<(message: RpcMessage) => void>();
      const channel: RpcMessageChannel = {
        send: (message) => sent.push(message),
        subscribe: (listener) => {
          listeners.add(listener);
          return () => listeners.delete(listener);
        },
      };
      const reports: boolean[] = [];
      const connection = createInternalReliableBackendConnection({
        channel,
        heartbeatIntervalMs: 5,
        onResponsivenessChange: (responsive) => reports.push(responsive),
      });
      const answer = (message: RpcMessage | undefined, result: unknown) => {
        if (!message || !("id" in message)) throw new Error("Expected a request");
        for (const receive of listeners) receive({ jsonrpc: "2.0", id: message.id, result: { result } });
      };
      const initializing = connection.initialize({
        clientInstanceId: "client-1" as ClientInstanceId,
        shell: { kind: "web" },
        requestedSurface: { kind: "home" },
        capabilities: { protocol: [], shell: [] },
      });
      answer(sent[0], initializeResult());
      await initializing;

      // One interval sends the heartbeat, one more leaves it merely late.
      await vi.advanceTimersByTimeAsync(10);
      expect(reports).toEqual([]);
      await vi.advanceTimersByTimeAsync(5);
      expect(reports).toEqual([false]);
      await vi.advanceTimersByTimeAsync(50);
      expect(reports).toEqual([false]);

      answer(sent.find((message) => "method" in message && message.method === CLIENT_HEARTBEAT), {});
      await vi.advanceTimersByTimeAsync(0);
      expect(reports).toEqual([false, true]);
      connection.close();
    } finally {
      vi.useRealTimers();
    }
  });

  it.each([
    {
      expiry: "transport" as const,
      failure: "HTTP 410",
      invalidationReason: "sessionExpired",
    },
    {
      expiry: "client" as const,
      failure: "client/initialize must succeed",
      invalidationReason: "clientLivenessExpired",
    },
  ])("reinitializes after $expiry expiry with safe replay semantics", async ({
    expiry,
    failure,
    invalidationReason,
  }) => {
    const transport = createExpiringSessionTransport(expiry);
    const connection = createReliableWebProxyBackendConnection({
      endpointUrl: "http://app-server.test/rpc",
      connectionId: "connection-1",
      fetch: transport.fetch,
      retryDelayMs: 1,
      heartbeatIntervalMs: 60_000,
    });
    const invalidations: string[] = [];
    connection.handleGenerationInvalidated(({ reason }) => invalidations.push(reason));
    const secretHandler = vi.fn(async () => ({ value: "secret" }));
    connection.handleRequest(SECRET_READ, secretHandler);
    await connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });

    const interruptedRequest = connection.request(TASK_LIST, { lifecycle: "open" });
    if (expiry === "transport") {
      await expect(interruptedRequest).rejects.toThrow(failure);
    } else {
      await expect(interruptedRequest).resolves.toEqual({ tasks: [], revision: 2 });
    }
    await vi.waitFor(() => expect(transport.openedSessions()).toBe(2));
    await vi.waitFor(() => expect(transport.initializedSessions()).toEqual([
      "session-1",
      "session-2",
    ]));

    if (expiry === "transport") {
      await expect(connection.request(TASK_LIST, { lifecycle: "open" })).resolves.toEqual({
        tasks: [],
        revision: 2,
      });
    }
    transport.sendSecretRead("session-2");
    await vi.waitFor(() => expect(secretHandler).toHaveBeenCalledOnce());
    await vi.waitFor(() => expect(transport.secretResponseSessions()).toEqual(["session-2"]));
    expect(transport.taskListSessions()).toEqual(["session-1", "session-2"]);
    expect(invalidations).toEqual([invalidationReason]);
    connection.close();
  });

  it("initializes a replacement session before polling it after mobile expiry", async () => {
    const transport = createExpiringSessionTransport("transport", "task", false, true);
    const connection = createReliableWebProxyBackendConnection({
      endpointUrl: "http://app-server.test/rpc",
      connectionId: "connection-1",
      fetch: transport.fetch,
      retryDelayMs: 1,
      heartbeatIntervalMs: 60_000,
    });
    await connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });

    await expect(connection.request(TASK_LIST, { lifecycle: "open" })).rejects.toThrow("HTTP 410");
    await vi.waitFor(() => expect(transport.initializedSessions()).toEqual([
      "session-1",
      "session-2",
    ]));
    await expect(connection.request(TASK_LIST, { lifecycle: "open" })).resolves.toEqual({
      tasks: [],
      revision: 2,
    });
    connection.close();
  });

  it("recovers an expired mobile client from the resumed heartbeat", async () => {
    const transport = createExpiringSessionTransport("client", "heartbeat");
    const connection = createReliableWebProxyBackendConnection({
      endpointUrl: "http://app-server.test/rpc",
      connectionId: "connection-1",
      fetch: transport.fetch,
      retryDelayMs: 1,
      heartbeatIntervalMs: 5,
    });
    const secretHandler = vi.fn(async () => ({ value: "secret" }));
    connection.handleRequest(SECRET_READ, secretHandler);
    await connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });

    await vi.waitFor(() => expect(transport.initializedSessions()).toEqual([
      "session-1",
      "session-2",
    ]));
    transport.sendSecretRead("session-2");
    await vi.waitFor(() => expect(secretHandler).toHaveBeenCalledOnce());
    connection.close();
  });

  it("does not retry a rejected request on a replacement without that method", async () => {
    const transport = createExpiringSessionTransport("client");
    const connection = createReliableWebProxyBackendConnection({
      endpointUrl: "http://app-server.test/rpc",
      connectionId: "connection-1",
      fetch: transport.fetch,
    });
    try {
      await connection.initialize({
        clientInstanceId: "client-1" as ClientInstanceId,
        shell: { kind: "web" },
        requestedSurface: { kind: "home" },
      });
      expect(connection.supports?.(FILE_VIEWER_RESOLVE_REFERENCES)).toBe(true);
      await expect(connection.request(FILE_VIEWER_RESOLVE_REFERENCES, {
        taskId: "task-1" as TaskId, references: ["file.ts"],
      })).rejects.toThrow("Update OpenAIDE");
      expect(transport.referenceSessions()).toEqual(["session-1"]);
      expect(connection.supports?.(FILE_VIEWER_RESOLVE_REFERENCES)).toBe(false);
      await expect(connection.request(TASK_LIST, { lifecycle: "open" })).resolves.toMatchObject({ tasks: [] });
    } finally {
      connection.close();
    }
  });

  it("publishes the replacement initialization baseline after client liveness expires", async () => {
    const transport = createExpiringSessionTransport("client");
    const connection = createReliableWebProxyBackendConnection({
      endpointUrl: "http://app-server.test/rpc",
      connectionId: "connection-1",
      fetch: transport.fetch,
      retryDelayMs: 1,
      heartbeatIntervalMs: 60_000,
    });
    const baselines: Array<{ reason: string; tag: string | null | undefined }> = [];
    connection.handleRecoveryBaseline(({ reason, result }) => {
      baselines.push({ reason, tag: result.snapshot.global.newTaskDefaults.projectId });
    });
    await connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });

    await connection.request(TASK_LIST, { lifecycle: "open" });

    await vi.waitFor(() => expect(baselines).toEqual([{
      reason: "clientLivenessExpired",
      tag: "cursor-2",
    }]));
    connection.close();
  });

  it("recovers an expired mobile client when wake restarts a frozen receive poll", async () => {
    const wakes = new Set<() => void>();
    const transport = createExpiringSessionTransport("client", "heartbeat");
    const connection = createReliableWebProxyBackendConnection({
      endpointUrl: "http://app-server.test/rpc",
      connectionId: "connection-1",
      fetch: transport.fetch,
      retryDelayMs: 1,
      heartbeatIntervalMs: 5,
      subscribeToWake(listener) {
        wakes.add(listener);
        return () => wakes.delete(listener);
      },
    });
    await connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });
    transport.freezeNextReceive();
    await vi.waitFor(() => expect(transport.frozenPolls()).toBe(1));
    await vi.waitFor(() => expect(transport.heartbeatSessions()).toContain("session-1"));

    for (const wake of wakes) wake();

    await vi.waitFor(() => expect(transport.initializedSessions()).toEqual([
      "session-1",
      "session-2",
    ]));
    connection.close();
  });

  it("invalidates stale state and reinitializes after server replay history expires", async () => {
    const transport = createExpiringSessionTransport("transport");
    const connection = createReliableWebProxyBackendConnection({
      endpointUrl: "http://app-server.test/rpc",
      connectionId: "connection-1",
      fetch: transport.fetch,
      retryDelayMs: 1,
      heartbeatIntervalMs: 60_000,
    });
    const invalidations: string[] = [];
    connection.handleGenerationInvalidated(({ reason }) => invalidations.push(reason));
    await connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });

    transport.expireReplayOnNextReceive();

    await vi.waitFor(() => expect(transport.initializedSessions()).toEqual([
      "session-1",
      "session-2",
    ]));
    expect(invalidations).toEqual(["serverReplayExpired"]);
    connection.close();
  });

  it("replaces a transport generation after consecutive receive deadlines", async () => {
    const transport = createStalledReceiveTransport();
    const connection = createReliableWebProxyBackendConnection({
      endpointUrl: "http://app-server.test/rpc",
      connectionId: "connection-1",
      fetch: transport.fetch,
      retryDelayMs: 1,
      receiveTimeoutMs: 5,
      maxConsecutiveReceiveTimeouts: 2,
      heartbeatIntervalMs: 60_000,
    });
    const invalidations: string[] = [];
    connection.handleGenerationInvalidated(({ reason }) => invalidations.push(reason));

    await connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });

    await vi.waitFor(() => expect(transport.openedSessions()).toBe(2));
    await vi.waitFor(() => expect(transport.initializedSessions()).toEqual([
      "session-1",
      "session-2",
    ]));
    expect(invalidations).toEqual(["receiveStalled"]);
    connection.close();
  });

  it("keeps requests behind the recovery barrier until every active scope has a baseline", async () => {
    const transport = createExpiringSessionTransport("transport");
    const connection = createReliableWebProxyBackendConnection({
      endpointUrl: "http://app-server.test/rpc",
      connectionId: "connection-1",
      fetch: transport.fetch,
      retryDelayMs: 1,
      heartbeatIntervalMs: 60_000,
    });
    const statuses: string[] = [];
    connection.handleSessionStatus(({ status }) => statuses.push(status));
    await connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });
    const projects = vi.fn();
    const agents = vi.fn();
    connection.subscribeState({ kind: "subagentCatalog", taskId: "projects" as never }, { onSnapshot: projects });
    connection.subscribeState({ kind: "subagentCatalog", taskId: "agents" as never }, { onSnapshot: agents });
    await vi.waitFor(() => expect(projects).toHaveBeenCalledOnce());
    await vi.waitFor(() => expect(agents).toHaveBeenCalledOnce());
    transport.holdNextSubscription("agents");

    transport.expireReplayOnNextReceive();
    await vi.waitFor(() => expect(statuses).toContain("recovering"));
    await vi.waitFor(() => expect(transport.subscriptionSessions()).toEqual([
      "session-1:projects",
      "session-1:agents",
      "session-2:projects",
      "session-2:agents",
    ]));
    const followUp = connection.request(TASK_LIST, { lifecycle: "open" });
    await Promise.resolve();
    expect(transport.taskListSessions()).not.toContain("session-2");

    transport.resolveHeldSubscription();

    await expect(followUp).resolves.toEqual({ tasks: [], revision: 2 });
    expect(statuses.at(-1)).toBe("ready");
    connection.close();
  });

  it("settles the recovery barrier as unavailable when replacement initialization fails", async () => {
    const transport = createExpiringSessionTransport("transport");
    const connection = createReliableWebProxyBackendConnection({
      endpointUrl: "http://app-server.test/rpc",
      connectionId: "connection-1",
      fetch: transport.fetch,
      retryDelayMs: 1,
      heartbeatIntervalMs: 60_000,
    });
    const statuses: string[] = [];
    connection.handleSessionStatus(({ status }) => statuses.push(status));
    await connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });
    transport.failNextReplacementInitialization();

    transport.expireReplayOnNextReceive();
    await vi.waitFor(() => expect(statuses).toContain("recovering"));
    const queuedRequest = connection.request(TASK_LIST, { lifecycle: "open" });

    await vi.waitFor(() => expect(statuses.at(-1)).toBe("unavailable"));
    await expect(queuedRequest).rejects.toThrow("replacement initialization failed");
    connection.close();
  });

  it("resynchronizes a restarted server behind the same proxy without replaying interrupted requests", async () => {
    const transport = createExpiringSessionTransport("transport");
    const connection = createReliableWebProxyBackendConnection({
      endpointUrl: "http://app-server.test/rpc",
      connectionId: "connection-1",
      fetch: transport.fetch,
      retryDelayMs: 1,
      heartbeatIntervalMs: 60_000,
    });
    const statuses: string[] = [];
    const baselines = vi.fn();
    const snapshots = vi.fn();
    connection.handleSessionStatus(({ status }) => statuses.push(status));
    connection.handleRecoveryBaseline(baselines);
    try {
      await connection.initialize({
        clientInstanceId: "client-1" as ClientInstanceId,
        shell: { kind: "web" },
        requestedSurface: { kind: "home" },
        capabilities: { protocol: [], shell: [] },
      });
      connection.subscribeState({ kind: "subagentCatalog", taskId: "projects" as never }, { onSnapshot: snapshots });
      await vi.waitFor(() => expect(snapshots).toHaveBeenCalledOnce());
      transport.restartServer();
      transport.holdNextSubscription("projects");
      await expect(connection.request(TASK_SEND, { taskId: "task-1" as never, message: { text: "Do not replay" } })).rejects.toThrow();
      await vi.waitFor(() => expect(transport.subscriptionSessions()).toContain("session-2:projects"));
      expect(statuses.at(-1)).toBe("recovering");
      expect(transport.sentMessageSessions()).toEqual(["session-1"]);
      const followUp = connection.request(TASK_LIST, { lifecycle: "open" });
      transport.resolveHeldSubscription();
      await expect(followUp).resolves.toEqual({ tasks: [], revision: 2 });
      expect(statuses.at(-1)).toBe("ready");
      expect(snapshots).toHaveBeenCalledTimes(2);
      expect(transport.sentMessageSessions()).toEqual(["session-1"]);
      expect(baselines).toHaveBeenCalledWith({ reason: "appServerRestarted", result: initializeResult("cursor-2", "server-2") });
    } finally {
      connection.close();
    }
  });

  it("explicitly retries a failed replacement once and shares its readiness barrier", async () => {
    const transport = createExpiringSessionTransport("transport");
    const connection = createReliableWebProxyBackendConnection({
      endpointUrl: "http://app-server.test/rpc", connectionId: "connection-1",
      fetch: transport.fetch, retryDelayMs: 1, heartbeatIntervalMs: 60_000,
    });
    const statuses: string[] = [];
    connection.handleSessionStatus(({ status }) => statuses.push(status));
    try {
      await connection.initialize({
        clientInstanceId: "client-1" as ClientInstanceId,
        shell: { kind: "web" }, requestedSurface: { kind: "home" },
        capabilities: { protocol: [], shell: [] },
      });
      transport.failNextReplacementInitialization();
      transport.expireReplayOnNextReceive();
      await vi.waitFor(() => expect(statuses.at(-1)).toBe("unavailable"));
      connection.retryRecovery?.();
      connection.retryRecovery?.();
      await vi.waitFor(() => expect(statuses.at(-1)).toBe("ready"));
      await expect(connection.request(TASK_LIST, { lifecycle: "open" })).resolves.toEqual({ tasks: [], revision: 2 });
      expect(transport.openedSessions()).toBe(3);
      expect(transport.taskListSessions()).toEqual(["session-3"]);
    } finally {
      connection.close();
    }
  });

  it("starts a rejected first initialization over on a fresh transport", async () => {
    const transport = createExpiringSessionTransport("transport");
    const connection = createReliableLocalHttpBackendConnection({
      endpointUrl: "http://app-server.test/rpc", authToken: "token-1", connectionId: "connection-1",
      fetch: transport.fetch, retryDelayMs: 1, heartbeatIntervalMs: 60_000,
    });
    const statuses: string[] = [];
    connection.handleSessionStatus(({ status }) => statuses.push(status));
    const params = {
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" as const }, requestedSurface: { kind: "home" as const },
      capabilities: { protocol: [], shell: [] },
    };
    try {
      transport.rejectNextInitialization("incompatibleProtocol");
      await expect(connection.initialize(params)).rejects.toMatchObject({
        protocolError: { code: "incompatibleProtocol" },
      });
      await expect(connection.request(TASK_LIST, { lifecycle: "open" })).rejects.toThrow("not initialized");

      // As after the computer is updated: the same connection initializes again.
      await expect(connection.initialize(params)).resolves.toEqual(initializeResult("cursor-2"));
      await expect(connection.request(TASK_LIST, { lifecycle: "open" })).resolves.toEqual({ tasks: [], revision: 2 });
      expect(transport.initializedSessions()).toEqual(["session-1", "session-2"]);
      expect(transport.taskListSessions()).toEqual(["session-2"]);
      expect(statuses.at(-1)).toBe("ready");
    } finally {
      connection.close();
    }
  });

  it("rejects an unannounced local server identity change", async () => {
    const transport = createExpiringSessionTransport("transport");
    const connection = createReliableLocalHttpBackendConnection({
      endpointUrl: "http://app-server.test/rpc", authToken: "token-1", connectionId: "connection-1",
      fetch: transport.fetch, retryDelayMs: 1, heartbeatIntervalMs: 60_000,
    });
    const statuses: string[] = [];
    connection.handleSessionStatus(({ status }) => statuses.push(status));
    try {
      await connection.initialize({
        clientInstanceId: "client-1" as ClientInstanceId,
        shell: { kind: "web" }, requestedSurface: { kind: "home" },
        capabilities: { protocol: [], shell: [] },
      });
      transport.restartServer();
      transport.expireReplayOnNextReceive();
      await vi.waitFor(() => expect(statuses.at(-1)).toBe("unavailable"));
      await expect(connection.request(TASK_LIST, { lifecycle: "open" })).rejects.toThrow("App Server instance changed");
    } finally {
      connection.close();
    }
  });

  it("returns replacement initialization when the old pending initialize is rejected by peer closure", async () => {
    const transport = createExpiringSessionTransport("transport", "task", true);
    let replaceEndpoint: ((endpoint: { endpointUrl: string; authToken: string }) => void) | undefined;
    let firstInitializeUploaded = false;
    const connection = createReliableLocalHttpBackendConnection({
      endpointUrl: "http://app-server-one.test/rpc",
      authToken: "token-1",
      connectionId: "connection-1",
      fetch: async (input, init) => {
        const body = JSON.parse(init.body ?? "{}") as { sessionId?: string; message?: { method?: string } };
        if (body.sessionId === "session-1" && body.message?.method === CLIENT_INITIALIZE) {
          firstInitializeUploaded = true;
          // Upload succeeded, but the old process never returns its RPC response.
          return response(204, "");
        }
        return transport.fetch(input, init);
      },
      retryDelayMs: 1,
      heartbeatIntervalMs: 60_000,
      subscribeToReplacement(listener) {
        replaceEndpoint = listener;
        return () => { replaceEndpoint = undefined; };
      },
    });
    const initializing = connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });
    void initializing.catch(() => undefined);
    try {
      await vi.waitFor(() => expect(firstInitializeUploaded).toBe(true));
      replaceEndpoint?.({ endpointUrl: "http://app-server-two.test/rpc", authToken: "token-2" });
      await expect(initializing).resolves.toEqual(initializeResult("cursor-2", "server-2"));
    } finally {
      connection.close();
    }
  });

  it("replaces the App Server process endpoint behind one logical session", async () => {
    const transport = createExpiringSessionTransport("transport", "task", true);
    let replaceEndpoint: ((endpoint: {
      endpointUrl: string;
      authToken: string;
    }) => void) | undefined;
    const connection = createReliableLocalHttpBackendConnection({
      endpointUrl: "http://app-server-one.test/rpc",
      authToken: "token-1",
      connectionId: "connection-1",
      fetch: transport.fetch,
      retryDelayMs: 1,
      heartbeatIntervalMs: 60_000,
      subscribeToReplacement(listener) {
        replaceEndpoint = listener;
        return () => {
          replaceEndpoint = undefined;
        };
      },
    });
    const invalidations: string[] = [];
    const statuses: string[] = [];
    const projectSnapshots = vi.fn();
    connection.handleGenerationInvalidated(({ reason }) => invalidations.push(reason));
    connection.handleSessionStatus(({ status }) => statuses.push(status));
    await connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });
    connection.subscribeState({ kind: "subagentCatalog", taskId: "projects" as never }, { onSnapshot: projectSnapshots });
    await vi.waitFor(() => expect(projectSnapshots).toHaveBeenCalledOnce());

    replaceEndpoint?.({
      endpointUrl: "http://app-server-two.test/rpc",
      authToken: "token-2",
    });

    await vi.waitFor(() => expect(transport.initializedSessions()).toEqual([
      "session-1",
      "session-2",
    ]));
    await vi.waitFor(() => expect(projectSnapshots).toHaveBeenCalledTimes(2));
    expect(transport.openedEndpoints()).toEqual([
      "http://app-server-one.test/rpc",
      "http://app-server-two.test/rpc",
    ]);
    expect(invalidations).toEqual(["appServerRestarted"]);
    expect(statuses.at(-1)).toBe("ready");
    connection.close();
  });

  it("applies a process replacement announced during expired-session recovery", async () => {
    const transport = createExpiringSessionTransport("transport", "task", true);
    let replaceEndpoint: ((endpoint: { endpointUrl: string; authToken: string }) => void) | undefined;
    const connection = createReliableLocalHttpBackendConnection({
      endpointUrl: "http://app-server-one.test/rpc",
      authToken: "token-1",
      connectionId: "connection-1",
      fetch: transport.fetch,
      retryDelayMs: 1,
      heartbeatIntervalMs: 60_000,
      subscribeToReplacement(listener) {
        replaceEndpoint = listener;
        return () => { replaceEndpoint = undefined; };
      },
    });
    const invalidations: string[] = [];
    connection.handleGenerationInvalidated(({ reason }) => invalidations.push(reason));
    await connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });
    transport.holdNextSessionOpen();

    const interrupted = connection.request(TASK_LIST, { lifecycle: "open" });
    void interrupted.catch(() => undefined);
    await vi.waitFor(() => expect(transport.openedSessions()).toBe(2));
    replaceEndpoint?.({
      endpointUrl: "http://app-server-two.test/rpc",
      authToken: "token-2",
    });
    transport.resolveHeldSessionOpen();

    await vi.waitFor(() => expect(transport.openedEndpoints()).toEqual([
      "http://app-server-one.test/rpc",
      "http://app-server-one.test/rpc",
      "http://app-server-two.test/rpc",
    ]));
    await vi.waitFor(() => expect(transport.initializedSessions()).toEqual([
      "session-1",
      "session-3",
    ]));
    expect(invalidations).toEqual(["sessionExpired"]);
    await expect(interrupted).rejects.toThrow();
    connection.close();
  });

  it("keeps an unrelated HTTP 409 terminal instead of discarding state", async () => {
    const transport = createExpiringSessionTransport("transport");
    const connection = createReliableWebProxyBackendConnection({
      endpointUrl: "http://app-server.test/rpc",
      connectionId: "connection-1",
      fetch: transport.fetch,
      retryDelayMs: 1,
      heartbeatIntervalMs: 60_000,
    });
    const invalidations = vi.fn();
    connection.handleGenerationInvalidated(invalidations);
    await connection.initialize({
      clientInstanceId: "client-1" as ClientInstanceId,
      shell: { kind: "web" },
      requestedSurface: { kind: "home" },
      capabilities: { protocol: [], shell: [] },
    });

    transport.rejectAcknowledgementOnNextReceive();
    await vi.waitFor(() => expect(transport.rejectedAcknowledgements()).toBe(1));

    await expect(connection.request(TASK_LIST, { lifecycle: "open" })).rejects.toThrow("HTTP 409");
    expect(transport.openedSessions()).toBe(1);
    expect(invalidations).not.toHaveBeenCalled();
    connection.close();
  });
});

function createExpiringSessionTransport(
  expiry: "transport" | "client",
  trigger: "task" | "heartbeat" = "task",
  serverByEndpoint = false,
  rejectReplacementPollBeforeInitialize = false,
) {
  const frames = new Map<string, Array<{ sequence: number; message: RpcMessage }>>();
  const initialized: string[] = [];
  const taskLists: string[] = [];
  const references: string[] = [];
  const sentMessages: string[] = [];
  const secretResponses: string[] = [];
  const heartbeats: string[] = [];
  const subscriptions: string[] = [];
  const openedEndpoints: string[] = [];
  const sessionServers = new Map<string, string>();
  let freezeNextReceive = false;
  let expireReplayOnNextReceive = false;
  let rejectAcknowledgementOnNextReceive = false;
  let failNextReplacementInitialization = false;
  let rejectNextInitialization: string | undefined;
  let rejectedAcknowledgementCount = 0;
  let frozenPollCount = 0;
  let opened = 0;
  let currentServerId = "server-1";
  let holdNextSessionOpen = false;
  let heldSessionOpen: { resolve: (value: ReturnType<typeof response>) => void; value: ReturnType<typeof response> }
    | undefined;
  let heldSubscriptionKind: "agents" | "projects" | undefined;
  let heldSubscription: { id: string | number; sessionId: string; scope: { kind: "subagentCatalog"; taskId: "agents" | "projects" } }
    | undefined;

  return {
    fetch: vi.fn<ReliableHttpFetch>(async (input, init) => {
      if (init.method === "GET") {
        if (rejectAcknowledgementOnNextReceive) {
          rejectAcknowledgementOnNextReceive = false;
          rejectedAcknowledgementCount += 1;
          return response(409, "invalid acknowledgement");
        }
        if (expireReplayOnNextReceive) {
          expireReplayOnNextReceive = false;
          return response(409, { resyncRequired: true });
        }
        if (freezeNextReceive) {
          freezeNextReceive = false;
          frozenPollCount += 1;
          return new Promise((_resolve, reject) => {
            init.signal?.addEventListener("abort", () => reject(abortError()), { once: true });
          });
        }
        const sessionId = init.headers["X-OpenAIDE-Session-Id"] ?? "";
        if (
          rejectReplacementPollBeforeInitialize
          && sessionId !== "session-1"
          && !initialized.includes(sessionId)
        ) {
          return response(410, "client is not initialized");
        }
        const after = Number(init.headers["X-OpenAIDE-After"] ?? "0");
        const available = (frames.get(sessionId) ?? []).filter((frame) => frame.sequence > after);
        if (available.length > 0) return response(200, { frames: available });
        return response(204, "");
      }

      const body = JSON.parse(init.body ?? "{}") as {
        transport?: string;
        sessionId?: string;
        message?: RpcMessage;
      };
      if (body.transport === "open") {
        opened += 1;
        const endpoint = String(input);
        openedEndpoints.push(endpoint);
        const serverId = serverByEndpoint && endpoint.includes("server-two")
          ? "server-2"
          : currentServerId;
        const sessionId = `session-${opened}`;
        sessionServers.set(sessionId, serverId);
        const openedResponse = response(200, {
          transportVersion: 1,
          sessionId,
          serverId,
        });
        if (holdNextSessionOpen) {
          holdNextSessionOpen = false;
          return new Promise((resolve) => {
            heldSessionOpen = { resolve, value: openedResponse };
          });
        }
        return openedResponse;
      }

      const sessionId = body.sessionId ?? "";
      const message = body.message;
      if (!message || !("id" in message)) {
        throw new Error("Test transport expected a JSON-RPC message with an id");
      }
      if (!("method" in message)) {
        secretResponses.push(sessionId);
        return response(204, "");
      }
      if (message.method === CLIENT_INITIALIZE) {
        initialized.push(sessionId);
        if (rejectNextInitialization) {
          const code = rejectNextInitialization;
          rejectNextInitialization = undefined;
          enqueue(sessionId, {
            jsonrpc: "2.0",
            id: message.id,
            error: { error: { code, message: "Update OpenAIDE on your computer", recoverable: false } },
          });
          return response(204, "");
        }
        if (sessionId !== "session-1" && failNextReplacementInitialization) {
          failNextReplacementInitialization = false;
          enqueue(sessionId, {
            jsonrpc: "2.0",
            id: message.id,
            error: {
              error: {
                code: "internal",
                message: "replacement initialization failed",
              },
            },
          });
          return response(204, "");
        }
        enqueue(sessionId, {
          jsonrpc: "2.0",
          id: message.id,
          result: {
            result: initializeResult(
              sessionId === "session-1" ? "cursor-1" : "cursor-2",
              sessionServers.get(sessionId) ?? "server-1",
              references.length ? 0 : 5,
            ),
          },
        });
        return response(204, "");
      }
      if (message.method === CLIENT_HEARTBEAT) {
        heartbeats.push(sessionId);
        if (sessionId === "session-1" && trigger === "heartbeat") {
          enqueueNotInitialized(sessionId, message.id);
        } else {
          enqueue(sessionId, {
            jsonrpc: "2.0",
            id: message.id,
            result: { result: {} },
          });
        }
        return response(204, "");
      }
      if (message.method === TASK_SEND) {
        sentMessages.push(sessionId);
        return response(410, "session expired");
      }
      if (message.method === FILE_VIEWER_RESOLVE_REFERENCES) {
        references.push(sessionId);
        enqueueNotInitialized(sessionId, message.id);
        return response(204, "");
      }
      if (message.method === TASK_LIST) {
        taskLists.push(sessionId);
        if (sessionId === "session-1") {
          if (expiry === "transport") return response(410, "session expired");
          enqueueNotInitialized(sessionId, message.id);
          return response(204, "");
        }
        enqueue(sessionId, {
          jsonrpc: "2.0",
          id: message.id,
          result: { result: { tasks: [], revision: 2 } },
        });
        return response(204, "");
      }
      if (message.method === STATE_SUBSCRIBE) {
        const scope = (message.params as { scope: { kind: "subagentCatalog"; taskId: "agents" | "projects" } }).scope;
        subscriptions.push(`${sessionId}:${scope.taskId}`);
        if (sessionId === "session-2" && heldSubscriptionKind === scope.taskId) {
          heldSubscriptionKind = undefined;
          heldSubscription = { id: message.id, sessionId, scope };
          return response(204, "");
        }
        enqueueSubscription(sessionId, message.id, scope);
        return response(204, "");
      }
      throw new Error(`Unexpected test request: ${message.method}`);
    }),
    openedSessions: () => opened,
    openedEndpoints: () => openedEndpoints,
    frozenPolls: () => frozenPollCount,
    heartbeatSessions: () => heartbeats,
    initializedSessions: () => initialized,
    referenceSessions: () => references,
    taskListSessions: () => taskLists,
    subscriptionSessions: () => subscriptions,
    secretResponseSessions: () => secretResponses,
    freezeNextReceive() {
      freezeNextReceive = true;
    },
    expireReplayOnNextReceive() {
      expireReplayOnNextReceive = true;
    },
    rejectAcknowledgementOnNextReceive() {
      rejectAcknowledgementOnNextReceive = true;
    },
    failNextReplacementInitialization() {
      failNextReplacementInitialization = true;
    },
    rejectNextInitialization(code: string) {
      rejectNextInitialization = code;
    },
    restartServer() {
      currentServerId = "server-2";
    },
    sentMessageSessions: () => sentMessages,
    rejectedAcknowledgements: () => rejectedAcknowledgementCount,
    holdNextSessionOpen() {
      holdNextSessionOpen = true;
    },
    resolveHeldSessionOpen() {
      if (!heldSessionOpen) throw new Error("No held session open");
      heldSessionOpen.resolve(heldSessionOpen.value);
      heldSessionOpen = undefined;
    },
    holdNextSubscription(kind: "agents" | "projects") {
      heldSubscriptionKind = kind;
    },
    resolveHeldSubscription() {
      if (!heldSubscription) throw new Error("No held subscription");
      enqueueSubscription(heldSubscription.sessionId, heldSubscription.id, heldSubscription.scope);
      heldSubscription = undefined;
    },
    sendSecretRead(sessionId: string) {
      enqueue(sessionId, {
        jsonrpc: "2.0",
        id: "secret-1",
        method: SECRET_READ,
        params: { key: "agent.secret" },
      });
    },
  };

  function enqueue(sessionId: string, message: RpcMessage) {
    const sessionFrames = frames.get(sessionId) ?? [];
    sessionFrames.push({ sequence: sessionFrames.length + 1, message });
    frames.set(sessionId, sessionFrames);
  }

  function enqueueNotInitialized(sessionId: string, id: string | number) {
    enqueue(sessionId, {
      jsonrpc: "2.0",
      id,
      error: {
        error: {
          code: "notInitialized",
          message: "client/initialize must succeed before product requests",
        },
      },
    });
  }

  function enqueueSubscription(
    sessionId: string,
    id: string | number,
    scope: { kind: "subagentCatalog"; taskId: "agents" | "projects" },
  ) {
    enqueue(sessionId, {
      jsonrpc: "2.0",
      id,
      result: {
        result: { scope, snapshot: { kind: "subagentCatalog", catalog: {} } },
      },
    });
  }
}

function createStalledReceiveTransport() {
  const frames = new Map<string, Array<{ sequence: number; message: RpcMessage }>>();
  const initialized: string[] = [];
  let opened = 0;
  let firstSessionDelivered = false;

  return {
    fetch: vi.fn<ReliableHttpFetch>(async (_input, init) => {
      if (init.method === "GET") {
        const sessionId = init.headers["X-OpenAIDE-Session-Id"] ?? "";
        if (sessionId === "session-1" && firstSessionDelivered) {
          // Models the affected embedded HTTP implementation: neither fetch nor
          // its AbortSignal ever settles after the initial response.
          return new Promise(() => undefined);
        }
        const after = Number(init.headers["X-OpenAIDE-After"] ?? "0");
        const available = (frames.get(sessionId) ?? []).filter((frame) => frame.sequence > after);
        if (sessionId === "session-1" && available.length > 0) firstSessionDelivered = true;
        if (available.length > 0) return response(200, { frames: available });
        if (sessionId !== "session-1") return response(204, "");
        return new Promise((_resolve, reject) => {
          init.signal?.addEventListener("abort", () => reject(abortError()), { once: true });
        });
      }

      const body = JSON.parse(init.body ?? "{}") as {
        transport?: string;
        sessionId?: string;
        message?: RpcMessage;
      };
      if (body.transport === "open") {
        opened += 1;
        return response(200, {
          transportVersion: 1,
          sessionId: `session-${opened}`,
          serverId: "server-1",
        });
      }
      const sessionId = body.sessionId ?? "";
      const message = body.message;
      if (!message || !("id" in message) || !("method" in message)) {
        throw new Error("Test transport expected a request");
      }
      if (message.method !== CLIENT_INITIALIZE) {
        throw new Error(`Unexpected test request: ${message.method}`);
      }
      initialized.push(sessionId);
      const sessionFrames = frames.get(sessionId) ?? [];
      sessionFrames.push({
        sequence: sessionFrames.length + 1,
        message: {
          jsonrpc: "2.0",
          id: message.id,
          result: { result: initializeResult(`cursor-${opened}`) },
        },
      });
      frames.set(sessionId, sessionFrames);
      return response(204, "");
    }),
    openedSessions: () => opened,
    initializedSessions: () => initialized,
  };
}

function response(status: number, body: unknown) {
  const text = typeof body === "string" ? body : JSON.stringify(body);
  return {
    ok: status >= 200 && status < 300,
    status,
    text: async () => text,
  };
}

function abortError() {
  const error = new Error("aborted");
  error.name = "AbortError";
  return error;
}

function initializeResult(tag = "cursor-1", serverId = "server-1", minor = 5) {
  return {
    snapshot: {
      server: { serverId, protocolVersion: { major: 5, minor }, capabilities: {} },
      stateRoot: { stateRootId: "root-1" },
      client: {
        clientInstanceId: "client-1",
        shellKind: "web" as const,
        surface: { kind: "home" as const },
      },
      global: { newTaskDefaults: { projectId: tag, agentId: null, nativeSessionConfigOptions: [] } },
    },
  };
}
