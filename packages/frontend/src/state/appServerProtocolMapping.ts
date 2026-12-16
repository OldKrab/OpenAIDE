import type {
  AgentSummary,
  ProjectSummary,
  NavigationReplica,
  NavigationRow as ProtocolNavigationRow,
  SubagentHistorySnapshot as ProtocolSubagentHistory,
  TaskSnapshot as ProtocolTaskSnapshot,
  TaskStatus as ProtocolTaskStatus,
  TaskSummary as ProtocolTaskSummary,
} from "@openaide/app-server-client";
import type {
  AgentListedSession,
  AgentCommandsCatalog,
  AgentPlan,
  ChatMessage,
  ConfigOptionsCatalog,
  TaskSnapshot,
  TaskSummary,
} from "@openaide/app-shell-contracts";
import { navigationGroupRows } from "@openaide/app-server-client";
import type { ChatWindow } from "./chatPageMerge";
import type { NavigationGroupState, NavigationRowState, SubagentChatState } from "./store";
import {
  mapProtocolChatItem,
  pendingRequestItems,
  recoveryItems,
  systemInterruptionItem,
} from "./appServerProtocolChatMapping";

const DEFAULT_LOCAL_ISOLATION = "local" as const;

export type ProtocolMappingContext = {
  agents?: AgentSummary[];
  projects?: ProjectSummary[];
};

export type ProtocolMappingWarning =
  | { kind: "pendingRequestsNeedNativeSurface"; requestIds: string[] }
  | { kind: "recoveryMappedToInterruption"; actions: string[] }
  | { kind: "preparationNeedsNativeSurface"; state: ProtocolTaskSnapshot["preparation"]["kind"] }
  | { kind: "sendCapabilityNeedsNativeSurface"; state: ProtocolTaskSnapshot["sendCapability"]["state"] }
  | { kind: "agentCommandsNeedNativeSurface"; state: ProtocolTaskSnapshot["agentCommands"]["state"] }
  | { kind: "projectDisplayNotMapped"; projectId: string }
  | { kind: "agentLabelMissing"; agentId: string };

export type ProtocolTaskNavigationMapping = {
  /** One group per Project, in the server's order, each with its rows in the server's order. */
  groups: NavigationGroupState[];
  /** Every row's Task in view order, for the lookups that are not per Project. */
  tasks: TaskSummary[];
  /** Every row's Native Session in view order. */
  sessions: AgentListedSession[];
  refreshing: boolean;
  refreshError?: string;
  recoveryKind?: "nodeJsRequired" | "authRequired" | "setupRequired" | "launchFailed";
  recoveryAgentId?: string;
  recoveryAgentLabel?: string;
  warnings: ProtocolMappingWarning[];
  requiresNativeSurface: boolean;
};

export type ProtocolTaskSnapshotMapping = {
  snapshot: TaskSnapshot;
  warnings: ProtocolMappingWarning[];
  requiresNativeSurface: boolean;
};

export class AppServerCompatibilityError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "AppServerCompatibilityError";
  }
}

type ProtocolChatItem = ProtocolTaskSnapshot["chat"]["items"][number];
type ChatItemProjectionCache = WeakMap<ProtocolChatItem, ChatMessage>;

/**
 * Maps a subscription's structurally shared protocol replica without changing
 * the identity of historical Chat rows on every focused Task event.
 */
export function createProtocolTaskSnapshotMapper() {
  const chatItems: ChatItemProjectionCache = new WeakMap();
  return (
    snapshot: ProtocolTaskSnapshot,
    context: ProtocolMappingContext = {},
  ) => mapProtocolTaskSnapshotWithCache(snapshot, context, chatItems);
}

/**
 * Maps a Subagent History replica with the same Chat row projection and per-row identity cache
 * as a Task's Chat: a row the replica did not change keeps its mapped object.
 * `createdAt` is the fallback timestamp for rows that carry none, as the Task's update time is
 * for the Task's own Chat.
 */
