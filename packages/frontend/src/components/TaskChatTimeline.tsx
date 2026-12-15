import { memo, useCallback, useMemo, useState } from "react";
import { ArrowDown, Check, CircleAlert } from "lucide-react";
import type {
  ActivityStep,
  BackgroundCommand,
  ChatMessage,
  ElicitationResponse,
  TaskSnapshot,
} from "@openaide/app-shell-contracts";
import type { ToolImagePreview } from "@openaide/app-server-client";
import { renderedChat } from "../state/chatPaging";
import type { AppState, TaskLiveTextPresentation } from "../state/store";
import { BackgroundCommandsRow } from "./BackgroundCommandsRow";
import { BackgroundToolCallsContext, ChatContentSizeChangeContext, ChatPauseFollowingContext } from "./ChatActivityView";
import { ChatRow } from "./ChatMessageView";
import { useChatFoldMotion } from "./chatFoldTransition";
import {
  ELAPSED_VISIBLE_AFTER_SECONDS,
  elapsedDurationLabel,
  formatElapsedDuration,
  useElapsedSeconds,
} from "./elapsedDuration";
import { keepTextEntryFocusOnTap } from "./mobileComposerBehavior";
import { QuoteSelectionAction } from "./QuoteSelectionAction";
import {
  permissionResponseForMessage,
  questionResponseForMessage,
} from "./taskChatPresentation";
import { CHAT_ROW_GAP_PX, useTaskChatScroll } from "./useTaskChatScroll";
import { UserMessageNavigator } from "./UserMessageNavigator";
import { RollingText } from "./RollingText";

export type TaskChatTimelineRow =
  | { key: "archived"; kind: "archived" }
  | { key: "load-earlier"; kind: "loadEarlier" }
  | { key: "chat-error"; kind: "error" }
  | {
      key: string;
      kind: "message";
      message: ChatMessage;
      permissionQueueCount?: number;
      permissionTool?: Extract<ActivityStep, { kind: "tool" }>;
      /** Set only while progress folds into a group (chatFoldTransition.ts). */
      fold?: "leaving" | "arriving";
    }
  | { key: "background-work"; kind: "background" }
  | { key: "timeline-status"; kind: "status" };

type TaskChatTimelineProps = {
  archived: boolean;
  canRestoreTask: boolean;
  chat: ReturnType<typeof renderedChat>;
  chatScroll: ReturnType<typeof useTaskChatScroll>;
  headerActionsTarget?: HTMLElement | null;
  /** The message a search hit just revealed; marked briefly. */
  revealedMessageId?: string;
  commandCatalog: TaskSnapshot["agent_commands"];
  items: ChatMessage[];
  liveTextPresentation?: TaskLiveTextPresentation;
  onLoadChatPage: (beforeCursor: string) => number | undefined;
  onLoadToolImagePreview?: (artifactId: string) => Promise<ToolImagePreview | undefined>;
  onOpenSubagent?: (subagentId: string) => void;
  onPermissionRespond: (requestId: string, optionId: string) => void;
  onQuestionRespond: (requestId: string, response: ElicitationResponse) => void;
  onQuote?: (text: string) => void;
  onRestoreTask: (taskId: string) => void;
  onSubscribeToolDetail: (artifactId: string) => () => void;
  permissionResponses: AppState["permissionResponses"];
  questionResponses: AppState["questionResponses"];
  rows: TaskChatTimelineRow[];
  taskId: string;
  taskStatus: TaskSnapshot["task"]["status"];
  toolDetails: AppState["toolDetails"];
  timelineStatusKind: "blocked" | "notice" | "progress";
  timelineStatusLabel?: string;
  workingStartedAt?: string;
  backgroundCommands: BackgroundCommand[];
  runningSubagentCount?: number;
  onStopBackgroundCommand?: (commandId: string) => void;
  /** Subscribes the Chat again after its baseline failed; set only while that error shows. */
  onRetryChat?: () => void;
};

