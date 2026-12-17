import { Brain, CircleAlert, FileText } from "lucide-react";
import { memo, useRef, useState } from "react";
import type { ActivityStep, ActivityToolDetails, AgentCommandsCatalog, AgentMessagePart, Attachment, ChatMessage, ElicitationResponse } from "@openaide/app-shell-contracts";
import type { ToolImagePreview } from "@openaide/app-server-client";
import { AgentMarkdown } from "./AgentMarkdown";
import {
  AttachmentImagePreviewLightbox,
  chatImagePreview,
  storedChatImageReference,
  type AttachmentImagePreviewSource,
} from "./AttachmentImagePreview";
import { storedChatImageSize, StoredChatImagePlaceholder, useStoredChatImage } from "./StoredChatImage";
import { CompactionView } from "./CompactionView";
import { SentClock, StoppedTurnDuration, TurnDuration, formatClockTime, settledSpanSeconds } from "./timeMarks";
import { AnimatedDisclosure, ChatActivityView } from "./ChatActivityView";
import { MessageCopyAction } from "./chatMessageActions";
import { ChatPermissionCard } from "./ChatPermissionCard";
import { ReferenceHoverLayer } from "./ComposerReferenceHover";
import { QuestionCard } from "./QuestionCard";
import { SlashCommandText } from "./SlashCommandText";
import { UserMessageAttachments } from "./UserMessageAttachments";
import { ChatVoiceMessage } from "./ChatVoiceMessage";
import { storedAudioReference } from "../state/voiceMessages";
import { useLiveMessagePresentation } from "./useLiveMessagePresentation";
import { currentFrontendShell } from "../services/frontendShell";
import { useAgentFileOpen } from "./agentFileOpen";
import { ClosedPlanView, CompletedPlanView } from "./AgentPlan";
import { presentThoughtMarkdown } from "./thoughtPresentation";

export { firstToolPath } from "../state/toolDetailsViewModel";

