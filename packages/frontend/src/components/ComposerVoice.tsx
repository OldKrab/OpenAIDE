import { CircleAlert, Mic, Square, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { ConfigOptionsCatalog } from "@openaide/app-shell-contracts";
import { formatVoiceTime } from "../services/voiceAudio";
import { selectedModelLabel } from "../state/configOptionState";
import { VOICE_RECORDING_MAX_MS, type VoiceRecorder } from "../services/voiceRecorder";
import { voiceBlockedMessage } from "./composerAvailability";
import type { ComposerVoice, ComposerVoiceTile } from "./useComposerVoice";
import { VoicePlayer } from "./VoicePlayer";
import {
  fade,
  growIn,
  releaseGapHost,
  rowGapOf,
  shrinkOut,
  useVoicePresence,
  useVoicePresenceList,
  widthIn,
  widthOut,
} from "./voiceMotion";

export { useComposerVoice } from "./useComposerVoice";

const LIVE_BARS = 48;

/**
 * The mic beside Send. It slides in when the selected model hears voice and out when it stops,
 * and turns into a red Stop while recording.
 */
export function ComposerVoiceMic({ voice }: { voice: ComposerVoice }) {
  const presence = useVoicePresence(voice.available || voice.recording ? true : undefined, { enter: widthIn, exit: widthOut });
  if (!presence.value) return null;
  const { recording } = voice;
  return (
    <button
      aria-label={recording ? "Stop recording" : "Record voice message"}
      aria-pressed={recording}
      className="composer-voice-mic"
      data-leaving={presence.leaving || undefined}
      data-recording={recording || undefined}
      disabled={presence.leaving || (!recording && !voice.canRecord)}
      onClick={recording ? voice.stop : voice.start}
      ref={presence.ref as (element: HTMLButtonElement | null) => void}
      title={recording ? "Stop recording (Enter)" : "Record voice message"}
      type="button"
    >
      <SwapIcon name={recording ? "stop" : "mic"}>
        {recording ? <Square fill="currentColor" size={11} strokeWidth={0} /> : <Mic size={16} />}
      </SwapIcon>
    </button>
  );
}

/**
 * One icon slot whose icon is swapped the way Send swaps its own: the old icon leaves small and
 * soft while the new one settles in (composer-icon-in/out), or only fades with reduced motion.
 */
function SwapIcon({ name, children }: { name: string; children: ReactNode }) {
  const [state, setState] = useState<{ name: string; now: ReactNode; was?: ReactNode; turn: number }>({ name, now: children, turn: 0 });
  if (state.name !== name) setState({ name, now: children, was: state.now, turn: state.turn + 1 });
  const current = state.name === name ? { ...state, now: children } : state;
  return (
    <span className="composer-voice-icon-slot">
      {current.was ? (
        <span
          aria-hidden="true"
          className="composer-voice-icon"
          data-leaving
          key={`was-${current.turn}`}
          onAnimationEnd={() => setState((value) => value.turn === current.turn ? { ...value, was: undefined } : value)}
        >
          {current.was}
        </span>
      ) : null}
      <span aria-hidden="true" className="composer-voice-icon" data-entering={current.turn > 0 || undefined} key={`now-${current.turn}`}>
        {current.now}
      </span>
    </span>
  );
}

/**
 * The live recording. It lies over the text field, which keeps its place, so starting and ending
 * a recording moves nothing. It follows the field each frame (a tile growing above pushes the
 * field down while the strip fades out) and redraws only itself, not the Composer.
 */
export function ComposerVoiceStrip({ voice }: { voice: ComposerVoice }) {
  const presence = useVoicePresence(voice.recorder, {
    enter: (element) => fade(element, 1, 160),
    exit: (element) => fade(element, 0, 120),
  });
  if (!presence.value) return null;
  return <RecordingStrip leaving={presence.leaving} onCancel={voice.cancel} presenceRef={presence.ref} recorder={presence.value} />;
}

function RecordingStrip({ leaving, onCancel, presenceRef, recorder }: {
  leaving: boolean;
  onCancel: () => void;
  presenceRef: (element: HTMLElement | null) => void;
  recorder: VoiceRecorder;
}) {
  const [, setFrame] = useState(0);
  const stripRef = useRef<HTMLDivElement | null>(null);
  const levels = useRef<number[]>(Array.from({ length: LIVE_BARS }, () => 0));
  const leavingRef = useRef(leaving);
  leavingRef.current = leaving;
  const follow = useCallback(() => {
    const strip = stripRef.current;
    const editor = strip?.closest(".composer")?.querySelector<HTMLElement>(":scope > .composer-editor");
    if (!strip || !editor) return;
    strip.style.top = `${editor.offsetTop}px`;
    strip.style.left = `${editor.offsetLeft}px`;
    strip.style.width = `${editor.offsetWidth}px`;
    strip.style.height = `${editor.offsetHeight}px`;
  }, []);
  useLayoutEffect(follow);
  useEffect(() => {
    let frame = 0;
    let last = 0;
    const tick = (now: number) => {
      follow();
      // About 14 level samples a second are enough for a meter and keep the redraws cheap.
      if (!leavingRef.current && recorder.phase === "recording" && now - last > 70) {
        levels.current = [...levels.current.slice(1), recorder.level()];
        last = now;
        setFrame((value) => value + 1);
      }
      frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [follow, recorder]);
  const setRef = useCallback((element: HTMLDivElement | null) => {
    stripRef.current = element;
    presenceRef(element);
  }, [presenceRef]);
  const starting = recorder.phase === "starting";
  const elapsed = recorder.elapsedMs();
  const remaining = VOICE_RECORDING_MAX_MS - elapsed;
  return (
    <div
      aria-label="Recording voice message"
      className="composer-voice-strip"
      data-leaving={leaving || undefined}
      data-starting={starting || undefined}
      ref={setRef}
      role="group"
    >
      <span aria-hidden="true" className="composer-voice-dot" />
      <span aria-live="polite" className="voice-time composer-voice-strip-time" role="timer">
        {starting ? "Starting…" : formatVoiceTime(elapsed)}
      </span>
      <span aria-hidden="true" className="composer-voice-live">
        {levels.current.map((level, index) => <span key={index} style={{ height: `${Math.round(12 + level * 88)}%` }} />)}
      </span>
      {!starting && remaining <= 60_000 ? (
        <span className="composer-voice-strip-note">Stops at {formatVoiceTime(VOICE_RECORDING_MAX_MS)}</span>
      ) : null}
      <button aria-label="Discard recording" className="composer-voice-strip-cancel" disabled={leaving} onClick={onCancel} title="Discard recording (Esc)" type="button">
        <X size={15} />
      </button>
    </div>
  );
}

/**
 * The draft's voice messages, above the text field. Each tile plays what was recorded and
 * grows in or shrinks out; while the selected model cannot hear voice, one notice under the
 * tiles says so and Send stays blocked (composerAttachmentReadiness).
 */
export function ComposerVoiceTiles({ configOptions, onRemove, voice }: {
  configOptions?: ConfigOptionsCatalog;
  onRemove: (id: string) => void;
  voice: ComposerVoice;
}) {
  const modelLabel = selectedModelLabel(configOptions);
  const gapHostRef = useRef<Element | null>(null);
  const { entries, exited } = useVoicePresenceList(voice.tiles, (tile) => tile.id);
  const blocked = voice.blocked && voice.tiles.length > 0;
  // The label is the model's when the notice appeared, so its exit does not name the next one.
  const notice = useVoicePresence(blocked ? voiceBlockedMessage(modelLabel) : undefined, {
    enter: (element) => growIn(element),
    exit: (element) => shrinkOut(element),
  });
  const empty = entries.length === 0 && !notice.value;
  // The last row's exit holds the next row pulled up by the grid gap. The pull is dropped in the
  // commit that removes this group, before paint: dropped any earlier, the gap shows for a frame.
  useLayoutEffect(() => {
    if (!empty || !gapHostRef.current) return;
    releaseGapHost(gapHostRef.current);
    gapHostRef.current = null;
  }, [empty]);
  if (empty) return null;
  const live = entries.filter((entry) => !entry.leaving).length;
  return (
    <div aria-label="Voice messages" className="composer-voice" role="group">
      {entries.map((entry) => (
        <VoiceTileRow
          blocked={voice.blocked}
          entering={entry.entering}
          // The grid gap above the voice rows comes and goes with the first and last tile.
          gapHost={(container) => {
            gapHostRef.current = container.nextElementSibling;
            return gapHostRef.current;
          }}
          key={entry.key}
          leaving={entry.leaving}
          lone={entries.length === 1 && live <= 1}
          onExited={() => exited(entry.key)}
          onRemove={() => onRemove(entry.key)}
          tile={entry.item}
        />
      ))}
      {notice.value ? (
        <div className="composer-voice-notice-row" ref={notice.ref as (element: HTMLDivElement | null) => void}>
          <span className="context-token-status error composer-voice-notice" role="status">
            <CircleAlert aria-hidden="true" size={11} />{notice.value}
          </span>
        </div>
      ) : null}
    </div>
  );
}

function VoiceTileRow({ blocked, entering, gapHost, leaving, lone, onExited, onRemove, tile }: {
  blocked: boolean;
  entering: boolean;
  /** The element below this group, which the first row pulls up by the gap while it grows. */
  gapHost: (container: HTMLElement) => Element | null;
  leaving: boolean;
  lone: boolean;
  onExited: () => void;
  onRemove: () => void;
  tile: ComposerVoiceTile;
}) {
  const rowRef = useRef<HTMLDivElement | null>(null);
  const onExitedRef = useRef(onExited);
  onExitedRef.current = onExited;
  useLayoutEffect(() => {
    const row = rowRef.current;
    if (!row || !entering) return;
    const container = row.parentElement;
    // The container's ref is not attached yet when the first row mounts; its DOM node is.
    if (lone && container) growIn(row, rowGapOf(container), gapHost(container));
    else growIn(row);
    // Only the mount enters; later renders of the row stay still.
  }, []);
  useLayoutEffect(() => {
    const row = rowRef.current;
    if (!leaving || !row) return undefined;
    const container = row.parentElement;
    const animation = lone && container ? shrinkOut(row, rowGapOf(container), gapHost(container)) : shrinkOut(row);
    if (!animation) {
      onExitedRef.current();
      return undefined;
    }
    animation.onfinish = () => onExitedRef.current();
    return () => animation.cancel();
  }, [leaving]);
  const upload = tile.upload;
  return (
    <div className="composer-voice-row" ref={rowRef}>
      <span
        className="composer-voice-tile"
        data-blocked={blocked || undefined}
        data-upload={upload?.state}
      >
        <VoicePlayer count={28} durationMs={tile.durationMs} peaks={tile.peaks} url={tile.url} />
        <button aria-label="Remove voice message" className="composer-voice-remove" disabled={leaving} onClick={onRemove} type="button">
          <X size={12} />
        </button>
        {upload?.state === "uploading" ? (
          <progress
            aria-label="Uploading voice message"
            className="composer-voice-progress"
            max={Math.max(upload.total, 1)}
            value={upload.loaded}
          />
        ) : null}
      </span>
      {upload?.state === "error" ? (
        <span aria-live="polite" className="context-token-status error composer-voice-upload-error" role="status">
          <CircleAlert aria-hidden="true" size={11} />Upload failed
          {upload.retry ? <button aria-label="Retry voice message upload" onClick={upload.retry} type="button">Retry</button> : null}
        </span>
      ) : null}
    </div>
  );
}
