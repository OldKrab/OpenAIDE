// @vitest-environment jsdom

import { act, useRef, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ConfigOptionsCatalog } from "@openaide/app-shell-contracts";
import type { PreSendAttachment } from "@openaide/app-server-client";
import { uploadedComposerAttachment, type ComposerAttachment } from "../state/composerOptions";
import type { VoiceRecorderPlatform } from "../services/voiceRecorder";
import type { TaskFileBrowserCallbacks } from "./appControllerCallbackTypes";
import { ComposerVoiceMic, ComposerVoiceStrip, ComposerVoiceTiles, useComposerVoice } from "./ComposerVoice";

class FakeMediaRecorder {
  state: RecordingState = "inactive";
  mimeType = "audio/webm;codecs=opus";
  ondataavailable: ((event: { data: Blob }) => void) | null = null;
  onstop: (() => void) | null = null;
  onerror: ((event: Event) => void) | null = null;

  start() {
    this.state = "recording";
  }

  stop() {
    if (this.state === "inactive") return;
    this.state = "inactive";
    queueMicrotask(() => {
      this.ondataavailable?.({ data: new Blob(["voice"], { type: this.mimeType }) });
      this.onstop?.();
    });
  }
}

type AttachOptions = Parameters<NonNullable<TaskFileBrowserCallbacks["attachFiles"]>>[1];
type Upload = { files: File[]; options: AttachOptions; resolve: () => void; reject: (error: unknown) => void };

function deferredUpload(uploads: Upload[]) {
  return vi.fn((files: File[], options: AttachOptions) => new Promise<void>((resolve, reject) => {
    uploads.push({ files, options, resolve, reject });
  }));
}

function microphone({ deny }: { deny?: string } = {}) {
  const tracks: Array<{ stop: ReturnType<typeof vi.fn> }> = [];
  const platform: VoiceRecorderPlatform = {
    getUserMedia: async () => {
      if (deny) throw Object.assign(new Error("blocked"), { name: deny });
      const track = { stop: vi.fn() };
      tracks.push(track);
      return { getTracks: () => [track] } as unknown as MediaStream;
    },
    createRecorder: () => new FakeMediaRecorder() as unknown as MediaRecorder,
    now: () => 0,
    setTimer: () => () => undefined,
  };
  return { platform, tracks };
}

const hearingModel: ConfigOptionsCatalog = {
  status: "ready",
  options: [{
    id: "model",
    label: "Model",
    category: "model",
    type: "select",
    current_value: { type: "id", value: "gpt-5" },
    values: [{ id: "gpt-5", label: "GPT-5" }],
  }],
} as never;

function Harness({ allowed = true, attachments, fileBrowser, onError, platform }: {
  allowed?: boolean;
  attachments: ComposerAttachment[];
  fileBrowser: TaskFileBrowserCallbacks;
  onError?: (message: string) => void;
  platform: VoiceRecorderPlatform;
}) {
  const composerRef = useRef<HTMLElement | null>(null);
  const voice = useComposerVoice({ allowed, attachments, composerRef, disabled: false, fileBrowser, onError, platform });
  return (
    <section className="composer" ref={composerRef}>
      <ComposerVoiceTiles configOptions={hearingModel} onRemove={(id) => voice.discard(id)} voice={voice} />
      <div className="composer-editor" />
      <div className="composer-actions"><ComposerVoiceMic voice={voice} /></div>
      <ComposerVoiceStrip voice={voice} />
      <output data-holds-send={voice.holdsSend} data-uploads={voice.uploadsInFlight} data-failed={voice.failedUploadIds.length} />
    </section>
  );
}

