import { act, create } from "react-test-renderer";
import type { ReactTestRenderer } from "react-test-renderer";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BackgroundCommand, ChatMessage, TaskSnapshot } from "@openaide/app-shell-contracts";
import { forgetPresentedMessages } from "./useLiveMessagePresentation";

describe("TaskView timeline presentation", () => {
  beforeEach(() => {
    // Cases reuse message ids and stream tokens, which never repeat in the app.
    forgetPresentedMessages();
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    vi.useFakeTimers();
    vi.stubGlobal("window", {
      acquireVsCodeApi: undefined,
      clearTimeout: globalThis.clearTimeout,
      setTimeout: globalThis.setTimeout,
    });
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("keeps live presentation on the latest Agent message across later non-Agent rows", async () => {
    const { TaskView } = await import("./TaskView");
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(<TaskView {...taskViewProps(snapshotWithAuthoritativeTail(true))} />);
    });
    expect(JSON.stringify(tree.toJSON())).not.toContain("chat-streaming-caret");

    const updated = snapshotWithAuthoritativeTail(true);
    const latestAgent = updated.chat.items.find((item) => item.message_id === "agent-later");
    if (latestAgent?.message.kind !== "agent_message" || latestAgent.message.parts[0]?.kind !== "text") {
      throw new Error("expected latest Agent text");
    }
    latestAgent.message.parts[0].text = "Latest update received live";
    act(() => {
      tree.update(
        <TaskView
          {...taskViewProps(updated)}
          liveTextPresentation={{
            agent: { messageId: "agent-later", eventToken: "cursor-live-1" },
          }}
        />,
      );
    });

    const renderedTask = JSON.stringify(tree.toJSON());
    expect(renderedTask).toContain("Earlier response");
    expect(renderedTask).toContain("Steered follow-up");
    expect(renderedTask).toContain("npm test");
    expect(renderedTask).toContain("Latest update");
    expect(renderedTask).not.toContain("received live");
    expect(renderedTask).toContain("chat-streaming-caret");

    for (let frame = 0; frame < 40; frame += 1) {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(20);
      });
    }
    await act(async () => {
      await vi.advanceTimersByTimeAsync(300);
    });
    const settledTask = JSON.stringify(tree.toJSON());
    expect(settledTask).toContain("Latest update received live");
    expect(settledTask).not.toContain("chat-streaming-caret");
  });

  it("finishes presenting the last streamed text after the task settles", async () => {
    const { TaskView } = await import("./TaskView");
    const initial = snapshotWithAuthoritativeTail(true);
    let tree!: ReactTestRenderer;
    act(() => {
      tree = create(<TaskView {...taskViewProps(initial)} />);
    });

    const terminal = structuredClone(initial);
    terminal.task.status = "inactive";
    const latestAgent = terminal.chat.items.find((item) => item.message_id === "agent-later");
    if (latestAgent?.message.kind !== "agent_message" || latestAgent.message.parts[0]?.kind !== "text") {
      throw new Error("expected latest Agent text");
    }
    latestAgent.message.parts[0].text = "Latest update delivered with terminal state";
    act(() => {
      tree.update(
        <TaskView
          {...taskViewProps(terminal)}
          liveTextPresentation={{
            agent: { messageId: "agent-later", eventToken: "cursor-terminal-text" },
          }}
        />,
      );
    });

    const firstPaint = JSON.stringify(tree.toJSON());
    expect(firstPaint).toContain("Latest update");
    expect(firstPaint).not.toContain("delivered with terminal state");
    expect(firstPaint).toContain("chat-streaming-caret");
  });

  it("bounds the visible presentation backlog of a large received suffix", async () => {
    const { TaskView } = await import("./TaskView");
    const initial = snapshotWithAuthoritativeTail(true);
    let tree!: ReactTestRenderer;
    act(() => {
      tree = create(<TaskView {...taskViewProps(initial)} />);
    });

    const updated = structuredClone(initial);
    const latestAgent = updated.chat.items.find((item) => item.message_id === "agent-later");
    if (latestAgent?.message.kind !== "agent_message" || latestAgent.message.parts[0]?.kind !== "text") {
      throw new Error("expected latest Agent text");
    }
    latestAgent.message.parts[0].text += `${" streamed".repeat(1_000)} END-OF-CHUNK`;
    act(() => {
      tree.update(
        <TaskView
          {...taskViewProps(updated)}
          liveTextPresentation={{
            agent: { messageId: "agent-later", eventToken: "cursor-large-chunk" },
          }}
        />,
      );
    });

    expect(JSON.stringify(tree.toJSON())).not.toContain("END-OF-CHUNK");
    // A large suffix is paced, but its end is visible within the lag cap.
    for (let frame = 0; frame < 42; frame += 1) {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(20);
      });
    }
    expect(JSON.stringify(tree.toJSON())).toContain("END-OF-CHUNK");
  });

  it("continues smoothing chunks after the first presentation deadline", async () => {
    const { TaskView } = await import("./TaskView");
    const initial = snapshotWithAuthoritativeTail(true);
    let tree!: ReactTestRenderer;
    act(() => {
      tree = create(<TaskView {...taskViewProps(initial)} />);
    });

    const firstUpdate = structuredClone(initial);
    const latestAgent = firstUpdate.chat.items.find((item) => item.message_id === "agent-later");
    if (latestAgent?.message.kind !== "agent_message" || latestAgent.message.parts[0]?.kind !== "text") {
      throw new Error("expected latest Agent text");
    }
    latestAgent.message.parts[0].text = "Latest update with the first streamed chunk";
    act(() => {
      tree.update(
        <TaskView
          {...taskViewProps(firstUpdate)}
          liveTextPresentation={{
            agent: { messageId: "agent-later", eventToken: "cursor-continuous-1" },
          }}
        />,
      );
    });
    for (let frame = 0; frame < 6; frame += 1) {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(20);
      });
    }
    expect(JSON.stringify(tree.toJSON())).toContain("Latest update with the first streamed chunk");

    const secondUpdate = structuredClone(firstUpdate);
    const continuingAgent = secondUpdate.chat.items.find((item) => item.message_id === "agent-later");
    if (continuingAgent?.message.kind !== "agent_message" || continuingAgent.message.parts[0]?.kind !== "text") {
      throw new Error("expected continuing Agent text");
    }
    continuingAgent.message.parts[0].text += " with a later substantial chunk";
    act(() => {
      tree.update(
        <TaskView
          {...taskViewProps(secondUpdate)}
          liveTextPresentation={{
            agent: { messageId: "agent-later", eventToken: "cursor-continuous-2" },
          }}
        />,
      );
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(20);
    });

    expect(JSON.stringify(tree.toJSON())).not.toContain("with a later substantial chunk");
    // The chunk is spread across the pause its arrival rhythm predicts.
    for (let frame = 0; frame < 8; frame += 1) {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(20);
      });
    }
    expect(JSON.stringify(tree.toJSON())).toContain("with a later substantial chunk");
  });

  it("shows authoritative text immediately while the document is hidden", async () => {
    vi.stubGlobal("document", {
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      visibilityState: "hidden",
    });
    const { TaskView } = await import("./TaskView");
    const initial = snapshotWithAuthoritativeTail(true);
    let tree!: ReactTestRenderer;
    act(() => {
      tree = create(<TaskView {...taskViewProps(initial)} />);
    });

    const updated = structuredClone(initial);
    const latestAgent = updated.chat.items.find((item) => item.message_id === "agent-later");
    if (latestAgent?.message.kind !== "agent_message" || latestAgent.message.parts[0]?.kind !== "text") {
      throw new Error("expected latest Agent text");
    }
    latestAgent.message.parts[0].text = "Latest update while hidden";
    act(() => {
      tree.update(
        <TaskView
          {...taskViewProps(updated)}
          liveTextPresentation={{
            agent: { messageId: "agent-later", eventToken: "cursor-hidden" },
          }}
        />,
      );
    });

    const rendered = JSON.stringify(tree.toJSON());
    expect(rendered).toContain("Latest update while hidden");
    expect(rendered).not.toContain("chat-streaming-caret");
  });

  it("waits for the matching Chat update when its live signal is reduced first", async () => {
    const { TaskView } = await import("./TaskView");
    const initial = snapshotWithAuthoritativeTail(false);
    const signal = {
      agent: { messageId: "agent-later", eventToken: "cursor-live-before-snapshot" },
    };
    let tree!: ReactTestRenderer;
    act(() => {
      tree = create(<TaskView {...taskViewProps(initial)} />);
    });
    act(() => {
      tree.update(<TaskView {...taskViewProps(initial)} liveTextPresentation={signal} />);
    });

    const updated = snapshotWithAuthoritativeTail(true);
    const latestAgent = updated.chat.items.find((item) => item.message_id === "agent-later");
    if (latestAgent?.message.kind !== "agent_message" || latestAgent.message.parts[0]?.kind !== "text") {
      throw new Error("expected latest Agent text");
    }
    latestAgent.message.parts[0].text = "Latest update received after signal";
    act(() => {
      tree.update(<TaskView {...taskViewProps(updated)} liveTextPresentation={signal} />);
    });

    const renderedTask = JSON.stringify(tree.toJSON());
    expect(renderedTask).not.toContain("received after signal");
    expect(renderedTask).toContain("chat-streaming-caret");
  });

  it("animates at most the latest message in each Agent and Thought channel", async () => {
    const { TaskView } = await import("./TaskView");
    const initial = snapshotWithAuthoritativeTail(false);
    initial.chat.items = [
      thoughtText("thought-old", "Old thought"),
      agentText("agent-latest", "Agent answer"),
      thoughtText("thought-latest", "Latest thought"),
    ];
    let tree!: ReactTestRenderer;
    act(() => {
      tree = create(<TaskView {...taskViewProps(initial)} />);
    });

    const lateOldThought = structuredClone(initial);
    const oldThought = lateOldThought.chat.items[0];
    if (oldThought?.message.kind !== "agent_message" || oldThought.message.parts[0]?.kind !== "text") {
      throw new Error("expected old Thought");
    }
    oldThought.message.parts[0].text = "Old thought arrived late";
    act(() => {
      tree.update(
        <TaskView
          {...taskViewProps(lateOldThought)}
          liveTextPresentation={{
            thought: { messageId: "thought-old", eventToken: "cursor-thought-old" },
          }}
        />,
      );
    });
    expect(JSON.stringify(tree.toJSON())).toContain("Old thought arrived late");
    expect(JSON.stringify(tree.toJSON())).not.toContain("chat-streaming-caret");

    const liveLatest = structuredClone(lateOldThought);
    const agent = liveLatest.chat.items[1];
    const thought = liveLatest.chat.items[2];
    if (agent?.message.kind !== "agent_message" || agent.message.parts[0]?.kind !== "text"
      || thought?.message.kind !== "agent_message" || thought.message.parts[0]?.kind !== "text") {
      throw new Error("expected latest Agent and Thought text");
    }
    agent.message.parts[0].text = "Agent answer live";
    thought.message.parts[0].text = "Latest thought live";
    act(() => {
      tree.update(
        <TaskView
          {...taskViewProps(liveLatest)}
          liveTextPresentation={{
            agent: { messageId: "agent-latest", eventToken: "cursor-agent-live" },
            thought: { messageId: "thought-latest", eventToken: "cursor-thought-live" },
          }}
        />,
      );
    });

    expect(JSON.stringify(tree.toJSON()).match(/chat-streaming-caret/g)).toHaveLength(2);
  });

  it("renders a task-open failure as a settled recoverable state", async () => {
    const { TaskLoadingView } = await import("./TaskView");
    const retry = vi.fn();
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(<TaskLoadingView error="Connection closed." onRetry={retry} />);
    });

    expect(tree.root.findByType("section").props["aria-label"]).toBe("Unable to open task");
    expect(tree.root.findAllByProps({ className: "working-status-dots" })).toHaveLength(0);
    expect(JSON.stringify(tree.toJSON())).toContain("Connection closed.");

    act(() => {
      tree.root.findByType("button").props.onClick();
    });
    expect(retry).toHaveBeenCalledOnce();
  });

  it("renders a missing routed Task without exposing the backend error as its heading", async () => {
    const { TaskLoadingView } = await import("./TaskView");
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(
        <TaskLoadingView
          error="task not found: task_unknown"
          errorKind="notFound"
        />,
      );
    });

    expect(tree.root.findByType("section").props["aria-label"]).toBe("Task not found");
    const rendered = JSON.stringify(tree.toJSON());
    expect(rendered).toContain("Task not found.");
    expect(rendered).toContain("This Task does not exist or is no longer available.");
    expect(rendered).not.toContain("task not found: task_unknown");
  });

  it("renders a Native Session writer conflict as an open-elsewhere state", async () => {
    const { TaskLoadingView } = await import("./TaskView");
    let tree!: ReactTestRenderer;
    const retry = vi.fn();

    act(() => {
      tree = create(
        <TaskLoadingView
          error="This session is open in another OpenAIDE window. Close it there, then try again."
          errorKind="conflict"
          onRetry={retry}
        />,
      );
    });

    expect(tree.root.findByType("section").props["aria-label"]).toBe("Session open elsewhere");
    const rendered = JSON.stringify(tree.toJSON());
    expect(rendered).toContain("Session open elsewhere.");
    expect(rendered).toContain("Close it there, then try again.");
    expect(rendered).not.toContain("Unable to open task.");
    const button = tree.root.findByType("button");
    expect(button.children).toEqual(["Try again"]);
    act(() => button.props.onClick());
    expect(retry).toHaveBeenCalledOnce();
  });

  it("uses the route-specific opening label", async () => {
    const { TaskLoadingView } = await import("./TaskView");
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(<TaskLoadingView label="Opening session" />);
    });

    expect(tree.root.findByType("section").props["aria-label"]).toBe("Opening session");
    expect(JSON.stringify(tree.toJSON())).toContain("Opening session");
  });

  it("announces a completed history generation only when it arrives after Task open", async () => {
    const { TaskView } = await import("./TaskView");
    const updated = snapshotWithAuthoritativeTail(true);
    updated.history_sync = { state: "updated", generation: 3 };
    updated.active_turn_started_at = String(Date.now() - 60_000);
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(<TaskView {...taskViewProps(updated)} />);
    });
    expect(JSON.stringify(tree.toJSON())).not.toContain("History updated");

    const syncing = snapshotWithAuthoritativeTail(true);
    syncing.history_sync = { state: "syncing", generation: 4 };
    const nextUpdate = snapshotWithAuthoritativeTail(true);
    nextUpdate.history_sync = { state: "updated", generation: 4 };
    act(() => {
      tree.update(<TaskView {...taskViewProps(syncing)} />);
    });
    act(() => {
      tree.update(<TaskView {...taskViewProps(nextUpdate)} />);
    });

    expect(JSON.stringify(tree.toJSON())).toContain("History updated");
    expect(tree.root.findAllByProps({ className: "working-status working-status-notice" })).toHaveLength(1);
    expect(tree.root.findAllByProps({ className: "working-status-dots" })).toHaveLength(0);
    expect(tree.root.findAllByProps({ className: "working-status-duration" })).toHaveLength(0);

    act(() => {
      vi.advanceTimersByTime(2_000);
    });
    // The notice ends here, and its words roll out of the status line before they leave the page.
    act(() => {
      vi.advanceTimersByTime(400);
    });
    expect(JSON.stringify(tree.toJSON())).not.toContain("History updated");

    act(() => {
      tree.update(<TaskView {...taskViewProps(nextUpdate)} />);
    });

    expect(JSON.stringify(tree.toJSON())).not.toContain("History updated");

    const openedTask = snapshotWithAuthoritativeTail(true);
    openedTask.task.task_id = "task-2";
    openedTask.chat.task_id = "task-2";
    openedTask.history_sync = { state: "updated", generation: 1 };
    act(() => {
      tree.update(<TaskView {...taskViewProps(openedTask)} />);
    });

    expect(JSON.stringify(tree.toJSON())).not.toContain("History updated");
  });

  it("offers an explicit reload when an inactive Task may have changed elsewhere", async () => {
    const { TaskView } = await import("./TaskView");
    const snapshot = snapshotWithAuthoritativeTail(true);
    snapshot.task.status = "inactive";
    snapshot.history_sync = { state: "reloadAvailable", generation: 3 };
    const onReloadNativeSession = vi.fn().mockResolvedValue(undefined);
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(<TaskView {...taskViewProps(snapshot)} onReloadNativeSession={onReloadNativeSession} />);
    });

    expect(JSON.stringify(tree.toJSON())).toContain("This Task may have changed elsewhere.");
    await act(async () => {
      tree.root.findByProps({ "aria-label": "Reload Task from Agent" }).props.onClick();
    });
    expect(onReloadNativeSession).toHaveBeenCalledTimes(1);
  });

  it("lists the commands holding a turn and stops one without ending the turn", async () => {
    const { TaskView } = await import("./TaskView");
    const held = snapshotWithAuthoritativeTail(true);
    held.task.status = "background";
    held.background_commands = [
      backgroundCommand("command-1", "npm run dev"),
      { ...backgroundCommand("command-2", "Watch the deploy"), kind_label: "monitor", paused: true },
    ];
    const onStopBackgroundCommand = vi.fn();
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(<TaskView {...taskViewProps(held)} onStopBackgroundCommand={onStopBackgroundCommand} />);
    });

    // Collapsed: the count alone, with no working indicator and the whole-turn Stop in the Composer.
    expect(JSON.stringify(tree.toJSON())).toContain("2 background commands running");
    expect(JSON.stringify(tree.toJSON())).not.toContain("npm run dev");
    expect(tree.root.findAllByProps({ className: "working-status-dots" })).toHaveLength(0);
    expect(tree.root.findAllByProps({ "aria-label": "Stop 2 background commands" }).length).toBeGreaterThan(0);

    act(() => tree.root.findByProps({ className: "background-commands-toggle" }).props.onClick());
    const expanded = JSON.stringify(tree.toJSON());
    expect(expanded).toContain("npm run dev");
    expect(expanded).toContain("Watch the deploy");
    expect(expanded).toContain("monitor");
    expect(expanded).toContain("Paused");

    act(() => tree.root.findByProps({ "aria-label": "Stop background command: Watch the deploy" }).props.onClick());
    expect(onStopBackgroundCommand).toHaveBeenCalledWith("command-2");

    const awaitingFollowup = { ...held, background_commands: [] };
    act(() => {
      tree.update(<TaskView {...taskViewProps(awaitingFollowup)} onStopBackgroundCommand={onStopBackgroundCommand} />);
    });
    expect(JSON.stringify(tree.toJSON())).toContain("Background command finished");
    expect(tree.root.findAllByProps({ "aria-label": "Stop task" }).length).toBeGreaterThan(0);
  });

  it("groups the only background command above the working indicator and keeps a failed stop on it", async () => {
    const { TaskView } = await import("./TaskView");
    const working = snapshotWithAuthoritativeTail(true);
    working.active_turn_started_at = String(Date.now() - 60_000);
    working.background_commands = [backgroundCommand("command-1", "npm run dev")];
    const onStopBackgroundCommand = vi.fn();
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(<TaskView {...taskViewProps(working)} onStopBackgroundCommand={onStopBackgroundCommand} />);
    });

    const rendered = JSON.stringify(tree.toJSON());
    expect(rendered).toContain("1 background command running");
    expect(rendered).not.toContain("npm run dev");
    expect(rendered.indexOf("background-commands")).toBeLessThan(rendered.indexOf("working-status-dots"));
    expect(tree.root.findAllByProps({ className: "working-status-dots" })).toHaveLength(1);
    expect(tree.root.findAllByProps({ "aria-label": "Stop task" }).length).toBeGreaterThan(0);

    const failed = { ...working, background_commands: [{ ...working.background_commands[0], stop_failed: true }] };
    act(() => {
      tree.update(<TaskView {...taskViewProps(failed)} onStopBackgroundCommand={onStopBackgroundCommand} />);
    });
    act(() => tree.root.findByProps({ className: "background-commands-toggle" }).props.onClick());
    expect(JSON.stringify(tree.toJSON())).toContain("Couldn't stop");
    act(() => tree.root.findByProps({ "aria-label": "Stop background command: npm run dev" }).props.onClick());
    expect(onStopBackgroundCommand).toHaveBeenCalledWith("command-1");
  });

  it("presents a bare waiting fallback as blocked instead of working", async () => {
    const { TaskView } = await import("./TaskView");
    const waiting = snapshotWithAuthoritativeTail(true);
    waiting.task.status = "waiting";
    waiting.active_turn_started_at = String(Date.now() - 60_000);
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(<TaskView {...taskViewProps(waiting)} />);
    });

    expect(JSON.stringify(tree.toJSON())).toContain("Permission needed");
    expect(tree.root.findAllByProps({ className: "working-status working-status-blocked" })).toHaveLength(1);
    expect(tree.root.findAllByProps({ className: "working-status-dots" })).toHaveLength(0);
    expect(tree.root.findAllByProps({ className: "working-status-duration" })).toHaveLength(0);
  });

  it("does not duplicate a send-capability interruption in the status footer", async () => {
    const { TaskView } = await import("./TaskView");
    const blocked = snapshotWithAuthoritativeTail(true);
    blocked.task.status = "waiting";
    blocked.chat.items.push(interruptionMessage(
      "app-server-send-capability",
      "Sending is not available.",
    ));
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(<TaskView {...taskViewProps(blocked)} />);
    });

    expect(JSON.stringify(tree.toJSON())).toContain("Sending is not available.");
    expect(tree.root.findAll((node) => (
      typeof node.props.className === "string"
      && node.props.className.split(" ").includes("working-status")
    ))).toHaveLength(0);
  });

  it("does not label a preparation interruption as permission work", async () => {
    const { TaskView } = await import("./TaskView");
    const blocked = snapshotWithAuthoritativeTail(true);
    blocked.task.status = "waiting";
    blocked.chat.items.push(interruptionMessage(
      "app-server-preparation-blocked",
      "Choose a workspace to continue.",
    ));
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(<TaskView {...taskViewProps(blocked)} />);
    });

    expect(JSON.stringify(tree.toJSON())).toContain("Choose a workspace to continue.");
    expect(JSON.stringify(tree.toJSON())).not.toContain("Permission needed");
    expect(tree.root.findAll((node) => (
      typeof node.props.className === "string"
      && node.props.className.split(" ").includes("working-status")
    ))).toHaveLength(0);
  });

  it("locks Agent configuration while the Task subscription is unavailable", async () => {
    const { TaskView } = await import("./TaskView");
    const snapshot = snapshotWithAuthoritativeTail(true);
    snapshot.agent_config = {
      agent_id: "codex",
      status: "ready",
      options: [{
        kind: "select", current_value: { type: "id", value: "off" },
        id: "fast-mode",
        label: "Fast mode",
        values: [
          { id: "off", label: "Off" },
          { id: "on", label: "On" },
        ],
      }],
    };
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(<TaskView {...taskViewProps(snapshot)} backendReady={false} />);
    });

    const configControl = tree.root.find((node) =>
      typeof node.props.className === "string"
      && node.props.className.split(/\s+/).includes("composer-config-control"));
    expect(configControl.props.disabled).toBe(true);
  });

  it("shows managed integration activity while a saved Codex Task restores its options", async () => {
    const { TaskView } = await import("./TaskView");
    const snapshot = snapshotWithAuthoritativeTail(true);
    snapshot.agent_config = {
      agent_id: "codex",
      status: "loading",
      options: [],
    };
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(
        <TaskView
          {...taskViewProps(snapshot)}
          agents={[{
            id: "codex",
            label: "Codex",
            description: "Codex Agent",
            icon: "openai",
            status: "installing",
          }]}
        />,
      );
    });

    const rendered = JSON.stringify(tree.toJSON());
    expect(rendered).toContain("Installing the Codex integration…");
    expect(rendered).not.toContain("Loading options…");
  });

  it("keeps the Agent identity in the header when there are no subagent histories", async () => {
    // The header shows the Agent's configured icon unless a subagent navigator replaces it, so
    // an Agent with no subagents must not lose its identity to an empty navigator.
    const { TaskView } = await import("./TaskView");
    const snapshot = snapshotWithAuthoritativeTail(true);
    snapshot.task.agent_id = "custom.retired";
    snapshot.task.agent_name = "Retired Agent";
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(
        <TaskView {...taskViewProps(snapshot)} agentIcons={{ "custom.retired": "sparkles" }} />,
      );
    });

    const identity = tree.root.findAllByProps({ className: "task-header-agent" });
    expect(identity).toHaveLength(1);
    expect(identity[0].findAllByProps({ icon: "sparkles" })).toHaveLength(1);
    expect(tree.root.findAllByProps({ className: "subagent-switcher-trigger" })).toHaveLength(0);
  });

  it("keeps permission handling available during unrelated Backend recovery", async () => {
    const { TaskView } = await import("./TaskView");
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(
        <TaskView
          {...taskViewProps(snapshotWithAuthoritativeTail(true))}
          backendReady={false}
          taskMutationReady
          onPermissionPolicyChange={vi.fn(async () => undefined)}
        />,
      );
    });

    const permissionControl = tree.root.findByProps({
      "aria-label": "Permission handling: Ask every time",
    });
    expect(permissionControl.props.disabled).toBe(false);
  });

  it("explains when permission handling is unavailable for the active Task", async () => {
    const { TaskView } = await import("./TaskView");
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(
        <TaskView
          {...taskViewProps(snapshotWithAuthoritativeTail(true))}
          taskMutationReady={false}
          onPermissionPolicyChange={vi.fn(async () => undefined)}
        />,
      );
    });

    const permissionControl = tree.root.findByProps({
      "aria-label": "Permission handling: Ask every time",
    });
    expect(permissionControl.props.disabled).toBe(true);
    expect(permissionControl.props.title).toBe(
      "Permission handling is unavailable until this Task is connected.",
    );
  });

  it("locks Configuration Options until the correlated change settles", async () => {
    const { TaskView } = await import("./TaskView");
    const snapshot = snapshotWithAuthoritativeTail(true);
    snapshot.agent_config = {
      agent_id: "codex",
      status: "ready",
      pending_change: {
        mutation_id: "mutation-1",
        option_id: "fast-mode",
        requested_value: { type: "id", value: "on" },
      },
      options: [{
        kind: "select", current_value: { type: "id", value: "off" },
        id: "fast-mode",
        label: "Fast mode",
        values: [
          { id: "off", label: "Off" },
          { id: "on", label: "On" },
        ],
      }],
    };
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(<TaskView {...taskViewProps(snapshot)} backendReady />);
    });

    const configControl = tree.root.find((node) =>
      typeof node.props.className === "string"
      && node.props.className.split(/\s+/).includes("composer-config-control"));
    expect(configControl.props.disabled).toBe(true);
  });

  it("renders an active request after the newest durable Chat row", async () => {
    const { TaskView } = await import("./TaskView");
    const current = snapshotWithAuthoritativeTail(true);
    current.active_requests = [{
      cursor: "pending-request-1",
      identity: "pending-request-1",
      message_id: "pending-request-1",
      message_type: "permission",
      message: {
        kind: "permission",
        id: "pending-request-1",
        request_id: "request-1",
        app_server_request_id: "request-1",
        title: "Approve final command",
        tool_call: { id: "tool-pending", title: "Final command", kind: "execute" },
        state: "pending",
        created_at: "2026-07-13T00:00:04Z",
        options: [{ id: "allow", label: "Allow", kind: "allow_once" }],
      },
    }, {
      cursor: "pending-request-2",
      identity: "pending-request-2",
      message_id: "pending-request-2",
      message_type: "permission",
      message: {
        kind: "permission",
        id: "pending-request-2",
        request_id: "request-2",
        app_server_request_id: "request-2",
        title: "Approve final command again",
        tool_call: { id: "tool-pending", title: "Final command", kind: "execute" },
        state: "pending",
        created_at: "2026-07-13T00:00:05Z",
        options: [{ id: "allow", label: "Allow", kind: "allow_once" }],
      },
    }];

    let tree!: ReactTestRenderer;
    act(() => {
      tree = create(<TaskView {...taskViewProps(current)} />);
    });

    const rendered = JSON.stringify(tree.toJSON());
    expect(rendered.indexOf("Final command")).toBeGreaterThan(rendered.indexOf("Latest update"));
    expect(rendered.match(/Approval required/g)).toHaveLength(1);
    const queueLabel = tree.root.findByProps({ className: "permission-queue" });
    expect(queueLabel.children.join("")).toBe("1 more pending");
  });

  it("keeps a draft editable while the Task subscription reconnects", async () => {
    const { TaskView } = await import("./TaskView");
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(
        <TaskView
          {...taskViewProps(snapshotWithAuthoritativeTail(true))}
          backendConnectionState={{ status: "reconnecting", message: "Connection closed." }}
          backendReady={false}
          taskInput={{ prompt: "Keep this draft", context: [] }}
        />,
      );
    });

    expect(JSON.stringify(tree.toJSON())).not.toContain("Reconnecting to App Server.");
    const editor = tree.root.findByProps({ role: "textbox", "aria-label": "Message" });
    expect(editor.props.contentEditable).toBe("plaintext-only");
    expect(editor.props["aria-placeholder"]).toBe("Send follow-up");
    expect(tree.root.findByProps({ "aria-label": "Send message" }).props.disabled).toBe(true);
    const rendered = JSON.stringify(tree.toJSON());
    expect(rendered).toContain("Reconnecting");
    expect(rendered).toContain("Draft saved");
    expect(rendered).not.toContain("Reconnecting to App Server.");
    expect(tree.root.findByProps({ className: "composer-footer-status" }).props["data-delayed"]).toBe(true);
    expect(rendered).not.toContain("Connection closed.");
  });

  it("shows cached task history with an in-place retry when task refresh fails", async () => {
    const { TaskView } = await import("./TaskView");
    const retry = vi.fn();
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(
        <TaskView
          {...taskViewProps(snapshotWithAuthoritativeTail(true))}
          backendConnectionState={{ status: "unavailable", message: "Connection closed." }}
          backendReady={false}
          onRetryConnection={retry}
          taskInput={{ prompt: "Keep this draft", context: [] }}
        />,
      );
    });

    const rendered = JSON.stringify(tree.toJSON());
    expect(rendered).toContain("Unable to refresh task.");
    expect(rendered).toContain("Disconnected");
    expect(rendered).not.toContain("Reconnecting");
    expect(tree.root.findByProps({ className: "composer-footer-status" }).props["data-delayed"]).toBeUndefined();
    expect(rendered).toContain("Earlier response");
    expect(rendered).toContain("Connection closed.");
    expect(tree.root.findByProps({ role: "textbox", "aria-label": "Message" }).props.contentEditable).toBe("plaintext-only");
    const retryButton = tree.root.find((node) => node.type === "button" && node.children.includes("Retry"));
    act(() => retryButton.props.onClick());
    expect(retry).toHaveBeenCalledOnce();
  });

  it("blocks new Images and explains an existing Image draft when the Agent lacks capability", async () => {
    const { TaskView } = await import("./TaskView");
    const snapshot = snapshotWithAuthoritativeTail(true);
    snapshot.task.status = "inactive";
    snapshot.input_capabilities = { image: false };
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(
        <TaskView
          {...taskViewProps(snapshot)}
          taskInput={{
            prompt: "what about now?",
            context: [{
              kind: "image",
              label: "screenshot.png",
              local_id: "image-1",
              preview_url: "data:image/png;base64,aW1hZ2U=",
              payload: { data: "aW1hZ2U=", mimeType: "image/png" },
            }],
          }}
        />,
      );
    });

    const imageStatus = tree.root.findByProps({ className: "context-token-status error" });
    expect(imageStatus.children.filter((child) => typeof child === "string").join("")).toBe(
      "Images aren’t supported by Codex",
    );
    expect(tree.root.findByProps({ "aria-label": "Add context" }).props.disabled).toBe(true);
    expect(tree.root.findByProps({ "aria-label": "Send message" }).props.disabled).toBe(true);
  });

  it("allows a file-only follow-up when the Agent does not accept Images", async () => {
    const { TaskView } = await import("./TaskView");
    const snapshot = snapshotWithAuthoritativeTail(true);
    snapshot.task.status = "inactive";
    snapshot.input_capabilities = { image: false };
    let tree!: ReactTestRenderer;

    act(() => {
      tree = create(
        <TaskView
          {...taskViewProps(snapshot)}
          taskInput={{
            prompt: "",
            context: [{
              kind: "file",
              label: "model.bin",
              local_id: "file-1",
              app_server_handle_id: "attachment-handle-1" as never,
            }],
          }}
        />,
      );
    });

    expect(JSON.stringify(tree.toJSON())).not.toContain("does not accept images");
    expect(JSON.stringify(tree.toJSON())).not.toContain("Attached context is not ready");
    expect(tree.root.findByProps({ "aria-label": "Send message" }).props.disabled).toBe(false);
  });
});