export const ChatRow = memo(function ChatRow({
  message,
  onLoadToolImagePreview,
  onOpenSubagent,
  onSubscribeToolDetail,
  onPermissionRespond,
  onQuestionRespond,
  permissionQueueCount,
  permissionResponse,
  permissionTool,
  questionResponse,
  taskId,
  toolDetails,
  commandCatalog,
  compactionLive = false,
  compactionLiveStartedAt,
  showStreamingCaret = false,
  liveTextEventToken,
  presentLiveText = false,
  hurryLiveText = false,
}: {
  commandCatalog?: AgentCommandsCatalog;
  /** Whether the Task's turn is running, so an in-progress Compaction row is the live indicator. */
  compactionLive?: boolean;
  compactionLiveStartedAt?: string;
  message: ChatMessage;
  onLoadToolImagePreview?: (artifactId: string) => Promise<ToolImagePreview | undefined>;
  onOpenSubagent?: (subagentId: string) => void;
  onSubscribeToolDetail?: (artifactId: string) => () => void;
  onPermissionRespond: (
    requestId: string,
    optionId: string,
  ) => void;
  onQuestionRespond?: (requestId: string, response: ElicitationResponse) => void;
  permissionQueueCount?: number;
  permissionResponse?: { responding: boolean; error?: string };
  permissionTool?: Extract<ActivityStep, { kind: "tool" }>;
  questionResponse?: { responding: boolean; error?: string };
  taskId: string;
  toolDetails?: Record<string, { loading: boolean; details?: ActivityToolDetails; error?: string }>;
  showStreamingCaret?: boolean;
  liveTextEventToken?: string;
  presentLiveText?: boolean;
  /** A Permission or Question is waiting, so live text must not trail it. */
  hurryLiveText?: boolean;
}) {
  const [openImage, setOpenImage] = useState<AttachmentImagePreviewSource | undefined>();
  const referenceRootRef = useRef<HTMLDivElement | null>(null);
  useAgentFileOpen();
  const body = message.message;
  if (body.kind === "user") {
    const hasText = body.text.trim().length > 0;
    return (
      <div className="chat-user-block" ref={referenceRootRef}>
        {body.attachments?.some((attachment) => attachment.kind !== "audio") ? (
          <UserAttachments
            attachments={body.attachments}
            messageId={message.message_id}
            onOpenImage={setOpenImage}
            taskId={taskId}
          />
        ) : null}
        {body.attachments?.flatMap((attachment, index) => {
          const reference = storedAudioReference(attachment);
          return reference ? [<ChatVoiceMessage key={`${reference.audioId}-${index}`} reference={reference} />] : [];
        })}
        {hasText ? <UserMessageText commandCatalog={commandCatalog} text={body.text} /> : null}
        {hasText || formatClockTime(body.sent_at) ? (
          <MessageCopyAction
            align="end"
            leading={<SentClock at={body.sent_at} />}
            text={hasText ? body.text : undefined}
          />
        ) : null}
        <ReferenceHoverLayer contentKey={body.text} rootRef={referenceRootRef} />
        {openImage ? <AttachmentImagePreviewLightbox image={openImage} onClose={() => setOpenImage(undefined)} /> : null}
      </div>
    );
  }
  if (body.kind === "agent_message") {
    return (
      <AgentMessageRow
        body={body}
        hurryLiveText={hurryLiveText}
        liveTextEventToken={liveTextEventToken}
        messageId={message.message_id}
        onCloseImage={() => setOpenImage(undefined)}
        onOpenImage={setOpenImage}
        openImage={openImage}
        presentLiveText={presentLiveText}
        showStreamingCaret={showStreamingCaret}
      />
    );
  }
  if (body.kind === "activity") {
    return (
      <ChatActivityView
        activity={body}
        onLoadToolImagePreview={onLoadToolImagePreview}
        onOpenSubagent={onOpenSubagent}
        onSubscribeToolDetail={onSubscribeToolDetail}
        taskId={taskId}
        toolDetails={toolDetails}
      />
    );
  }
  if (body.kind === "completed_plan") {
    return <CompletedPlanView entries={body.entries} />;
  }
  if (body.kind === "compaction") {
    return (
      <CompactionView
        error={body.error}
        live={compactionLive}
        liveStartedAt={body.run && !body.run.ended_at ? body.run.started_at : compactionLiveStartedAt}
        run={body.run}
        status={body.status}
        summary={body.summary}
      />
    );
  }
  if (body.kind === "closed_plan") {
    return <ClosedPlanView entries={body.entries} />;
  }
  if (body.kind === "interruption") {
    if (body.recoverable) {
      return (
        <section className="recovery-banner" role="status">
          <span>
            {body.message}
            <StoppedTurnDuration turn={body.closed_turn} />
          </span>
        </section>
      );
    }
    return (
      <p className="chat-system">
        {body.message}
        <StoppedTurnDuration turn={body.closed_turn} />
      </p>
    );
  }
  if (body.kind === "permission") {
    return (
      <ChatPermissionCard
        onLoadToolImagePreview={onLoadToolImagePreview}
        onRespond={onPermissionRespond}
        onSubscribeToolDetail={onSubscribeToolDetail}
        permission={body}
        queued={permissionQueueCount}
        relatedTool={permissionTool}
        response={permissionResponse}
        taskId={taskId}
        toolDetails={toolDetails}
      />
    );
  }
  if (body.kind === "elicitation") {
    return <QuestionCard elicitation={body} response={questionResponse} onRespond={onQuestionRespond ?? unavailableQuestionResponse} />;
  }
  return null;
});

