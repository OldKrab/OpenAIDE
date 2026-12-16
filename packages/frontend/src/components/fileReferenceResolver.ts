import { createContext, useContext, useEffect, useSyncExternalStore } from "react";
import { FILE_VIEWER_RESOLVE_REFERENCES, type AppServerSession, type FileReferenceMatch, type FileReferenceResolution, type TaskId } from "@openaide/app-server-client";
import { resolveFileReferences } from "../intents/projectFileIntents";

/** The App Server answers at most this many references per request. */
const BATCH_SIZE = 100;
/** A reference found to name nothing is asked again when its message is shown after this long. */
const MISSING_RECHECK_MS = 15_000;
/** After a failed request, references stay unlinked this long instead of asking again. */
const FAILURE_BACKOFF_MS = 60_000;
/** Chat is virtualized, so its rows mount over several commits; their references wait this long to share a request. */
const COALESCE_MS = 150;

/** What a reference names: one match opens directly, several open a chooser. */
export type FileReferenceMatches = { kind: "found"; matches: FileReferenceMatch[]; total: number };
/**
 * `unchecked` when no Task Workspace can answer, `pending` until App Server has, `none` when the
 * reference names nothing (or the last request failed).
 */
export type FileReferenceState = { kind: "unchecked" | "pending" | "none" } | FileReferenceMatches;

// Shared values, so a snapshot read twice without a change is the same object.
const UNCHECKED: FileReferenceState = { kind: "unchecked" };
const PENDING: FileReferenceState = { kind: "pending" };
const NONE: FileReferenceState = { kind: "none" };

type Resolve = (references: string[]) => Promise<FileReferenceResolution[]>;
type ScheduleDrain = (drain: () => void) => void;

/**
 * Remembers, for one Task on one connection, what the paths the Agent wrote name. References
 * requested close together go to the App Server in one request, only one request runs at a time,
 * and a backlog waits between requests. A reference that names something keeps that answer; one
 * that names nothing is asked again later, since the Agent may create the file after mentioning it.
 */
export class FileReferenceResolver {
  private readonly known = new Map<string, { found?: FileReferenceMatches; checkedAt: number }>();
  private readonly queued = new Set<string>();
  private readonly inFlight = new Set<string>();
  private readonly listeners = new Set<() => void>();
  private draining = false;
  private failedUntil = 0;

  constructor(
    private readonly resolve: Resolve,
    private readonly now: () => number = Date.now,
    private readonly schedule: ScheduleDrain = (drain) => { setTimeout(drain, COALESCE_MS); },
  ) {}

  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  state(reference: string): FileReferenceState {
    const known = this.known.get(reference);
    if (known) return known.found ?? NONE;
    return this.now() < this.failedUntil ? NONE : PENDING;
  }

  /** Asks about a reference unless its answer is still current. */
  request(reference: string) {
    const known = this.known.get(reference);
    if (known?.found || this.queued.has(reference) || this.inFlight.has(reference)) return;
    if (known && this.now() - known.checkedAt < MISSING_RECHECK_MS) return;
    if (this.now() < this.failedUntil) return;
    this.queued.add(reference);
    if (this.draining) return;
    this.draining = true;
    this.schedule(() => void this.drain());
  }

  /** Sends one request; what is queued after it waits a window, so it shares the next one. */
  private async drain() {
    const batch = [...this.queued].slice(0, BATCH_SIZE);
    batch.forEach((reference) => {
      this.queued.delete(reference);
      this.inFlight.add(reference);
    });
    let answers: Map<string, FileReferenceResolution> | undefined;
    try {
      answers = new Map((await this.resolve(batch)).map((answer) => [answer.reference, answer]));
    } catch {
      // The intent has logged the failure.
      this.failedUntil = this.now() + FAILURE_BACKOFF_MS;
      this.queued.clear();
    }
    const checkedAt = this.now();
    for (const reference of batch) {
      this.inFlight.delete(reference);
      if (!answers) continue;
      const answer = answers.get(reference);
      const found: FileReferenceMatches | undefined = answer && answer.matches.length > 0
        ? { kind: "found", matches: answer.matches, total: answer.total }
        : undefined;
      this.known.set(reference, { found, checkedAt });
    }
    this.listeners.forEach((listener) => listener());
    if (this.queued.size > 0) this.schedule(() => void this.drain());
    else this.draining = false;
  }
}

type ResolveConnection = Pick<AppServerSession, "request" | "supports">;

/** Outlives the views of a Task, which mount again on every return to it, and goes with the connection. */
const resolversByConnection = new WeakMap<ResolveConnection, Map<string, FileReferenceResolver>>();

/** The answers for one Task's workspace, shared by every view of it on this connection. */
export function fileReferenceResolverFor(connection: ResolveConnection, taskId: string) {
  if (connection.supports?.(FILE_VIEWER_RESOLVE_REFERENCES) === false) return null;
  let resolvers = resolversByConnection.get(connection);
  if (!resolvers) resolversByConnection.set(connection, resolvers = new Map());
  let resolver = resolvers.get(taskId);
  if (!resolver) resolvers.set(taskId, resolver = resolvingOnAppServer(connection, taskId));
  return resolver;
}

/** Resolves through the read-only `fileViewer/resolveReferences` intent. */
function resolvingOnAppServer(connection: ResolveConnection, taskId: string) {
  return new FileReferenceResolver(async (references) => {
    const result = await resolveFileReferences(connection, { taskId: taskId as TaskId, references });
    if (result.error) throw new Error(result.error);
    return result.references;
  });
}

// null keeps references plain on an older server. Outside a Task (undefined),
// explicit path links can still use their existing open-file fallback.
export const FileReferenceResolverContext = createContext<FileReferenceResolver | null | undefined>(undefined);

const subscribeToNothing = () => () => {};

/** What [reference] names; `unchecked` when no Task Workspace can answer. */
export function useFileReferenceState(reference: string | undefined): FileReferenceState {
  const resolver = useContext(FileReferenceResolverContext);
  const snapshot = () => {
    if (resolver === null) return NONE;
    return resolver && reference ? resolver.state(reference) : UNCHECKED;
  };
  const state = useSyncExternalStore(resolver?.subscribe ?? subscribeToNothing, snapshot, snapshot);
  useEffect(() => {
    if (resolver && reference) resolver.request(reference);
  }, [resolver, reference]);
  return state;
}

/** Whether Chat can ask what references name; prose is linked only then. */
export function useFileReferencesResolvable() {
  return Boolean(useContext(FileReferenceResolverContext));
}
