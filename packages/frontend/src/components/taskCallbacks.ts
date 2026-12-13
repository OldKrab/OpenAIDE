import {
  ATTACHMENT_CREATE_FILE_REFERENCE,
  ATTACHMENT_LIST_DIRECTORY,
  ATTACHMENT_LIST_ROOTS,
  ATTACHMENT_REVEAL,
  TASK_CHAT_PAGE,
  TASK_SEARCH_FILES,
  TASK_SET_CONFIG_OPTION,
  TASK_TOOL_IMAGE_PREVIEW,
  type AppServerSession,
  type AgentConfigOptionId,
  type BackendConnection,
  type ClientMutationId,
  type ClientInstanceId,
  type FileBrowserEntryId,
  type MessageId,
  type StateRootId,
  type SubagentId,
  type FileBrowserRootId,
  type TaskId,
} from "@openaide/app-server-client";
import { postHostMessage } from "../services/hostBridge";
import { startAppServerStateSubscription } from "../services/appServerStateSubscriptions";
import {
  attachmentHandleResource,
  releaseAttachmentResources,
} from "../services/attachmentResources";
import { createConfirmedEmbeddedAttachment } from "../services/embeddedAttachmentSelection";
import {
  appendTaskQueueIntent,
  cancelTaskIntent,
  stopBackgroundCommandIntent,
  stopSubagentIntent,
  closeTaskPlanIntent,
  removeTaskQueueMessageIntent,
  reloadNativeSessionIntent,
  setTaskPermissionPolicyIntent,
  moveTaskQueueMessageIntent,
  takeTaskQueueMessageIntent,
  sendTaskQueueMessageNowIntent,
  resumeTaskQueueIntent,
  sendTaskPromptIntent,
} from "../intents/taskMutationIntents";
import { requestComposerHistory } from "../intents/taskReadIntents";
import { requestChatImage } from "../intents/chatImageIntents";
import { requestChatAudio } from "../intents/chatAudioIntents";
import { decodeVoiceAudio } from "../services/voiceAudio";
import { recordFrontendLifecycleEvent } from "../services/frontendLifecycleTelemetry";
import { respondToPermissionIntent, respondToQuestionIntent } from "../intents/taskIntents";
import { appServerAttachment, localImageAttachment, uploadedComposerAttachment } from "../state/composerOptions";
import type { VoiceRecordingSummary } from "../state/voiceMessages";
import type { ClientDiagnosticFields } from "../intents/clientDiagnosticsIntents";
import type { FileUploadKind } from "../services/fileUploadHttp";
import { uploadComposerFile } from "../services/composerUploads";
import { mapProtocolConfigOptions } from "../state/appServerProtocolMapping";
import { configOptionsMutable } from "../state/configOptionState";
import { mapProtocolChatPage } from "../state/taskReadMapping";
import { chatKey } from "../state/store";
import type { AppCallbacksDependencies, TaskCallbacks } from "./appControllerCallbackTypes";
import { currentFrontendShell } from "../services/frontendShell";

type TaskDependencies = Pick<
  AppCallbacksDependencies,
  | "attachmentResources"
  | "asyncOperations"
  | "backendConnection"
  | "clientInstanceId"
  | "createSnapshotRequestId"
  | "dispatch"
  | "state"
>;

type TaskBackendConnection = Partial<Pick<
  AppServerSession,
  "request" | "subscribeState"
>>;

function canRequest(
  connection: TaskBackendConnection | undefined,
): connection is TaskBackendConnection & Pick<BackendConnection, "request"> {
  return Boolean(connection?.request);
}

