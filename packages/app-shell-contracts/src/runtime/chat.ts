import type {
  ActivityStatus,
  InterruptionReason,
  PermissionDecision,
  PermissionOptionKind,
  PermissionState,
} from "./primitives.js";
import type { ElicitationMessage } from "./elicitation.js";
import type { AgentPlanEntry } from "./task.js";

export type ChatMessage = {
  cursor: string;
  identity: string;
  message_type: string;
  message_id: string;
  message: NormalizedMessage;
};

export type NormalizedMessage =
  | { kind: "user"; id: string; text: string; created_at: string; sent_at?: string; attachments?: Attachment[] }
  | { kind: "agent_message"; id: string; role: AgentMessageRole; phase?: "commentary" | "finalAnswer" | "completedAnswer"; parts: AgentMessagePart[]; created_at: string; closed_turn?: TimeSpan }
  | { kind: "activity"; id: string; title: string; status: ActivityStatus; created_at: string; collapsed: boolean; steps: ActivityStep[] }
  | { kind: "completed_plan"; id: string; entries: AgentPlanEntry[]; created_at: string }
  | { kind: "closed_plan"; id: string; entries: AgentPlanEntry[]; created_at: string }
  | { kind: "compaction"; id: string; status: CompactionStatus; summary?: string; error?: string; created_at: string; run?: TimeSpan }
  | { kind: "permission"; id: string; request_id: string; app_server_request_id?: string; title: string; description?: string; scope?: string; risk?: string; tool_call: PermissionToolCall; state: PermissionState; created_at: string; requested_at?: string; options: PermissionOption[]; selected_option?: string; decision?: PermissionDecision; resolution_message?: string }
  | ElicitationMessage
  | { kind: "interruption"; id: string; reason: InterruptionReason; message: string; created_at: string; recoverable: boolean; closed_turn?: TimeSpan };

/**
 * A wall-clock span the App Server observed itself. Absent wherever it did not see the work
 * happen, such as history loaded from an Agent session, so a missing span means "unknown".
 */
export type TimeSpan = {
  started_at: string;
  /** Absent while the work is still running. */
  ended_at?: string;
};

/** Agent-owned context compaction lifecycle; `unknown` preserves a status this client does not recognize. */
export type CompactionStatus = "in_progress" | "completed" | "failed" | "cancelled" | "unknown";

export type Attachment = {
  /** Stable identity from the App Server projection; labels are not unique. */
  id?: string;
  /** `audio` is a voice message (ADR-0090); its payload is a {@link StoredAudioAttachmentPayload} once sent. */
  kind: "file" | "context" | "text" | "image" | "audio";
  label: string;
  path?: string;
  payload?: unknown;
};

export type AgentMessageRole = "agent" | "thought";

/** Ordered App Server-owned content for one logical ACP Agent or Thought message. */
export type AgentMessagePart =
  | { kind: "text"; text: string }
  /**
   * A stored image of the Task (ADR-0075); Frontend loads its bytes by `image_id` when shown.
   * `width` and `height` are its display size in pixels, when App Server could read them.
   */
  | { kind: "image"; media_type: string; image_id: string; size_bytes: number; width?: number; height?: number; uri?: string }
  | { kind: "resource"; uri: string; name?: string; title?: string; description?: string; media_type?: string; size_bytes?: number; text?: string }
  | { kind: "unsupported"; content_type: string; media_type?: string; uri?: string };

/**
 * `Attachment.payload` of a sent Image the App Server stored for its Task (ADR-0075).
 * It carries no bytes; Frontend loads them by `imageId` when the attachment is shown.
 */
export type StoredImageAttachmentPayload = {
  imageId: string;
  mimeType: string;
  sizeBytes?: number;
  /** Display size in pixels, so the attachment reserves its space before the bytes arrive. */
  width?: number;
  height?: number;
};

/**
 * `Attachment.payload` of a sent voice message the App Server stored for its Task (ADR-0090).
 * It carries no bytes, waveform, or duration; Frontend loads the bytes by `audioId` when the
 * message is shown and computes the rest from them.
 */
export type StoredAudioAttachmentPayload = {
  audioId: string;
  mimeType: string;
  sizeBytes: number;
};