/** Renders only the measured Chat rows selected by the virtualizer. */
export const TaskChatTimeline = memo(function TaskChatTimeline({
  archived,
  canRestoreTask,
  chat,
  chatScroll,
  headerActionsTarget,
  revealedMessageId,
  commandCatalog,
  items,
  liveTextPresentation,
  onLoadChatPage,
  onLoadToolImagePreview,
  onOpenSubagent,
  onPermissionRespond,
  onQuestionRespond,
  onQuote,
  onRestoreTask,
  onSubscribeToolDetail,
  permissionResponses,
  questionResponses,
  rows,
  taskId,
  taskStatus,
  toolDetails,
  timelineStatusKind,
  timelineStatusLabel,
  workingStartedAt,
  backgroundCommands,
  runningSubagentCount,
  onStopBackgroundCommand,
  onRetryChat,
}: TaskChatTimelineProps) {
  const backgroundToolCalls = useMemo(
    () => new Set(backgroundCommands.flatMap((command) => command.tool_call_id ?? [])),
    [backgroundCommands],
  );
  const [messageListElement, setMessageListElement] = useState<HTMLDivElement | null>(null);
  const setMessageListRef = useCallback((element: HTMLDivElement | null) => {
    chatScroll.messageListRef.current = element;
    setMessageListElement(element);
  }, [chatScroll.messageListRef]);
  // Drives the edge fade under the Task header. Read on scroll only: the offset
  // is the one thing that changes it, and Chat restores its position by scrolling.
  const [moreAbove, setMoreAbove] = useState(false);
  const chatScrollOnScroll = chatScroll.onScroll;
  const onScroll = useCallback<typeof chatScrollOnScroll>((...args) => {
    setMoreAbove((chatScroll.messageListRef.current?.scrollTop ?? 0) > 2);
    return chatScrollOnScroll(...args);
  }, [chatScroll.messageListRef, chatScrollOnScroll]);
  const latestTextMessageIds = latestTextMessageIdsByChannel(items);
  const awaitsUserAnswer = items.some(isPendingUserAnswer);
  const virtualItems = chatScroll.virtualItems;
  useChatFoldMotion(chatScroll.messageListRef, rows);
  const measureChangedChatContent = useCallback((content: HTMLElement) => {
    const row = content.closest<HTMLElement>(".message-list-virtual-row");
    if (!row) return;
    const index = Number(row.dataset.index);
    if (!Number.isInteger(index)) return;
    // Disclosure state commits before paint. Measure here too so the next
    // absolute row moves in the same frame instead of awaiting ResizeObserver.
    chatScroll.virtualizer.resizeItem(index, row.offsetHeight);
  }, [chatScroll.virtualizer]);
  return (
    <div
      className="message-list-shell"
      data-more-above={String(moreAbove)}
      data-more-below={String(chatScroll.moreBelow)}
      onMouseDown={keepTextEntryFocusOnTap}
    >
      <div
        className="message-list"
        onKeyDown={chatScroll.onKeyDown}
        onPointerCancel={chatScroll.onPointerCancel}
        onPointerDown={chatScroll.onPointerDown}
        onPointerUp={chatScroll.onPointerUp}
        onScroll={onScroll}
        onScrollEnd={chatScroll.onScrollEnd}
        onWheel={chatScroll.onWheel}
        ref={setMessageListRef}
        >
        <BackgroundToolCallsContext.Provider value={backgroundToolCalls}>
        <ChatPauseFollowingContext.Provider value={chatScroll.pauseFollowing}>
        <ChatContentSizeChangeContext.Provider value={measureChangedChatContent}>
          <div className="message-list-virtualizer" ref={chatScroll.virtualizer.containerRef}>
            {/* Rows are out of flow, so a drag-selection that leaves them above or below
                needs an in-flow edge to resolve to; without one it jumps to the list start. */}
            <div aria-hidden="true" className="message-list-selection-edge" />
            {virtualItems.map((virtualRow) => {
              const row = rows[virtualRow.index];
              if (!row) return null;
              const previousRow = rows[virtualRow.index - 1];
              return (
              <div
                className="message-list-virtual-row"
                data-after-activity={String(
                  previousRow?.kind === "message" && previousRow.message.message.kind === "activity",
                )}
                data-follows-agent-answer={
                  followsAgentAnswer(previousRow, row) ? "true" : undefined
                }
                data-fold={row.kind === "message" ? row.fold : undefined}
                data-index={virtualRow.index}
                data-reveal-target={
                  revealedMessageId !== undefined
                  && row.kind === "message"
                  && row.message.message_id === revealedMessageId
                    ? "true"
                    : undefined
                }
                data-row-key={row.key}
                data-row-kind={row.kind}
                // A row folding away is already gone from the Chat; it only shows its exit.
                inert={row.kind === "message" && row.fold === "leaving" ? true : undefined}
                data-user-message-navigation-target={
                  row.kind === "message"
                  && row.message.message.kind === "user"
                  && chatScroll.userMessageNavigation.targetKey === row.key
                    ? "true"
                    : undefined
                }
                key={virtualRow.key}
                ref={chatScroll.virtualizer.measureElement}
                style={{ position: "absolute", top: 0, left: 0, paddingBlockEnd: CHAT_ROW_GAP_PX }}
              >
                {row.kind === "archived" ? (
                  <div className="archived-task-notice" role="status">
                    <span>Archived task. Restore it to send a follow-up.</span>
                    {canRestoreTask ? (
                      <button type="button" onClick={() => onRestoreTask(taskId)}>
                        Restore
                      </button>
                    ) : null}
                  </div>
                ) : row.kind === "loadEarlier" ? (
                  <div className="load-earlier-row">
                    <button
                      disabled={chat.pending || !chat.beforeCursor}
                      onClick={() => {
                        if (!chat.beforeCursor || chat.pending) return;
                        chatScroll.loadEarlier(chat.beforeCursor);
                      }}
                      type="button"
                    >
                      {chat.pending ? "Loading earlier" : "Load earlier"}
                    </button>
                  </div>
                ) : row.kind === "error" ? (
                  <p className="chat-system">
                    {chat.error}
                    {onRetryChat ? <button onClick={onRetryChat} type="button">Retry</button> : null}
                  </p>
                ) : row.kind === "message" ? (
                  <ChatRow
                    commandCatalog={commandCatalog}
                    compactionLive={isLiveCompaction(row.message, taskStatus)}
                    compactionLiveStartedAt={
                      isLiveCompaction(row.message, taskStatus) ? workingStartedAt : undefined
                    }
                    hurryLiveText={awaitsUserAnswer}
                    liveTextEventToken={liveTextTokenForMessage(
                      liveTextPresentation,
                      latestTextMessageIds,
                      row.message,
                    )}
                    message={row.message}
                    onLoadToolImagePreview={onLoadToolImagePreview}
                    onOpenSubagent={onOpenSubagent}
                    onPermissionRespond={onPermissionRespond}
                    onQuestionRespond={onQuestionRespond}
                    onSubscribeToolDetail={onSubscribeToolDetail}
                    permissionQueueCount={row.permissionQueueCount}
                    permissionResponse={permissionResponseForMessage(row.message.message, permissionResponses)}
                    permissionTool={row.permissionTool}
                    presentLiveText={
                      isLiveTextMessage(liveTextPresentation, row.message)
                    }
                    questionResponse={questionResponseForMessage(row.message.message, questionResponses)}
                    taskId={taskId}
                    toolDetails={toolDetails}
                  />
                ) : row.kind === "background" ? (
                  <BackgroundCommandsRow
                    commands={backgroundCommands}
                    onStop={onStopBackgroundCommand}
                    runningSubagentCount={runningSubagentCount}
                  />
                ) : timelineStatusLabel ? (
                  <TimelineStatus
                    kind={timelineStatusKind}
                    label={timelineStatusLabel}
                    startedAt={workingStartedAt}
                  />
                ) : null}
              </div>
              );
            })}
            <div aria-hidden="true" className="message-list-selection-edge" />
          </div>
        </ChatContentSizeChangeContext.Provider>
        </ChatPauseFollowingContext.Provider>
        </BackgroundToolCallsContext.Provider>
      </div>
      {/* Sibling keys must differ: duplicate keys orphan the old portaled header picker on task switch. */}
      <UserMessageNavigator key={`navigator:${taskId}`} navigation={chatScroll.userMessageNavigation} target={headerActionsTarget} />
      {onQuote && messageListElement ? (
        <QuoteSelectionAction key={`quote:${taskId}`} onQuote={onQuote} root={messageListElement} />
      ) : null}
      {chatScroll.showJumpToLatest ? (
        <button
          aria-label="Jump to latest message"
          className="jump-to-latest"
          onClick={chatScroll.jumpToLatest}
          title="Jump to latest"
          type="button"
        >
          <ArrowDown aria-hidden="true" size={14} />
        </button>
      ) : null}
    </div>
  );
});

