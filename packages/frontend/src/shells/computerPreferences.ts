import type { ComputersCapability, ComputersSnapshot } from "../services/computers";

const prefix = "openaide.computer.";

/** Names belong to this browser profile or Desktop webview. Remember only the last
 * installed version, never an offer or the authority to update another computer. */
export function withComputerPreferences(source: ComputersCapability, host: Window): ComputersCapability {
  let previous: ComputersSnapshot | undefined;
  let decorated: ComputersSnapshot | undefined;
  const listeners = new Set<() => void>();
  const invalidate = () => {
    previous = undefined;
    listeners.forEach(listener => listener());
  };
  const changed = (event: StorageEvent) => {
    if (!event.key || event.key.startsWith(prefix)) invalidate();
  };
  const read = (id: string, field: string) => {
    try { return host.localStorage.getItem(prefix + field + "." + id) || undefined; }
    catch { return undefined; }
  };
  const write = (id: string, field: string, value: string) => {
    if (!source.snapshot()?.computers.some(computer => computer.id === id)) throw new Error("Unknown computer");
    const key = prefix + field + "." + id;
    if (value) host.localStorage.setItem(key, value);
    else host.localStorage.removeItem(key);
    invalidate();
  };
  return {
    ...source,
    snapshot() {
      const snapshot = source.snapshot();
      if (!snapshot) return undefined;
      if (previous !== snapshot) {
        previous = snapshot;
        decorated = { ...snapshot, computers: snapshot.computers.map(computer => ({
          ...computer, alias: read(computer.id, "alias"), lastVersion: read(computer.id, "version"),
        })) };
      }
      return decorated;
    },
    subscribe(listener) {
      if (!listeners.size) {
        previous = undefined;
        host.addEventListener("storage", changed);
      }
      listeners.add(listener);
      const unsubscribe = source.subscribe(listener);
      return () => {
        unsubscribe();
        listeners.delete(listener);
        if (!listeners.size) host.removeEventListener("storage", changed);
      };
    },
    async rename(id, name) { write(id, "alias", name.trim()); },
    async rememberVersion(id, version) { write(id, "version", version); },
    async forget(id) {
      await source.forget(id);
      try {
        host.localStorage.removeItem(prefix + "alias." + id);
        host.localStorage.removeItem(prefix + "version." + id);
      } catch { console.warn("computer_preferences_clear_failed error_kind=storage"); }
      invalidate();
    },
  };
}
