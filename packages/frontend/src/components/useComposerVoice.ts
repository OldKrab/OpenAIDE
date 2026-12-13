import { useEffect, useRef, useState, type RefObject } from "react";
import type { ComposerAttachment } from "../state/composerOptions";
import { voiceDraftPayload, type VoiceRecordingSummary } from "../state/voiceMessages";
import { reportUnsentInput } from "../services/unsentInput";
import {
  browserVoiceRecorderPlatform,
  voiceCaptureSupported,
  voiceRecordingFailureMessage,
  VoiceRecorder,
  type VoiceRecorderPlatform,
  type VoiceRecording,
} from "../services/voiceRecorder";
import type { TaskFileBrowserCallbacks } from "./appControllerCallbackTypes";
import { composerErrorMessage } from "./composerDraftPolicy";

/** One voice message tile: an uploaded draft row, or a recording still uploading or failed. */
export type ComposerVoiceTile = {
  id: string;
  url?: string;
  durationMs: number;
  peaks: number[];
  upload?: { state: "uploading" | "error"; loaded: number; total: number; retry?: () => void };
};

/** What the Composer's voice parts render and how they hold Send. */
export type ComposerVoice = {
  /** The mic is offered: the Task hears voice, the shell uploads, and the page can record. */
  available: boolean;
  /** The selected model cannot hear voice, so a voice message blocks Send. */
  blocked: boolean;
  /** A new recording can start now. */
  canRecord: boolean;
  /** The live recording, from asking for the microphone until its bytes are handed over. */
  recorder?: VoiceRecorder;
  recording: boolean;
  tiles: ComposerVoiceTile[];
  uploadsInFlight: number;
  failedUploadIds: string[];
  /** Send must wait: a recording is open, or a voice message the model cannot hear is attached. */
  holdsSend: boolean;
  start(): void;
  /** Stops and keeps the recording as a tile. */
  stop(): void;
  cancel(): void;
  /** Drops a recording that has not reached the draft; false for a draft row. */
  discard(id: string): boolean;
};

type LocalClip = {
  id: string;
  ownerKey?: string;
  url?: string;
  file: File;
  durationMs: number;
  peaks: number[];
  state: "uploading" | "error";
  loaded: number;
  total: number;
  error?: string;
};

type AttachFiles = NonNullable<TaskFileBrowserCallbacks["attachFiles"]>;

const MAX_DRAFT_FILES = 20;
let clipSequence = 0;

/**
 * Owns voice input of one Composer: the recording, the recordings uploading through the
 * upload route (kind `audio`, ADR-0090), and the tiles of both. An uploaded recording becomes
 * an ordinary draft row whose `local_id` is the tile's id, so the tile keeps its player.
 * Recordings belong to the Task they were made in; a Task switch cancels a live recording and
 * an unmount also aborts the uploads, so the microphone is never left open.
 */
