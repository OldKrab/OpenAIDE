import type { TaskImageVariant } from "@openaide/app-server-client";
import type { LoadedChatImage } from "../intents/chatImageIntents";
import { createTaskMediaCache, type TaskMediaCache } from "./taskMediaCache";

/**
 * In-memory copy of the stored Chat images this Frontend has shown (ADR-0075), keyed by
 * image and variant (ADR-0084): a Chat row holds the preview, the full-size view the
 * original.
 *
 * An image id is the SHA-256 of its bytes, so an id never names different bytes: a cached
 * entry is never stale and is never revalidated, and one entry serves every Task and view
 * that shows the same image. The cache only bounds memory and shares requests; App Server
 * stays the owner of the images and of access to them.
 */
export type ChatImageCache = TaskMediaCache<LoadedChatImage>;

/**
 * Bound on cached base64 text: a few dozen screenshots at typical sizes. JavaScript strings
 * may take up to two bytes per character, so the heap cost can reach twice this figure.
 */
export const CHAT_IMAGE_CACHE_MAX_BYTES = 64 * 1024 * 1024;

/** The cache key of one copy of one stored image. */
export function chatImageCacheKey(imageId: string, variant: TaskImageVariant) {
  return `${imageId}:${variant}`;
}

export function createChatImageCache({ maxBytes = CHAT_IMAGE_CACHE_MAX_BYTES }: { maxBytes?: number } = {}): ChatImageCache {
  return createTaskMediaCache<LoadedChatImage>(maxBytes);
}

/** The Frontend's one cache, shared by every App Shell surface that shows a Chat. */
export const chatImageCache = createChatImageCache();