export function createTaskCallbacks({
  attachmentResources,
  asyncOperations,
  backendConnection,
  clientInstanceId,
  createSnapshotRequestId,
  dispatch,
  state,
}: TaskDependencies): TaskCallbacks {
  return {
    addToQueue: (notBefore) => {
      if (!state.snapshot) return;
      const taskId = state.snapshot.task.task_id;
      const input = state.taskInputs[taskId] ?? { prompt: "", context: [] };
      appendTaskQueueIntent({
        attachmentResources,
        backendConnection,
        clientInstanceId,
        createSnapshotRequestId,
        dispatch,
        postHostMessage,
        stateRootId: state.appServerStateRootId,
      }, state.snapshot, input, notBefore);
    },
    cancel: () => {
      const cancel = () => cancelTaskIntent(
        {
          backendConnection,
          clientInstanceId,
          createSnapshotRequestId,
          dispatch,
          postHostMessage,
          stateRootId: state.appServerStateRootId,
        },
        state.snapshot,
      );
      cancel();
    },
    stopBackgroundCommand: (commandId) => {
      void stopBackgroundCommandIntent(
        {
          backendConnection,
          clientInstanceId,
          createSnapshotRequestId,
          dispatch,
          postHostMessage,
          stateRootId: state.appServerStateRootId,
        },
        state.snapshot,
        commandId,
      );
    },
    stopSubagent: (subagentId) => stopSubagentIntent(
      {
        backendConnection,
        clientInstanceId,
        createSnapshotRequestId,
        dispatch,
        postHostMessage,
        stateRootId: state.appServerStateRootId,
      },
      state.snapshot,
      subagentId,
    ),
    closePlan: () => closeTaskPlanIntent(
      {
        backendConnection,
        clientInstanceId,
        createSnapshotRequestId,
        dispatch,
        postHostMessage,
        stateRootId: state.appServerStateRootId,
      },
      state.snapshot,
    ),
    fileBrowser: createTaskFileBrowserCallbacks(backendConnection, dispatch, state, attachmentResources),
    // Pass the connection itself: callbacks are rebuilt on every App render, and
    // the Task page keys its file-existence cache and file panel on this identity.
    fileViewer: canRequest(backendConnection) ? backendConnection : undefined,
    loadComposerHistory: () => {
      const taskId = state.snapshot?.task.task_id;
      if (!taskId) return Promise.resolve([]);
      return requestComposerHistory(
        backendConnection?.request ? { request: backendConnection.request } : undefined,
        { kind: "task", taskId: taskId as TaskId },
      );
    },
    loadChatPage: (beforeCursor, subagentId) => {
      if (!state.snapshot) return;
      const task = state.snapshot.task;
      const key = chatKey(task.task_id, subagentId);
      const operation = asyncOperations.claim(`chat-page:${key}`);
      const requestGeneration = operation.id;
      dispatch({ type: "chatPage:start", taskId: task.task_id, subagentId, requestGeneration });
      if (!backendConnection?.request) {
        dispatch({
          type: "chatPage:error",
          taskId: task.task_id,
          subagentId,
          requestGeneration,
          message: appServerRequiredMessage(),
        });
        return undefined;
      }
      void backendConnection.request(TASK_CHAT_PAGE, {
        taskId: task.task_id as TaskId,
        ...(subagentId ? { subagentId: subagentId as SubagentId } : {}),
        beforeCursor: beforeCursor as MessageId,
        limit: 50,
      })
        .then((page) => {
          if (!asyncOperations.owns(operation)) return;
          dispatch({
            type: "chatPage:result",
            taskId: task.task_id,
            subagentId,
            requestGeneration,
            page: mapProtocolChatPage(page, task.updated_at),
          });
        })
        .catch((error) => {
          if (!asyncOperations.owns(operation)) return;
          dispatch({
            type: "chatPage:error",
            taskId: task.task_id,
            subagentId,
            requestGeneration,
            message: safeErrorMessage(error),
          });
        });
      return requestGeneration;
    },
    reportToolDetailUnavailable: ({ toolKind, scope }) => {
      if (!state.snapshot) return;
      // Metadata only: a Tool kind from a fixed set, the Chat scope and the Task id.
      recordFrontendLifecycleEvent(
        backendConnection as Pick<BackendConnection, "request"> | undefined,
        "tool_detail_unavailable",
        { task_id: state.snapshot.task.task_id, tool_kind: toolKind, scope },
      );
    },
    subscribeSubagentChat: (subagentId) => {
      if (!state.snapshot) return () => undefined;
      const task = state.snapshot.task;
      const fields = { task_id: task.task_id, subagent_id: subagentId };
      const subscribeState = backendConnection?.subscribeState;
      if (!subscribeState) {
        dispatch({ type: "subagentChat:error", taskId: task.task_id, subagentId, message: appServerRequiredMessage() });
        return () => undefined;
      }
      const diagnostics = backendConnection as Pick<BackendConnection, "request"> | undefined;
      const startedAt = Date.now();
      recordFrontendLifecycleEvent(diagnostics, "subagent_history_subscription_started", fields);
      let settled = false;
      const stop = startAppServerStateSubscription({
        backendConnection: { subscribeState },
        context: {},
        dispatch,
        onBaselineError: (error) => {
          recordFrontendLifecycleEvent(diagnostics, "subagent_history_baseline_failed", {
            ...fields,
            duration_ms: Date.now() - startedAt,
            error_name: error instanceof Error ? error.name : typeof error,
          });
          dispatch({
            type: "subagentChat:error",
            taskId: task.task_id,
            subagentId,
            message: "Unable to load this subagent's history.",
          });
        },
        onBaselineReady: () => {
          if (settled) return;
          settled = true;
          recordFrontendLifecycleEvent(diagnostics, "subagent_history_baseline_ready", {
            ...fields,
            duration_ms: Date.now() - startedAt,
          });
        },
        scope: { kind: "subagentHistory", taskId: task.task_id as TaskId, subagentId: subagentId as SubagentId },
        subagentCreatedAt: task.updated_at,
      });
      return () => {
        stop();
        dispatch({ type: "subagentChat:close", taskId: task.task_id, subagentId });
      };
    },
    loadToolImagePreview: async (artifactId) => {
      if (!state.snapshot || !backendConnection?.request) return undefined;
      try {
        const result = await backendConnection.request(TASK_TOOL_IMAGE_PREVIEW, {
          taskId: state.snapshot.task.task_id as TaskId,
          artifactId,
        });
        return result.preview ?? undefined;
      } catch {
        // Preview is an optional enhancement; Tool text remains the recovery surface.
        return undefined;
      }
    },
    loadChatImage: (taskId, imageId, variant) => {
      if (!backendConnection?.request) return Promise.reject(new Error(appServerRequiredMessage()));
      // The session object itself keys the diagnostics batch shared with route events.
      const connection = backendConnection as Required<Pick<NonNullable<typeof backendConnection>, "request">>;
      return requestChatImage(connection, taskId, imageId, variant, (event, fields) =>
        recordFrontendLifecycleEvent(connection, event, fields));
    },
    loadChatAudio: (taskId, audioId) => {
      if (!backendConnection?.request) return Promise.reject(new Error(appServerRequiredMessage()));
      const connection = backendConnection as Required<Pick<NonNullable<typeof backendConnection>, "request">>;
      return requestChatAudio(connection, taskId, audioId, {
        decode: (data) => decodeVoiceAudio(data),
        log: (event, fields) => recordFrontendLifecycleEvent(connection, event, fields),
      });
    },
    subscribeToolDetail: (artifactId) => {
      if (!state.snapshot) return () => undefined;
      const taskId = state.snapshot.task.task_id;
      if (!backendConnection?.subscribeState || !state.appServerStateRootId) {
        dispatch({ type: "toolDetail:error", taskId, artifactId, message: appServerRequiredMessage() });
        return () => undefined;
      }
      dispatch({ type: "toolDetail:start", taskId, artifactId });
      return startAppServerStateSubscription({
        backendConnection: {
          subscribeState: backendConnection.subscribeState,
        },
        context: {},
        dispatch,
        onBaselineError: (error) => dispatch({
          type: "toolDetail:error",
          taskId,
          artifactId,
          message: safeErrorMessage(error),
        }),
        scope: { kind: "toolDetail", taskId: taskId as TaskId, artifactId },
      });
    },
    moveAttachment: (attachmentId, targetIndex) => {
      if (!state.snapshot) return;
      dispatch({ type: "taskInput:attachment:move", taskId: state.snapshot.task.task_id, attachmentId, targetIndex });
    },
    removeAttachment: (attachmentId) => {
      if (!state.snapshot) return;
      const taskId = state.snapshot.task.task_id;
      const attachment = state.taskInputs[taskId]?.context.find((item) => item.local_id === attachmentId);
      dispatch({ type: "taskInput:attachment:remove", taskId, attachmentId });
      if (attachment?.app_server_handle_id && attachmentResources) {
        attachmentResources.release({ taskId, handleId: attachment.app_server_handle_id });
        return;
      }
      releaseAttachmentResources(
        backendConnection,
        taskId,
        attachment?.app_server_handle_id
          ? [attachmentHandleResource(attachment.app_server_handle_id)]
          : [],
      );
    },
    removeQueueMessage: (queuedMessageId) => {
      return removeTaskQueueMessageIntent({
        attachmentResources,
        backendConnection,
        clientInstanceId,
        createSnapshotRequestId,
        dispatch,
        postHostMessage,
        stateRootId: state.appServerStateRootId,
      }, state.snapshot, queuedMessageId);
    },
    reloadNativeSession: () => reloadNativeSessionIntent({
      attachmentResources,
      backendConnection,
      clientInstanceId,
      createSnapshotRequestId,
      dispatch,
      postHostMessage,
      stateRootId: state.appServerStateRootId,
    }, state.snapshot),
    takeQueueMessage: (queuedMessageId) => {
      const taskId = state.snapshot?.task.task_id;
      if (!taskId) return Promise.resolve();
      return takeTaskQueueMessageIntent({
        attachmentResources, backendConnection, clientInstanceId, createSnapshotRequestId,
        dispatch, postHostMessage, stateRootId: state.appServerStateRootId,
      }, state.snapshot, state.taskInputs[taskId] ?? { prompt: "", context: [] }, queuedMessageId);
    },
    moveQueueMessage: (queuedMessageId, targetIndex) => {
      return moveTaskQueueMessageIntent({
        attachmentResources, backendConnection, clientInstanceId, createSnapshotRequestId,
        dispatch, postHostMessage, stateRootId: state.appServerStateRootId,
      }, state.snapshot, queuedMessageId, targetIndex);
    },
    sendQueueMessageNow: (queuedMessageId) => {
      return sendTaskQueueMessageNowIntent({
        attachmentResources, backendConnection, clientInstanceId, createSnapshotRequestId,
        dispatch, postHostMessage, stateRootId: state.appServerStateRootId,
      }, state.snapshot, queuedMessageId);
    },
    resumeQueue: () => resumeTaskQueueIntent({
      attachmentResources, backendConnection, clientInstanceId, createSnapshotRequestId,
      dispatch, postHostMessage, stateRootId: state.appServerStateRootId,
    }, state.snapshot),
    revealAttachment: (attachmentId) => {
      if (!state.snapshot || !backendConnection?.request) return Promise.reject(new Error(appServerRequiredMessage()));
      const taskId = state.snapshot.task.task_id;
      const attachment = state.taskInputs[taskId]?.context.find((item) => item.local_id === attachmentId);
      if (!attachment?.app_server_handle_id) return Promise.reject(new Error("Attachment handle unavailable"));
      return backendConnection
        .request(ATTACHMENT_REVEAL, {
          taskId: taskId as TaskId,
          handleId: attachment.app_server_handle_id,
        })
        .then(() => undefined);
    },
    respondToPermission: (requestId, optionId) => {
      respondToPermissionIntent(
        {
          backendConnection: backendConnection?.request
            ? { request: backendConnection.request }
            : undefined,
          dispatch,
          state,
        },
        requestId,
        optionId,
      );
    },
    respondToQuestion: (requestId, response) => {
      respondToQuestionIntent({
        backendConnection: backendConnection?.request
          ? { request: backendConnection.request }
          : undefined,
        dispatch,
        state,
      }, requestId, response);
    },
    sendPrompt: (prompt) => {
      if (!state.snapshot) return;
      const taskId = state.snapshot.task.task_id;
      const taskInput = state.taskInputs[taskId] ?? { prompt: "", context: [] };
      const input = prompt === undefined ? taskInput : { ...taskInput, prompt };
      sendTaskPromptIntent(
        {
          attachmentResources,
          backendConnection,
          clientInstanceId,
          createSnapshotRequestId,
          dispatch,
          postHostMessage,
          stateRootId: state.appServerStateRootId,
        },
        state.snapshot,
        input,
      );
    },
    setPermissionPolicy: (policy) => setTaskPermissionPolicyIntent(
      {
        backendConnection,
        clientInstanceId,
        createSnapshotRequestId,
        dispatch,
        postHostMessage,
        stateRootId: state.appServerStateRootId,
      },
      state.snapshot,
      policy,
    ),
    selectConfigOption: (configId, value) => {
      if (!state.snapshot) return;
      const taskId = state.snapshot.task.task_id;
      const catalog = state.snapshot.agent_config;
      if (!configOptionsMutable(state.snapshot.agent_config)) {
        dispatch({
          type: "taskInput:error",
          taskId,
          message: "Configuration options are not currently editable.",
        });
        return;
      }
      const request = backendConnection?.request;
      if (!request) {
        dispatch({ type: "taskInput:error", taskId, message: appServerRequiredMessage() });
        return;
      }
      const mutationId = createTaskConfigMutationId(configId);
      void request(TASK_SET_CONFIG_OPTION, {
        taskId: taskId as TaskId,
        configId: configId as AgentConfigOptionId,
        value,
        clientMutationId: mutationId,
      })
        .then((result) => {
          // The result remains authoritative if the event stream is interrupted,
          // but it owns only the Agent Configuration Option projection.
          dispatch({
            type: "taskConfig:result",
            taskId,
            catalog: mapProtocolConfigOptions(result.agentConfig, state.snapshot!.task.agent_id),
          });
        })
        .catch((error) => {
          dispatch({
            type: "taskInput:configError",
            taskId,
            mutationId,
            message: safeErrorMessage(error),
            catalog,
          });
          // Any durable change the failed mutation made arrives through the
          // Task subscription, so nothing is re-read here.
          globalThis.setTimeout(() => {
            dispatch({ type: "taskInput:configError:clear", taskId, mutationId });
          }, 10_000);
        });
    },
  };
}

