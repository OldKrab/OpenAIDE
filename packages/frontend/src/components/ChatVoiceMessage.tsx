import { CircleAlert } from "lucide-react";
import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { StoredAudioAttachmentPayload } from "@openaide/app-shell-contracts";
import type { LoadedChatAudio } from "../intents/chatAudioIntents";
import { chatAudioCache, type ChatAudioCache } from "../state/chatAudioCache";
import { VoicePlayer } from "./VoicePlayer";

export type ChatAudioLoader = (taskId: string, audioId: string) => Promise<LoadedChatAudio>;

type ChatAudioSource = {
  cache: ChatAudioCache;
  load(audioId: string): Promise<LoadedChatAudio>;
  taskId?: string;
};

const unavailableSource: ChatAudioSource = {
  cache: chatAudioCache,
  load: () => Promise.reject(new Error("Voice messages are unavailable here.")),
};

const ChatAudioContext = createContext<ChatAudioSource>(unavailableSource);

/**
 * Lets every Chat row of one Task load its stored voice messages through the Frontend intent
 * layer (`task/audio`, ADR-0090), so rendering components never call the protocol themselves.
 */
export function ChatAudioProvider({
  cache = chatAudioCache,
  children,
  loadAudio,
  taskId,
}: {
  cache?: ChatAudioCache;
  children: ReactNode;
  loadAudio?: ChatAudioLoader;
  taskId: string;
}) {
  // The loader is read at call time so a new callback identity does not restart loads.
  const loadAudioRef = useRef(loadAudio);
  loadAudioRef.current = loadAudio;
  const source = useMemo<ChatAudioSource>(() => ({
    cache,
    load: (audioId) => loadAudioRef.current ? loadAudioRef.current(taskId, audioId) : unavailableSource.load(audioId),
    taskId,
  }), [cache, taskId]);
  return <ChatAudioContext.Provider value={source}>{children}</ChatAudioContext.Provider>;
}

export type StoredChatAudioState =
  | { status: "loading" }
  | { status: "ready"; url: string; durationMs?: number; peaks: number[] }
  | { status: "failed"; retry: () => void };

type Loaded = { key: string; audio?: LoadedChatAudio; failed?: boolean };

/** Loads a stored voice message through the shared cache once it is shown. */
export function useStoredChatAudio(reference: StoredAudioAttachmentPayload): StoredChatAudioState {
  const { cache, load, taskId = "" } = useContext(ChatAudioContext);
  const { audioId, mimeType } = reference;
  const key = `${taskId}\u0000${audioId}`;
  const [loaded, setLoaded] = useState<Loaded>(() => ({ key, audio: cache.get(audioId) }));
  // A reused row adopts the new message at once, from memory when it is cached.
  const current = loaded.key === key ? loaded : { key, audio: cache.get(audioId) };
  const needsLoad = current.audio === undefined && !current.failed;

  useEffect(() => {
    if (!needsLoad) return;
    let active = true;
    cache.load(taskId, audioId, () => load(audioId)).then(
      (audio) => { if (active) setLoaded({ key, audio }); },
      () => { if (active) setLoaded({ key, failed: true }); },
    );
    return () => { active = false; };
  }, [audioId, cache, key, load, needsLoad, taskId]);

  const audio = current.audio;
  const url = useMemo(() => audio === undefined ? undefined : `data:${mimeType};base64,${audio.data}`, [audio, mimeType]);
  if (audio && url) return { status: "ready", url, durationMs: audio.durationMs, peaks: audio.peaks };
  if (current.failed) return { status: "failed", retry: () => setLoaded({ key }) };
  return { status: "loading" };
}

/**
 * A sent voice message in the user's Chat bubble. It shows a still waveform while the
 * recording loads, and says when it cannot be loaded, with Retry.
 */
export function ChatVoiceMessage({ reference }: { reference: StoredAudioAttachmentPayload }) {
  const state = useStoredChatAudio(reference);
  return (
    <div className="chat-user chat-voice-message" data-state={state.status}>
      {state.status === "failed" ? (
        <span className="chat-voice-unavailable" role="status">
          <CircleAlert aria-hidden="true" size={13} />Voice message unavailable
          <button onClick={state.retry} type="button">Retry</button>
        </span>
      ) : (
        <VoicePlayer
          count={36}
          disabled={state.status !== "ready"}
          durationMs={state.status === "ready" ? state.durationMs : undefined}
          peaks={state.status === "ready" ? state.peaks : []}
          url={state.status === "ready" ? state.url : undefined}
        />
      )}
    </div>
  );
}
