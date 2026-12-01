import type { ActivityToolDetails, Attachment, MessagePage } from "@openaide/app-shell-contracts";
import { mergePageState } from "./chatPaging";
import { invalidateAppServerAttachments, localAttachment, moveAttachment, selectionWithProject } from "./composerOptions";
import type { ComposerAttachment } from "./composerOptions";
import type { AppAction } from "./appReducer";
import { configOptionsCatalogKey } from "./configOptionState";
import { chatKey, toolDetailCacheKey, type AppState, type TaskOpenError } from "./store";

type TaskInteractionAction =
  | { type: "taskConfig:result"; taskId: string; catalog: import("@openaide/app-shell-contracts").ConfigOptionsCatalog }
  | { type: "taskInput:prompt"; taskId: string; prompt: string }
  | { type: "taskInput:attachment:add"; taskId: string; attachment: Attachment }
  | { type: "taskInput:attachment:addAppServer"; taskId: string; attachment: ComposerAttachment }
  | { type: "taskInput:attachment:remove"; taskId: string; attachmentId: string }
  | { type: "taskInput:attachment:move"; taskId: string; attachmentId: string; targetIndex: number }
  | { type: "taskInput:clear"; taskId: string }
  | { type: "taskInput:submit"; taskId: string; input?: { prompt: string; context: ComposerAttachment[] } }
  | { type: "taskInput:sendError"; taskId: string; message?: string }
  | {
      type: "taskSend:accepted";
      taskId: string;
      userMessageId: import("@openaide/app-server-client").MessageId;
      snapshot?: import("@openaide/app-shell-contracts").TaskSnapshot;
    }
  | {
      type: "newTaskSend:accepted";
      taskId: string;
      userMessageId: import("@openaide/app-server-client").MessageId;
    }
  | { type: "taskQueue:accepted"; taskId: string; queueRevision: number }
  | { type: "taskQueue:take:start"; taskId: string; item: import("@openaide/app-shell-contracts").QueuedMessage; index: number }
  | { type: "taskQueue:take:collapse"; taskId: string; queuedMessageId: string; context: ComposerAttachment[] }
  | { type: "taskQueue:take:accepted"; taskId: string; queuedMessageId: string; prompt: string; context: ComposerAttachment[] }
  | { type: "taskQueue:take:error"; taskId: string; queuedMessageId: string; message: string }
  | { type: "taskInput:error"; taskId: string; message?: string }
  | { type: "taskInput:error:clear"; taskId: string }
  | {
      type: "taskInput:configError";
      taskId: string;
      mutationId: string;
      message: string;
      catalog?: import("@openaide/app-shell-contracts").ConfigOptionsCatalog;
    }
  | { type: "taskInput:configError:clear"; taskId: string; mutationId: string }
  | { type: "taskInput:cancelError"; taskId: string; message: string }
  | { type: "taskInput:attachments:invalidate"; taskId: string; message: string }
  | { type: "taskOpen:start"; taskId: string }
  | { type: "taskOpen:accepted"; taskId: string }
  | { type: "taskOpen:error"; taskId: string; kind?: TaskOpenError["kind"]; message: string }
  | { type: "chatPage:start"; taskId: string; subagentId?: string; requestGeneration: number }
  | { type: "chatPage:result"; taskId: string; subagentId?: string; requestGeneration: number; page: MessagePage }
  | { type: "chatPage:error"; taskId: string; subagentId?: string; requestGeneration: number; message: string }
  | { type: "toolDetail:start"; taskId: string; artifactId: string }
  | { type: "toolDetail:result"; taskId: string; artifactId: string; details: ActivityToolDetails }
  | { type: "toolDetail:error"; taskId: string; artifactId: string; message: string }
  | { type: "permission:responding"; requestId: string }
  | { type: "permission:error"; requestId: string; message: string }
  | { type: "question:responding"; requestId: string }
  | { type: "question:error"; requestId: string; message: string };