/** Builds stable row identities so prepends can anchor to the same visible message. */
export function buildTaskChatTimelineRows({
  archived,
  chat,
  items,
  showBackgroundWork = false,
  timelineStatusLabel,
}: {
  archived: boolean;
  chat: ReturnType<typeof renderedChat>;
  items: ChatMessage[];
  /** The Background Work row sits above the status line so both can show in one turn. */
  showBackgroundWork?: boolean;
  timelineStatusLabel?: string;
}): TaskChatTimelineRow[] {
  const toolSteps = permissionToolSteps(items);
  const messageRows: Extract<TaskChatTimelineRow, { kind: "message" }>[] = [];
  const permissionRowsByTool = new Map<string, number>();
  for (const message of items) {
    const permission = message.message.kind === "permission" && message.message.state === "pending"
      ? message.message
      : undefined;
    const existingIndex = permission ? permissionRowsByTool.get(permission.tool_call.id) : undefined;
    if (existingIndex !== undefined) {
      const existing = messageRows[existingIndex];
      existing.permissionQueueCount = (existing.permissionQueueCount ?? 0) + 1;
      continue;
    }
    const row: Extract<TaskChatTimelineRow, { kind: "message" }> = {
      key: `message:${chatRowKey(message)}`,
      kind: "message",
      message,
      permissionTool: permission ? toolSteps.get(permission.tool_call.id) : undefined,
    };
    if (permission) permissionRowsByTool.set(permission.tool_call.id, messageRows.length);
    messageRows.push(row);
  }
  return [
    ...(archived ? [{ key: "archived", kind: "archived" } as const] : []),
    ...(chat.hasBefore ? [{ key: "load-earlier", kind: "loadEarlier" } as const] : []),
    ...(chat.error ? [{ key: "chat-error", kind: "error" } as const] : []),
    ...messageRows,
    ...(showBackgroundWork ? [{ key: "background-work", kind: "background" } as const] : []),
    ...(timelineStatusLabel ? [{ key: "timeline-status", kind: "status" } as const] : []),
  ];
}