function createTaskFileBrowserCallbacks(
  backendConnection: TaskBackendConnection | undefined,
  dispatch: TaskDependencies["dispatch"],
  state: TaskDependencies["state"],
  attachmentResources: TaskDependencies["attachmentResources"],
) {
  const request = backendConnection?.request;
  const taskId = state.snapshot?.task.task_id;
  const files = currentFrontendShell()?.files;
  if (!request || !taskId) return undefined;
  return {
    ownerKey: `task:${taskId}`,
    ...(currentFrontendShell()?.photoCapture ? { photoCapture: true as const } : {}),
    ...(files ? { attachmentMode: files.kind, attachFiles: async (
      selectedFiles: File[],
      options: { onProgress: (progress: { loaded: number; total: number }) => void; signal: AbortSignal; maxFiles: number; kind?: FileUploadKind; voice?: VoiceRecordingSummary },
    ) => {
      const attachments = files.kind === "nativePicker"
        ? await files.pick(taskId)
        : selectedFiles.length === 1
          ? [await uploadComposerFile(files, backendConnection, taskId, selectedFiles[0], options)]
          : [];
      const release = (attachment: (typeof attachments)[number]) => {
        if (attachmentResources) {
          attachmentResources.release({ taskId, handleId: attachment.handleId });
          return;
        }
        releaseAttachmentResources(
          backendConnection,
          taskId,
          [attachmentHandleResource(attachment.handleId)],
        );
      };
      const adoption = attachmentResources?.beginAdoption(taskId);
      if (attachmentResources && !adoption) {
        attachments.forEach(release);
        return;
      }
      for (const attachment of attachments.slice(0, options.maxFiles)) {
        if (attachmentResources?.adopt({ taskId, handleId: attachment.handleId }, adoption) === false) return;
        dispatch({
          type: "taskInput:attachment:addAppServer",
          taskId,
          attachment: uploadedComposerAttachment(attachment, selectedFiles[0], options),
        });
      }
      attachments.slice(options.maxFiles).forEach(release);
    } } : {}),
    recordComposerEvent: (event: string, fields: ClientDiagnosticFields) => recordFrontendLifecycleEvent(
      backendConnection as Required<Pick<NonNullable<typeof backendConnection>, "request">>,
      event,
      { task_id: taskId, ...fields },
    ),
    searchFiles: (query: string) => request(TASK_SEARCH_FILES, {
      taskId: taskId as TaskId,
      query,
    }),
    listRoots: async () => {
      const result = await request(ATTACHMENT_LIST_ROOTS, { taskId: taskId as TaskId });
      return result.roots;
    },
    listDirectory: (rootId: FileBrowserRootId, directoryId?: FileBrowserEntryId) =>
      request(ATTACHMENT_LIST_DIRECTORY, {
        taskId: taskId as TaskId,
        rootId,
        directoryId,
    }),
    attachFileReference: async (entryId: FileBrowserEntryId) => {
      const adoption = attachmentResources?.beginAdoption(taskId);
      if (attachmentResources && !adoption) return;
      const result = await request(ATTACHMENT_CREATE_FILE_REFERENCE, {
        taskId: taskId as TaskId,
        entryId,
      });
      if (attachmentResources?.adopt({ taskId, handleId: result.attachment.handleId }, adoption) === false) return;
      dispatch({
        type: "taskInput:attachment:addAppServer",
        taskId,
        attachment: appServerAttachment(result.attachment),
      });
    },
    attachImage: async (file: File) => {
      const data = await fileToBase64(file);
      dispatch({
        type: "taskInput:attachment:addAppServer",
        taskId,
        attachment: localImageAttachment(file, data),
      });
    },
    attachEmbedded: async (entryId: FileBrowserEntryId) => {
      const adoption = attachmentResources?.beginAdoption(taskId);
      if (attachmentResources && !adoption) return;
      const attachment = await createConfirmedEmbeddedAttachment(
        { request },
        taskId as TaskId,
        entryId,
        () => attachmentAdoptionDisposition(attachmentResources, adoption),
      );
      if (attachmentResources?.adopt({ taskId, handleId: attachment.handleId }, adoption) === false) return;
      dispatch({
        type: "taskInput:attachment:addAppServer",
        taskId,
        attachment: appServerAttachment(attachment),
      });
    },
  };
}

function attachmentAdoptionDisposition(
  attachmentResources: TaskDependencies["attachmentResources"],
  adoption: ReturnType<NonNullable<TaskDependencies["attachmentResources"]>["beginAdoption"]>,
) {
  if (!attachmentResources || !adoption) return "current" as const;
  const status = attachmentResources.adoptionStatus(adoption);
  if (status === "replacedReplica") return "forget" as const;
  return status === "current" ? "current" as const : "release" as const;
}

async function fileToBase64(file: File) {
  const bytes = new Uint8Array(await file.arrayBuffer());
  let binary = "";
  const chunkSize = 0x8000;
  for (let index = 0; index < bytes.length; index += chunkSize) {
    binary += String.fromCharCode(...bytes.subarray(index, index + chunkSize));
  }
  return btoa(binary);
}

function safeErrorMessage(error: unknown) {
  return error instanceof Error ? error.message : "Task read request failed";
}

function appServerRequiredMessage() {
  return "App Server connection unavailable.";
}

let nextTaskConfigMutationId = 1;

function createTaskConfigMutationId(configId: string): ClientMutationId {
  const id = `frontend-task-config-${configId}-${nextTaskConfigMutationId}`;
  nextTaskConfigMutationId += 1;
  return id as ClientMutationId;
}
