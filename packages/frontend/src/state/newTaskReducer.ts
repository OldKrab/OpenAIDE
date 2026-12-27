import type {
  AgentListSessionsResult,
  Attachment,
  ConfigOptionsCatalog,
  IsolationKind,
} from "@openaide/app-shell-contracts";
import {
  invalidateAppServerAttachments,
  invalidateAttachmentHandles,
  localAttachment,
  selectionWithAgent,
  selectionWithIsolation,
  selectionWithProject,
  selectionWithWorkspace,
  type ComposerAttachment,
  type ProjectOption,
  type WorkspaceRoot,
} from "./composerOptions";
import type { AppAction } from "./appReducer";
import type { AppState, NativeSessionsState } from "./store";
import { newTaskPreparationKey } from "./newTaskPreparationContext";

type NewTaskAction =
  | { type: "prompt"; prompt: string }
  | { type: "newTask:error:clear" }
  | { type: "submit:start"; prompt?: string; context?: AppState["newTask"]["context"] }
  | { type: "submit:cancel" }
  | { type: "submit:error"; message: string }
  | { type: "submit:attachments:invalidate"; taskId: string; message: string }
  | { type: "newTask:reset" }
  | { type: "newTask:prepared"; taskId: string }
  | { type: "newTask:replaced"; staleTaskId: string; taskId: string }
  | { type: "newTask:attachments:lost"; handleIds: string[]; message: string }
  | { type: "newTask:leaseExpired"; taskId: string; message: string; configOptions?: ConfigOptionsCatalog }
  | { type: "newTask:agent"; agentId: string; agentLabel?: string; newTaskId?: string }
  | { type: "newTask:project"; project: ProjectOption; newTaskId?: string }
  | { type: "newTask:projectId"; projectId: string; newTaskId?: string }
  | { type: "newTask:isolation"; isolation: IsolationKind }
  | { type: "newTask:configOptions:start" }
  | { type: "newTask:configOptions:result"; catalog: ConfigOptionsCatalog }
  | { type: "newTask:configOptions:error"; message: string }
  | { type: "newTask:nativeSessions:start"; append: boolean }
  | { type: "newTask:nativeSessions:result"; result: AgentListSessionsResult; append: boolean }
  | { type: "newTask:nativeSessions:listError"; message: string }
  | {
      type: "newTask:nativeSessions:error";
      sessionId: string;
      kind?: "conflict" | "notFound";
      message: string;
      recoverable?: boolean;
    }
  | { type: "newTask:nativeSessions:adopt"; sessionId: string }
  | { type: "newTask:nativeSessions:remove"; sessionId: string }
  | { type: "newTask:workspace"; workspace: WorkspaceRoot; newTaskId?: string }
  | { type: "newTask:worktree"; worktreeId?: string; label: string; path: string; newTaskId?: string }
  | { type: "newTask:attachment:add"; attachment: Attachment }
  | { type: "newTask:attachment:remove"; attachmentId: string }
  | { type: "newTask:attachment:order"; order: string[] };