export function createProtocolSubagentHistoryMapper(createdAt: string) {
  const chatItems: ChatItemProjectionCache = new WeakMap();
  return (history: ProtocolSubagentHistory): Required<Pick<SubagentChatState, "window" | "availability">>
    & Pick<SubagentChatState, "plan"> => {
    const items = mapChatItemsCached(history.chat.items, createdAt, chatItems);
    const window: ChatWindow = {
      items,
      has_before: history.chat.hasMoreBefore === true,
      start_cursor: history.chat.startCursor ?? history.startCursor ?? items[0]?.cursor,
    };
    return { window, availability: history.availability, plan: mapProtocolPlan(history.currentPlan) };
  };
}

function mapProtocolPlan(plan: ProtocolSubagentHistory["currentPlan"]): AgentPlan | undefined {
  if (!plan) return undefined;
  return { entries: plan.entries.map(mapProtocolPlanEntry) };
}

function mapChatItemsCached(
  protocolItems: ProtocolChatItem[],
  createdAt: string,
  cache?: ChatItemProjectionCache,
): ChatMessage[] {
  return protocolItems.map((item) => {
    const cached = cache?.get(item);
    if (cached) return cached;
    const mapped = mapProtocolChatItem(item, createdAt);
    cache?.set(item, mapped);
    return mapped;
  });
}

/**
 * Maps a Navigation view replica for presentation. App Server owns the order, window and counts,
 * so this only translates each row and never sorts, filters or limits.
 */
export function mapProtocolTaskNavigation(
  navigation: NavigationReplica,
  context: ProtocolMappingContext = {},
): ProtocolTaskNavigationMapping {
  if (!Array.isArray(navigation?.groups)) {
    throw new AppServerCompatibilityError(
      "OpenAIDE received an incompatible App Server response. Reload the VS Code window.",
    );
  }
  const warnings: ProtocolMappingWarning[] = [];
  const groups = navigation.groups.map((group): NavigationGroupState => ({
    projectId: group.projectId,
    label: group.projectLabel,
    rows: navigationGroupRows(group).map((row): NavigationRowState => {
      const mapped = mapProtocolNavigationRow(row, context);
      warnings.push(...mapped.warnings);
      return mapped.row;
    }),
    total: group.total,
    hidden: group.hidden,
    undiscovered: group.undiscovered,
    discovery: group.discovery,
  }));
  const rows = groups.flatMap((group) => group.rows);
  return {
    groups,
    tasks: rows.flatMap((row) => row.kind === "task" ? [row.task] : []),
    sessions: rows.flatMap((row) => row.kind === "session" ? [row.session] : []),
    refreshing: groups.some((group) => group.discovery === "loading"),
    ...navigationRecovery(groups, context),
    warnings,
    requiresNativeSurface: false,
  };
}

/**
 * Maps one Navigation row body, the shape a Navigation frame and a search hit share, to its
 * presentation row. The one place a protocol Native Session becomes an `AgentListedSession`.
 */
export function mapProtocolNavigationRow(
  row: ProtocolNavigationRow,
  context: ProtocolMappingContext = {},
): { row: NavigationRowState; warnings: ProtocolMappingWarning[] } {
  const { entry } = row;
  if (entry.kind === "task") {
    const mapped = mapProtocolTaskSummaryWithWarnings(entry.task, 0, context);
    return { row: { kind: "task", task: mapped.task, live: row.live }, warnings: mapped.warnings };
  }
  return {
    warnings: [],
    row: {
      kind: "session",
      live: row.live,
      session: {
        agent_id: entry.session.reference.agentId,
        agent_name: context.agents?.find((agent) => agent.agentId === entry.session.reference.agentId)?.label
          ?? entry.session.reference.agentId,
        session_id: entry.session.reference.sessionId,
        project_id: entry.session.projectId,
        cwd: entry.session.workspaceRoot,
        title: entry.session.title ?? undefined,
        pinned: entry.session.pinned,
        last_activity: entry.session.lastActivity ?? undefined,
      },
    },
  };
}

