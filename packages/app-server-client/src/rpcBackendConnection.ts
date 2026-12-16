import type {
  BackendConnection,
  BackendEventListener,
  BackendGenerationInvalidation,
  BackendRecoveryBaseline,
  BackendRecoveryFailure,
  BackendSyncListener,
  BackendUnsubscribe,
} from "./backendConnection.js";
import { createDiagnosticsLogger, type DiagnosticsLogger } from "./diagnostics.js";
import {
  CLIENT_HEARTBEAT,
  CLIENT_INITIALIZE,
  CLIENT_PROBE,
  type AppServerEvent,
  type InitializeParams,
  type InitializeResult,
  type ProtocolMethod,
  type ProtocolVersion,
  type RequestMeta,
  type RequestParamsByMethod,
  type ResponseEnvelope,
  type ResponseResultByMethod,
  type ServerRequestMethod,
  type ServerRequestParamsByMethod,
  type ServerRequestResponseResultByMethod,
  type SyncNotification,
} from "./generated/protocol.js";
import { supportsMethod } from "./protocolSupport.js";
import { AppServerProtocolError, errorEnvelopeFromUnknown } from "./protocolError.js";
import {
  createRpcPeer,
  RpcResponseError,
  type RpcMessageChannel,
  type RpcNotificationMap,
  type RpcRequestMap,
} from "./rpcPeer.js";
import { transportLinkErrorDiagnosticFields } from "./transportLink.js";

type ClientRequests = RpcRequestMap & {
  [M in ProtocolMethod]: {
    params: RequestParamsByMethod[M];
    result: ResponseEnvelope<ResponseResultByMethod[M]>;
  };
};

type ServerRequests = RpcRequestMap & {
  [M in ServerRequestMethod]: {
    params: ServerRequestParamsByMethod[M];
    result: ServerRequestResponseResultByMethod[M];
  };
};

type ServerNotifications = RpcNotificationMap & {
  "app/event": { params: AppServerEvent };
  sync: { params: SyncNotification };
};

export type ReliableBackendConnectionOptions = {
  channel: RpcMessageChannel & { close?(): void };
  heartbeatIntervalMs?: number;
  connectionId?: string;
  logger?: DiagnosticsLogger;
};

export type InternalReliableBackendConnectionOptions = ReliableBackendConnectionOptions & {
  onRequestError?: (error: unknown, method: ProtocolMethod) => void;
  /** Called when heartbeats stop being answered and when the next one is. */
  onResponsivenessChange?: (responsive: boolean) => void;
};

/**
 * Heartbeat intervals one heartbeat may stay unanswered before the App Server
 * counts as silent. The link retries inside itself, so a lost heartbeat stays
 * pending instead of failing. Counting ticks rather than time keeps a page
 * whose timers were paused in the background from reporting silence on wake.
 */
const SILENT_AFTER_HEARTBEAT_TICKS = 2;

/** Adapts the generated App Server contract onto the transport-independent peer. */
export function createReliableBackendConnection(
  options: ReliableBackendConnectionOptions,
): BackendConnection {
  return createInternalReliableBackendConnection(options);
}