export function reduceNewTaskState(state: AppState, action: AppAction): AppState | undefined {
  if (!isNewTaskAction(action)) return undefined;
  switch (action.type) {
    case "prompt":
      return {
        ...state,
        newTask: { ...state.newTask, prompt: action.prompt, error: undefined, errorRetryable: undefined },
      };
    case "newTask:error:clear":
      return {
        ...state,
        newTask: { ...state.newTask, error: undefined, errorRetryable: undefined },
      };
    case "submit:start": {
      const submittedPrompt = action.prompt ?? state.newTask.prompt;
      const submittedContext = action.context ?? state.newTask.context;
      return {
        ...state,
        newTask: {
          ...state.newTask,
          prompt: submittedPrompt,
          context: submittedContext,
          pending: {
            prompt: submittedPrompt,
            context: submittedContext,
            configOptions: state.newTask.configOptions,
          },
          submitting: true,
          error: undefined,
          errorRetryable: undefined,
        },
      };
    }
    case "submit:error":
      return {
        ...state,
        newTask: {
          ...state.newTask,
          prompt: state.newTask.pending?.prompt ?? state.newTask.prompt,
          context: state.newTask.pending?.context ?? state.newTask.context,
          pending: undefined,
          submitting: false,
          error: action.message,
          errorRetryable: state.newTask.pending !== undefined,
          configOptionsLoading: false,
          nativeSessions: { ...state.newTask.nativeSessions, adoptingSessionId: undefined },
        },
      };
    case "submit:cancel":
      return {
        ...state,
        newTask: {
          ...state.newTask,
          prompt: state.newTask.pending?.prompt ?? state.newTask.prompt,
          context: state.newTask.pending?.context ?? state.newTask.context,
          pending: undefined,
          submitting: false,
          error: undefined,
          errorRetryable: undefined,
          nativeSessions: { ...state.newTask.nativeSessions, adoptingSessionId: undefined },
        },
      };
    case "submit:attachments:invalidate": {
      const pending = state.newTask.pending ?? {
        prompt: state.newTask.prompt,
        context: state.newTask.context,
      };
      const context = invalidateAppServerAttachments(pending.context, action.message);
      return {
        ...state,
        newTask: {
          ...state.newTask,
          prompt: pending.prompt,
          context,
          pending: undefined,
          submitting: false,
          error: action.message,
          errorRetryable: false,
          nativeSessions: { ...state.newTask.nativeSessions, adoptingSessionId: undefined },
        },
        taskInputs: {
          ...state.taskInputs,
          [action.taskId]: {
            prompt: pending.prompt,
            context,
            error: action.message,
          },
        },
      };
    }
    case "newTask:reset":
      return {
        ...state,
        newTask: {
          ...state.newTask,
          prompt: "",
          context: [],
          pending: undefined,
          submitting: false,
          error: undefined,
          errorRetryable: undefined,
          nativeSessions: { ...state.newTask.nativeSessions, adoptingSessionId: undefined },
        },
      };
    case "newTask:prepared": {
      return {
        ...state,
        newTask: { ...state.newTask, configOptionsLoading: false },
      };
    }
    case "newTask:replaced": {
      const staleInput = state.taskInputs[action.staleTaskId];
      const { [action.staleTaskId]: _staleInput, ...taskInputs } = state.taskInputs;
      return {
        ...state,
        newTask: { ...state.newTask, configOptionsLoading: false },
        taskInputs: staleInput
          ? { ...taskInputs, [action.taskId]: staleInput }
          : taskInputs,
      };
    }
    case "newTask:attachments:lost": {
      // A moved draft keeps its rows; only rows whose handles App Server could not move
      // to the successor Prepared Task show an error, before the user presses Send.
      const lost = new Set(action.handleIds);
      const mark = (context: ComposerAttachment[]) => invalidateAttachmentHandles(context, lost, action.message);
      return {
        ...state,
        newTask: {
          ...state.newTask,
          context: mark(state.newTask.context),
          pending: state.newTask.pending && { ...state.newTask.pending, context: mark(state.newTask.pending.context) },
        },
        taskInputs: Object.fromEntries(Object.entries(state.taskInputs).map(([taskId, input]) => {
          const context = mark(input.context);
          return [taskId, context === input.context ? input : { ...input, context }];
        })),
      };
    }
    case "newTask:leaseExpired": {
      const preparedInput = state.taskInputs[action.taskId];
      const draft = preparedInput?.pending ?? preparedInput;
      const { [action.taskId]: _expiredInput, ...taskInputs } = state.taskInputs;
      return {
        ...state,
        newTask: {
          ...state.newTask,
          prompt: draft?.prompt ?? state.newTask.prompt,
          context: invalidateAppServerAttachments(
            draft?.context ?? state.newTask.context,
            action.message,
          ),
          // Keep the last authoritative Agent controls visible while a replacement
          // Prepared Task is acquired after client-liveness recovery.
          configOptions: action.configOptions ?? state.newTask.configOptions,
          pending: undefined,
          submitting: false,
        },
        taskInputs,
      };
    }
    case "newTask:agent": {
      const sameAgent = state.newTask.selection.agentId === action.agentId;
      return replacePreparedDraftOnContextChange(state, {
          ...state.newTask,
          selection: selectionWithAgent(state.newTask.selection, action.agentId, action.agentLabel),
          configOptions: sameAgent ? state.newTask.configOptions : undefined,
          configOptionsLoading: sameAgent ? state.newTask.configOptionsLoading : false,
          configOptionsError: sameAgent ? state.newTask.configOptionsError : undefined,
          nativeSessions: sameAgent ? state.newTask.nativeSessions : emptyNativeSessions(state.newTask.nativeSessions),
      }, action.newTaskId);
    }
    case "newTask:project":
      return replacePreparedDraftOnContextChange(state, {
          ...state.newTask,
          selection: selectionWithProject(state.newTask.selection, action.project),
          workspaceRootsSeededProject: undefined,
          configOptions: undefined,
          configOptionsLoading: false,
          configOptionsError: undefined,
          nativeSessions: emptyNativeSessions(state.newTask.nativeSessions),
      }, action.newTaskId);
    case "newTask:projectId": {
      const project = state.projects.find((candidate) => candidate.projectId === action.projectId);
      const sameProject = state.newTask.selection.projectId === action.projectId;
      return replacePreparedDraftOnContextChange(state, {
          ...state.newTask,
          selection: {
            ...state.newTask.selection,
            projectId: action.projectId,
            workspaceLabel: project?.label ?? state.newTask.selection.workspaceLabel,
          },
          workspaceRootsSeededProject: undefined,
          configOptions: sameProject ? state.newTask.configOptions : undefined,
          configOptionsLoading: sameProject ? state.newTask.configOptionsLoading : false,
          configOptionsError: sameProject ? state.newTask.configOptionsError : undefined,
          nativeSessions: sameProject ? state.newTask.nativeSessions : emptyNativeSessions(state.newTask.nativeSessions),
      }, action.newTaskId);
    }
    case "newTask:isolation":
      return {
        ...state,
        newTask: { ...state.newTask, selection: selectionWithIsolation(state.newTask.selection, action.isolation) },
      };
    case "newTask:configOptions:start":
      return {
        ...state,
        newTask: { ...state.newTask, configOptionsLoading: true, configOptionsError: undefined },
      };
    case "newTask:configOptions:result":
      return {
        ...state,
        newTask: {
          ...state.newTask,
          configOptions: action.catalog,
          configOptionsLoading: false,
          configOptionsError: undefined,
        },
      };
    case "newTask:configOptions:error":
      return {
        ...state,
        newTask: {
          ...state.newTask,
          configOptionsLoading: false,
          configOptionsError: action.message,
        },
      };
    case "newTask:nativeSessions:start":
      return {
        ...state,
        newTask: {
          ...state.newTask,
          nativeSessions: {
            ...state.newTask.nativeSessions,
            loading: true,
            error: undefined,
            recoveryKind: undefined,
          },
        },
      };
    case "newTask:nativeSessions:result": {
      const prior = action.append ? state.newTask.nativeSessions.items : [];
      const merged = new Map(prior.map((session) => [session.session_id, session]));
      for (const session of action.result.sessions) {
        merged.set(session.session_id, session);
      }
      return {
        ...state,
        newTask: {
          ...state.newTask,
          nativeSessions: {
            ...state.newTask.nativeSessions,
            items: [...merged.values()],
            loading: false,
            loaded: true,
            nextCursor: action.result.next_cursor,
            error: undefined,
          },
        },
      };
    }
    case "newTask:nativeSessions:listError":
      return {
        ...state,
        newTask: {
          ...state.newTask,
          nativeSessions: {
            ...state.newTask.nativeSessions,
            loading: false,
            loaded: true,
            error: action.message,
            recoveryKind: action.recoveryKind,
          },
        },
      };
    case "newTask:nativeSessions:error":
      if (state.newTask.nativeSessions.adoptingSessionId !== action.sessionId) return state;
      return {
        ...state,
        newTask: {
          ...state.newTask,
          submitting: false,
          nativeSessions: {
            ...state.newTask.nativeSessions,
            adoptingSessionId: undefined,
            loading: false,
            loaded: true,
            adoptionError: {
              sessionId: action.sessionId,
              ...(action.kind ? { kind: action.kind } : {}),
              message: action.message,
              ...(action.recoverable ? { recoverable: true } : {}),
            },
          },
        },
      };
    case "newTask:nativeSessions:adopt":
      return {
        ...state,
        newTask: {
          ...state.newTask,
          submitting: true,
          error: undefined,
          errorRetryable: undefined,
          nativeSessions: {
            ...state.newTask.nativeSessions,
            adoptingSessionId: action.sessionId,
            adoptionError: undefined,
          },
        },
      };
    case "newTask:nativeSessions:remove": {
      const settlesCurrentAdoption = state.newTask.nativeSessions.adoptingSessionId === action.sessionId;
      return {
        ...state,
        newTask: {
          ...state.newTask,
          submitting: settlesCurrentAdoption ? false : state.newTask.submitting,
          nativeSessions: {
            ...state.newTask.nativeSessions,
            adoptingSessionId: settlesCurrentAdoption
              ? undefined
              : state.newTask.nativeSessions.adoptingSessionId,
            items: state.newTask.nativeSessions.items.filter((session) => session.session_id !== action.sessionId),
          },
        },
      };
    }
    case "newTask:workspace":
      return replacePreparedDraftOnContextChange(state, {
          ...state.newTask,
          selection: selectionWithWorkspace(state.newTask.selection, action.workspace),
          workspaceRootsSeededProject: undefined,
          configOptions: undefined,
          configOptionsLoading: false,
          configOptionsError: undefined,
          nativeSessions: emptyNativeSessions(state.newTask.nativeSessions),
      }, action.newTaskId);
    case "newTask:worktree":
      return replacePreparedDraftOnContextChange(state, {
        ...state.newTask,
        selection: {
          ...state.newTask.selection,
          worktreeId: action.worktreeId,
          workspaceLabel: action.label,
          workspaceRoot: action.path,
          isolation: action.worktreeId ? "git_worktree" : "local",
        },
        workspaceRootsSeededProject: undefined,
        configOptions: undefined,
        configOptionsLoading: false,
        configOptionsError: undefined,
      }, action.newTaskId);
    case "newTask:attachment:add":
      return {
        ...state,
        newTask: {
          ...state.newTask,
          context: [...state.newTask.context, localAttachment(action.attachment)],
        },
      };
    case "newTask:attachment:remove":
      return {
        ...state,
        newTask: {
          ...state.newTask,
          context: state.newTask.context.filter((attachment) => attachment.local_id !== action.attachmentId),
        },
      };
    case "newTask:attachment:order":
      return { ...state, newTask: { ...state.newTask, contextOrder: action.order } };
  }
}