function navigationRecovery(
  groups: NavigationGroupState[],
  context: ProtocolMappingContext,
) {
  const blocked = context.agents?.find((agent) => (
    agent.status === "authRequired" || agent.status === "setupRequired" || agent.status === "failed"
  ));
  if (blocked?.status === "authRequired") {
    return {
      refreshError: `${blocked.label} needs sign-in. Sign in or disable ${blocked.label} to continue.`,
      recoveryKind: "authRequired" as const,
      recoveryAgentId: blocked.agentId,
      recoveryAgentLabel: blocked.label,
    };
  }
  if (blocked?.status === "setupRequired") {
    // The Agent's status names the cause; a failed refresh's message is the raw launch error
    // ("Agent command not found: npx"), which names neither the Agent nor the fix.
    const nodeJs = blocked.setupReason === "nodeJsRequired";
    return {
      refreshError: nodeJs
        ? `${blocked.label} needs Node.js. Its sessions show here once it is set up.`
        : `${blocked.label} needs setup. Its sessions show here once it is set up.`,
      recoveryKind: nodeJs ? "nodeJsRequired" as const : "setupRequired" as const,
      recoveryAgentId: blocked.agentId,
      recoveryAgentLabel: blocked.label,
    };
  }
  if (blocked?.status === "failed" || groups.some((group) => group.discovery === "failed")) {
    return {
      refreshError: `${blocked?.label ?? "Agent"} history unavailable`,
      recoveryKind: "launchFailed" as const,
      recoveryAgentId: blocked?.agentId,
      recoveryAgentLabel: blocked?.label,
    };
  }
  return {
    refreshError: undefined,
    recoveryKind: undefined,
    recoveryAgentId: undefined,
    recoveryAgentLabel: undefined,
  };
}

export function mapProtocolTaskSnapshot(
  snapshot: ProtocolTaskSnapshot,
  context: ProtocolMappingContext = {},
): ProtocolTaskSnapshotMapping {
  return mapProtocolTaskSnapshotWithCache(snapshot, context);
}