function AgentMessageRow({
  body,
  hurryLiveText,
  liveTextEventToken,
  messageId,
  onCloseImage,
  onOpenImage,
  openImage,
  presentLiveText,
  showStreamingCaret,
}: {
  body: Extract<ChatMessage["message"], { kind: "agent_message" }>;
  hurryLiveText: boolean;
  liveTextEventToken?: string;
  messageId: string;
  onCloseImage: () => void;
  onOpenImage: (image: AttachmentImagePreviewSource) => void;
  openImage?: AttachmentImagePreviewSource;
  presentLiveText: boolean;
  showStreamingCaret: boolean;
}) {
  const presentation = useLiveMessagePresentation({
    enabled: presentLiveText,
    eventToken: liveTextEventToken,
    messageId,
    parts: body.parts,
    urgent: hurryLiveText,
  });
  const streaming = showStreamingCaret || presentation.streaming;
  // Copy takes the received text, not the part of it revealed so far.
  const text = agentMessageText(body.parts);
  // A streaming answer has not closed its turn; the live indicator owns the time until it does.
  const closedTurn = streaming || settledSpanSeconds(body.closed_turn) === undefined ? undefined : body.closed_turn;
  // The final text and turn closure can arrive together. The live signal then
  // survives the reveal, and there may be no later snapshot to clear it.
  const renderDiagrams = !streaming && (!presentLiveText || !!body.closed_turn?.ended_at);
  const content = (
    <AgentMessageParts
      muted={body.role === "thought"}
      onOpenImage={onOpenImage}
      parts={presentation.parts}
      renderDiagrams={renderDiagrams}
      streaming={streaming}
    />
  );
  if (body.role === "thought") {
    return (
      <>
        <AnimatedDisclosure
          busy={streaming}
          className="chat-thought-block"
          trigger={<><Brain aria-hidden="true" className="activity-kind-icon" size={12} /><span>Thinking</span></>}
        >
          {content}
          {text ? <MessageCopyAction text={text} /> : null}
        </AnimatedDisclosure>
        {openImage ? <AttachmentImagePreviewLightbox image={openImage} onClose={onCloseImage} /> : null}
      </>
    );
  }
  return (
    <>
      <div className="chat-agent-block" data-phase={body.phase} aria-busy={streaming || undefined}>
        {content}
        {/* A progress note is a step of the work, not an answer to copy; a turn stopped on one still
            shows how long it ran. */}
        {(text && body.phase !== "commentary") || closedTurn ? (
          <MessageCopyAction
            leading={<TurnDuration turn={closedTurn} />}
            text={body.phase === "commentary" ? undefined : text || undefined}
          />
        ) : null}
      </div>
      {openImage ? <AttachmentImagePreviewLightbox image={openImage} onClose={onCloseImage} /> : null}
    </>
  );
}

function unavailableQuestionResponse() {}

function UserAttachments({
  attachments,
  messageId,
  onOpenImage,
  taskId,
}: {
  attachments: Attachment[];
  messageId: string;
  onOpenImage: (image: AttachmentImagePreviewSource) => void;
  taskId: string;
}) {
  const fileInteraction = currentFrontendShell()?.sentFiles;
  // Voice messages have their own bubble; App Server still counts them in the index it reads.
  const shown = attachments.flatMap((attachment, index) => attachment.kind === "audio" ? [] : [{ attachment, index }]);
  return (
    <UserMessageAttachments
      attachments={shown.map(({ attachment, index }) => ({
        id: attachment.id ?? `${attachment.label}-${index}`,
        image: chatImagePreview(attachment),
        storedImage: storedChatImageReference(attachment),
        label: attachment.label,
      }))}
      fileAction={fileInteraction?.sentFileAction}
      onOpenFile={fileInteraction ? (attachment, shownIndex) => fileInteraction.openSentFile({
        taskId,
        messageId,
        attachmentIndex: shown[shownIndex]?.index ?? shownIndex,
        label: attachment.label,
      }) : undefined}
      onOpenImage={onOpenImage}
    />
  );
}

function AgentMessageParts({
  parts,
  renderDiagrams,
  streaming,
  ...contentProps
}: {
  parts: AgentMessagePart[];
  renderDiagrams: boolean;
  streaming: boolean;
  muted: boolean;
  onOpenImage: (image: AttachmentImagePreviewSource) => void;
}) {
  return parts.map((part, index) => part.kind === "text" ? (
    <AgentMarkdown
      className={contentProps.muted ? "chat-thought" : "chat-agent"}
      linkProseFiles
      onOpenImage={contentProps.onOpenImage}
      key={index}
      quoteSource={contentProps.muted ? undefined : "agent"}
      renderDiagrams={!contentProps.muted && renderDiagrams}
      streaming={streaming && index === parts.length - 1}
      text={contentProps.muted ? presentThoughtMarkdown(part.text) : part.text}
    />
  ) : (
    <AgentContentMessage content={part} key={index} {...contentProps} />
  ));
}