/** Moves the whole Frontend-owned draft across Prepared-Task lease changes. */
function replacePreparedDraftOnContextChange(
  state: AppState,
  nextNewTask: AppState["newTask"],
  newTaskId?: string,
) {
  if (newTaskPreparationKey({ newTask: state.newTask }) === newTaskPreparationKey({ newTask: nextNewTask })) {
    return { ...state, newTask: nextNewTask };
  }
  // Preparation errors belong to the Project/Agent/worktree combination that
  // produced them; carrying one into a new context makes valid choices look broken.
  nextNewTask = { ...nextNewTask, error: undefined, errorRetryable: undefined };
  const preparedTaskId = newTaskId;
  if (!preparedTaskId) return { ...state, newTask: nextNewTask };
  const preparedInput = state.taskInputs[preparedTaskId];
  const { [preparedTaskId]: _discardedInput, ...taskInputs } = state.taskInputs;
  return {
    ...state,
    newTask: {
      ...nextNewTask,
      prompt: preparedInput?.prompt ?? nextNewTask.prompt,
      context: preparedInput?.context ?? nextNewTask.context,
    },
    taskInputs,
  };
}

function isNewTaskAction(action: AppAction): action is NewTaskAction {
  return action.type === "prompt"
    || action.type === "submit:start"
    || action.type === "submit:cancel"
    || action.type === "submit:error"
    || action.type === "submit:attachments:invalidate"
    || action.type.startsWith("newTask:");
}

/**
 * Clears a selection's transient session state. The rows belong to the Navigation subscription,
 * which sends a frame only when they change, so a selection change must not drop them.
 */
function emptyNativeSessions(current?: NativeSessionsState): NativeSessionsState {
  return {
    items: current?.items ?? [],
    groups: current?.groups ?? [],
    recentProjectIds: current?.recentProjectIds,
    loading: false,
    loaded: current?.loaded ?? false,
  };
}