function mapProtocolTaskSnapshotWithCache(
  snapshot: ProtocolTaskSnapshot,
  context: ProtocolMappingContext,
  chatItemCache?: ChatItemProjectionCache,
): ProtocolTaskSnapshotMapping {
  const mappedTask = mapProtocolTaskSummaryWithWarnings(
    snapshot.task,
    snapshot.revision,
    context,
    snapshot.lifecycle === "prepared" ? "New task" : "Untitled task",
  );
  const task = mappedTask.task;
  const items = mapChatItemsCached(snapshot.chat.items, task.updated_at, chatItemCache);
  const extraItems = [
    ...sendCapabilityItems(snapshot, task.updated_at),
    ...recoveryItems(snapshot.recovery, task.updated_at),
  ];
  const allItems = [...items, ...extraItems];
  const warnings = [
    ...mappedTask.warnings,
    ...snapshotWarnings(snapshot),
  ];
  const sendBlockers = snapshot.sendCapability.blockers ?? [];

  return {
    snapshot: {
      lifecycle: snapshot.lifecycle,
      permission_policy: snapshot.permissionPolicy === "autoApprove"
        ? "auto_approve"
        : "ask_every_time",
      task: taskWithCapabilityStatus(task, snapshot),
      chat: {
        task_id: task.task_id,
        items: allItems,
        has_before: snapshot.chat.hasMoreBefore === true,
        has_messages: snapshot.chat.hasMessages,
        total_count: snapshot.chat.hasMessages ? Math.max(allItems.length, 1) : 0,
        version: snapshot.revision,
        start_cursor: snapshot.chat.startCursor ?? allItems[0]?.cursor,
        end_cursor: snapshot.chat.endCursor ?? allItems.at(-1)?.cursor,
      },
      active_turn_started_at: snapshot.activeTurnStartedAt ?? undefined,
      background_commands: (snapshot.backgroundCommands ?? []).map((command) => ({
        command_id: command.commandId,
        description: command.description,
        kind_label: command.kindLabel ?? undefined,
        started_at: command.startedAt,
        paused: command.paused,
        can_stop: command.canStop,
        stop_failed: command.stopFailed,
        tool_call_id: command.toolCallId ?? undefined,
      })),
      active_requests: pendingRequestItems(snapshot.pendingRequests ?? [], task.updated_at),
      message_queue: {
        revision: snapshot.messageQueue?.revision ?? 0,
        pause: snapshot.messageQueue?.pause ?? undefined,
        items: (snapshot.messageQueue?.items ?? []).map((item) => ({
          queued_message_id: item.queuedMessageId,
          not_before: item.notBefore,
          text: item.text,
          created_at: item.createdAt,
          attachments: item.attachments,
        })),
      },
      settings_summary: {
        agent_id: task.agent_id,
        isolation: DEFAULT_LOCAL_ISOLATION,
      },
      agent_config: mapProtocolConfigOptions(snapshot.agentConfig, task.agent_id),
      agent_commands: mapProtocolAgentCommands(snapshot.agentCommands, task.agent_id),
      preparation: mapTaskPreparation(snapshot.preparation),
      send_capability: {
        state: snapshot.sendCapability.state,
        ...(sendBlockers.length > 0
          ? { blockers: sendBlockers.map((blocker) => ({ ...blocker })) }
          : {}),
      },
      input_capabilities: {
        image: snapshot.inputCapabilities?.image ?? false,
        audio: snapshot.inputCapabilities?.audio ?? false,
      },
      context_usage: snapshot.contextUsage ? {
        used_tokens: snapshot.contextUsage.usedTokens,
        capacity_tokens: snapshot.contextUsage.capacityTokens,
        ...(snapshot.contextUsage.cost ? {
          cost: {
            amount: snapshot.contextUsage.cost.amount,
            currency: snapshot.contextUsage.cost.currency,
          },
        } : {}),
        ...(snapshot.contextUsage.lastTurn ? {
          last_turn: {
            total_tokens: snapshot.contextUsage.lastTurn.totalTokens,
            input_tokens: snapshot.contextUsage.lastTurn.inputTokens,
            output_tokens: snapshot.contextUsage.lastTurn.outputTokens,
            reasoning_tokens: snapshot.contextUsage.lastTurn.reasoningTokens ?? undefined,
            cached_read_tokens: snapshot.contextUsage.lastTurn.cachedReadTokens ?? undefined,
            cached_write_tokens: snapshot.contextUsage.lastTurn.cachedWriteTokens ?? undefined,
          },
        } : {}),
      } : undefined,
      current_plan: snapshot.currentPlan ? {
        entries: snapshot.currentPlan.entries.map(mapProtocolPlanEntry),
      } : undefined,
      revision: snapshot.revision,
      history_sync: mapHistorySync(snapshot.historySync ?? { state: "idle", generation: 0 }),
    },
    warnings,
    requiresNativeSurface: warnings.some(requiresNativeSurface),
  };
}

function mapProtocolPlanEntry(
  entry: import("@openaide/app-server-client").AgentPlanEntrySnapshot,
): import("@openaide/app-shell-contracts").AgentPlanEntry {
  return {
    content: entry.content,
    priority: entry.priority,
    status: entry.status === "inProgress" ? "in_progress" : entry.status,
  };
}

function mapTaskPreparation(
  preparation: ProtocolTaskSnapshot["preparation"],
): NonNullable<TaskSnapshot["preparation"]> {
  switch (preparation.kind) {
    case "blocked":
      return { kind: "blocked", blocker: { kind: preparation.blocker.kind } };
    case "failed":
      return preparation.error.code === "notFound"
        ? { kind: "failed", recovery: "replaceTask" }
        : { kind: "failed" };
    case "preparing":
      return preparation.steps.length ? { kind: "preparing" } : { kind: "preparing", suspended: true };
    case "ready":
      return { kind: "ready" };
  }
}

function mapHistorySync(sync: ProtocolTaskSnapshot["historySync"]): NonNullable<TaskSnapshot["history_sync"]> {
  switch (sync.state) {
    case "reloadAvailable": return { state: "reloadAvailable", generation: sync.generation };
    case "syncing": return { state: "syncing", generation: sync.generation };
    case "updated": return { state: "updated", generation: sync.generation };
    case "idle": return { state: "idle", generation: sync.generation };
  }
}

export function mapProtocolTaskSummary(
  summary: ProtocolTaskSummary,
  revision = 0,
  context: ProtocolMappingContext = {},
): TaskSummary {
  return mapProtocolTaskSummaryWithWarnings(summary, revision, context).task;
}