/** Adds the request-failure hook the recovering connection classifies with. */
export function createInternalReliableBackendConnection(
  options: InternalReliableBackendConnectionOptions,
): BackendConnection {
  const logger = options.logger ?? createDiagnosticsLogger();
  const connectionContext = connectionDiagnosticFields(options.connectionId);
  const peer = createRpcPeer<
    ClientRequests,
    RpcNotificationMap,
    ServerRequests,
    ServerNotifications
  >(options.channel);
  const eventListeners = new Set<BackendEventListener>();
  const syncListeners = new Set<BackendSyncListener>();
  const generationInvalidationListeners = new Set<
    (event: BackendGenerationInvalidation) => void
  >();
  const recoveryBaselineListeners = new Set<(event: BackendRecoveryBaseline) => void>();
  const recoveryFailureListeners = new Set<(event: BackendRecoveryFailure) => void>();
  let serverProtocol: ProtocolVersion | undefined;
  let initializePromise: Promise<InitializeResult> | undefined;
  let heartbeat: ReturnType<typeof setInterval> | undefined;
  let heartbeatFailureCount = 0;
  let heartbeatFailureActive = false;
  let heartbeatPending = false;
  let heartbeatOverdueTicks = 0;
  let silent = false;
  let silentSince = 0;
  let requestSequence = 0;

  // RpcPeer owns the single protocol handler. Backend consumers are independent
  // projections of that notification stream and therefore need local multicast.
  peer.handleNotification("app/event", (event) => {
    notifyListeners(eventListeners, event, logger, "app_event");
  });
  peer.handleNotification("sync", (notification) => {
    notifyListeners(syncListeners, notification.changes, logger, "sync");
  });

  const connection: BackendConnection = {
    initialize(params: InitializeParams, meta?: RequestMeta) {
      if (initializePromise) return initializePromise;
      initializePromise = sendRequest(CLIENT_INITIALIZE, params, meta).then((result) => {
        serverProtocol = result.snapshot.server.protocolVersion;
        startHeartbeat();
        return result;
      });
      return initializePromise;
    },
    probe() {
      return sendRequest(CLIENT_PROBE, {});
    },
    request(method, params, meta) {
      if (!serverProtocol) return Promise.reject(new Error("Backend connection is not initialized"));
      // Recovery can retry a pre-dispatch rejection on a different App Server.
      // Check the version of the physical connection that will send the request.
      if (!supportsMethod(serverProtocol, method)) {
        logger.warn("backend_rpc_method_unavailable", {
          ...connectionContext, method, server_protocol: serverProtocol, error_kind: "unsupported_method",
        });
        return Promise.reject(new Error("Update OpenAIDE on the connected computer to use this feature."));
      }
      return sendRequest(method, params, meta);
    },
    notify(method, params) {
      if (supportsMethod(serverProtocol, method)) peer.notify(method, params);
    },
    handleRequest(method, handler) {
      return peer.handleRequest(method, (params, context) => handler(params as never, {
        requestId: String(context.requestId) as import("./generated/protocol.js").RequestId,
        scope: context.scope,
        signal: context.signal,
      })) as BackendUnsubscribe;
    },
    handleNotification(method: "app/event" | "sync", handler: BackendEventListener | BackendSyncListener) {
      const listeners = (method === "sync" ? syncListeners : eventListeners) as Set<typeof handler>;
      listeners.add(handler);
      return () => listeners.delete(handler);
    },
    handleGenerationInvalidated(handler) {
      generationInvalidationListeners.add(handler);
      return () => generationInvalidationListeners.delete(handler);
    },
    handleRecoveryBaseline(handler) {
      recoveryBaselineListeners.add(handler);
      return () => recoveryBaselineListeners.delete(handler);
    },
    handleRecoveryFailed(handler) {
      recoveryFailureListeners.add(handler);
      return () => recoveryFailureListeners.delete(handler);
    },
    close() {
      if (heartbeat) clearInterval(heartbeat);
      heartbeat = undefined;
      serverProtocol = undefined;
      logger.info("backend_rpc_connection_closed", connectionContext);
      peer.close();
      options.channel.close?.();
      eventListeners.clear();
      syncListeners.clear();
      generationInvalidationListeners.clear();
      recoveryBaselineListeners.clear();
      recoveryFailureListeners.clear();
    },
  };
  return connection;

  async function sendRequest<M extends ProtocolMethod>(
    method: M,
    params: RequestParamsByMethod[M],
    meta?: RequestMeta,
  ): Promise<ResponseResultByMethod[M]> {
    const operationId = `client-rpc-${++requestSequence}`;
    const logRequest = method !== CLIENT_HEARTBEAT;
    const startedAt = Date.now();
    if (logRequest) {
      logger.info("backend_rpc_request_started", {
        ...connectionContext,
        operation_id: operationId,
        method,
        has_client_request_id: Boolean(meta?.clientRequestId),
      });
    }
    try {
      const response = await peer.request(method, params, meta === undefined ? undefined : {
        meta,
      }) as unknown as ResponseEnvelope<
        ResponseResultByMethod[M]
      >;
      if (logRequest) {
        logger.info("backend_rpc_request_completed", {
          ...connectionContext,
          operation_id: operationId,
          method,
          duration_ms: Date.now() - startedAt,
        });
      }
      return response.result;
    } catch (error) {
      let requestError = error;
      if (error instanceof RpcResponseError) {
        const envelope = errorEnvelopeFromUnknown(error.responseError);
        if (envelope) requestError = new AppServerProtocolError(envelope);
      }
      options.onRequestError?.(requestError, method);
      if (logRequest) {
        logger.warn("backend_rpc_request_failed", {
          ...connectionContext,
          operation_id: operationId,
          method,
          duration_ms: Date.now() - startedAt,
          ...diagnosticErrorFields(requestError),
        });
      }
      throw requestError;
    }
  }

  function startHeartbeat() {
    if (heartbeat) clearInterval(heartbeat);
    heartbeat = setInterval(() => {
      if (!serverProtocol) return;
      if (heartbeatPending) {
        heartbeatOverdueTicks += 1;
        if (heartbeatOverdueTicks === SILENT_AFTER_HEARTBEAT_TICKS && !silent) {
          silent = true;
          silentSince = Date.now();
          logger.warn("backend_heartbeat_overdue", { ...connectionContext, overdue_ticks: heartbeatOverdueTicks });
          options.onResponsivenessChange?.(false);
        }
        return;
      }
      heartbeatPending = true;
      heartbeatOverdueTicks = 0;
      void sendRequest(CLIENT_HEARTBEAT, {})
        .then(() => {
          if (silent) {
            silent = false;
            logger.info("backend_heartbeat_answered_after_silence", {
              ...connectionContext,
              duration_ms: Date.now() - silentSince,
            });
            options.onResponsivenessChange?.(true);
          }
          if (!heartbeatFailureActive) return;
          const recoveredAfterFailureCount = heartbeatFailureCount;
          heartbeatFailureActive = false;
          heartbeatFailureCount = 0;
          logger.info("backend_heartbeat_recovered", {
            ...connectionContext,
            failure_count: recoveredAfterFailureCount,
          });
        })
        .catch((error) => {
          heartbeatFailureCount += 1;
          if (!heartbeatFailureActive) {
            heartbeatFailureActive = true;
            logger.warn("backend_heartbeat_failed", {
              ...connectionContext,
              failure_count: heartbeatFailureCount,
              ...diagnosticErrorFields(error),
            });
          }
        })
        .finally(() => {
          heartbeatPending = false;
        });
    }, options.heartbeatIntervalMs ?? 5_000);
  }
}

export function diagnosticErrorFields(error: unknown) {
  return {
    error_kind: error instanceof Error && error.name ? error.name : typeof error,
    ...(error instanceof AppServerProtocolError
      ? { error_code: error.protocolError.code }
      : {}),
    ...transportLinkErrorDiagnosticFields(error),
  };
}

function connectionDiagnosticFields(connectionId: string | undefined) {
  return connectionId === undefined ? {} : { connection_id: connectionId };
}

export function notifyListeners<T>(
  listeners: Iterable<(event: T) => void>,
  event: T,
  logger: DiagnosticsLogger,
  listenerKind: string,
) {
  for (const listener of listeners) {
    try {
      listener(event);
    } catch (error) {
      // Recovery ownership must not depend on the health of an independent observer.
      logger.error("backend_lifecycle_listener_failed", {
        listener_kind: listenerKind,
        error_kind: error instanceof Error && error.name ? error.name : typeof error,
      });
    }
  }
}