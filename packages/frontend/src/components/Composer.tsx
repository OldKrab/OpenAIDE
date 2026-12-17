import { composerBlockedStatus } from "./composerBlockedStatus";
import { ComposerPreferencesStatus } from "./ComposerPreferencesStatus";
import { ComposerContextUsageControl } from "./ContextUsageIndicator";
import { ComposerSendRow } from "./ComposerSendRow";
import { ComposerVoiceMic, ComposerVoiceStrip, ComposerVoiceTiles, useComposerVoice } from "./ComposerVoice";
import { CircleAlert, LoaderCircle, X } from "lucide-react";
import { usePhone } from "./usePhone";
import { useAgentTurn } from "./useAgentTurn";
import { useEffect, useId, useRef, useState } from "react";
import { useComposerFileDrop } from "./useComposerFileDrop";
import type { AgentCommandsCatalog, AgentSlashCommand, ComposerSubmitShortcut, ConfigOptionCurrentValue, ConfigOptionsCatalog, IsolationKind } from "@openaide/app-shell-contracts";
import { agentOptions, type AgentOption, type ComposerAttachment, type ComposerSelection } from "../state/composerOptions";
import {
  ComposerAttachments,
  type ComposerFileUpload,
} from "./ComposerAttachments";
import { ComposerControls, type ComposerMenu, type ComposerUploadSelection } from "./ComposerMenus";
import { ComposerEditor, type ComposerEditorHandle } from "./ComposerEditor";
import {
  composerErrorMessage,
  hasComposerContent,
  pastedImageFiles,
} from "./composerDraftPolicy";
import { composerCanSubmit, type ComposerAvailability } from "./composerAvailability";
import type { TaskFileBrowserCallbacks } from "./appControllerCallbackTypes";
import { shouldInsertComposerNewline, shouldQueueComposerKey, shouldSubmitComposerKey } from "./composerKeymap";
import {
  commandCatalogKey,
  SlashCommandPicker,
  slashPickerForCatalog,
  replaceCommandToken,
  type SlashPickerState,
} from "./ComposerSlashCommands";
import { attachEveryImage } from "./imageAttachmentBatch";
import { appendQuoteToDraft } from "./quoteSelection";
import { useComposerAutoFocus } from "./useComposerAutoFocus";
import { useComposerHistory } from "./useComposerHistory";
import { useSendAfterUploads } from "./useSendAfterUploads";
import { releaseTextEntryWhenKeyboardHides, usesMobileComposerBehavior } from "./mobileComposerBehavior";
import { agentIntegrationInstallingLabel } from "./agentActivityPresentation";
import { useBackNavigation } from "./useBackNavigation";
import {
  FileMentionPicker,
  fileMentionTokenAtCursor,
  replaceFileMention,
  useFileMentionPicker,
  type FileMentionToken,
} from "./ComposerFileMentions";

export { shouldInsertComposerNewline, shouldQueueComposerKey, shouldSubmitComposerKey } from "./composerKeymap";

type ComposerProps = {
  agentLocked?: boolean;
  attachments: ComposerAttachment[];
  autoFocus?: boolean;
  availability: ComposerAvailability;
  commandCatalog?: AgentCommandsCatalog;
  configLocked?: boolean;
  configOptions?: ConfigOptionsCatalog;
  onRequestOptions?: () => void;
  onBusyChange?: (busy: boolean) => void;
  preparationKey?: string;
  preparationFailed?: boolean;
  draftKey?: string;
  error?: string;
  /** A failed option change, also shown inside the phone's Options panel. */
  optionError?: string;
  fileBrowser?: TaskFileBrowserCallbacks;
  focusRequestKey?: number | string;
  historyScopeKey?: string;
  imageAttachmentsAllowed?: boolean;
  loadComposerHistory?: () => Promise<string[]>;
  agents?: AgentOption[];
  onCancel?: () => void;
  /** Names what Stop ends when that is not the Agent's own work. */
  cancelLabel?: string;
  onAddToQueue?: () => void;
  onSchedule?: (notBefore: string) => void;
  onChange: (prompt: string) => void;
  onDismissError?: () => void;
  onUnsupportedImageAttachment?: (message?: string) => void;
  onRevealAttachment?: (attachmentId: string) => Promise<void> | void;
  onMoveAttachment?: (attachmentId: string, targetIndex: number) => void;
  onRemoveAttachment: (attachmentId: string) => void;
  onSelectAgent?: (agentId: string) => void;
  onSelectConfigOption?: (configId: string, value: ConfigOptionCurrentValue) => void;
  onRetryConfigOptions?: () => void;
  onResolveConfigPreferences?: (action: "retry" | "useCurrentSettings") => Promise<void>;
  onRetryError?: () => void;
  onSelectIsolation?: (isolation: IsolationKind) => void;
  onSubmit: (prompt: string) => void;
  prompt: string;
  quoteRequest?: { id: number | string; text: string };
  /** The request owner must drop a consumed request; a remounted Composer would insert it again. */
  onQuoteRequestHandled?: () => void;
  selection: ComposerSelection;
  submitShortcut: ComposerSubmitShortcut;
  submissionSettlementKey?: number | string;
  showAgentSelector?: boolean;
  showIsolationSelector?: boolean;
  /** The Task's `input_capabilities.audio` (ADR-0090): true offers the mic, false blocks voice messages. */
  voiceMessagesAllowed?: boolean;
};