export function mapProtocolConfigOptions(
  snapshot: ProtocolTaskSnapshot["agentConfig"],
  agentId: string,
): ConfigOptionsCatalog {
  const options = (snapshot.options ?? []).map((option) => ({
    id: option.configId,
    label: option.label,
    description: option.description ?? undefined,
    category: configCategoryFromProtocol(option.category),
    kind: option.kind,
    current_value: option.currentValue,
    values: option.values.map((value) => ({
      id: value.value,
      label: value.label,
      description: value.description ?? undefined,
    })),
  }));
  return {
    agent_id: agentId,
    status: snapshot.state === "ready" ? (options.length ? "ready" : "empty") : snapshot.state,
    options,
    preferences: snapshot.preferences ?? undefined,
    pending_change: snapshot.pendingChange ? {
      mutation_id: snapshot.pendingChange.clientMutationId,
      option_id: snapshot.pendingChange.configId,
      requested_value: snapshot.pendingChange.requestedValue,
    } : undefined,
    error: snapshot.error?.message,
  };
}

export function mapProtocolAgentCommands(
  snapshot: ProtocolTaskSnapshot["agentCommands"],
  agentId: string,
): AgentCommandsCatalog | undefined {
  if (snapshot.state !== "ready") return undefined;
  const commands = (snapshot.commands ?? []).map((command) => ({
    name: command.name,
    description: command.description,
    input_hint: command.input?.hint ?? undefined,
  }));
  return {
    agent_id: agentId,
    status: commands.length ? "ready" : "empty",
    commands,
  };
}

function mapProtocolTaskSummaryWithWarnings(
  summary: ProtocolTaskSummary,
  revision: number,
  context: ProtocolMappingContext,
  fallbackTitle = "Untitled task",
): { task: TaskSummary; warnings: ProtocolMappingWarning[] } {
  const agent = context.agents?.find((candidate) => candidate.agentId === summary.agentId);
  const project = context.projects?.find((candidate) => candidate.projectId === summary.projectId);
  const warnings: ProtocolMappingWarning[] = [];
  const agentLabel = agent?.label ?? knownBuiltInAgentLabel(summary.agentId) ?? summary.agentId;
  if (!agent) warnings.push({ kind: "agentLabelMissing", agentId: summary.agentId });
  if (!project) warnings.push({ kind: "projectDisplayNotMapped", projectId: summary.projectId });
  const lastActivity = summary.lastActivity ?? summary.updatedAt;

  return {
    task: {
      task_id: summary.taskId,
      project_id: summary.projectId,
      project_label: project?.label,
      title: summary.title?.value ?? fallbackTitle,
      title_source: summary.title?.source,
      status: taskSummaryStatusFromProtocol(summary.status),
      task_version: revision,
      message_history_version: revision,
      has_messages: summary.hasMessages,
      unread: summary.unread,
      pinned: summary.pinned ?? false,
      attention: summary.attention ? {
        notification_client_id: summary.attention.notificationClientId ?? undefined,
        event_id: summary.attention.eventId,
        reason: summary.attention.reason,
        occurred_at: summary.attention.occurredAt,
      } : undefined,
      created_at: summary.updatedAt,
      updated_at: summary.updatedAt,
      last_activity: lastActivity,
      agent_id: summary.agentId,
      agent_name: agentLabel,
      isolation: DEFAULT_LOCAL_ISOLATION,
      workspace_root: "",
      worktree_id: summary.worktreeId ?? undefined,
      workspace_available: summary.workspaceAvailable,
    },
    warnings,
  };
}

function knownBuiltInAgentLabel(agentId: string) {
  switch (agentId) {
    case "codex":
      return "Codex";
    case "opencode":
      return "OpenCode";
    case "claude-code":
      return "Claude Code";
    default:
      return undefined;
  }
}