export type ActivityStep =
  | { kind: "text"; text: string; level?: "info" | "warning" | "error" | "agent_boundary" }
  | { kind: "commentary"; message_id: string; text: string }
  | { kind: "thought"; message_id?: string; text: string; streaming?: boolean }
  | { kind: "tool"; tool_call_id?: string; name: string; status: ActivityStatus; presentation?: ToolPresentation; description?: string; input_summary?: string; output_preview?: string; detail_artifact_id?: string; details?: ActivityToolDetails; permission_outcomes?: ToolPermissionOutcome[]; background_outcome?: "completed" | "failed" | "stopped"; /** Announced by the Agent but not started: its input may still be streaming, or it waits for permission. `status` stays "running". */ pending?: boolean; run?: TimeSpan }
  | { kind: "command"; command_label: string; status: ActivityStatus; exit_code?: number; output_preview?: string; run?: TimeSpan }
  | {
      kind: "subagent";
      subagent_id?: string;
      name: string;
      path: string[];
      status: ActivityStatus;
      events: SubagentActivity[];
      tool_call_id?: string;
      title?: string;
      thread_id?: string;
      raw_path?: string;
      activity?: string;
      run?: TimeSpan;
    };

export type SubagentActivity =
  | "delegated"
  | "interacted"
  | "running"
  | "completed"
  | "failed"
  | "stopped";

/** Semantic compact-row chrome; the Tool's actual `name` still owns detail routing. */
export type ToolPresentation = {
  actions: ToolPresentationAction[];
};

export type ToolPresentationAction =
  | { kind: "skill" | "read" | "view" | "list"; subjects: string[] }
  | {
      kind: "search";
      query: string;
      scopes: string[];
      target: "contents" | "paths";
    };

export type ActivityToolDetails = {
  locations: ActivityToolLocation[];
  content: ActivityToolContent[];
  input?: ActivityToolInput;
  output?: ActivityToolOutput;
  terminal_outputs?: Array<{ terminal_id: string; output: string }>;
};

/** Durable authorization history for a tool, independent of its execution status. */
export type ToolPermissionOutcome = {
  request_id: string;
  decision: "approved" | "rejected" | "cancelled";
  option_id?: string;
  option_label?: string;
  resolved_at: string;
};

export type ActivityToolLocation = {
  path: string;
  line?: number;
};

export type ActivityToolContent =
  | { kind: "text"; text: string }
  | { kind: "diff"; path: string; old_text?: string; new_text: string }
  | { kind: "terminal"; terminal_id: string }
  | { kind: "image"; media_type: string; data_url: string; uri?: string }
  | { kind: "audio"; media_type: string; data_url: string }
  | { kind: "resource"; uri: string; name?: string; title?: string; description?: string; media_type?: string; size_bytes?: number; text?: string }
  | { kind: "unsupported"; content_type: string; media_type?: string; uri?: string };

export type ActivityToolInput = {
  command: string[];
  cwd?: string;
  query?: string;
  queries?: string[];
  url?: string;
  path?: string;
  fields: ActivityToolField[];
};

export type ActivityToolOutput = {
  stdout?: string;
  stderr?: string;
  formatted_output?: string;
  aggregated_output?: string;
  exit_code?: number;
  success?: boolean;
  fields: ActivityToolField[];
};

export type ActivityToolField = {
  name: string;
  value: ActivityToolValue;
};

export type ActivityToolValue =
  | { kind: "null" }
  | { kind: "boolean"; value: boolean }
  | { kind: "number"; value: string }
  | { kind: "string"; value: string }
  | { kind: "array"; items: ActivityToolValue[] }
  | { kind: "object"; fields: ActivityToolField[] }
  | { kind: "redacted" };

export type PermissionOption = {
  id: string;
  label: string;
  kind?: PermissionOptionKind;
  description?: string;
};

export type PermissionToolCall = {
  id: string;
  title: string;
  kind?: string;
};

export type MessagePage = {
  task_id: string;
  items: ChatMessage[];
  has_before: boolean;
  has_messages: boolean;
  total_count: number;
  version: number;
  start_cursor?: string;
  end_cursor?: string;
};