function taskViewProps(snapshot: TaskSnapshot) {
  return {
    backendReady: true,
    chatPageState: undefined,
    intents: {
      changePrompt: vi.fn(),
      recordScroll: vi.fn(),
      refreshWorkspace: vi.fn(),
      reportAttachmentError: vi.fn(),
    },
    onCancel: vi.fn(),
    onLoadChatPage: vi.fn(),
    onSubscribeToolDetail: vi.fn(() => vi.fn()),
    onPermissionRespond: vi.fn(),
    onRevealAttachment: vi.fn(),
    onRemoveAttachment: vi.fn(),
    onSendPrompt: vi.fn(),
    onSelectConfigOption: vi.fn(),
    permissionResponses: {},
    snapshot,
    taskInput: { prompt: "", context: [] },
    toolDetails: {},
    submitShortcut: "mod_enter" as const,
  };
}

function snapshotWithAuthoritativeTail(includeTail: boolean): TaskSnapshot {
  const revision = includeTail ? 4 : 1;
  const items: ChatMessage[] = [agentText("agent-streaming", "Earlier response")];
  if (includeTail) {
    items.push(
      agentText("agent-later", "Latest update"),
      {
        cursor: "user-steer",
        identity: "user-steer",
        message_id: "user-steer",
        message_type: "user",
        message: {
          kind: "user",
          id: "user-steer",
          text: "Steered follow-up",
          created_at: "2026-07-12T00:00:01Z",
        },
      },
      {
        cursor: "tool-running",
        identity: "tool-running",
        message_id: "tool-running",
        message_type: "activity",
        message: {
          kind: "activity",
          id: "tool-running",
          title: "Run tests",
          status: "running",
          created_at: "2026-07-12T00:00:02Z",
          collapsed: true,
          steps: [{ kind: "tool", name: "execute", status: "running", input_summary: "npm test" }],
        },
      },
    );
  }

  return {
    lifecycle: "open",
    permission_policy: "ask_every_time",
    task: {
      task_id: "task-1",
      title: "Task",
      status: "active",
      task_version: revision,
      message_history_version: revision,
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
    history_sync: { state: "idle", generation: 0 },
    chat: {
      task_id: "task-1",
      items,
      has_before: false,
      has_messages: true,
      total_count: items.length,
      version: revision,
    },
    active_requests: [],
    send_capability: { state: "ready" },
    settings_summary: { agent_id: "codex", isolation: "local" },
    revision,
  };
}

function backgroundCommand(commandId: string, description: string): BackgroundCommand {
  return {
    command_id: commandId,
    description,
    started_at: String(Date.now() - 5_000),
    paused: false,
    can_stop: true,
    stop_failed: false,
  };
}

function agentText(messageId: string, text: string): ChatMessage {
  return {
    cursor: messageId,
    identity: messageId,
    message_id: messageId,
    message_type: "agent_message",
    message: {
      kind: "agent_message",
      id: messageId,
      role: "agent",
      parts: [{ kind: "text", text }],
      created_at: "2026-07-12T00:00:00Z",
    },
  };
}

function thoughtText(messageId: string, text: string): ChatMessage {
  return {
    cursor: messageId,
    identity: messageId,
    message_id: messageId,
    message_type: "agent_message",
    message: {
      kind: "agent_message",
      id: messageId,
      role: "thought",
      parts: [{ kind: "text", text }],
      created_at: "2026-07-12T00:00:00Z",
    },
  };
}

function interruptionMessage(messageId: string, message: string): ChatMessage {
  return {
    cursor: messageId,
    identity: messageId,
    message_id: messageId,
    message_type: "interruption",
    message: {
      kind: "interruption",
      id: messageId,
      reason: "backend_unavailable",
      message,
      created_at: "2026-07-12T00:00:00Z",
      recoverable: true,
    },
  };
}
