import { Pause, Play } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { formatVoiceTime, voiceBars } from "../services/voiceAudio";

/** Keys the waveform slider handles, with the step each takes in milliseconds. */
const SEEK_STEPS: Record<string, number> = {
  ArrowLeft: -1000,
  ArrowDown: -1000,
  ArrowRight: 1000,
  ArrowUp: 1000,
  PageDown: -5000,
  PageUp: 5000,
};

/**
 * The fraction a key moves the slider to, or nothing for a key the slider leaves alone.
 * Exported for tests; Home and End jump to the ends.
 */
export function voiceSeekTarget(key: string, progress: number, durationMs: number) {
  if (key === "Home") return 0;
  if (key === "End") return 1;
  const step = SEEK_STEPS[key];
  if (step === undefined) return undefined;
  return durationMs > 0 ? progress + step / durationMs : progress;
}

/**
 * The waveform doubles as the seek slider. A mouse or pen seeks on press and scrubs while held.
 * A touch seeks on a tap or once the finger moves sideways, so a vertical swipe scrolls the
 * Chat and leaves the position alone (`touch-action: pan-y`). Arrow keys step a second and
 * Page keys five; handled keys stop here, so the Composer and Chat shortcuts never see them.
 */
export function VoiceWaveform({ count, disabled = false, durationMs, onSeek, peaks, progress }: {
  count: number;
  disabled?: boolean;
  durationMs: number;
  onSeek: (fraction: number) => void;
  peaks: readonly number[];
  progress: number;
}) {
  const heights = voiceBars(peaks, count);
  const [scrubbing, setScrubbing] = useState(false);
  /** The pointer that is scrubbing; touch has implicit capture, so capture alone can't tell. */
  const scrubber = useRef<number | undefined>(undefined);
  const touchStart = useRef<{ id: number; x: number; y: number } | undefined>(undefined);
  const fractionAt = (event: PointerEvent<HTMLElement>) => {
    const box = event.currentTarget.getBoundingClientRect();
    return box.width > 0 ? (event.clientX - box.left) / box.width : 0;
  };
  const beginScrub = (event: PointerEvent<HTMLElement>) => {
    event.currentTarget.setPointerCapture?.(event.pointerId);
    scrubber.current = event.pointerId;
    setScrubbing(true);
    onSeek(fractionAt(event));
  };
  const endScrub = () => {
    scrubber.current = undefined;
    touchStart.current = undefined;
    setScrubbing(false);
  };
  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (disabled) return;
    const target = voiceSeekTarget(event.key, progress, durationMs);
    if (target === undefined) return;
    onSeek(target);
    event.preventDefault();
    event.stopPropagation();
  };
  return (
    <span
      aria-disabled={disabled || undefined}
      aria-label="Position in voice message"
      aria-valuemax={Math.round(durationMs / 1000)}
      aria-valuemin={0}
      aria-valuenow={Math.round((progress * durationMs) / 1000)}
      aria-valuetext={`${formatVoiceTime(progress * durationMs)} of ${formatVoiceTime(durationMs)}`}
      className="voice-waveform"
      data-scrubbing={scrubbing || undefined}
      onKeyDown={onKeyDown}
      onPointerCancel={endScrub}
      onPointerDown={(event) => {
        if (disabled || event.button !== 0) return;
        if (event.pointerType === "touch") touchStart.current = { id: event.pointerId, x: event.clientX, y: event.clientY };
        else beginScrub(event);
      }}
      onPointerMove={(event) => {
        if (scrubber.current === event.pointerId) {
          onSeek(fractionAt(event));
          return;
        }
        const touch = touchStart.current;
        if (touch?.id !== event.pointerId) return;
        const dx = Math.abs(event.clientX - touch.x);
        const dy = Math.abs(event.clientY - touch.y);
        if (dx > 6 && dx > dy) beginScrub(event);
      }}
      onPointerUp={(event) => {
        // A touch that never scrubbed seeks only as a tap; a swipe that did not scroll is not a tap.
        const touch = touchStart.current;
        const tapped = scrubber.current !== event.pointerId && touch?.id === event.pointerId
          && Math.hypot(event.clientX - touch.x, event.clientY - touch.y) <= 6;
        if (tapped) onSeek(fractionAt(event));
        endScrub();
      }}
      role="slider"
      tabIndex={disabled ? -1 : 0}
    >
      {heights.map((height, index) => (
        <span
          aria-hidden="true"
          data-played={index / count < progress || undefined}
          key={index}
          style={{ height: `${Math.round(18 + height * 82)}%` }}
        />
      ))}
    </span>
  );
}