function permissionToolSteps(items: ChatMessage[]) {
  const tools = new Map<string, Extract<ActivityStep, { kind: "tool" }>>();
  for (const item of items) {
    if (item.message.kind !== "activity") continue;
    for (const step of item.message.steps) {
      if (step.kind === "tool" && step.tool_call_id) tools.set(step.tool_call_id, step);
    }
  }
  return tools;
}

/**
 * Whether a row is an Agent answer directly after another Agent answer. Nothing else marks where
 * one message ends and the next begins, such as consecutive cycles of a held background turn, so
 * Chat spaces them apart; paragraph spacing alone would read them as one message.
 */
export function followsAgentAnswer(previousRow: TaskChatTimelineRow | undefined, row: TaskChatTimelineRow) {
  return isAgentAnswerRow(previousRow) && isAgentAnswerRow(row);
}

/** A progress note is a step of the work, so it keeps the steps' rhythm instead of an answer's spacing. */
function isAgentAnswerRow(row: TaskChatTimelineRow | undefined) {
  return row?.kind === "message"
    && row.message.message.kind === "agent_message"
    && row.message.message.role === "agent"
    && row.message.message.phase !== "commentary";
}

export function chatRowKey(message: ChatMessage) {
  return message.message_id;
}

function liveTextTokenForMessage(
  presentation: TaskLiveTextPresentation | undefined,
  latestMessageIds: Partial<Record<"agent" | "thought", string>>,
  message: ChatMessage,
) {
  if (message.message.kind !== "agent_message") return undefined;
  if (latestMessageIds[message.message.role] !== message.message_id) return undefined;
  const signal = presentation?.[message.message.role];
  return signal?.messageId === message.message_id ? signal.eventToken : undefined;
}

