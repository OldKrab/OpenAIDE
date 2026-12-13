/**
 * In-memory copy of stored Chat media this Frontend has shown, bounded by the base64 text it
 * holds and evicting the least recently shown entry first.
 *
 * Stored Chat media ids are content hashes, so an id never names different bytes: an entry is
 * never stale and never revalidated, and one entry serves every Task and view that shows the
 * same media. The cache only bounds memory and shares requests; App Server stays the owner
 * of the media and of access to them.
 */
export type TaskMediaCache<T extends { data: string }> = {
  /** The cached entry, marking it as the most recently shown. */
  get(key: string): T | undefined;
  /**
   * Returns the entry from memory, or from `fetch`. Every view of the same Task media that
   * asks while a request is in flight shares that request. A failure is not cached, so the
   * next call (a Retry) requests again.
   */
  load(taskId: string, key: string, fetch: () => Promise<T>): Promise<T>;
  /** Forgets every cached entry; in-flight requests still settle for their callers. */
  clear(): void;
  /** Base64 characters held, the quantity the bound applies to. */
  heldBytes(): number;
};

export function createTaskMediaCache<T extends { data: string }>(maxBytes: number): TaskMediaCache<T> {
  // Map iteration follows insertion order; re-inserting on every read makes the first key
  // the least recently shown, which is the one evicted first.
  const entries = new Map<string, T>();
  // In-flight requests are keyed by Task as well as media: access is checked per Task, so a
  // failure in one Task must not fail the same media shown in another.
  const inFlight = new Map<string, Promise<T>>();
  let held = 0;

  const remember = (key: string, entry: T) => {
    const previous = entries.get(key);
    if (previous !== undefined) {
      entries.delete(key);
      held -= previous.data.length;
    }
    // An entry larger than the whole bound is shown but not retained.
    if (entry.data.length > maxBytes) return;
    entries.set(key, entry);
    held += entry.data.length;
    for (const [oldestKey, oldest] of entries) {
      if (held <= maxBytes) break;
      entries.delete(oldestKey);
      held -= oldest.data.length;
    }
  };

  const get = (key: string) => {
    const entry = entries.get(key);
    if (entry === undefined) return undefined;
    entries.delete(key);
    entries.set(key, entry);
    return entry;
  };

  return {
    get,
    load(taskId, key, fetch) {
      const cached = get(key);
      if (cached !== undefined) return Promise.resolve(cached);
      const requestKey = `${taskId}\u0000${key}`;
      const pending = inFlight.get(requestKey);
      if (pending) return pending;
      const request = Promise.resolve()
        .then(fetch)
        .then(
          (entry) => {
            inFlight.delete(requestKey);
            remember(key, entry);
            return entry;
          },
          (error: unknown) => {
            inFlight.delete(requestKey);
            throw error;
          },
        );
      inFlight.set(requestKey, request);
      return request;
    },
    clear() {
      entries.clear();
      held = 0;
    },
    heldBytes: () => held,
  };
}