/** The one voice message playing; starting another pauses it, as a messenger does. */
let playingAudio: HTMLAudioElement | undefined;

/**
 * Plays one voice message and seeks within it; the Composer's tile and Chat's bubble share it.
 * The position lives here: a seek sets it and the audio's clock advances it. `durationMs` is
 * the recorder's or the decoder's, since a recorded WebM often reports no duration of its own.
 */
export function VoicePlayer({ count, disabled = false, durationMs, peaks, url }: {
  count: number;
  disabled?: boolean;
  durationMs?: number;
  peaks: readonly number[];
  url?: string;
}) {
  const [playing, setPlaying] = useState(false);
  const [progress, setProgress] = useState(0);
  const [mediaDurationMs, setMediaDurationMs] = useState<number>();
  const audioRef = useRef<HTMLAudioElement>(null);
  const progressRef = useRef(0);
  const length = durationMs && durationMs > 0 ? durationMs : mediaDurationMs ?? 0;
  const playable = Boolean(url) && !disabled;
  const seek = useCallback((fraction: number) => {
    const next = Math.min(Math.max(Number.isFinite(fraction) ? fraction : 0, 0), 1);
    progressRef.current = next;
    setProgress(next);
    const audio = audioRef.current;
    if (audio && length > 0) audio.currentTime = (next * length) / 1000;
  }, [length]);
  useEffect(() => {
    if (!playing || length <= 0) return undefined;
    let frame = 0;
    const tick = () => {
      const audio = audioRef.current;
      if (!audio) return;
      const next = Math.min((audio.currentTime * 1000) / length, 1);
      progressRef.current = next;
      setProgress(next);
      frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [length, playing]);
  useEffect(() => () => {
    const audio = audioRef.current;
    if (audio && playingAudio === audio) playingAudio = undefined;
  }, []);
  const toggle = () => {
    const audio = audioRef.current;
    if (!audio) return;
    if (playing) {
      audio.pause();
      return;
    }
    // Play from the end starts over.
    if (progressRef.current >= 1) seek(0);
    if (playingAudio && playingAudio !== audio) playingAudio.pause();
    playingAudio = audio;
    void audio.play().catch(() => setPlaying(false));
  };
  return (
    <span className="voice-player" data-playing={playing || undefined}>
      <button
        aria-label={playing ? "Pause voice message" : "Play voice message"}
        className="voice-play"
        disabled={!playable}
        onClick={toggle}
        type="button"
      >
        {playing ? <Pause fill="currentColor" size={13} strokeWidth={0} /> : <Play fill="currentColor" size={13} strokeWidth={0} />}
      </button>
      <VoiceWaveform count={count} disabled={!playable} durationMs={length} onSeek={seek} peaks={peaks} progress={progress} />
      <span className="voice-time">{formatVoiceTime(progress > 0 ? progress * length : length)}</span>
      {url ? (
        <audio
          onEnded={() => {
            setPlaying(false);
            seek(0);
          }}
          onLoadedMetadata={(event) => {
            const seconds = event.currentTarget.duration;
            if (Number.isFinite(seconds) && seconds > 0) setMediaDurationMs(seconds * 1000);
          }}
          onPause={() => setPlaying(false)}
          onPlay={() => setPlaying(true)}
          preload="metadata"
          ref={audioRef}
          src={url}
        />
      ) : null}
    </span>
  );
}
