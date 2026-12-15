import type {
  ActivityStatus as ProtocolActivityStatus,
  ActivityStepSnapshot,
  ChatItem,
  ChatItemTiming,
  MessagePart,
  PendingRequestSnapshot,
  PermissionRequestOptionKind,
  PermissionRequestParams,
  ToolDetailSnapshot,
  TaskSnapshot as ProtocolTaskSnapshot,
} from "@openaide/app-server-client";
import type {
  ActivityStatus,
  ActivityStep,
  ActivityToolDetails,
  AgentMessagePart,
  Attachment,
  ChatMessage,
  NormalizedMessage,
  PermissionOptionKind,
  StoredAudioAttachmentPayload,
  StoredImageAttachmentPayload,
  TimeSpan,
  ToolPresentationAction,
} from "@openaide/app-shell-contracts";
import { mapPendingProtocolQuestion, mapProtocolQuestion } from "./questionProtocolMapping";
import { VOICE_MESSAGE_LABEL } from "./voiceMessages";

export function mapProtocolChatItem(item: ChatItem, createdAt: string): ChatMessage {
  const message = mapProtocolMessage(item, createdAt);
  return chatMessageFromProtocol(item.messageId, message);
}

export function pendingRequestItems(requests: PendingRequestSnapshot[], createdAt: string): ChatMessage[] {
  return requests.flatMap((request) => {
    if (request.scope.kind !== "task") return [];
    const permission = permissionRequestParams(request);
    if (request.kind === "permission" && permission) {
      return [permissionMessageFromPendingRequest(request, permission, createdAt)];
    }
    if (request.kind === "question" && request.question) {
      const messageId = `pending-${request.requestId}`;
      return [chatMessageFromProtocol(messageId, {
        ...mapPendingProtocolQuestion(request.requestId, request.question, createdAt),
        id: messageId,
        ...(request.createdAt ? { requested_at: request.createdAt } : {}),
      })];
    }
    return [];
  });
}

function permissionRequestParams(request: PendingRequestSnapshot): PermissionRequestParams | undefined {
  return request.permission ?? undefined;
}

function permissionMessageFromPendingRequest(
  request: PendingRequestSnapshot,
  params: PermissionRequestParams,
  createdAt: string,
): ChatMessage {
  const messageId = `pending-${request.requestId}`;
  return chatMessageFromProtocol(messageId, {
    kind: "permission",
    id: messageId,
    request_id: request.requestId,
    app_server_request_id: request.requestId,
    title: params.title,
    description: params.description ?? undefined,
    scope: params.scope ?? undefined,
    risk: params.risk ?? undefined,
    tool_call: {
      id: params.toolCall.id,
      title: params.toolCall.title,
      kind: params.toolCall.kind ?? undefined,
    },
    state: "pending",
    created_at: createdAt,
    ...(request.createdAt ? { requested_at: request.createdAt } : {}),
    options: params.options.map((option) => ({
      id: option.optionId,
      label: option.name,
      kind: permissionOptionKind(option.kind),
    })),
  });
}

function permissionOptionKind(kind: PermissionRequestOptionKind): PermissionOptionKind {
  if (kind === "allowOnce") return "allow_once";
  if (kind === "allowAlways") return "allow_always";
  if (kind === "rejectOnce") return "reject_once";
  if (kind === "rejectAlways") return "reject_always";
  return "other";
}

export function recoveryItems(recovery: ProtocolTaskSnapshot["recovery"], createdAt: string): ChatMessage[] {
  if (!recovery) return [];
  return [
    chatMessageFromProtocol(
      "app-server-recovery",
      interruptionMessage("app-server-recovery", recovery.message, createdAt, recovery.actions.length > 0),
    ),
  ];
}

export function systemInterruptionItem(
  messageId: string,
  message: string,
  createdAt: string,
  recoverable: boolean,
): ChatMessage {
  return chatMessageFromProtocol(messageId, interruptionMessage(messageId, message, createdAt, recoverable));
}

/** The App Server omits a span it did not observe; an absent span stays absent rather than guessed. */
function timeSpan(span: ChatItemTiming["run"]): TimeSpan | undefined {
  if (!span) return undefined;
  return { started_at: span.startedAt, ...(span.endedAt ? { ended_at: span.endedAt } : {}) };
}

