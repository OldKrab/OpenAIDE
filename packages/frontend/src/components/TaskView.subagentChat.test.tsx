import { useReducer, type ReactElement } from "react";
import { act, create, type ReactTestRenderer } from "react-test-renderer";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TaskSnapshot } from "@openaide/app-shell-contracts";
import type {
  AppServerSession,
  AppServerStateObserver,
  SubscriptionScope,
} from "@openaide/app-server-client";

import { appReducer } from "../state/appReducer";
import { AsyncOperationOwner } from "../state/asyncOperationOwner";
import { createInitialState } from "../state/store";
import { createTaskCallbacks } from "./taskCallbacks";
import { ToolDetailTelemetryProvider } from "./toolDetailTelemetry";

vi.mock("../services/hostBridge", async (importOriginal) => ({
  ...await importOriginal<typeof import("../services/hostBridge")>(),
  postHostMessage: vi.fn(),
}));

const TASK = "task-1";
const SUB = "subagent_11111111111111111111111111111111";
const MAIN_STARTED = "2026-07-12T00:00:00.000Z";
const SUB_STARTED = "2026-07-12T00:05:00.000Z";

type Subscription = { scope: SubscriptionScope; observer: AppServerStateObserver; stopped: boolean };

describe("TaskView over a Subagent's Chat in the app store", () => {
  let subscriptions: Subscription[];
  let request: ReturnType<typeof vi.fn>;
  let connection: Pick<AppServerSession, "request" | "subscribeState">;
  let tree: ReactTestRenderer | undefined;
  let callbacks: ReturnType<typeof createTaskCallbacks>;

  beforeEach(() => {
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    vi.useFakeTimers();
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      addEventListener: vi.fn(),
      clearTimeout: globalThis.clearTimeout,
      removeEventListener: vi.fn(),
      setTimeout: globalThis.setTimeout,
    });
    subscriptions = [];
    request = vi.fn(async () => ({}));
    connection = {
      request,
      subscribeState(scope: SubscriptionScope, observer: AppServerStateObserver) {
        const entry = { scope, observer, stopped: false };
        subscriptions.push(entry);
        return () => { entry.stopped = true; };
      },
    } as unknown as Pick<AppServerSession, "request" | "subscribeState">;
  });

  afterEach(async () => {
    await act(async () => tree?.unmount());
    tree = undefined;
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  async function mount() {
    const { TaskView } = await import("./TaskView");
    const owner = new AsyncOperationOwner();
    function Harness(): ReactElement {
      const [state, dispatch] = useReducer(appReducer, undefined, () => {
        let initial = appReducer(createInitialState(), { type: "appServer:replica", epoch: 1, stateRootId: "root" });
        initial = appReducer(initial, { type: "snapshot", snapshot: taskSnapshot(), intent: "open" });
        return initial;
      });
      callbacks = createTaskCallbacks({
        asyncOperations: owner,
        backendConnection: connection as never,
        clientInstanceId: "client" as never,
        createSnapshotRequestId: (() => "request") as never,
        dispatch,
        state,
      });
      return (
        <TaskView
          backendReady
          chatPageState={state.chatPages[TASK]}
          chatPages={state.chatPages}
          intents={{
            changePrompt: vi.fn(),
            recordScroll: vi.fn(),
            refreshWorkspace: vi.fn(),
            reportAttachmentError: vi.fn(),
          } as never}
          liveTextPresentations={state.taskLiveTextPresentation}
          onCancel={vi.fn()}
          onLoadChatPage={callbacks.loadChatPage}
          onLoadToolImagePreview={callbacks.loadToolImagePreview}
          onPermissionRespond={vi.fn()}
          onRemoveAttachment={vi.fn()}
          onRevealAttachment={vi.fn()}
          onSelectConfigOption={vi.fn()}
          onSendPrompt={vi.fn()}
          onSubscribeSubagentChat={callbacks.subscribeSubagentChat}
          onSubscribeToolDetail={callbacks.subscribeToolDetail}
          onToolDetailUnavailable={callbacks.reportToolDetailUnavailable}
          permissionResponses={{}}
          snapshot={state.snapshot!}
          subagentChats={state.subagentChats}
          subagentConnection={connection}
          submitShortcut="mod_enter"
          taskInput={{ prompt: "", context: [] }}
          toolDetails={state.toolDetails}
        />
      );
    }
    await act(async () => { tree = create(<Harness />); });
    const catalog = subscriptions.find(({ scope }) => scope.kind === "subagentCatalog")!;
    return { catalog };
  }

  const timeline = () => tree!.root.find((node) =>
    typeof node.props.onOpenSubagent === "function" && "liveTextPresentation" in node.props);

  async function open(catalog: Subscription, status: "running" | "completed" = "running") {
    await act(async () => catalog.observer.onSnapshot(catalogSnapshot(status) as never));
    await act(async () => timeline().props.onOpenSubagent(SUB));
    return subscriptions.find(({ scope }) => scope.kind === "subagentHistory")!;
  }

  it("shows a running Subagent's own working status and time, not the Task's", async () => {
    const { catalog } = await mount();
    const history = await open(catalog);
    expect(timeline().props.timelineStatusLabel).toBe("Loading subagent history");

    await act(async () => history.observer.onSnapshot(historySnapshot([agentText("m1", "Hello")]) as never));
    expect(timeline().props.chat.items).toHaveLength(1);
    expect(timeline().props.timelineStatusLabel).toBe("Writing response");
    expect(timeline().props.workingStartedAt).toBe(SUB_STARTED);
    expect(timeline().props.taskStatus).toBe("active");
    expect(timeline().props.backgroundCommands).toEqual([]);

    // The footer follows the Subagent's own status: a finished Subagent is no longer working.
    await act(async () => catalog.observer.onSnapshot(catalogSnapshot("completed") as never));
    expect(timeline().props.timelineStatusLabel).toBeUndefined();
    expect(timeline().props.workingStartedAt).toBeUndefined();
    expect(timeline().props.taskStatus).toBe("completed");
  });

  it("shows the Task's own status again after returning from a Subagent", async () => {
    const { catalog } = await mount();
    await open(catalog);
    await act(async () => {
      tree!.root.findByProps({ className: "subagent-inspection-return" }).props.onClick();
    });
    expect(timeline().props.workingStartedAt).toBe(MAIN_STARTED);
    expect(timeline().props.taskStatus).toBe("active");
    const history = subscriptions.find(({ scope }) => scope.kind === "subagentHistory")!;
    expect(history.stopped).toBe(true);
  });

  it("shows the error and retries when the Subagent's history cannot be subscribed", async () => {
    const { catalog } = await mount();
    const first = await open(catalog);

    await act(async () => first.observer.onBaselineError?.(new Error("offline")));
    expect(timeline().props.chat.error).toBe("Unable to load this subagent's history.");
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    const logged = request.mock.calls
      .filter(([method]) => method === "diagnostics/recordClientEvents")
      .flatMap(([, params]) => params.events as Array<{ event: string; fields: Record<string, unknown> }>);
    expect(logged.find(({ event }) => event === "subagent_history_baseline_failed")?.fields).toMatchObject({
      task_id: TASK,
      subagent_id: SUB,
      error_kind: "Error",
    });
    expect(timeline().props.timelineStatusLabel).toBeUndefined();
    expect(typeof timeline().props.onRetryChat).toBe("function");

    await act(async () => timeline().props.onRetryChat());
    expect(first.stopped).toBe(true);
    const histories = subscriptions.filter(({ scope }) => scope.kind === "subagentHistory");
    expect(histories).toHaveLength(2);
    await act(async () => histories[1]!.observer.onSnapshot(historySnapshot([agentText("m1", "Back")]) as never));
    expect(timeline().props.chat.error).toBeUndefined();
    expect(timeline().props.onRetryChat).toBeUndefined();
    expect(timeline().props.chat.items).toHaveLength(1);
  });

  it("pages earlier rows into the store and shows a failed page instead of swallowing it", async () => {
    const { catalog } = await mount();
    const history = await open(catalog);
    await act(async () => history.observer.onSnapshot(historySnapshot([agentText("m2", "tail")], true) as never));
    expect(timeline().props.chat.hasBefore).toBe(true);

    request.mockResolvedValueOnce({
      taskId: TASK,
      subagentId: SUB,
      items: [{ messageId: "m1", role: "agent", status: "complete", parts: [{ kind: "text", text: "older" }] }],
      hasBefore: false,
      totalCount: 2,
      revision: 1,
      startCursor: "cursor_m1",
    });
    await act(async () => timeline().props.onLoadChatPage("cursor_m2"));
    expect(request).toHaveBeenCalledWith("task/chatPage", {
      taskId: TASK,
      subagentId: SUB,
      beforeCursor: "cursor_m2",
      limit: 50,
    });
    expect(timeline().props.chat.items.map((item: { message_id: string }) => item.message_id)).toEqual(["m1", "m2"]);
    expect(timeline().props.chat.hasBefore).toBe(false);

    // A later tail update keeps the paged rows; a copy of a row the tail carries is not older.
    await act(async () => history.observer.onSnapshot(
      historySnapshot([agentText("m2", "tail"), agentText("m3", "newer")], true) as never,
    ));
    expect(timeline().props.chat.items.map((item: { message_id: string }) => item.message_id)).toEqual(["m1", "m2", "m3"]);
  });

  it("reports a failed earlier-page request on the Chat", async () => {
    const { catalog } = await mount();
    const history = await open(catalog);
    await act(async () => history.observer.onSnapshot(historySnapshot([agentText("m2", "tail")], true) as never));
    request.mockRejectedValueOnce(new Error("page failed"));
    await act(async () => timeline().props.onLoadChatPage("cursor_m2"));
    expect(timeline().props.chat.error).toBe("page failed");
    expect(timeline().props.chat.pending).toBe(false);
    expect(timeline().props.chat.hasBefore).toBe(true);
  });

  it("re-tokens live text only for an event that appended text", async () => {
    const { catalog } = await mount();
    const history = await open(catalog);
    await act(async () => history.observer.onSnapshot(historySnapshot([agentText("m1", "Hello")]) as never));
    expect(timeline().props.liveTextPresentation).toBeUndefined();

    await act(async () => history.observer.onSnapshot(
      historySnapshot([agentText("m1", "Hello world")], false, 5) as never,
      changed(5, [{ kind: "appendText", messageId: "m1", text: " world" }]) as never,
    ));
    expect(timeline().props.liveTextPresentation?.agent).toEqual({ messageId: "m1", eventToken: "5" });

    await act(async () => history.observer.onSnapshot(
      historySnapshot([agentText("m1", "Hello world")], false, 6) as never,
      changed(6, []) as never,
    ));
    expect(timeline().props.liveTextPresentation?.agent?.eventToken).toBe("5");
  });

  it("loads a Subagent Read's image preview through its artifact id", async () => {
    const { catalog } = await mount();
    const history = await open(catalog);
    await act(async () => history.observer.onSnapshot(historySnapshot([toolRow("t1", "read", "artifact_read")]) as never));
    const step = toolStep();
    expect(step.detail_artifact_id).toBe("artifact_read");

    const preview = { label: "diagram.png", mediaType: "image/png", dataUrl: "data:image/png;base64,aW1hZ2U=" };
    request.mockResolvedValueOnce({ preview });
    await expect(timeline().props.onLoadToolImagePreview("artifact_read")).resolves.toEqual(preview);
    expect(request).toHaveBeenCalledWith("task/toolImagePreview", { taskId: TASK, artifactId: "artifact_read" });
  });

  it("shows a Subagent Execute's terminal output from its Tool detail artifact", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const { catalog } = await mount();
    const history = await open(catalog);
    await act(async () => history.observer.onSnapshot(historySnapshot([toolRow("t1", "execute", "artifact_exec")]) as never));
    const step = timeline().props.chat.items[0].message.steps[0];

    const rowProps = () => ({
      step,
      onLoadToolImagePreview: timeline().props.onLoadToolImagePreview,
      onSubscribeToolDetail: timeline().props.onSubscribeToolDetail,
      taskId: TASK,
      toolDetails: timeline().props.toolDetails,
    });
    let row!: ReactTestRenderer;
    await act(async () => { row = create(<ActivityStepRow {...rowProps()} />); });
    await act(async () => {
      row.root.findByProps({ className: "activity-disclosure-trigger" }).props.onClick();
    });
    const detail = subscriptions.find(({ scope }) => scope.kind === "toolDetail")!;
    expect(detail.scope).toMatchObject({ taskId: TASK, artifactId: "artifact_exec" });

    await act(async () => detail.observer.onSnapshot({
      kind: "toolDetail",
      taskId: TASK,
      artifactId: "artifact_exec",
      details: {
        locations: [],
        content: [{ kind: "terminal", terminalId: "term_1" }],
        terminalOutputs: [{ terminalId: "term_1", output: "build ok\n" }],
        input: { command: ["npm", "test"], fields: [] },
      },
    } as never));
    await act(async () => row.update(<ActivityStepRow {...rowProps()} />));
    expect(JSON.stringify(row.toJSON())).toContain("build ok");
    expect(JSON.stringify(row.toJSON())).not.toContain("No output returned.");
    await act(async () => row.unmount());
  });

  it("renders a Tool step's inline details when it has no artifact, rather than an empty result", async () => {
    // After step 1's migration a Subagent Tool carries an artifact id and no inline details, so a
    // Subagent can no longer send this shape; Task rows that predate artifacts still can.
    const { ActivityStepRow } = await import("./ChatActivityView");
    const step = {
      kind: "tool" as const,
      name: "read",
      status: "completed" as const,
      input_summary: "Read notes.txt",
      details: {
        locations: [],
        content: [{ kind: "text" as const, text: "inline notes" }],
        output: { stdout: "inline notes", fields: [] },
      },
    };
    let row!: ReactTestRenderer;
    await act(async () => { row = create(<ActivityStepRow step={step} taskId={TASK} />); });
    await act(async () => {
      row.root.findByProps({ className: "activity-disclosure-trigger" }).props.onClick();
    });
    expect(JSON.stringify(row.toJSON())).toContain("inline notes");
    expect(JSON.stringify(row.toJSON())).not.toContain("No output returned.");
    await act(async () => row.unmount());
  });

  it("reports an expanded Tool step with no artifact and no output once, naming only its kind and Chat", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const onUnavailable = vi.fn();
    const step = {
      kind: "tool" as const,
      name: "read",
      status: "completed" as const,
      input_summary: "Read secret.txt",
      details: { locations: [{ path: "/workspace/secret.txt" }], content: [], input: { command: [], path: "/workspace/secret.txt", fields: [] } },
    };
    let row!: ReactTestRenderer;
    await act(async () => {
      row = create(
        <ToolDetailTelemetryProvider onUnavailable={onUnavailable} scope="subagent">
          <ActivityStepRow step={step} taskId={TASK} />
        </ToolDetailTelemetryProvider>,
      );
    });
    expect(onUnavailable).not.toHaveBeenCalled();
    await act(async () => {
      row.root.findByProps({ className: "activity-disclosure-trigger" }).props.onClick();
    });
    expect(onUnavailable).toHaveBeenCalledExactlyOnceWith({ toolKind: "read", scope: "subagent" });
    await act(async () => row.unmount());
  });

  it("does not report a Tool step that has an artifact to load or output to show", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const onUnavailable = vi.fn();
    const base = { kind: "tool" as const, name: "read", status: "completed" as const };
    for (const step of [
      { ...base, detail_artifact_id: "artifact_1" },
      { ...base, output_preview: "text" },
      { ...base, details: { locations: [], content: [{ kind: "text" as const, text: "x" }] } },
    ]) {
      let row!: ReactTestRenderer;
      await act(async () => {
        row = create(
          <ToolDetailTelemetryProvider onUnavailable={onUnavailable} scope="main">
            <ActivityStepRow onSubscribeToolDetail={() => () => undefined} step={step} taskId={TASK} />
          </ToolDetailTelemetryProvider>,
        );
      });
      await act(async () => {
        row.root.findByProps({ className: "activity-disclosure-trigger" }).props.onClick();
      });
      await act(async () => row.unmount());
    }
    expect(onUnavailable).not.toHaveBeenCalled();
  });

  it("names the open Chat's scope and forwards the event with metadata only", async () => {
    const { catalog } = await mount();
    expect(tree!.root.findByType(ToolDetailTelemetryProvider).props.scope).toBe("main");
    await open(catalog);
    expect(tree!.root.findByType(ToolDetailTelemetryProvider).props.scope).toBe("subagent");

    callbacks.reportToolDetailUnavailable({ toolKind: "read", scope: "subagent" });
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    const batch = request.mock.calls.find(([method]) => method === "diagnostics/recordClientEvents");
    const events = batch?.[1].events as Array<{ event: string; fields: unknown }>;
    expect(events.find(({ event }) => event === "tool_detail_unavailable")?.fields).toEqual(
      { task_id: TASK, tool_kind: "read", scope: "subagent" },
    );
    // The Subagent's subscription lifecycle is in the same log.
    expect(events.map(({ event }) => event)).toContain("subagent_history_subscription_started");
  });

  function toolStep(): { detail_artifact_id?: string } {
    const message = timeline().props.chat.items[0].message;
    return message.kind === "activity" ? message.steps[0] : message;
  }
});

