/**
 * Presentation helpers shared by the Composer's voice tile and Chat's voice player: one
 * loudness scale for the recorder's live level and for a decoded recording, so a voice
 * message has the same waveform before and after it is sent.
 */

/** A waveform keeps one loudness value per this many milliseconds of audio. */
export const VOICE_PEAK_INTERVAL_MS = 100;

/**
 * Loudness from 0 to 1 on a decibel scale: -55 dB is silence and -10 dB fills the bar. A linear
 * scale left a phone's speech at a few percent, so the meter looked dead.
 */
export function voiceLoudness(rms: number) {
  const decibels = 20 * Math.log10(Math.max(rms, 1e-5));
  return Math.min(1, Math.max(0, (decibels + 55) / 45));
}

/** One loudness value per {@link VOICE_PEAK_INTERVAL_MS} of a decoded channel. */
export function voicePeaksFromSamples(samples: Float32Array, sampleRate: number) {
  const window = Math.max(1, Math.round((sampleRate * VOICE_PEAK_INTERVAL_MS) / 1000));
  const peaks: number[] = [];
  for (let start = 0; start < samples.length; start += window) {
    const end = Math.min(samples.length, start + window);
    let sum = 0;
    for (let index = start; index < end; index += 1) sum += samples[index] * samples[index];
    peaks.push(voiceLoudness(Math.sqrt(sum / (end - start))));
  }
  return peaks;
}

/** Spreads per-interval loudness over a fixed number of bars, taking the loudest in each. */
export function voiceBars(peaks: readonly number[], count: number) {
  if (peaks.length === 0) return Array.from({ length: count }, () => 0.1);
  return Array.from({ length: count }, (_, index) => {
    const from = Math.floor((index * peaks.length) / count);
    const to = Math.max(from + 1, Math.floor(((index + 1) * peaks.length) / count));
    return Math.max(0.08, ...peaks.slice(from, to));
  });
}

/** `m:ss`, the way a voice message shows its length and position. */
export function formatVoiceTime(ms: number) {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

export function base64Bytes(data: string): ArrayBuffer {
  const binary = atob(data);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
  return bytes.buffer;
}

export type DecodedVoiceAudio = { durationMs: number; peaks: number[] };

type DecodingContext = Pick<BaseAudioContext, "decodeAudioData">;

/**
 * The browser's decoder, or nothing where Web Audio is missing. An offline context decodes
 * without asking to play, so it is not held back by autoplay rules.
 */
export function browserVoiceDecoder(): (() => DecodingContext) | undefined {
  const scope = globalThis as typeof globalThis & { webkitOfflineAudioContext?: typeof OfflineAudioContext };
  const Offline = scope.OfflineAudioContext ?? scope.webkitOfflineAudioContext;
  if (typeof Offline === "function") return () => new Offline(1, 1, 44_100);
  if (typeof scope.AudioContext === "function") return () => new scope.AudioContext();
  return undefined;
}

/**
 * Decodes a recording once for its length and waveform. Rejects where the browser cannot
 * decode it; the caller then plays it without a waveform.
 */
export async function decodeVoiceAudio(
  data: string,
  createContext: (() => DecodingContext) | undefined = browserVoiceDecoder(),
): Promise<DecodedVoiceAudio> {
  if (!createContext) throw new VoiceDecodeUnavailableError();
  const context = createContext();
  try {
    const buffer = await context.decodeAudioData(base64Bytes(data));
    return {
      durationMs: buffer.duration * 1000,
      peaks: buffer.numberOfChannels > 0 ? voicePeaksFromSamples(buffer.getChannelData(0), buffer.sampleRate) : [],
    };
  } finally {
    const closable = context as Partial<Pick<AudioContext, "close">>;
    if (typeof closable.close === "function") void closable.close.call(context).catch(() => undefined);
  }
}

export class VoiceDecodeUnavailableError extends Error {
  override name = "VoiceDecodeUnavailableError";
}
