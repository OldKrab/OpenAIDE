import type { LoadedChatAudio } from "../intents/chatAudioIntents";
import { createTaskMediaCache, type TaskMediaCache } from "./taskMediaCache";

/**
 * In-memory copy of the voice messages this Frontend has shown (ADR-0090), keyed by audio id
 * (the SHA-256 of the stored bytes), each decoded once. See {@link TaskMediaCache}.
 */
export type ChatAudioCache = TaskMediaCache<LoadedChatAudio>;

/**
 * Bound on cached base64 text: about an hour of voice at the recorder's rate. JavaScript
 * strings may take up to two bytes per character, so the heap cost can reach twice this.
 */
export const CHAT_AUDIO_CACHE_MAX_BYTES = 24 * 1024 * 1024;

export function createChatAudioCache({ maxBytes = CHAT_AUDIO_CACHE_MAX_BYTES }: { maxBytes?: number } = {}): ChatAudioCache {
  return createTaskMediaCache<LoadedChatAudio>(maxBytes);
}

/** The Frontend's one cache, shared by every App Shell surface that shows a Chat. */
export const chatAudioCache = createChatAudioCache();