function taskWithCapabilityStatus(task: TaskSummary, snapshot: ProtocolTaskSnapshot): TaskSummary {
  if (snapshot.preparation.kind === "preparing") {
    return { ...task, status: "active" };
  }
  if (snapshot.preparation.kind === "blocked" || snapshot.preparation.kind === "failed") {
    return { ...task, status: snapshot.preparation.kind === "failed" ? "failed" : "waiting" };
  }
  if (sendCapabilityBlockedByTaskWork(snapshot) || sendCapabilityBlockedByTaskPreparation(snapshot)) return task;
  if (snapshot.sendCapability.state !== "ready") return { ...task, status: "waiting" };
  return task;
}

function taskSummaryStatusFromProtocol(status: ProtocolTaskStatus): TaskSummary["status"] {
  switch (status) {
    case "running":
    case "starting":
    case "preparing":
      return "active";
    case "background":
      return "background";
    case "stopping":
      return "stopping";
    case "waiting":
      return "waiting";
    case "failed":
    case "interrupted":
      return "failed";
    case "completed":
      return "completed";
    case "idle":
      return "inactive";
  }
}

function sendCapabilityItems(snapshot: ProtocolTaskSnapshot, createdAt: string) {
  if (
    snapshot.sendCapability.state === "ready"
    || sendCapabilityBlockedByTaskWork(snapshot)
    || sendCapabilityBlockedByTaskPreparation(snapshot)
  ) return [];
  const message = snapshot.sendCapability.blockers?.map((blocker) => blocker.message).join(" ") || "Sending is not available.";
  return [systemInterruptionItem("app-server-send-capability", message, createdAt, snapshot.sendCapability.state !== "failed")];
}

function configCategoryFromProtocol(category: string | null | undefined): ConfigOptionsCatalog["options"][number]["category"] {
  switch (category) {
    case "mode":
    case "model":
    case "thought_level":
      return category;
    case "thoughtLevel":
      return "thought_level";
    default:
      return "other";
  }
}

function snapshotWarnings(snapshot: ProtocolTaskSnapshot): ProtocolMappingWarning[] {
  const warnings: ProtocolMappingWarning[] = [];
  const taskRequests = (snapshot.pendingRequests ?? []).filter((request) => (
    request.scope.kind === "task"
    && !(
      (request.kind === "permission" && request.permission)
      || (request.kind === "question" && request.question)
    )
  ));
  if (taskRequests.length) {
    warnings.push({
      kind: "pendingRequestsNeedNativeSurface",
      requestIds: taskRequests.map((request) => request.requestId),
    });
  }
  if (snapshot.recovery) {
    warnings.push({ kind: "recoveryMappedToInterruption", actions: snapshot.recovery.actions });
  }
  if (snapshot.preparation.kind !== "ready") {
    warnings.push({ kind: "preparationNeedsNativeSurface", state: snapshot.preparation.kind });
  }
  if (snapshot.sendCapability.state !== "ready" && !sendCapabilityBlockedByTaskWork(snapshot)) {
    warnings.push({ kind: "sendCapabilityNeedsNativeSurface", state: snapshot.sendCapability.state });
  }
  if (snapshot.agentCommands.state !== "ready") {
    warnings.push({ kind: "agentCommandsNeedNativeSurface", state: snapshot.agentCommands.state });
  }
  return warnings;
}

function sendCapabilityBlockedByTaskWork(snapshot: ProtocolTaskSnapshot) {
  return snapshot.sendCapability.state === "blocked" &&
    snapshot.sendCapability.blockers?.some((blocker) => blocker.kind === "taskRunning") === true;
}

function sendCapabilityBlockedByTaskPreparation(snapshot: ProtocolTaskSnapshot) {
  const blockers = snapshot.sendCapability.blockers ?? [];
  return (snapshot.sendCapability.state === "loading" || snapshot.sendCapability.state === "blocked")
    && blockers.length > 0
    && blockers.every((blocker) => blocker.kind === "taskPreparing");
}

function requiresNativeSurface(warning: ProtocolMappingWarning) {
  switch (warning.kind) {
    case "pendingRequestsNeedNativeSurface":
    case "preparationNeedsNativeSurface":
    case "sendCapabilityNeedsNativeSurface":
    case "agentCommandsNeedNativeSurface":
    case "recoveryMappedToInterruption":
      return true;
    case "projectDisplayNotMapped":
    case "agentLabelMissing":
      return false;
  }
}