function mapProtocolMessage(item: ChatItem, createdAt: string): NormalizedMessage {
  const text = textFromParts(item.parts);
  const run = timeSpan(item.timing?.run);
  const closedTurn = timeSpan(item.timing?.closedTurn);
  const compaction = item.parts.find(
    (part): part is Extract<MessagePart, { kind: "compaction" }> => part.kind === "compaction",
  );
  if (compaction) {
    return {
      kind: "compaction",
      id: item.messageId,
      status: compaction.status === "inProgress" ? "in_progress" : compaction.status,
      ...(compaction.summary ? { summary: compaction.summary } : {}),
      ...(compaction.error ? { error: compaction.error } : {}),
      created_at: createdAt,
      ...(run ? { run } : {}),
    };
  }
  const completedPlan = item.parts.find(
    (part): part is Extract<MessagePart, { kind: "completedPlan" }> => part.kind === "completedPlan",
  );
  if (completedPlan) {
    return {
      kind: "completed_plan",
      id: item.messageId,
      entries: completedPlan.entries.map((entry) => ({
        content: entry.content,
        priority: entry.priority,
        status: entry.status === "inProgress" ? "in_progress" : entry.status,
      })),
      created_at: createdAt,
    };
  }
  const closedPlan = item.parts.find(
    (part): part is Extract<MessagePart, { kind: "closedPlan" }> => part.kind === "closedPlan",
  );
  if (closedPlan) {
    return {
      kind: "closed_plan",
      id: item.messageId,
      entries: closedPlan.entries.map((entry) => ({
        content: entry.content,
        priority: entry.priority,
        status: entry.status === "inProgress" ? "in_progress" : entry.status,
      })),
      created_at: createdAt,
    };
  }
  const activity = firstActivityPart(item.parts);
  if (activity) {
    return {
      kind: "activity",
      id: item.messageId,
      title: activity.title,
      status: activityStatusFromProtocol(activity.status),
      created_at: createdAt,
      collapsed: activity.status !== "running",
      steps: activitySteps(activity, run),
    };
  }
  if (item.status === "interrupted") {
    return {
      ...interruptionMessage(item.messageId, text || "Task was interrupted.", createdAt, true),
      ...(closedTurn ? { closed_turn: closedTurn } : {}),
    };
  }

  if (item.role === "user") {
    return {
      kind: "user",
      id: item.messageId,
      text,
      created_at: createdAt,
      ...(item.timing?.sentAt ? { sent_at: item.timing.sentAt } : {}),
      attachments: attachmentsFromParts(item.parts),
    };
  }

  const question = firstQuestionPart(item.parts);
  if (question) {
    return {
      ...mapProtocolQuestion(question, createdAt),
      id: item.messageId,
    };
  }

  const agentParts = agentMessageParts(item.parts);
  if (agentParts.length > 0) {
    return {
      kind: "agent_message",
      id: item.messageId,
      role: item.role === "system" ? "thought" : "agent",
      ...(item.phase && item.role === "agent" ? { phase: item.phase } : {}),
      parts: agentParts,
      created_at: createdAt,
      ...(closedTurn ? { closed_turn: closedTurn } : {}),
    };
  }

  return interruptionMessage(item.messageId, text || "Unsupported Chat message.", createdAt, false);
}

function interruptionMessage(
  id: string,
  message: string,
  createdAt: string,
  recoverable: boolean,
): Extract<NormalizedMessage, { kind: "interruption" }> {
  return {
    kind: "interruption",
    id,
    reason: "backend_unavailable",
    message,
    created_at: createdAt,
    recoverable,
  };
}

function chatMessageFromProtocol(messageId: string, message: NormalizedMessage): ChatMessage {
  return {
    cursor: messageId,
    identity: messageId,
    message_type: message.kind,
    message_id: messageId,
    message,
  };
}

function textFromParts(parts: MessagePart[]) {
  return parts
    .filter((part): part is Extract<MessagePart, { kind: "text" }> => part.kind === "text")
    .map((part) => part.text)
    .join("");
}

function attachmentsFromParts(parts: MessagePart[]): Attachment[] | undefined {
  const attachments = parts.flatMap((part): Attachment[] => {
    if (part.kind === "attachment") {
      return [{
        id: part.attachment.attachmentId,
        kind: "file",
        label: part.attachment.label,
        payload: attachmentPayload(part.attachment),
      }];
    }
    if (part.kind === "audio") {
      return [{
        kind: "audio",
        label: VOICE_MESSAGE_LABEL,
        payload: {
          audioId: part.audioId,
          mimeType: part.mediaType,
          sizeBytes: part.sizeBytes,
        } satisfies StoredAudioAttachmentPayload,
      }];
    }
    if (part.kind === "image") {
      return [{
        kind: "image",
        label: "Image",
        payload: {
          imageId: part.imageId,
          mimeType: part.mediaType,
          sizeBytes: part.sizeBytes,
          ...part.dimensions,
        } satisfies StoredImageAttachmentPayload,
      }];
    }
    return [];
  });
  return attachments.length ? attachments : undefined;
}