describe("Composer voice messages", () => {
  let container: HTMLDivElement;
  let root: Root;
  let mounted: boolean;

  beforeEach(() => {
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    // Frames never run here: the level meter stays still and no entrance animates.
    vi.stubGlobal("requestAnimationFrame", () => 1);
    vi.stubGlobal("cancelAnimationFrame", () => undefined);
    container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    mounted = true;
  });

  afterEach(() => {
    if (mounted) act(() => root.unmount());
    container.remove();
    vi.unstubAllGlobals();
  });

  const query = (selector: string) => container.querySelector<HTMLElement>(selector);
  const press = async (key: string) => {
    await act(async () => {
      document.body.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
    });
  };
  const fileBrowser = (overrides: Partial<TaskFileBrowserCallbacks> = {}) => ({
    ownerKey: "task:1",
    attachmentMode: "webUpload",
    recordComposerEvent: vi.fn(),
    ...overrides,
  }) as unknown as TaskFileBrowserCallbacks;

  it("records, keeps the recording on Enter, uploads it as a voice message, and holds Send until it lands", async () => {
    const uploads: Upload[] = [];
    const { platform, tracks } = microphone();
    const browser = fileBrowser({ attachFiles: deferredUpload(uploads) });
    function Draft() {
      const [attachments, setAttachments] = useState<ComposerAttachment[]>([]);
      // The upload lands in the draft the way taskCallbacks.attachFiles dispatches it.
      browser.attachFiles = async (files, options) => {
        await deferredUpload(uploads)(files, options);
        const handle: PreSendAttachment = { handleId: "attachment-voice" as never, label: "Voice message" };
        setAttachments((current) => [...current, uploadedComposerAttachment(handle, files[0], options)]);
      };
      return <Harness attachments={attachments} fileBrowser={browser} platform={platform} />;
    }
    await act(async () => root.render(<Draft />));

    const mic = query(".composer-voice-mic")!;
    expect(mic.getAttribute("aria-label")).toBe("Record voice message");
    await act(async () => mic.click());

    expect(query(".composer-voice-strip")).not.toBeNull();
    expect(query(".composer-voice-mic")?.getAttribute("aria-label")).toBe("Stop recording");
    expect(query("output")?.dataset.holdsSend).toBe("true");

    await press("Enter");

    expect(query(".composer-voice-strip")).toBeNull();
    expect(tracks[0].stop).toHaveBeenCalledTimes(1);
    expect(uploads).toHaveLength(1);
    expect(uploads[0].options).toMatchObject({ kind: "audio", maxFiles: 1 });
    expect(uploads[0].files[0].type).toBe("audio/webm;codecs=opus");
    const tile = query(".composer-voice-tile")!;
    expect(tile.dataset.upload).toBe("uploading");
    expect(query("output")?.dataset.uploads).toBe("1");
    expect(query("output")?.dataset.holdsSend).toBe("false");
    expect(vi.mocked(browser.recordComposerEvent!).mock.calls.map(([event]) => event))
      .toEqual(["voice_recording_started", "voice_recording_finished"]);

    await act(async () => uploads[0].resolve());

    // The uploaded draft row keeps the same tile, now without upload progress.
    expect(container.querySelectorAll(".composer-voice-tile")).toHaveLength(1);
    expect(query(".composer-voice-tile")?.dataset.upload).toBeUndefined();
    expect(query("output")?.dataset.uploads).toBe("0");
  });

  it("offers Retry for a failed upload and counts it as failed until it succeeds", async () => {
    const uploads: Upload[] = [];
    const { platform } = microphone();
    const browser = fileBrowser({ attachFiles: deferredUpload(uploads) });
    await act(async () => root.render(<Harness attachments={[]} fileBrowser={browser} platform={platform} />));
    await act(async () => query(".composer-voice-mic")!.click());
    await press("Enter");

    await act(async () => uploads[0].reject(new Error("network down")));

    expect(query(".composer-voice-upload-error")?.textContent).toContain("Upload failed");
    expect(query("output")?.dataset.failed).toBe("1");
    await act(async () => query(".composer-voice-upload-error button")!.click());
    expect(uploads).toHaveLength(2);
    expect(query("output")?.dataset.failed).toBe("0");
    expect(query("output")?.dataset.uploads).toBe("1");
  });

  it("discards on Escape and releases the microphone on a Task switch and on unmount", async () => {
    const { platform, tracks } = microphone();
    const browser = fileBrowser({ attachFiles: vi.fn() });
    const render = (ownerKey: string) => root.render(
      <Harness attachments={[]} fileBrowser={{ ...browser, ownerKey }} platform={platform} />,
    );
    await act(async () => render("task:1"));

    await act(async () => query(".composer-voice-mic")!.click());
    await press("Escape");
    expect(query(".composer-voice-strip")).toBeNull();
    expect(tracks[0].stop).toHaveBeenCalledTimes(1);

    await act(async () => query(".composer-voice-mic")!.click());
    await act(async () => render("task:2"));
    expect(query(".composer-voice-strip")).toBeNull();
    expect(tracks[1].stop).toHaveBeenCalledTimes(1);

    await act(async () => query(".composer-voice-mic")!.click());
    act(() => root.unmount());
    mounted = false;
    expect(tracks[2].stop).toHaveBeenCalledTimes(1);

    const cancelled = vi.mocked(browser.recordComposerEvent!).mock.calls
      .filter(([event]) => event === "voice_recording_cancelled")
      .map(([, fields]) => fields.reason);
    expect(cancelled).toEqual(["user", "task_switch", "unmount"]);
    expect(browser.attachFiles).not.toHaveBeenCalled();
  });

  it("explains a blocked microphone and leaves no recording open", async () => {
    const { platform } = microphone({ deny: "NotAllowedError" });
    const onError = vi.fn();
    await act(async () => root.render(<Harness attachments={[]} fileBrowser={fileBrowser({ attachFiles: vi.fn() })} onError={onError} platform={platform} />));

    await act(async () => query(".composer-voice-mic")!.click());

    expect(onError).toHaveBeenCalledWith("Microphone access is blocked. Allow it, then record again.");
    expect(query(".composer-voice-strip")).toBeNull();
    expect(query("output")?.dataset.holdsSend).toBe("false");
  });

  it("hides the mic and holds Send with a notice when the selected model cannot hear voice", async () => {
    const { platform } = microphone();
    const voice: ComposerAttachment = {
      kind: "audio",
      label: "Voice message",
      local_id: "voice-1",
      app_server_handle_id: "attachment-voice" as never,
      payload: { mimeType: "audio/webm", durationMs: 3_000, peaks: [0.5, 0.2] },
    };
    await act(async () => root.render(
      <Harness allowed={false} attachments={[voice]} fileBrowser={fileBrowser({ attachFiles: vi.fn() })} platform={platform} />,
    ));

    expect(query(".composer-voice-mic")).toBeNull();
    expect(query(".composer-voice-tile")?.dataset.blocked).toBe("true");
    expect(query(".composer-voice-notice")?.textContent).toBe("GPT-5 can’t hear voice. Switch the model or remove it.");
    expect(query("output")?.dataset.holdsSend).toBe("true");
    expect(query(".voice-time")?.textContent).toBe("0:03");
  });
});
