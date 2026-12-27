import {
  type AgentSummary,
  type AppServerEvent,
  type AppServerSession,
  type ChatItem,
  type TaskChatChange,
  type ClientSnapshot,
  type ProjectSummary,
  type SubscriptionScope,
  type ReplicaSnapshot,
  type NavigationReplica,
  type NavigationViewParams,
} from "@openaide/app-server-client";
import type { Dispatch } from "react";
import type { AppAction } from "../state/appReducer";
import {
  createProtocolSubagentHistoryMapper,
  createProtocolTaskSnapshotMapper,
  mapProtocolTaskNavigation,
  mapProtocolTaskSummary,
} from "../state/appServerProtocolMapping";
import { mapProtocolToolDetail } from "../state/appServerProtocolChatMapping";
import type { AgentOption } from "../state/composerOptions";

type StateSubscriptionConnection = Pick<AppServerSession, "subscribeState">;

export type StateSubscriptionMappingContext = {
  agents?: AgentSummary[];
  projects?: ProjectSummary[];
  taskNavigations?: Partial<Record<"tasks" | "archive", NavigationReplica>>;
};

export function mappingContextFromClientSnapshot(snapshot: ClientSnapshot): StateSubscriptionMappingContext {
  return {
    agents: snapshot.global.agents.agents,
    projects: snapshot.global.projects.projects,
  };
}

/** Maps the session-owned scope replica into Frontend presentation actions. */
export function startAppServerStateSubscription({
  backendConnection,
  context,
  currentAgentId,
  dispatch,
  onBaselineError,
  onBaselineLost,
  onBaselineReady,
  onTaskRemoved,
  setAgents,
  scope,
  subagentCreatedAt,
  view,
}: {
  backendConnection: StateSubscriptionConnection;
  context: StateSubscriptionMappingContext;
  currentAgentId?: () => string;
  dispatch: Dispatch<AppAction>;
  onBaselineLost?: () => void;
  onBaselineError?: (error: unknown) => void;
  onBaselineReady?: () => void;
  onTaskRemoved?: (taskId: string) => void;
  setAgents?: (agents: AgentOption[]) => void;
  scope: SubscriptionScope;
  /** Fallback timestamp for a Subagent History's rows; a Task's rows take the Task's update time. */
  subagentCreatedAt?: string;
  /** The parameters of a Navigation view; required when `scope` is a `taskNavigation` scope. */
  view?: NavigationViewParams;
}) {
  const mapTaskSnapshot = createProtocolTaskSnapshotMapper();
  const mapSubagentHistory = createProtocolSubagentHistoryMapper(subagentCreatedAt ?? "");
  const observer: Parameters<StateSubscriptionConnection["subscribeState"]>[1] = {
    onBaselineError,
    onBaselineLost,
    onBaselineReady,
    onSnapshot(snapshot, event, snapshotChanged = true) {
      const removedTaskId = event?.payload.kind === "taskChanged"
        && event.payload.changes.removed
        ? event.payload.taskId
        : undefined;
      if (removedTaskId) {
        dispatch({ type: "task:list:remove", taskId: removedTaskId });
        onTaskRemoved?.(removedTaskId);
        return;
      }
      const liveText = event ? liveTextPresentationAction(event, snapshot) : undefined;
      if (!snapshotChanged) {
        if (liveText) dispatch(liveText);
        return;
      }
      for (const action of actionsFromSubscriptionSnapshot(snapshot, context, {
        currentAgentId,
        dispatch,
        setAgents,
      }, mapTaskSnapshot, mapSubagentHistory)) {
        const liveTextSignal = liveText && {
          messageId: liveText.messageId,
          channel: liveText.channel,
          eventToken: liveText.eventToken,
        };
        if (
          action.type === "snapshot"
          && liveText
          && !liveText.subagentId
          && action.snapshot.task.task_id === liveText.taskId
        ) {
          dispatch({ ...action, liveText: liveTextSignal });
        } else if (
          action.type === "subagentChat:history"
          && liveText
          && liveText.subagentId === action.subagentId
          && liveText.taskId === action.taskId
        ) {
          dispatch({ ...action, liveText: liveTextSignal });
        } else {
          dispatch(action);
        }
      }
    },
  };
  return view
    ? backendConnection.subscribeState(scope, observer, view)
    : backendConnection.subscribeState(scope, observer);
}