function timelineMessage(step: Record<string, unknown>) {
  return {
    message_id: "activity_1",
    cursor: "cursor_1",
    identity: "activity_1",
    message: {
      kind: "activity",
      id: "activity_1",
      title: "Read",
      status: "completed",
      created_at: "t",
      collapsed: true,
      steps: [step],
    },
  } as never;
}

function agentText(messageId: string, text: string) {
  return { messageId, role: "agent", status: "streaming", parts: [{ kind: "text", text }] };
}

function toolRow(messageId: string, name: string, artifactId?: string) {
  return {
    messageId,
    role: "agent",
    status: "complete",
    parts: [{
      kind: "activity",
      title: name,
      status: "completed",
      steps: [{
        kind: "tool",
        name,
        status: "completed",
        toolCallId: `call_${messageId}`,
        inputSummary: name === "execute" ? "npm test" : "diagram.png",
        detailArtifactId: artifactId,
        permissionOutcomes: [],
      }],
    }],
  };
}

function changed(chatVersion: number, chat: unknown[]) {
  return { payload: { kind: "subagentHistoryChanged", taskId: TASK, subagentId: SUB, chatVersion, chat } };
}

function historySnapshot(items: unknown[], hasMoreBefore = false, chatVersion = 1) {
  return {
    kind: "subagentHistory",
    chatVersion,
    history: {
      taskId: TASK,
      subagentId: SUB,
      availability: "available",
      chat: { items, hasMoreBefore, hasMessages: items.length > 0 },
    },
  };
}