export function Composer({
  agentLocked = false,
  attachments,
  autoFocus = false,
  availability,
  commandCatalog,
  configLocked = false,
  preparationKey, preparationFailed, draftKey, onRequestOptions, onBusyChange,
  configOptions,
  error,
  optionError,
  fileBrowser,
  focusRequestKey,
  historyScopeKey,
  imageAttachmentsAllowed = true,
  loadComposerHistory,
  agents = agentOptions,
  onCancel,
  cancelLabel = "Stop task",
  onAddToQueue,
  onSchedule,
  onChange,
  onDismissError,
  onUnsupportedImageAttachment,
  onRevealAttachment,
  onMoveAttachment,
  onRemoveAttachment,
  onSelectAgent,
  onSelectConfigOption,
  onRetryConfigOptions,
  onResolveConfigPreferences,
  onRetryError,
  onQuoteRequestHandled,
  onSelectIsolation,
  onSubmit,
  prompt,
  quoteRequest,
  selection,
  submitShortcut,
  submissionSettlementKey,
  showAgentSelector,
  showIsolationSelector,
  voiceMessagesAllowed,
}: ComposerProps) {
  const disabled = !availability.canEdit;
  const phone = usePhone();
  const [openMenu, setOpenMenu] = useState<ComposerMenu | undefined>();
  const [slashPicker, setSlashPicker] = useState<SlashPickerState | undefined>();
  const [fileMentionToken, setFileMentionToken] = useState<FileMentionToken | undefined>();
  const completionId = useId();
  const [editorText, setEditorText] = useState(prompt);
  const [editorRenderRevision, setEditorRenderRevision] = useState(0);
  const [fileUploads, setFileUploads] = useState<ComposerFileUpload[]>([]);
  // VS Code reads pasted or dropped Images into the draft asynchronously; Send waits for them too.
  const [inlineImagesPending, setInlineImagesPending] = useState(0);
  const editorRef = useRef<ComposerEditorHandle | null>(null);
  const composerRef = useRef<HTMLElement | null>(null);
  const configMutationSequenceRef = useRef(0);
  const fileDropHandlerRef = useRef<((uploads: ComposerUploadSelection[]) => void) | undefined>(undefined);
  // Upload shells send Images through the same upload route as files; VS Code keeps them inline.
  const imagesUpload = fileBrowser?.attachmentMode === "webUpload" && Boolean(fileBrowser.attachFiles);
  const voice = useComposerVoice({ allowed: voiceMessagesAllowed, attachments, composerRef, disabled, fileBrowser, onError: onUnsupportedImageAttachment });
  const draftRef = useRef(prompt);
  const lastPromptRef = useRef(prompt);
  const submittedDraftRef = useRef<string | undefined>(undefined);
  const handledQuoteRequestRef = useRef<number | string | undefined>(undefined);
  const commandCatalogRevision = commandCatalogKey(commandCatalog);
  const [optimisticConfigChange, setOptimisticConfigChange] = useState<NonNullable<ConfigOptionsCatalog["pending_change"]>>();
  const presentedConfigChange = configOptions?.pending_change ?? optimisticConfigChange;
  const presentedConfigOptions = configOptions && presentedConfigChange
    ? { ...configOptions, pending_change: presentedConfigChange }
    : configOptions;
  const configLoadingLabel = agents.find((agent) => agent.id === selection.agentId)?.status === "installing"
    ? agentIntegrationInstallingLabel(selection.agentLabel)
    : `Connecting to ${selection.agentLabel}…`;
  const configMutationId = presentedConfigChange?.mutation_id;
  const [configChangeStage, setConfigChangeStage] = useState<{ index: number; mutationId: string }>();
  const configChangeStatus = configMutationId && configChangeStage?.mutationId === configMutationId
    ? configChangeStage.index
    : undefined;
  const changingConfigOption = presentedConfigChange
    ? presentedConfigOptions?.options.find((option) => option.id === presentedConfigChange.option_id)
    : undefined;
  const configChangeLabel = (configOptions?.preferences === undefined || configOptions.preferences.state === "settled") && changingConfigOption && configChangeStatus !== undefined
    ? slowConfigChangeLabel(
        selection.agentLabel,
        changingConfigOption.label.trim() || changingConfigOption.id,
        configChangeStatus,
      )
    : undefined;
  const [filePicker, setFilePicker] = useFileMentionPicker(fileBrowser, fileMentionToken);
  // The platform Back action dismisses an open completion list, as Escape does.
  useBackNavigation(Boolean(slashPicker || filePicker), () => {
    setSlashPicker(undefined);
    setFileMentionToken(undefined);
  });
  const completionListboxId = filePicker
    ? `${completionId}-files`
    : slashPicker ? `${completionId}-commands` : undefined;
  const activeCompletionId = filePicker
    ? `${completionListboxId}-option-${filePicker.activeIndex}`
    : slashPicker ? `${completionListboxId}-option-${slashPicker.activeIndex}` : undefined;
  const lastCommandCatalogKey = useRef(commandCatalogRevision);
  const lastSubmissionSettlementKey = useRef(submissionSettlementKey);
  const hasDraftContent = hasComposerContent(editorText, attachments.length);
  const uploadsInFlight = fileUploads.filter((upload) => upload.state !== "error").length + inlineImagesPending + voice.uploadsInFlight;
  const uploadPending = uploadsInFlight > 0;
  useEffect(() => {
    onBusyChange?.(uploadPending);
    return () => onBusyChange?.(false);
  }, [onBusyChange, uploadPending]);
  const settingsSettled = !presentedConfigChange
    && (!configOptions?.preferences || configOptions.preferences.state === "settled");
  const canSubmit = composerCanSubmit(availability, editorText, attachments.length) && !uploadPending
    && settingsSettled && !voice.holdsSend;
  // Send pressed while only uploads block it is held until they finish; an
  // in-flight Image counts as draft content so an Image-only paste can be sent.
  const canWaitForAgent = Boolean(preparationKey && availability.canEdit && !availability.submitting
    && !voice.holdsSend && !preparationFailed && settingsSettled
    && (hasDraftContent || uploadPending));
  const canSendAfterUploads = canWaitForAgent || uploadPending && settingsSettled && !voice.holdsSend
    && composerCanSubmit(availability, editorText, attachments.length + uploadsInFlight);
  const canAddToQueue = availability.canEdit
    && hasDraftContent
    && !uploadPending
    && !availability.submitting && !voice.holdsSend;
  const composerHistory = useComposerHistory({
    load: loadComposerHistory,
    refreshKey: submissionSettlementKey,
    scopeKey: historyScopeKey,
  });

  useComposerAutoFocus({ autoFocus, disabled, editorRef, focusRequestKey });
  useEffect(() => releaseTextEntryWhenKeyboardHides(), []);

  useEffect(() => {
    if (!configMutationId) {
      setConfigChangeStage(undefined);
      return undefined;
    }
    setConfigChangeStage(undefined);
    const timers = CONFIG_CHANGE_STATUS_STAGES.map((stage, index) => (
      globalThis.setTimeout(() => {
        setConfigChangeStage({ index, mutationId: configMutationId });
      }, stage.afterMs)
    ));
    return () => timers.forEach((timer) => globalThis.clearTimeout(timer));
  }, [configMutationId]);

  useEffect(() => {
    setOptimisticConfigChange((current) => {
      if (!current) return current;
      // Once App Server projects the mutation, its snapshot owns presentation.
      if (configOptions?.pending_change) return undefined;
      const option = configOptions?.options.find((candidate) => candidate.id === current.option_id);
      if (!option || configValueEquals(option.current_value, current.requested_value)) return undefined;
      return current;
    });
  }, [configOptions]);

  useEffect(() => {
    if (error) setOptimisticConfigChange(undefined);
  }, [error]);

  const selectConfigOption = (configId: string, value: ConfigOptionCurrentValue) => {
    sendAfterUploads.cancel("edited");
    if (!onSelectConfigOption) return;
    configMutationSequenceRef.current += 1;
    // Frontend owns this immediate feedback only until an authoritative snapshot arrives.
    setOptimisticConfigChange({
      mutation_id: `local:${configId}:${configMutationSequenceRef.current}`,
      option_id: configId,
      requested_value: value,
    });
    onSelectConfigOption(configId, value);
  };

  useEffect(() => {
    if (!configLocked) return;
    // A connection reset can lock configuration while its menu is open. Close
    // that stale affordance before it can issue a mutation without a baseline.
    setOpenMenu((current) =>
      current === "options" || current?.startsWith("config:") ? undefined : current);
  }, [configLocked]);

  useEffect(() => {
    if (!disabled) return;
    // Sending freezes the full composer input, including any popover or slash
    // command flow that could otherwise complete after the request begins.
    setOpenMenu(undefined);
    setSlashPicker(undefined);
    setFileMentionToken(undefined);
  }, [disabled]);

  useEffect(() => {
    const settlementChanged = submissionSettlementKey !== lastSubmissionSettlementKey.current;
    lastSubmissionSettlementKey.current = submissionSettlementKey;
    const promptChanged = prompt !== lastPromptRef.current;
    lastPromptRef.current = prompt;

    // The submitted text remains visible while task/send is pending. It is cleared
    // only when the task-scoped draft is authoritatively reset after acceptance.
    const acceptedWithoutIntermediateRender = settlementChanged
      && submittedDraftRef.current !== undefined
      && prompt === "";
    const externallyChanged = promptChanged && prompt !== draftRef.current;
    if (externallyChanged) sendAfterUploads.cancel("edited");
    if (externallyChanged || acceptedWithoutIntermediateRender) {
      draftRef.current = prompt;
      renderEditorText(prompt);
    }
    if (!availability.submitting && (prompt === "" || error)) submittedDraftRef.current = undefined;
  }, [availability.submitting, error, prompt, submissionSettlementKey]);

  useEffect(() => {
    const catalogChanged = commandCatalogRevision !== lastCommandCatalogKey.current;
    lastCommandCatalogKey.current = commandCatalogRevision;
    if (commandCatalog?.status !== "ready") {
      setSlashPicker(undefined);
      return;
    }
    if (!catalogChanged) return;
    const draft = draftRef.current;
    const selection = editorRef.current?.selectionRange();
    const picker = slashPickerForCatalog(commandCatalog, draft, selection?.start ?? draft.length);
    setSlashPicker(picker);
    if (picker) setOpenMenu(undefined);
  }, [commandCatalogRevision, commandCatalog]);

  const toggleMenu = (menu: ComposerMenu) => {
    if (disabled) return;
    setOpenMenu((current) => (current === menu ? undefined : menu));
  };

  const selectAndClose = (select: () => void) => {
    select();
    setOpenMenu(undefined);
  };

  const renderEditorText = (value: string) => {
    setEditorText(value);
    setEditorRenderRevision((revision) => revision + 1);
  };

  const syncDraft = (value: string, options: { renderEditor?: boolean } = {}) => {
    if (value !== draftRef.current) sendAfterUploads.cancel("edited");
    draftRef.current = value;
    if (options.renderEditor) renderEditorText(value);
    else setEditorText(value);
  };

  const updateSlashPicker = (value: string, cursor: number) => {
    const picker = slashPickerForCatalog(commandCatalog, value, cursor);
    setSlashPicker(picker);
    if (picker) setOpenMenu(undefined);
  };

  const updateCompletionPickers = (value: string, cursor: number) => {
    updateSlashPicker(value, cursor);
    const token = fileMentionTokenAtCursor(value, cursor);
    setFileMentionToken(token);
    if (token) {
      setSlashPicker(undefined);
      setOpenMenu(undefined);
    }
  };

  const sendable = canSubmit || canSendAfterUploads;
  const agentTurn = useAgentTurn(Boolean(onCancel));
  const blockedStatus = !canSubmit && availability.submissionBlockedMessage
    ? composerBlockedStatus(availability.submissionBlockedMessage)
    : undefined;

  const submitDraft = () => {
    const draft = draftRef.current;
    if (!canSubmit) return;
    submittedDraftRef.current = draft;
    onSubmit(draft);
  };
  const sendAfterUploads = useSendAfterUploads({
    preparing: Boolean(preparationKey),
    blocked: preparationFailed || configOptions?.preferences?.state === "failed",
    draftKey,
    canSubmit,
    failedUploadIds: [...fileUploads.filter((upload) => upload.state === "error").map((upload) => upload.id), ...voice.failedUploadIds],
    submit: submitDraft,
    uploadsInFlight,
  });
  const removeAttachment = (attachmentId: string) => {
    sendAfterUploads.cancel("edited");
    if (!voice.discard(attachmentId)) onRemoveAttachment(attachmentId);
  };
  /** The user's Send: immediate when ready, otherwise held until uploads finish. */
  const requestSend = () => {
    if (canSendAfterUploads) {
      onRequestOptions?.();
      sendAfterUploads.hold();
    }
    else submitDraft();
  };
  /** Reads Images into the draft inline (VS Code), keeping Send blocked until they land. */
  const attachInlineImages = (images: File[], attach: (image: File) => Promise<void>) => {
    setInlineImagesPending((count) => count + images.length);
    return attachEveryImage(images, attach).then(
      () => setInlineImagesPending((count) => count - images.length),
      (error: unknown) => {
        // End the held Send before the count drops, so it cannot fire without the Image.
        sendAfterUploads.cancel("upload_failed");
        setInlineImagesPending((count) => count - images.length);
        throw error;
      },
    );
  };

  const selectSlashCommand = (command: AgentSlashCommand) => {
    const picker = slashPicker;
    if (!picker) return;
    const next = replaceCommandToken(draftRef.current, picker.token, command);
    syncDraft(next.text, { renderEditor: true });
    onChange(next.text);
    setSlashPicker(undefined);
    queueEditorSelection(next.cursor);
  };

  const selectFileMention = (path: string) => {
    if (!filePicker) return;
    const next = replaceFileMention(draftRef.current, filePicker.token, path);
    syncDraft(next.text, { renderEditor: true });
    onChange(next.text);
    setFileMentionToken(undefined);
    queueEditorSelection(next.cursor);
  };

  const insertEditorText = (text: string) => {
    const selection = editorRef.current?.selectionRange() ?? {
      start: draftRef.current.length,
      end: draftRef.current.length,
    };
    const draft = draftRef.current;
    const nextText = `${draft.slice(0, selection.start)}${text}${draft.slice(selection.end)}`;
    const cursor = selection.start + text.length;
    syncDraft(nextText, { renderEditor: true });
    onChange(nextText);
    queueEditorSelection(cursor);
  };

  const queueEditorSelection = (cursor: number) => {
    const restore = () => {
      editorRef.current?.setSelectionRange(cursor, cursor);
      editorRef.current?.focus();
    };
    if (typeof queueMicrotask === "function") {
      queueMicrotask(restore);
    } else {
      setTimeout(restore, 0);
    }
  };

  useEffect(() => {
    if (!quoteRequest || quoteRequest.id === handledQuoteRequestRef.current) return;
    handledQuoteRequestRef.current = quoteRequest.id;
    onQuoteRequestHandled?.();
    if (disabled) return;
    const nextText = appendQuoteToDraft(draftRef.current, quoteRequest.text);
    // A Quote is the same kind of local edit as typing, including leaving
    // Composer History navigation and any completion affordance behind.
    composerHistory.edited(nextText, nextText.length);
    syncDraft(nextText, { renderEditor: true });
    onChange(nextText);
    setOpenMenu(undefined);
    setSlashPicker(undefined);
    setFileMentionToken(undefined);
    queueEditorSelection(nextText.length);
  }, [composerHistory, disabled, onChange, onQuoteRequestHandled, quoteRequest]);

  const fileDropActive = useComposerFileDrop(composerRef, {
    disabled,
    onFiles: (dropped) => {
      const images = dropped.filter((file) => file.type.startsWith("image/"));
      const files = dropped.filter((file) => !file.type.startsWith("image/"));
      const uploads: ComposerUploadSelection[] = files.map((file) => ({ file, kind: "file" }));
      if (images.length > 0) {
        if (!imageAttachmentsAllowed) {
          onUnsupportedImageAttachment?.("This Agent does not accept images.");
        } else if (!fileBrowser?.attachImage) {
          onUnsupportedImageAttachment?.("Images can be attached after the Task is open.");
        } else if (imagesUpload) {
          uploads.unshift(...images.map((file) => ({ file, kind: "image" as const })));
        } else {
          const draft = { prompt: draftRef.current, context: attachments };
          void attachInlineImages(images, (image) => fileBrowser.attachImage(image, draft)).catch((error: unknown) => {
            onUnsupportedImageAttachment?.(composerErrorMessage(error, "Unable to attach image."));
          });
        }
      }
      if (uploads.length > 0) {
        if (fileDropHandlerRef.current) fileDropHandlerRef.current(uploads);
        else onUnsupportedImageAttachment?.("Files can be attached after the Task is open.");
      }
    },
  });

  return (
    <section
      ref={composerRef}
      className="composer"
      aria-label="Message composer"
      // Wider than a phone: mouse-sized controls (composer-desktop.css); a phone has its own layout.
      data-desktop={phone ? undefined : true}
      data-agent={agentTurn}
      data-file-drop={fileDropActive ? true : undefined}
      data-recording={voice.recording || undefined}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          setOpenMenu(undefined);
          setSlashPicker(undefined);
          setFileMentionToken(undefined);
          sendAfterUploads.cancel("cancelled");
        }
      }}
    >
      <ComposerAttachments
        agentLabel={selection.agentLabel}
        attachments={attachments}
        disabled={disabled}
        imageAttachmentsAllowed={imageAttachmentsAllowed}
        onMoveAttachment={onMoveAttachment && ((id, index) => {
          sendAfterUploads.cancel("edited");
          onMoveAttachment(id, index);
        })}
        onRemoveAttachment={removeAttachment}
        onRevealAttachment={onRevealAttachment}
        uploads={sendAfterUploads.waiting ? fileUploads.map((upload) => ({
          ...upload,
          cancel: () => {
            sendAfterUploads.cancel("edited");
            upload.cancel();
          },
        })) : fileUploads}
      />
      <ComposerVoiceTiles configOptions={configOptions} onRemove={removeAttachment} voice={voice} />
      <ComposerEditor
        activeDescendant={activeCompletionId}
        ariaLabel="Message"
        commandCatalog={commandCatalog}
        controls={completionListboxId}
        disabled={disabled || voice.recording}
        onInputText={(value, cursor) => {
          composerHistory.edited(value, cursor);
          syncDraft(value);
          onChange(value);
          updateCompletionPickers(value, cursor);
        }}
        onPointerDown={() => {
          setOpenMenu(undefined);
          setSlashPicker(undefined);
          setFileMentionToken(undefined);
        }}
        onPaste={(event) => {
          sendAfterUploads.cancel("edited");
          if (disabled) return;
          const images = pastedImageFiles(event.clipboardData);
          if (images.length > 0) {
            event.preventDefault();
            if (!imageAttachmentsAllowed) {
              onUnsupportedImageAttachment?.("This Agent does not accept images.");
              return;
            }
            if (!fileBrowser?.attachImage) {
              onUnsupportedImageAttachment?.("Images can be attached after the Task is open.");
              return;
            }
            if (imagesUpload && fileDropHandlerRef.current) {
              fileDropHandlerRef.current(images.map((file) => ({ file, kind: "image" })));
              return;
            }
            const draft = { prompt: draftRef.current, context: attachments };
            void attachInlineImages(images, (image) => fileBrowser.attachImage(image, draft)).catch((error: unknown) => {
              onUnsupportedImageAttachment?.(composerErrorMessage(error, "Unable to attach image."));
            });
            return;
          }
        }}
        onKeyDown={(event) => {
          if (filePicker) {
            if (event.key === "ArrowDown" && filePicker.paths.length > 0) {
              event.preventDefault();
              setFilePicker((current) => current ? {
                ...current,
                activeIndex: (current.activeIndex + 1) % current.paths.length,
              } : current);
              return;
            }
            if (event.key === "ArrowUp" && filePicker.paths.length > 0) {
              event.preventDefault();
              setFilePicker((current) => current ? {
                ...current,
                activeIndex: (current.activeIndex - 1 + current.paths.length) % current.paths.length,
              } : current);
              return;
            }
            if ((event.key === "Tab" || event.key === "Enter") && filePicker.paths.length > 0) {
              event.preventDefault();
              selectFileMention(filePicker.paths[filePicker.activeIndex]);
              return;
            }
            if (event.key === "Escape") {
              setFileMentionToken(undefined);
              return;
            }
          }
          if (slashPicker) {
            if (event.key === "ArrowDown") {
              event.preventDefault();
              setSlashPicker((current) => current ? {
                ...current,
                activeIndex: (current.activeIndex + 1) % current.results.length,
              } : current);
              return;
            }
            if (event.key === "ArrowUp") {
              event.preventDefault();
              setSlashPicker((current) => current ? {
                ...current,
                activeIndex: (current.activeIndex - 1 + current.results.length) % current.results.length,
              } : current);
              return;
            }
            if (event.key === "Tab" || event.key === "Enter") {
              event.preventDefault();
              selectSlashCommand(slashPicker.results[slashPicker.activeIndex]);
              return;
            }
            if (event.key === "Escape") {
              setSlashPicker(undefined);
              return;
            }
          }
          if (
            (event.key === "ArrowUp" || event.key === "ArrowDown")
            && !event.altKey
            && !event.ctrlKey
            && !event.metaKey
            && !event.shiftKey
            && !event.nativeEvent.isComposing
          ) {
            const selectionState = editorRef.current?.selectionState();
            const next = selectionState
              ? composerHistory.navigate(
                  event.key === "ArrowUp" ? "older" : "newer",
                  draftRef.current,
                  selectionState,
                )
              : undefined;
            if (next) {
              event.preventDefault();
              syncDraft(next.text, { renderEditor: true });
              onChange(next.text);
              queueEditorSelection(next.caret);
              return;
            }
          }
          const mobileComposerBehavior = usesMobileComposerBehavior();
          if (
            !mobileComposerBehavior
            && onAddToQueue
            && canAddToQueue
            && shouldQueueComposerKey(event)
          ) {
            event.preventDefault();
            onAddToQueue();
            return;
          }
          if (
            !mobileComposerBehavior
            && shouldSubmitComposerKey(event, submitShortcut)
            && (canSubmit || canSendAfterUploads)
          ) {
            event.preventDefault();
            requestSend();
            return;
          }
          if (shouldInsertComposerNewline(event, submitShortcut)) {
            event.preventDefault();
            insertEditorText("\n");
            return;
          }
          if (event.key === "Enter") {
            event.preventDefault();
            insertEditorText("\n");
          }
        }}
        placeholder={availability.placeholder}
        ref={editorRef}
        renderRevision={editorRenderRevision}
        value={editorText}
      />
      {slashPicker ? (
        <SlashCommandPicker
          activeIndex={slashPicker.activeIndex}
          anchorRef={composerRef}
          commands={slashPicker.results}
          id={`${completionId}-commands`}
          onSelect={selectSlashCommand}
        />
      ) : null}
      {filePicker ? (
        <FileMentionPicker
          anchorRef={composerRef}
          id={`${completionId}-files`}
          onSelect={selectFileMention}
          state={filePicker}
        />
      ) : null}
      <ComposerPreferencesStatus
        preferences={configOptions?.preferences}
        onResolve={onResolveConfigPreferences}
      />
      <div className="composer-footer">
        {onRequestOptions ? <button type="button" className="composer-pill" onClick={onRequestOptions}>Options</button> : null}
        {sendAfterUploads.waiting && preparationKey ? <span role="status">Sends when ready</span> : null}
        <ComposerControls
          agentLocked={agentLocked}
          agents={agents}
          configLocked={configLocked || optimisticConfigChange !== undefined}
          configChangeLabel={configChangeLabel}
          optionError={optionError}
          configOptions={presentedConfigOptions}
          configLoadingLabel={configLoadingLabel}
          disabled={disabled}
          fileBrowser={fileBrowser}
          fileDropHandlerRef={fileDropHandlerRef}
          attachmentCount={attachments.filter((attachment) => attachment.kind !== "image").length}
          imageAttachmentsAllowed={imageAttachmentsAllowed}
          onFileUploadsChange={setFileUploads}
          attachInlineImages={attachInlineImages}
          onUnsupportedImageAttachment={onUnsupportedImageAttachment}
          onSelectAgent={onSelectAgent}
          onSelectConfigOption={selectConfigOption}
          onRetryConfigOptions={onRetryConfigOptions}
          onSelectIsolation={onSelectIsolation}
          openMenu={openMenu}
          setOpenMenu={setOpenMenu}
          selectAndClose={selectAndClose}
          selection={selection}
          toggleMenu={toggleMenu}
          showAgentSelector={showAgentSelector}
          showIsolationSelector={showIsolationSelector}
        />
        {error ? (
          <span aria-live="assertive" className="composer-footer-status error" role="alert">
            <CircleAlert aria-hidden="true" size={13} />
            {error}
            {onRetryError ? <button onClick={onRetryError} type="button">Retry</button> : null}
            {onDismissError ? (
              <button aria-label="Dismiss error" onClick={onDismissError} type="button">
                <X aria-hidden="true" size={13} />
              </button>
            ) : null}
          </span>
        ) : blockedStatus?.placement === "footer" ? (
          <span
            aria-live="polite"
            className="composer-footer-status"
            data-delayed={blockedStatus.delayed || undefined}
            role="status"
          >
            {blockedStatus.label !== "Disconnected" ? <LoaderCircle aria-hidden="true" size={13} /> : null}
            <strong>{blockedStatus.label}</strong>
            {blockedStatus.secondary ? <small>{blockedStatus.secondary}</small> : null}
          </span>
        ) : null}
        <div className="composer-actions">
          <ComposerContextUsageControl />
          {blockedStatus?.placement === "action" ? (
            <span aria-live="polite" className="composer-action-status" role="status">
              <LoaderCircle aria-hidden="true" size={13} /> {blockedStatus.label}
            </span>
          ) : null}
          <ComposerSendRow
            beforeSend={<ComposerVoiceMic voice={voice} />}
            cancelLabel={cancelLabel}
            canQueue={canAddToQueue}
            hasDraft={hasDraftContent}
            onAddToQueue={onAddToQueue}
            onCancel={onCancel}
            onCancelWaiting={() => sendAfterUploads.cancel("cancelled")}
            onSchedule={onSchedule}
            onSend={requestSend}
            phone={phone}
            sendable={sendable}
            sendLabel={availability.submitActionLabel}
            sendingLabel={availability.submitPendingLabel ?? "Sending"}
            submitting={availability.submitting}
            preparing={Boolean(preparationKey)}
            waiting={sendAfterUploads.waiting}
          />
        </div>
      </div>
      <ComposerVoiceStrip voice={voice} />
    </section>
  );
}

function slowConfigChangeLabel(agentLabel: string, optionLabel: string, stage: number) {
  if (stage === 0) return `Asking ${agentLabel} to change ${optionLabel}…`;
  if (stage === 1) return `${agentLabel} is taking its time with ${optionLabel}…`;
  if (stage === 2) return `Still waiting on ${agentLabel}. We did pass the message along…`;
  return `${agentLabel} hasn’t changed ${optionLabel} yet. Suspicious…`;
}

function configValueEquals(left: ConfigOptionCurrentValue, right: ConfigOptionCurrentValue) {
  return left.type === right.type && left.value === right.value;
}

const CONFIG_CHANGE_STATUS_STAGES = [
  { afterMs: 2_000 },
  { afterMs: 5_000 },
  { afterMs: 10_000 },
  { afterMs: 15_000 },
] as const;