/**
 * An in-progress Compaction row is the live indicator only while its turn runs. Scoped to that row
 * so a Task status change does not re-render every memoized Chat row.
 */
function isLiveCompaction(message: ChatMessage, taskStatus: TaskSnapshot["task"]["status"]) {
  return taskStatus === "active"
    && message.message.kind === "compaction"
    && message.message.status === "in_progress";
}

export function isLiveTextMessage(
  presentation: TaskLiveTextPresentation | undefined,
  message: ChatMessage,
) {
  if (message.message.kind !== "agent_message") return false;
  return presentation?.[message.message.role]?.messageId === message.message_id;
}

/** A row the user must answer; live text above it stops trailing behind. */
function isPendingUserAnswer(item: ChatMessage) {
  const body = item.message;
  return (body.kind === "permission" || body.kind === "elicitation") && body.state === "pending";
}

function latestTextMessageIdsByChannel(items: ChatMessage[]) {
  const latest: Partial<Record<"agent" | "thought", string>> = {};
  for (let index = items.length - 1; index >= 0; index -= 1) {
    const item = items[index];
    if (item?.message.kind !== "agent_message") continue;
    latest[item.message.role] ??= item.message_id;
    if (latest.agent && latest.thought) break;
  }
  return latest;
}

function TimelineStatus({
  kind,
  label,
  onRetry,
  startedAt,
}: {
  kind: "blocked" | "notice" | "progress";
  label: string;
  onRetry?: () => void;
  startedAt?: string;
}) {
  const elapsedSeconds = useElapsedSeconds(kind === "progress" ? startedAt : undefined);
  const visibleElapsed = elapsedSeconds !== undefined && elapsedSeconds >= ELAPSED_VISIBLE_AFTER_SECONDS
    ? formatElapsedDuration(elapsedSeconds)
    : undefined;
  return (
    <div className={`working-status working-status-${kind}`}>
      {kind === "progress" ? (
        <span className="working-status-dots" aria-hidden="true">
          <span />
          <span />
          <span />
        </span>
      ) : kind === "notice" ? (
        <Check aria-hidden="true" className="working-status-notice-icon" size={14} />
      ) : <CircleAlert aria-hidden="true" className="working-status-blocked-icon" size={14} />}
      <span className="working-status-label" role="status" aria-live="polite"><RollingText text={label} /></span>
      {visibleElapsed && elapsedSeconds !== undefined ? (
        <>
          <span className="working-status-duration-separator" aria-hidden="true" />
          <time
            aria-label={`Elapsed time ${elapsedDurationLabel(elapsedSeconds)}`}
            className="working-status-duration"
            dateTime={`PT${elapsedSeconds}S`}
          >
            {visibleElapsed}
          </time>
        </>
      ) : null}
      {onRetry ? <button type="button" onClick={onRetry}>Retry</button> : null}
    </div>
  );
}

export { formatElapsedDuration };