export function reduceTaskInteractionState(state: AppState, action: AppAction): AppState | undefined {
  if (!isTaskInteractionAction(action)) return undefined;
  switch (action.type) {
    case "taskConfig:result": {
      const cachedSnapshot = state.taskSnapshots[action.taskId];
      const activeSnapshot = state.snapshot?.task.task_id === action.taskId
        ? state.snapshot
        : undefined;
      if (!cachedSnapshot && !activeSnapshot) return state;
      // Config mutation responses confirm only Agent-owned controls. They must not
      // replace unrelated Task state such as Chat, permissions, or runtime status.
      const nextCachedSnapshot = cachedSnapshot
        ? { ...cachedSnapshot, agent_config: action.catalog }
        : undefined;
      const nextActiveSnapshot = activeSnapshot
        ? { ...activeSnapshot, agent_config: action.catalog }
        : state.snapshot;
      return {
        ...state,
        snapshot: nextActiveSnapshot,
        taskSnapshots: nextCachedSnapshot
          ? { ...state.taskSnapshots, [action.taskId]: nextCachedSnapshot }
          : state.taskSnapshots,
      };
    }
    case "taskInput:prompt":
      const input = state.taskInputs[action.taskId];
      if (input?.pending || input?.queueTake) return state;
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: {
            ...input,
            prompt: action.prompt,
            context: input?.context ?? [],
            error: undefined,
          },
        },
      };
    case "taskInput:attachment:add": {
      const input = state.taskInputs[action.taskId] ?? { prompt: "", context: [] };
      if (input.pending || input.queueTake) return state;
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: {
            ...input,
            context: [...input.context, localAttachment(action.attachment)],
            error: undefined,
          },
        },
      };
    }
    case "taskInput:attachment:addAppServer": {
      const input = state.taskInputs[action.taskId] ?? { prompt: "", context: [] };
      if (input.pending || input.queueTake) return state;
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: {
            ...input,
            context: [...input.context, action.attachment],
            error: undefined,
          },
        },
      };
    }
    case "taskInput:attachment:remove": {
      const input = state.taskInputs[action.taskId] ?? { prompt: "", context: [] };
      if (input.pending || input.queueTake) return state;
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: {
            ...input,
            context: input.context.filter((attachment) => attachment.local_id !== action.attachmentId),
            error: undefined,
          },
        },
      };
    }
    case "taskInput:attachment:move": {
      const input = state.taskInputs[action.taskId];
      if (!input || input.pending || input.queueTake) return state;
      const context = moveAttachment(input.context, action.attachmentId, action.targetIndex);
      if (context === input.context) return state;
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: { ...input, context },
        },
      };
    }
    case "taskInput:clear": {
      const { [action.taskId]: _input, ...taskInputs } = state.taskInputs;
      return { ...state, taskInputs };
    }
    case "taskInput:submit": {
      const previousInput = state.taskInputs[action.taskId];
      if (previousInput?.queueTake) return state;
      const input = action.input ?? previousInput ?? { prompt: "", context: [] };
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: {
            prompt: input.prompt,
            context: input.context,
            ...acceptedInputIdentity(previousInput),
            error: undefined,
            pending: {
              prompt: input.prompt,
              context: input.context,
              state: "sending",
            },
          },
        },
      };
    }
    case "taskQueue:take:start": {
      const input = state.taskInputs[action.taskId] ?? { prompt: "", context: [] };
      if (input.pending || input.queueTake || input.prompt.length > 0 || input.context.length > 0) return state;
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: {
            ...input,
            error: undefined,
            queueTake: { item: action.item, index: action.index, stage: "pending" },
          },
        },
      };
    }
    case "taskQueue:take:collapse": {
      const input = state.taskInputs[action.taskId];
      if (input?.queueTake?.item.queued_message_id !== action.queuedMessageId) return state;
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: {
            ...input,
            queueTake: { ...input.queueTake, stage: "collapsing", context: action.context },
          },
        },
      };
    }
    case "taskQueue:take:accepted": {
      const input = state.taskInputs[action.taskId];
      if (input?.queueTake?.item.queued_message_id !== action.queuedMessageId) return state;
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: {
            prompt: action.prompt,
            context: action.context,
            acceptedQueueTakeId: action.queuedMessageId,
          },
        },
      };
    }
    case "taskQueue:take:error": {
      const input = state.taskInputs[action.taskId];
      if (input?.queueTake?.item.queued_message_id !== action.queuedMessageId) return state;
      const { queueTake: _queueTake, ...rest } = input;
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: { ...rest, error: action.message },
        },
      };
    }
    case "taskInput:sendError": {
      const input = state.taskInputs[action.taskId];
      if (!input?.pending) return state;
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: {
            prompt: input.pending.prompt,
            context: input.pending.context,
            ...acceptedInputIdentity(input),
            error: action.message,
          },
        },
      };
    }
    case "newTaskSend:accepted":
    case "taskSend:accepted": {
      const input = state.taskInputs[action.taskId];
      const hasAcceptedMessage = typeof action.userMessageId === "string" && action.userMessageId.length > 0;
      const acceptedTaskInput = input?.pending !== undefined && hasAcceptedMessage;
      const acceptedNewTask = action.type === "newTaskSend:accepted"
        && state.newTask.pending !== undefined && hasAcceptedMessage;
      if (!acceptedTaskInput && !acceptedNewTask) return state;
      const selectedProject = state.projects.find(
        (project) => project.projectId === state.newTask.selection.projectId,
      );
      return {
        ...state,
        taskInputs: acceptedTaskInput
          ? {
              ...state.taskInputs,
              [action.taskId]: {
                prompt: "",
                context: [],
                acceptedUserMessageId: action.userMessageId,
              },
            }
          : state.taskInputs,
        newTask: acceptedNewTask
          ? {
              ...state.newTask,
              prompt: "",
              context: [],
              pending: undefined,
              submitting: false,
              error: undefined,
              configOptions: undefined,
              configOptionsLoading: false,
              configOptionsError: undefined,
              // The accepted worktree belongs to the promoted Task. A fresh New Task
              // starts from its Project root while retaining the Project and Agent.
              selection: selectedProject
                  ? {
                    ...selectionWithProject(state.newTask.selection, selectedProject),
                    isolation: "local",
                  }
                : state.newTask.selection,
            }
          : state.newTask,
      };
    }
    case "taskQueue:accepted": {
      const input = state.taskInputs[action.taskId];
      if (!input?.pending) return state;
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: {
            prompt: "",
            context: [],
            acceptedQueueRevision: action.queueRevision,
          },
        },
      };
    }
    case "taskInput:error": {
      const input = state.taskInputs[action.taskId];
      if (!action.message) return state;
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: {
            ...(input ?? { prompt: "", context: [] }),
            error: action.message,
          },
        },
      };
    }
    case "taskInput:error:clear": {
      const input = state.taskInputs[action.taskId];
      if (!input?.error) return state;
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: { ...input, error: undefined },
        },
      };
    }
    case "taskInput:configError": {
      const input = state.taskInputs[action.taskId] ?? { prompt: "", context: [] };
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: {
            ...input,
            configError: {
              mutationId: action.mutationId,
              message: action.message,
              catalogKey: configOptionsCatalogKey(action.catalog),
            },
          },
        },
      };
    }
    case "taskInput:configError:clear": {
      const input = state.taskInputs[action.taskId];
      if (!input?.configError || input.configError.mutationId !== action.mutationId) return state;
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: { ...input, configError: undefined },
        },
      };
    }
    case "taskInput:cancelError": {
      const input = state.taskInputs[action.taskId] ?? { prompt: "", context: [] };
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: { ...input, error: action.message },
        },
      };
    }
    case "taskInput:attachments:invalidate": {
      const input = state.taskInputs[action.taskId];
      const draft = input?.pending ?? input ?? { prompt: "", context: [] };
      return {
        ...state,
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: {
            prompt: draft.prompt,
            context: invalidateAppServerAttachments(draft.context, action.message),
            ...acceptedInputIdentity(input),
            error: action.message,
          },
        },
      };
    }
    case "taskOpen:start":
      if (state.taskOpenError?.taskId !== action.taskId) return state;
      return { ...state, taskOpenError: undefined };
    case "taskOpen:accepted": {
      // The open selects the Task; its subscription owns the snapshot (ADR-0074).
      // A copy cached by that subscription in this replica epoch shows at once;
      // otherwise the Task's baseline fills `snapshot` when it arrives.
      const cached = state.taskSnapshotReplicaEpochs[action.taskId] === state.appServerReplicaEpoch
        ? state.taskSnapshots[action.taskId]
        : undefined;
      return {
        ...state,
        activeTaskId: action.taskId,
        snapshot: state.snapshot?.task.task_id === action.taskId ? state.snapshot : cached,
        searchQuery: "",
        taskOpenError: undefined,
        newTask: {
          ...state.newTask,
          configOptionsLoading: false,
          configOptionsError: undefined,
        },
      };
    }
    case "taskOpen:error":
      if (
        (state.snapshot && state.snapshot.task.task_id !== action.taskId)
        || (state.activeTaskId !== undefined && state.activeTaskId !== action.taskId)
      ) return state;
      return {
        ...state,
        taskOpenError: {
          taskId: action.taskId,
          kind: action.kind ?? "failed",
          message: action.message,
        },
      };
    case "chatPage:start": {
      const key = chatKey(action.taskId, action.subagentId);
      const current = state.chatPages[key] ?? { olderItems: [], hasBefore: true };
      if ((current.requestGeneration ?? 0) >= action.requestGeneration) return state;
      return {
        ...state,
        chatPages: {
          ...state.chatPages,
          [key]: {
            ...current,
            requestGeneration: action.requestGeneration,
            pending: true,
            error: undefined,
          },
        },
      };
    }
    case "chatPage:result": {
      const key = chatKey(action.taskId, action.subagentId);
      const current = state.chatPages[key];
      if (!current?.pending || current.requestGeneration !== action.requestGeneration) return state;
      return {
        ...state,
        chatPages: {
          ...state.chatPages,
          [key]: mergePageState(current, action.page),
        },
      };
    }
    case "chatPage:error": {
      const key = chatKey(action.taskId, action.subagentId);
      const current = state.chatPages[key];
      if (!current?.pending || current.requestGeneration !== action.requestGeneration) return state;
      return {
        ...state,
        chatPages: {
          ...state.chatPages,
          [key]: { ...current, pending: false, error: action.message },
        },
      };
    }
    case "toolDetail:start": {
      const key = toolDetailCacheKey(action.taskId, action.artifactId);
      return {
        ...state,
        toolDetails: {
          ...state.toolDetails,
          [key]: { ...state.toolDetails[key], loading: true, error: undefined },
        },
      };
    }
    case "toolDetail:result": {
      const key = toolDetailCacheKey(action.taskId, action.artifactId);
      return {
        ...state,
        toolDetails: {
          ...state.toolDetails,
          [key]: { loading: false, details: action.details },
        },
      };
    }
    case "toolDetail:error": {
      const key = toolDetailCacheKey(action.taskId, action.artifactId);
      return {
        ...state,
        toolDetails: {
          ...state.toolDetails,
          [key]: { loading: false, error: action.message },
        },
      };
    }
    case "permission:responding":
      return {
        ...state,
        permissionResponses: {
          ...state.permissionResponses,
          [action.requestId]: { responding: true },
        },
      };
    case "permission:error":
      return {
        ...state,
        permissionResponses: {
          ...state.permissionResponses,
          [action.requestId]: { responding: false, error: action.message },
        },
      };
    case "question:responding":
      return {
        ...state,
        questionResponses: {
          ...state.questionResponses,
          [action.requestId]: { responding: true },
        },
      };
    case "question:error":
      return {
        ...state,
        questionResponses: {
          ...state.questionResponses,
          [action.requestId]: { responding: false, error: action.message },
        },
      };
  }
}

function acceptedInputIdentity(input: AppState["taskInputs"][string] | undefined) {
  return {
    ...(input?.acceptedUserMessageId
      ? { acceptedUserMessageId: input.acceptedUserMessageId }
      : {}),
    ...(input?.acceptedQueueRevision !== undefined
      ? { acceptedQueueRevision: input.acceptedQueueRevision }
      : {}),
  };
}

function isTaskInteractionAction(action: AppAction): action is TaskInteractionAction {
  return action.type === "taskConfig:result"
    || action.type.startsWith("taskInput:")
    || action.type === "taskSend:accepted"
    || action.type === "newTaskSend:accepted"
    || action.type === "taskQueue:accepted"
    || action.type.startsWith("taskQueue:take:")
    || action.type === "taskOpen:start"
    || action.type === "taskOpen:accepted"
    || action.type === "taskOpen:error"
    || action.type.startsWith("chatPage:")
    || action.type.startsWith("toolDetail:")
    || action.type.startsWith("permission:")
    || action.type.startsWith("question:");
}
