import type { ChatMessage, MessagePage } from "./chat.js";
import type { AgentCommandsCatalog, ConfigOptionsCatalog } from "./agent.js";
import type { IsolationKind, TaskStatus } from "./primitives.js";

export type TaskSummary = {
  task_id: string;
  project_id?: string;
  project_label?: string;
  title: string;
  title_source?: "prompt" | "agent" | "user";
  status: TaskStatus;
  task_version: number;
  message_history_version: number;
  has_messages: boolean;
  unread: boolean;
  pinned: boolean;
  attention?: TaskAttentionEvent;
  created_at: string;
  updated_at: string;
  last_activity: string;
  agent_id: string;
  agent_name: string;
  isolation: IsolationKind;
  workspace_root: string;
  worktree_id?: string;
  workspace_available?: boolean;
  worktree_name?: string;
  git_ref?: string;
};

export type TaskAttentionEvent = {
  notification_client_id?: string;
  event_id: string;
  reason: "finished" | "needsPermission" | "needsAnswer" | "stopped" | "failed";
  occurred_at: string;
};

/** User-owned handling for future permission requests in one Task. */
export type TaskPermissionPolicy = "ask_every_time" | "auto_approve";

/** One command an Agent left running. Its description is Agent-authored content. */
export type BackgroundCommand = {
  command_id: string;
  description: string;
  /** Label for work that is not a shell command. */
  kind_label?: string;
  started_at: string;
  paused: boolean;
  can_stop: boolean;
  /** The last stop request for this command did not succeed. */
  stop_failed: boolean;
  /** The Tool row that started the command, once known. */
  tool_call_id?: string;
};

export type TaskSnapshot = {
  lifecycle: "prepared" | "open" | "archived";
  task: TaskSummary;
  permission_policy: TaskPermissionPolicy;
  /** App Server-authored start of the active turn; absent when no turn is running. */
  active_turn_started_at?: string;
  /** Agent-reported background commands still alive in the active turn, in start order. */
  background_commands?: BackgroundCommand[];
  chat: MessagePage;
  /** Active App Server requests render after durable Chat and never enter history. */
  active_requests: ChatMessage[];
  /** Durable follow-ups that have not entered Chat yet. */
  message_queue?: TaskMessageQueue;
  settings_summary: {
    agent_id: string;
    isolation: IsolationKind;
    model_id?: string;
  };
  agent_config?: ConfigOptionsCatalog;
  agent_commands?: AgentCommandsCatalog;
  preparation?:
    | { kind: "preparing"; suspended?: boolean }
    | { kind: "ready" }
    | {
        kind: "blocked";
        blocker: {
          kind: "authRequired" | "setupRequired" | "nodeJsRequired" | "capabilityUnavailable" | "nativeSessionUnavailable";
        };
      }
    | { kind: "failed"; recovery?: "replaceTask" };
  send_capability: {
    state: "loading" | "ready" | "blocked" | "failed";
    blockers?: Array<{
      kind:
        | "taskPreparing"
        | "taskRunning"
        | "agentConfigNotReady"
        | "slashCommandsNotReady"
        | "attachmentsNeedRefresh"
        | "emptyMessage"
        | "missingRequiredOptions"
        | "failedValidation";
      message: string;
    }>;
  };
  input_capabilities?: {
    image: boolean;
    /**
     * Whether the selected model hears voice messages (ADR-0090); it changes with the model
     * selection. Absent from an App Server older than protocol 5.2.
     */
    audio?: boolean;
  };
  context_usage?: TaskContextUsage;
  current_plan?: AgentPlan;
  revision: number;
  history_sync: HistorySyncState;
};

export type TaskMessageQueue = {
  revision: number;
  pause?: "restarted" | "unsuccessfulTurn" | "attachmentUnavailable";
  items: QueuedMessage[];
};

export type QueuedMessage = {
  queued_message_id: string;
  /** Earliest automatic delivery, as UTC epoch milliseconds; queue order still applies. */
  not_before?: string;
  text: string;
  created_at: string;
  attachments?: Array<{ kind: string; label: string }>;
};

export type AgentPlan = {
  entries: AgentPlanEntry[];
};

export type AgentPlanEntry = {
  content: string;
  priority: "high" | "medium" | "low";
  status: "pending" | "in_progress" | "completed";
};

export type TaskContextUsage = {
  used_tokens: number;
  capacity_tokens: number;
  cost?: {
    amount: string;
    currency: string;
  };
  last_turn?: {
    total_tokens: number;
    input_tokens: number;
    output_tokens: number;
    reasoning_tokens?: number;
    cached_read_tokens?: number;
    cached_write_tokens?: number;
  };
};

export type HistorySyncState =
  | { state: "idle"; generation: number }
  | { state: "reloadAvailable"; generation: number }
  | { state: "syncing"; generation: number }
  | { state: "updated"; generation: number };

export type TaskListResult = {
  tasks: TaskSummary[];
  revision: number;
  lifecycle: "open" | "archived";
};