function AgentContentMessage({
  content,
  muted,
  onOpenImage,
}: {
  content: Exclude<AgentMessagePart, { kind: "text" }>;
  muted: boolean;
  onOpenImage: (image: AttachmentImagePreviewSource) => void;
}) {
  if (content.kind === "image") {
    return <AgentContentImage content={content} onOpenImage={onOpenImage} />;
  }
  if (content.kind === "resource") {
    const label = content.title || content.name || resourceLabel(content.uri);
    const metadata = [content.media_type, formatByteSize(content.size_bytes)].filter(Boolean).join(" · ");
    const header = (
      <>
        <FileText aria-hidden="true" size={14} />
        <span className="chat-agent-content-title">{label}</span>
        {metadata ? <span className="chat-agent-content-meta">{metadata}</span> : null}
      </>
    );
    if (content.text !== undefined) {
      return (
        <details className={`chat-agent-content-resource${muted ? " muted" : ""}`}>
          <summary>{header}</summary>
          {content.description ? <p>{content.description}</p> : null}
          <pre>{content.text}</pre>
        </details>
      );
    }
    return (
      <section className={`chat-agent-content-resource${muted ? " muted" : ""}`}>
        <div className="chat-agent-content-resource-heading">{header}</div>
        {content.description ? <p>{content.description}</p> : null}
        <code>{content.uri}</code>
      </section>
    );
  }
  const label = content.content_type === "audio" ? "Audio output" : "Binary resource";
  return (
    <section className={`chat-agent-content-unsupported${muted ? " muted" : ""}`}>
      <CircleAlert aria-hidden="true" size={14} />
      <span>{label} is not previewable yet.</span>
      {content.media_type ? <code>{content.media_type}</code> : null}
    </section>
  );
}

/** An Agent image stored for the Task; its preview loads when shown, and opening it loads the original. */
function AgentContentImage({
  content,
  onOpenImage,
}: {
  content: Extract<AgentMessagePart, { kind: "image" }>;
  onOpenImage: (image: AttachmentImagePreviewSource) => void;
}) {
  const label = content.uri ? resourceLabel(content.uri) : "Agent image";
  const reference = {
    imageId: content.image_id,
    mediaType: content.media_type,
    sizeBytes: content.size_bytes,
    width: content.width,
    height: content.height,
  };
  const state = useStoredChatImage(reference);
  const size = storedChatImageSize(reference);
  if (state.status !== "ready") {
    return <StoredChatImagePlaceholder className="chat-agent-content-image" label={label} size={size} state={state} />;
  }
  return (
    <button
      aria-label={`Open ${label}`}
      className="chat-agent-content-image"
      onClick={() => onOpenImage({ label, url: state.url, storedImage: reference })}
      type="button"
    >
      <img alt={label} height={size?.height} src={state.url} width={size?.width} />
    </button>
  );
}

function resourceLabel(uri: string) {
  const withoutQuery = uri.split(/[?#]/, 1)[0] ?? uri;
  const segment = withoutQuery.split("/").filter(Boolean).at(-1);
  return segment || "Agent resource";
}

function formatByteSize(size: number | undefined) {
  if (size === undefined) return undefined;
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`;
  return `${(size / (1024 * 1024)).toFixed(1)} MB`;
}

function agentMessageText(parts: AgentMessagePart[]) {
  return parts
    .filter((part): part is Extract<AgentMessagePart, { kind: "text" }> => part.kind === "text")
    .map((part) => part.text)
    .join("");
}

function UserMessageText({
  commandCatalog,
  text,
}: {
  commandCatalog?: AgentCommandsCatalog;
  text: string;
}) {
  return <p className="chat-user" data-quote-source="user"><SlashCommandText commands={commandCatalog} text={text} /></p>;
}