/** A stored preview image becomes a reference; its bytes load when the attachment is shown. */
function attachmentPayload(attachment: Extract<MessagePart, { kind: "attachment" }>["attachment"]): Attachment["payload"] {
  if (attachment.previewImageId && attachment.mediaType) {
    return {
      imageId: attachment.previewImageId,
      mimeType: attachment.mediaType,
      sizeBytes: attachment.sizeBytes ?? undefined,
    } satisfies StoredImageAttachmentPayload;
  }
  if (!attachment.mediaType && attachment.sizeBytes === undefined) return undefined;
  return {
    mimeType: attachment.mediaType ?? undefined,
    sizeBytes: attachment.sizeBytes ?? undefined,
  };
}

function firstActivityPart(parts: MessagePart[]) {
  return parts.find((part): part is Extract<MessagePart, { kind: "activity" }> => part.kind === "activity");
}

function agentMessageParts(parts: MessagePart[]): AgentMessagePart[] {
  return parts.flatMap((part): AgentMessagePart[] => {
    if (part.kind === "text") return [{ kind: "text", text: part.text }];
    if (part.kind === "image") {
      return [{
        kind: "image",
        media_type: part.mediaType,
        image_id: part.imageId,
        size_bytes: part.sizeBytes,
        ...part.dimensions,
        uri: part.uri ?? undefined,
      }];
    }
    if (part.kind === "resource") {
      return [{
        kind: "resource",
        uri: part.uri,
        name: part.name ?? undefined,
        title: part.title ?? undefined,
        description: part.description ?? undefined,
        media_type: part.mediaType ?? undefined,
        size_bytes: part.sizeBytes ?? undefined,
        text: part.text ?? undefined,
      }];
    }
    if (part.kind === "unsupported") {
      return [{
        kind: "unsupported",
        content_type: part.contentType,
        media_type: part.mediaType ?? undefined,
        uri: part.uri ?? undefined,
      }];
    }
    return [];
  });
}

function firstQuestionPart(parts: MessagePart[]) {
  return parts.find((part): part is Extract<MessagePart, { kind: "question" }> => part.kind === "question");
}

function activitySteps(activity: Extract<MessagePart, { kind: "activity" }>, run?: TimeSpan): ActivityStep[] {
  if (activity.steps?.length) {
    const steps = activity.steps.map((step) => activityStepFromProtocol(step, activity.title));
    // The App Server times a whole Activity row. Only a single-step row says how long that step
    // took, and it keeps the time when adjacent rows are grouped for display.
    const [only] = steps;
    return run && steps.length === 1 && only && (only.kind === "tool" || only.kind === "command" || only.kind === "subagent")
      ? [{ ...only, run }]
      : steps;
  }
  return [
    {
      kind: "text",
      text: activity.title,
      level: activity.status === "failed" ? "error" : "info",
    },
  ];
}

function activityStepFromProtocol(step: ActivityStepSnapshot, activityTitle: string): ActivityStep {
  if (step.kind === "text") {
    return {
      kind: "text",
      text: step.text,
      level: activityStepLevel(step.level),
    };
  }
  if (step.kind === "command") {
    return {
      kind: "command",
      command_label: step.commandLabel,
      status: activityStatusFromProtocol(step.status),
      exit_code: step.exitCode ?? undefined,
      output_preview: step.outputPreview ?? undefined,
    };
  }
  if (step.kind === "subagent") {
    return {
      kind: "subagent",
      subagent_id: step.subagentId ?? undefined,
      name: step.name,
      path: step.path,
      status: activityStatusFromProtocol(step.status),
      events: step.events,
      tool_call_id: step.toolCallId ?? undefined,
      title: step.title ?? undefined,
      thread_id: step.threadId ?? undefined,
      raw_path: step.rawPath ?? undefined,
      activity: step.activity ?? undefined,
    };
  }
  const presentation = toolPresentationFromProtocol(step.presentation);
  return {
    kind: "tool",
    tool_call_id: step.toolCallId ?? undefined,
    name: step.name,
    status: activityStatusFromProtocol(step.status),
    ...(presentation ? { presentation } : {}),
    ...(step.description ? { description: step.description } : {}),
    // An announced Tool's title is a placeholder ("Terminal"), not its input.
    input_summary: step.inputSummary ?? (step.pending ? undefined : activityTitle),
    output_preview: step.outputPreview ?? undefined,
    detail_artifact_id: step.detailArtifactId ?? undefined,
    details: step.details ? mapProtocolToolDetail(step.details) : undefined,
    permission_outcomes: (step.permissionOutcomes ?? []).map((outcome) => ({
      request_id: outcome.requestId,
      decision: outcome.decision,
      option_id: outcome.optionId ?? undefined,
      option_label: outcome.optionLabel ?? undefined,
      resolved_at: outcome.resolvedAt,
    })),
    ...(step.backgroundOutcome ? { background_outcome: step.backgroundOutcome } : {}),
    ...(step.pending ? { pending: true } : {}),
  };
}