function catalogSnapshot(status: "running" | "completed") {
  return {
    kind: "subagentCatalog",
    catalog: {
      taskId: TASK,
      revision: 1,
      entries: [{
        subagentId: SUB,
        name: "Explorer",
        delegatedTask: "Inspect the code",
        status,
        runningSince: status === "running" ? SUB_STARTED : undefined,
        capabilities: { cancel: false, close: false },
        spawnedOrder: 1,
        historyRevision: 1,
      }],
    },
  };
}

function taskSnapshot(): TaskSnapshot {
  return {
    lifecycle: "open",
    permission_policy: "ask_every_time",
    task: {
      task_id: TASK,
      title: "Task",
      status: "active",
      task_version: 1,
      message_history_version: 1,
      has_messages: true,
      unread: false,
      pinned: false,
      created_at: "2026-07-12T00:00:00Z",
      updated_at: "2026-07-12T00:00:03Z",
      last_activity: "2026-07-12T00:00:03Z",
      agent_id: "codex",
      agent_name: "Codex",
      isolation: "local",
      workspace_root: "/workspace",
    },
    active_turn_started_at: MAIN_STARTED,
    history_sync: { state: "idle", generation: 0 },
    chat: { task_id: TASK, items: [], has_before: false, has_messages: true, total_count: 0, version: 1 },
    active_requests: [],
    send_capability: { state: "ready" },
    settings_summary: { agent_id: "codex", isolation: "local" },
    revision: 1,
  } as unknown as TaskSnapshot;
}

