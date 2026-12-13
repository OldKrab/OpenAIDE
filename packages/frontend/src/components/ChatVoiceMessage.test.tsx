import { act, create, type ReactTestRenderer } from "react-test-renderer";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Attachment, ChatMessage } from "@openaide/app-shell-contracts";
import type { LoadedChatAudio } from "../intents/chatAudioIntents";
import type { ChatAudioLoader } from "./ChatVoiceMessage";

const AUDIO_ID = "d".repeat(64);
const AUDIO_DATA = "dm9pY2U=";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((onResolve, onReject) => {
    resolve = onResolve;
    reject = onReject;
  });
  return { promise, resolve, reject };
}

const voiceMessage: Attachment = {
  kind: "audio",
  label: "Voice message",
  payload: { audioId: AUDIO_ID, mimeType: "audio/webm;codecs=opus", sizeBytes: 5 },
};

function userMessage(attachments: Attachment[], text = ""): ChatMessage {
  return {
    cursor: "u1",
    identity: "u1",
    message_type: "user",
    message_id: "u1",
    message: { kind: "user", id: "u1", text, created_at: "2026-10-01T00:00:00Z", attachments },
  };
}

async function renderRow(message: ChatMessage, loadAudio: ChatAudioLoader) {
  const { ChatRow } = await import("./ChatMessageView");
  const { ChatAudioProvider } = await import("./ChatVoiceMessage");
  const { createChatAudioCache } = await import("../state/chatAudioCache");
  let tree!: ReactTestRenderer;
  await act(async () => {
    tree = create(
      <ChatAudioProvider cache={createChatAudioCache()} loadAudio={loadAudio} taskId="task_1">
        <ChatRow message={message} onPermissionRespond={vi.fn()} taskId="task_1" />
      </ChatAudioProvider>,
    );
  });
  return tree;
}

describe("Chat voice messages", () => {
  beforeEach(() => {
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    vi.resetModules();
    vi.stubGlobal("window", { acquireVsCodeApi: undefined, addEventListener: vi.fn(), removeEventListener: vi.fn() });
    vi.stubGlobal("requestAnimationFrame", () => 1);
    vi.stubGlobal("cancelAnimationFrame", () => undefined);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("loads the recording once shown, with a still waveform until it plays", async () => {
    const load = deferred<LoadedChatAudio>();
    const loadAudio = vi.fn<ChatAudioLoader>(() => load.promise);
    const tree = await renderRow(userMessage([voiceMessage], "listen"), loadAudio);

    expect(loadAudio).toHaveBeenCalledWith("task_1", AUDIO_ID);
    const bubble = tree.root.findByProps({ className: "chat-user chat-voice-message" });
    expect(bubble.props["data-state"]).toBe("loading");
    expect(bubble.findByProps({ "aria-label": "Play voice message" }).props.disabled).toBe(true);
    expect(tree.root.findAllByType("audio")).toHaveLength(0);
    // The voice message has its own bubble, not a file row.
    expect(tree.root.findAllByProps({ className: "chat-attachment-list" })).toHaveLength(0);
    expect(JSON.stringify(tree.toJSON())).toContain("listen");

    await act(async () => load.resolve({ data: AUDIO_DATA, durationMs: 65_000, peaks: [0.1, 0.9] }));

    expect(bubble.props["data-state"]).toBe("ready");
    expect(tree.root.findByType("audio").props.src).toBe(`data:audio/webm;codecs=opus;base64,${AUDIO_DATA}`);
    expect(bubble.findByProps({ "aria-label": "Play voice message" }).props.disabled).toBe(false);
    expect(bubble.findByProps({ className: "voice-time" }).children.join("")).toBe("1:05");
  });

  it("says the voice message is unavailable and loads it again on Retry", async () => {
    const loadAudio = vi.fn<ChatAudioLoader>()
      .mockRejectedValueOnce(new Error("not found"))
      .mockResolvedValueOnce({ data: AUDIO_DATA, durationMs: 2_000, peaks: [] });
    const tree = await renderRow(userMessage([voiceMessage]), loadAudio);

    const unavailable = tree.root.findByProps({ className: "chat-voice-unavailable" });
    expect(unavailable.children.filter((child) => typeof child === "string").join("")).toBe("Voice message unavailable");

    await act(async () => unavailable.findByType("button").props.onClick());

    expect(loadAudio).toHaveBeenCalledTimes(2);
    expect(tree.root.findAllByProps({ className: "chat-voice-unavailable" })).toHaveLength(0);
    expect(tree.root.findByType("audio").props.src).toContain(AUDIO_DATA);
  });
});