export function useComposerVoice({
  allowed,
  attachments,
  composerRef,
  disabled,
  fileBrowser,
  onError,
  platform: injectedPlatform,
}: {
  /** The Task's `input_capabilities.audio`; unknown while a New Task is being prepared. */
  allowed?: boolean;
  attachments: ComposerAttachment[];
  composerRef: RefObject<HTMLElement | null>;
  disabled: boolean;
  fileBrowser?: TaskFileBrowserCallbacks;
  onError?: (message: string) => void;
  platform?: VoiceRecorderPlatform;
}): ComposerVoice {
  const [recorder, setRecorder] = useState<VoiceRecorder>();
  const [, setRevision] = useState(0);
  const [clips, setClips] = useState<LocalClip[]>([]);
  const recorderRef = useRef<VoiceRecorder | undefined>(undefined);
  const uploads = useRef(new Map<string, { controller: AbortController; attach: AttachFiles }>());
  const clipsRef = useRef(clips);
  clipsRef.current = clips;
  const ownerKey = fileBrowser?.ownerKey;
  const uploadShell = fileBrowser?.attachmentMode === "webUpload" && Boolean(fileBrowser.attachFiles);
  const available = allowed === true && uploadShell && (injectedPlatform !== undefined || voiceCaptureSupported());

  const updateClip = (id: string, change: Partial<LocalClip>) => {
    setClips((current) => current.map((clip) => clip.id === id ? { ...clip, ...change } : clip));
  };
  const dropClip = (id: string, revoke: boolean) => {
    const clip = clipsRef.current.find((candidate) => candidate.id === id);
    if (revoke && clip?.url) URL.revokeObjectURL?.(clip.url);
    setClips((current) => current.filter((candidate) => candidate.id !== id));
  };
  const upload = (clip: LocalClip, attach: AttachFiles) => {
    const controller = new AbortController();
    uploads.current.set(clip.id, { controller, attach });
    updateClip(clip.id, { state: "uploading", loaded: 0, total: clip.file.size, error: undefined });
    const voice: VoiceRecordingSummary = { localId: clip.id, url: clip.url, durationMs: clip.durationMs, peaks: clip.peaks };
    void attach([clip.file], {
      kind: "audio",
      maxFiles: 1,
      signal: controller.signal,
      voice,
      onProgress: ({ loaded, total }) => updateClip(clip.id, { loaded, total }),
    }).then(
      // The draft row now carries the recording and its object URL.
      () => dropClip(clip.id, false),
      (error: unknown) => {
        if (controller.signal.aborted) return;
        updateClip(clip.id, { state: "error", error: composerErrorMessage(error, "Unable to upload voice message.") });
      },
    ).finally(() => {
      if (uploads.current.get(clip.id)?.controller === controller) uploads.current.delete(clip.id);
    });
  };
  const keep = (recording: VoiceRecording, owner: TaskFileBrowserCallbacks | undefined) => {
    const attach = owner?.attachFiles;
    if (!attach) return;
    clipSequence += 1;
    const id = `voice-${Date.now().toString(36)}-${clipSequence}`;
    const file = new File([recording.blob], `voice-message.${fileExtension(recording.mimeType)}`, { type: recording.mimeType });
    const clip: LocalClip = {
      id,
      ownerKey: owner?.ownerKey,
      url: typeof URL.createObjectURL === "function" ? URL.createObjectURL(recording.blob) : undefined,
      file,
      durationMs: recording.durationMs,
      peaks: recording.peaks,
      state: "uploading",
      loaded: 0,
      total: file.size,
    };
    setClips((current) => [...current, clip]);
    upload(clip, attach);
  };
  const settle = (ended: VoiceRecorder) => {
    if (recorderRef.current !== ended) return;
    recorderRef.current = undefined;
    setRecorder(undefined);
  };

  const start = () => {
    if (recorderRef.current || !available || disabled) return;
    const platform = injectedPlatform ?? browserVoiceRecorderPlatform();
    if (!platform) return;
    const owner = fileBrowser;
    const next: VoiceRecorder = new VoiceRecorder(platform, {
      log: (event, fields) => owner?.recordComposerEvent?.(event, fields),
      onChange: () => setRevision((revision) => revision + 1),
      onAutoFinish: (recording) => {
        settle(next);
        keep(recording, owner);
      },
      onFailed: (failure) => {
        settle(next);
        onError?.(voiceRecordingFailureMessage(failure));
      },
    });
    recorderRef.current = next;
    setRecorder(next);
    void next.start();
  };
  const stop = () => {
    const current = recorderRef.current;
    if (!current) return;
    const owner = fileBrowser;
    void current.finish().then((recording) => {
      settle(current);
      if (recording) keep(recording, owner);
    });
  };
  const cancel = () => {
    const current = recorderRef.current;
    if (!current) return;
    current.cancel("user");
    settle(current);
  };
  const discard = (id: string) => {
    if (!clipsRef.current.some((clip) => clip.id === id)) return false;
    uploads.current.get(id)?.controller.abort();
    uploads.current.delete(id);
    dropClip(id, true);
    return true;
  };
  const retry = (id: string) => {
    const clip = clipsRef.current.find((candidate) => candidate.id === id);
    const attach = uploads.current.get(id)?.attach ?? fileBrowser?.attachFiles;
    if (clip && attach) upload(clip, attach);
  };

  // A Task switch keeps the Composer mounted; the recording was the other Task's.
  const ownerRef = useRef(ownerKey);
  useEffect(() => {
    if (ownerRef.current === ownerKey) return;
    ownerRef.current = ownerKey;
    const current = recorderRef.current;
    if (!current) return;
    current.cancel("task_switch");
    settle(current);
  }, [ownerKey]);
  useEffect(() => () => {
    recorderRef.current?.cancel("unmount");
    recorderRef.current = undefined;
    for (const { controller } of uploads.current.values()) controller.abort();
    uploads.current.clear();
    for (const clip of clipsRef.current) if (clip.url) URL.revokeObjectURL?.(clip.url);
  }, []);

  // Enter keeps the recording and Escape discards it, wherever focus is in this Composer.
  const actions = useRef({ stop, cancel });
  actions.current = { stop, cancel };
  useEffect(() => {
    if (!recorder) return undefined;
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || (event.key !== "Enter" && event.key !== "Escape")) return;
      const root = composerRef.current;
      const target = event.target;
      const outside = root && target instanceof Node && target !== document.body && target !== document.documentElement
        && !root.contains(target);
      if (outside) return;
      event.preventDefault();
      event.stopPropagation();
      if (event.key === "Escape") actions.current.cancel();
      else actions.current.stop();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [composerRef, recorder]);

  const ownClips = clips.filter((clip) => clip.ownerKey === ownerKey);
  const active = Boolean(recorder) || ownClips.some((clip) => clip.state === "uploading");
  useEffect(() => active ? reportUnsentInput(() => true) : undefined, [active]);

  const draftIds = new Set<string>();
  const tiles: ComposerVoiceTile[] = [];
  for (const attachment of attachments) {
    if (attachment.kind !== "audio") continue;
    const recorded = voiceDraftPayload(attachment);
    draftIds.add(attachment.local_id);
    tiles.push({ id: attachment.local_id, url: attachment.preview_url, durationMs: recorded?.durationMs ?? 0, peaks: recorded?.peaks ?? [] });
  }
  for (const clip of ownClips) {
    if (draftIds.has(clip.id)) continue;
    tiles.push({
      id: clip.id,
      url: clip.url,
      durationMs: clip.durationMs,
      peaks: clip.peaks,
      upload: { state: clip.state, loaded: clip.loaded, total: clip.total, retry: clip.state === "error" ? () => retry(clip.id) : undefined },
    });
  }
  const pendingClips = ownClips.filter((clip) => !draftIds.has(clip.id));
  const draftFiles = attachments.filter((attachment) => attachment.kind !== "image").length + pendingClips.length;
  const blocked = allowed === false;
  return {
    available,
    blocked,
    canRecord: available && !disabled && draftFiles < MAX_DRAFT_FILES,
    recorder,
    recording: recorder !== undefined,
    tiles,
    uploadsInFlight: pendingClips.filter((clip) => clip.state === "uploading").length,
    failedUploadIds: pendingClips.filter((clip) => clip.state === "error").map((clip) => clip.id),
    holdsSend: recorder !== undefined || (blocked && tiles.length > 0),
    start,
    stop,
    cancel,
    discard,
  };
}

function fileExtension(mimeType: string) {
  const subtype = mimeType.split(";")[0]?.split("/")[1]?.trim().toLowerCase();
  if (subtype === "mp4" || subtype === "x-m4a" || subtype === "aac") return "m4a";
  if (subtype === "ogg" || subtype === "webm" || subtype === "wav" || subtype === "mpeg") return subtype === "mpeg" ? "mp3" : subtype;
  return "webm";
}