/**
 * The live-text signal of one change event, for the Task's Chat or a Subagent's. A signal exists
 * only when the event itself appended text; a snapshot replayed without one never animates.
 */
function liveTextPresentationAction(
  event: AppServerEvent,
  snapshot: ReplicaSnapshot,
): (Extract<AppAction, { type: "taskChat:liveText" }>) | undefined {
  const payload = event.payload;
  let chat: ChatItem[] | undefined;
  let changes: TaskChatChange[] | undefined;
  let subagentId: string | undefined;
  let token: string;
  if (snapshot.kind === "task" && payload.kind === "taskChanged") {
    chat = snapshot.task.chat.items;
    changes = payload.changes.chat ?? undefined;
    // The Task revision is unique per event, so it tells a fresh live-text event from a replay.
    token = String(payload.revision);
  } else if (snapshot.kind === "subagentHistory" && payload.kind === "subagentHistoryChanged") {
    chat = snapshot.history.chat.items;
    changes = payload.chat ?? undefined;
    subagentId = payload.subagentId;
    token = String(payload.chatVersion);
  } else {
    return undefined;
  }
  const liveChange = [...(changes ?? [])].reverse().find((change) => (
    change.kind === "append" || change.kind === "appendText"
  ));
  if (!liveChange) return undefined;
  const messageId = liveChange.kind === "append" ? liveChange.item.messageId : liveChange.messageId;
  const item = liveChange.kind === "append"
    ? liveChange.item
    : chat.find((candidate) => candidate.messageId === messageId);
  const channel = item && textChannel(item);
  if (!channel) return undefined;
  return {
    type: "taskChat:liveText",
    taskId: payload.taskId,
    ...(subagentId ? { subagentId } : {}),
    messageId,
    channel,
    eventToken: token,
  };
}

function textChannel(item: ChatItem) {
  if (!item.parts.some((part) => part.kind === "text")) return undefined;
  if (item.role === "agent") return "agent" as const;
  if (item.role === "system") return "thought" as const;
  return undefined;
}

function actionsFromSubscriptionSnapshot(
  snapshot: ReplicaSnapshot,
  context: StateSubscriptionMappingContext,
  agents: {
    currentAgentId?: () => string;
    dispatch: Dispatch<AppAction>;
    setAgents?: (agents: AgentOption[]) => void;
  },
  mapTaskSnapshot = createProtocolTaskSnapshotMapper(),
  mapSubagentHistory = createProtocolSubagentHistoryMapper(""),
): AppAction[] {
  switch (snapshot.kind) {
    case "taskNavigation":
      context.taskNavigations = {
        ...context.taskNavigations,
        [snapshot.navigation.section]: snapshot.navigation,
      };
      return remappedTaskNavigationActions(context);
    case "task": {
      const mapped = mapTaskSnapshot(snapshot.task, context);
      return [{ type: "snapshot", snapshot: mapped.snapshot, intent: "refresh" }];
    }
    case "toolDetail":
      return [{
        type: "toolDetail:result",
        taskId: snapshot.taskId,
        artifactId: snapshot.artifactId,
        details: mapProtocolToolDetail(snapshot.details),
      }];
    case "subagentHistory":
      return [{
        type: "subagentChat:history",
        taskId: snapshot.history.taskId,
        subagentId: snapshot.history.subagentId,
        chat: mapSubagentHistory(snapshot.history),
      }];
    case "subagentCatalog":
      // The Task page's Subagent navigation owns this independently ordered replica.
      return [];
  }
}

export function remappedTaskNavigationActions(context: StateSubscriptionMappingContext): AppAction[] {
  return (["tasks", "archive"] as const).flatMap((section): AppAction[] => {
    const navigation = context.taskNavigations?.[section];
    if (!navigation) return [];
    const mapped = mapProtocolTaskNavigation(navigation, context);
    const actions: AppAction[] = [{
      type: "tasks",
      archived: section === "archive",
      tasks: mapped.tasks,
    }];
    actions.push({
      type: "taskNavigation",
      archived: section === "archive",
      tasks: mapped.tasks,
      sessions: mapped.sessions,
      groups: mapped.groups,
      recentProjectIds: navigation.recentProjectIds,
      refreshing: mapped.refreshing,
      refreshError: mapped.refreshError,
      recoveryKind: mapped.recoveryKind,
      recoveryAgentId: mapped.recoveryAgentId,
      recoveryAgentLabel: mapped.recoveryAgentLabel,
    });
    return actions;
  });
}