function toolPresentationFromProtocol(
  presentation: Extract<ActivityStepSnapshot, { kind: "tool" }>["presentation"],
) {
  if (!presentation || presentation.actions.length === 0 || presentation.actions.length > 8) {
    return undefined;
  }
  let subjectCount = 0;
  const actions: ToolPresentationAction[] = [];
  for (const action of presentation.actions) {
    if (action.kind === "search") {
      const query = action.query.trim();
      const scopes = action.scopes.map((scope) => scope.trim());
      if (
        !query
        || query.length > 512
        || scopes.length > 8
        || scopes.some((scope) => !scope || scope.length > 512)
      ) return undefined;
      subjectCount += 1;
      actions.push({ kind: "search", query, scopes, target: action.target });
      continue;
    }
    const subjects = action.subjects.map((subject) => subject.trim());
    if (
      subjects.length === 0
      || subjects.some((subject) => !subject || subject.length > 512)
    ) return undefined;
    subjectCount += subjects.length;
    actions.push({ kind: action.kind, subjects });
  }
  if (subjectCount === 0 || subjectCount > 8) return undefined;
  const kinds = new Set(actions.map((action) => action.kind));
  const supported = actions.length === 1
    || (kinds.size === 1 && kinds.has("search"))
    || (
      kinds.has("search")
      && [...kinds].every((kind) => kind === "read" || kind === "skill" || kind === "search")
      && (kinds.has("read") || kinds.has("skill"))
    );
  return supported ? { actions } : undefined;
}

function activityStatusFromProtocol(status: ProtocolActivityStatus): ActivityStatus {
  return status === "failed" ? "error" : status;
}

function activityStepLevel(level: string | null | undefined): Extract<ActivityStep, { kind: "text" }>["level"] {
  if (level === "info" || level === "warning" || level === "error" || level === "agent_boundary") return level;
  return undefined;
}

export function mapProtocolToolDetail(details: ToolDetailSnapshot): ActivityToolDetails {
  return {
    terminal_outputs: (details.terminalOutputs ?? []).map((terminal) => ({
      terminal_id: terminal.terminalId,
      output: terminal.output,
    })),
    locations: details.locations.map((location) => ({
      path: location.path,
      line: location.line ?? undefined,
    })),
    content: details.content.map((content) => {
      if (content.kind === "text") return content;
      if (content.kind === "diff") {
        return {
          kind: "diff" as const,
          path: content.path,
          old_text: content.oldText ?? undefined,
          new_text: content.newText,
        };
      }
      if (content.kind === "terminal") return { kind: "terminal" as const, terminal_id: content.terminalId };
      if (content.kind === "image") {
        return {
          kind: "image" as const,
          media_type: content.mediaType,
          data_url: content.dataUrl,
          uri: content.uri ?? undefined,
        };
      }
      if (content.kind === "audio") {
        return { kind: "audio" as const, media_type: content.mediaType, data_url: content.dataUrl };
      }
      if (content.kind === "resource") {
        return {
          kind: "resource" as const,
          uri: content.uri,
          name: content.name ?? undefined,
          title: content.title ?? undefined,
          description: content.description ?? undefined,
          media_type: content.mediaType ?? undefined,
          size_bytes: content.sizeBytes ?? undefined,
          text: content.text ?? undefined,
        };
      }
      return {
        kind: "unsupported" as const,
        content_type: content.contentType,
        media_type: content.mediaType ?? undefined,
        uri: content.uri ?? undefined,
      };
    }),
    input: details.input
      ? {
          command: details.input.command,
          cwd: details.input.cwd ?? undefined,
          query: details.input.query ?? undefined,
          queries: details.input.queries ?? undefined,
          url: details.input.url ?? undefined,
          path: details.input.path ?? undefined,
          fields: details.input.fields,
        }
      : undefined,
    output: details.output
      ? {
          stdout: details.output.stdout ?? undefined,
          stderr: details.output.stderr ?? undefined,
          formatted_output: details.output.formattedOutput ?? undefined,
          aggregated_output: details.output.aggregatedOutput ?? undefined,
          exit_code: details.output.exitCode ?? undefined,
          success: details.output.success ?? undefined,
          fields: details.output.fields,
        }
      : undefined,
  };
}
