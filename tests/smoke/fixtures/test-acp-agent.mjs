#!/usr/bin/env node

import readline from "node:readline";
import { released } from "./gate.mjs";
import { encodedPng } from "./png.mjs";

const sessions = new Map();
const history = new Map();
const pendingClientRequests = new Map();
const supportsNativeSubagents = process.argv.includes("--native-subagents");
let nativeSubagentsNegotiated = false;
let messagePhasesRequested = false;
/** Released-form child session id to its parent session id. */
const releasedChildren = new Map();
const nativeSessionScenario = process.argv.includes("--active-writer") ? "active-writer" : undefined;
let nextSession = 1;
let nextClientRequest = 1;

const input = readline.createInterface({ input: process.stdin });
input.on("line", (line) => {
  let message;
  try {
    message = JSON.parse(line);
  } catch (error) {
    log(`invalid input: ${error.message}`);
    return;
  }

  if (message.method) {
    void handleRequestOrNotification(message).catch((error) => {
      log(`${message.method} failed: ${error.stack ?? error.message}`);
      if (message.id !== undefined) respondError(message.id, -32603, error.message);
    });
    return;
  }

  const pending = pendingClientRequests.get(String(message.id));
  if (!pending) return;
  pendingClientRequests.delete(String(message.id));
  if (message.error) pending.reject(new Error(message.error.message ?? "Client request failed"));
  else pending.resolve(message.result);
});

async function handleRequestOrNotification(message) {
  const params = message.params ?? {};
  switch (message.method) {
    case "initialize":
      messagePhasesRequested = params.clientCapabilities?._meta?.openaide?.messagePhase === true;
      nativeSubagentsNegotiated = supportsNativeSubagents
        && params.clientCapabilities?.subagents !== undefined;
      respond(message.id, {
        protocolVersion: params.protocolVersion ?? 1,
        agentCapabilities: {
          loadSession: true,
          promptCapabilities: { image: true, embeddedContext: true },
          sessionCapabilities: {
            close: {}, list: {}, delete: {},
            ...(supportsNativeSubagents ? { subagents: {} } : {}),
          },
        },
        authMethods: [],
        agentInfo: { name: "OpenAIDE Test Agent", version: "1" },
      });
      break;
    case "session/new":
      createSession(message);
      break;
    case "session/load":
      loadSession(message);
      break;
    case "session/list":
      respond(message.id, {
        // The conflict scenario adds one external session; it must not hide real history.
        sessions: [
          ...history.values(),
          ...(nativeSessionScenario === "active-writer" ? [{
            sessionId: "smoke-active-writer-session",
            cwd: params.cwd,
            title: "Session open elsewhere",
          }] : []),
        ].filter((session) => !params.cwd || session.cwd === params.cwd),
      });
      break;
    case "session/set_config_option":
      setConfigOption(message);
      break;
    case "session/prompt":
      // Prompt work remains asynchronous so another prompt, a permission response,
      // or cancellation can cross the same real ACP connection while it is active.
      void runPrompt(message);
      break;
    case "session/cancel":
      cancelSession(params.sessionId);
      break;
    case "session/delete":
      cancelSession(params.sessionId);
      sessions.delete(params.sessionId);
      history.delete(params.sessionId);
      respond(message.id, {});
      break;
    case "session/close":
      sessions.delete(params.sessionId);
      respond(message.id, {});
      break;
    default:
      if (message.id !== undefined) respondError(message.id, -32601, `Unknown method: ${message.method}`);
  }
}

function createSession(message) {
  const sessionId = `smoke-session-${nextSession++}`;
  sessions.set(sessionId, { activePrompts: new Map(), promptCount: 0 });
  history.set(sessionId, { sessionId, cwd: message.params.cwd, title: "Smoke session" });
  respond(message.id, {
    sessionId,
    configOptions: configOptions("balanced"),
  });
  update(sessionId, {
    sessionUpdate: "available_commands_update",
    availableCommands: [
      { name: "permission", description: "Exercise a live ACP permission request." },
      { name: "hold", description: "Keep a prompt active for steering and cancellation." },
      {
        name: "describe-release",
        description: "Write reviewer-facing release notes from branch context, verification output, and explicit deployment requirements.",
      },
    ],
  });
}

function loadSession(message) {
  const sessionId = message.params.sessionId;
  if (sessionId === "smoke-active-writer-session") {
    respondError(
      message.id,
      -32603,
      'Internal error: {"details":"thread smoke-active-writer already has an active writer"}',
    );
    return;
  }
  sessions.set(sessionId, { activePrompts: new Map(), promptCount: 0 });
  textUpdate(sessionId, "user_message_chunk", "Earlier question", "replay-user");
  textUpdate(sessionId, "agent_thought_chunk", "Earlier reasoning", "replay-thought");
  textUpdate(sessionId, "agent_message_chunk", "Earlier answer", "replay-agent");
  respond(message.id, { configOptions: configOptions("balanced") });
}

function setConfigOption(message) {
  const value = message.params.value;
  const options = configOptions(value);
  update(message.params.sessionId, {
    sessionUpdate: "config_option_update",
    configOptions: options,
  });
  respond(message.id, { configOptions: options });
}

async function runPrompt(message) {
  const sessionId = message.params.sessionId;
  const session = sessions.get(sessionId);
  if (!session) {
    respondError(message.id, -32000, `Unknown session: ${sessionId}`);
    return;
  }
  session.promptCount += 1;
  const promptNumber = session.promptCount;
  const text = promptText(message.params.prompt);
  const prompt = { id: message.id, cancelled: false };
  session.activePrompts.set(String(message.id), prompt);

  if (text.includes("smoke:message-phase")) {
    const report = (id, phase, value) => update(sessionId, {
      sessionUpdate: "agent_message_chunk", messageId: `${id}-${promptNumber}`,
      content: { type: "text", text: value },
      ...(messagePhasesRequested ? { _meta: { codex: { phase } } } : {}),
    });
    report("before", "commentary", "Checking the project.");
    toolUpdate(sessionId, {
      sessionUpdate: "tool_call", toolCallId: `phase-read-${promptNumber}`,
      title: "Read README.md", kind: "read", status: "completed", rawInput: { path: "README.md" },
    });
    report("after", "commentary", "Found the documentation.");
    // Holds the notes on screen, as they look while the Agent works, until the answer starts.
    await released("message-phase-answer");
    if (prompt.cancelled) return;
    report("answer", "final_answer", "The guide is ready.");
    await released("message-phase");
    if (prompt.cancelled) return;
    session.activePrompts.delete(String(message.id));
    if (text.includes("fail")) respondError(message.id, -32603, "Test failure");
    else respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    return;
  }

  if (text.includes("smoke:native-subagents")) {
    if (!nativeSubagentsNegotiated) {
      textUpdate(sessionId, "agent_message_chunk", "Native Subagent capability was not negotiated");
    } else {
      const childId = `${sessionId}:reviewer:${promptNumber}`;
      const nestedId = `${childId}:details`;
      update(sessionId, {
        sessionUpdate: "subagent_update", sessionId: childId,
        title: "Reviewer", description: "Review the implementation",
        state: { state: "running" },
        _meta: { claudeCode: { nativeSubagent: { type: "reviewer", model: "test-model" } } },
      });
      textUpdate(childId, "agent_thought_chunk", "Checking the implementation", "child-thought");
      update(childId, {
        sessionUpdate: "subagent_update", sessionId: nestedId,
        title: "Detail reviewer",
        description: "Check a nested detail with a delegated task longer than a phone-width inspection bar",
        state: { state: "running" },
      });
      textUpdate(nestedId, "agent_message_chunk", "Nested review result", "nested-result");
      update(childId, {
        sessionUpdate: "subagent_update", sessionId: nestedId,
        state: { state: "idle", stopReason: "end_turn" },
      });
      textUpdate(childId, "agent_message_chunk", "Child review result", "child-result");
      update(sessionId, {
        sessionUpdate: "subagent_update", sessionId: childId,
        state: { state: "idle", stopReason: "end_turn" },
      });
      textUpdate(sessionId, "agent_message_chunk", "Main review result", `main-${promptNumber}`);
    }
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }

  if (text.includes("smoke:released-subagents")) {
    if (!nativeSubagentsNegotiated) {
      textUpdate(sessionId, "agent_message_chunk", "Native Subagent capability was not negotiated");
    } else {
      // The released ACP form: the parent announces each child with subagent_update,
      // and the delegated prompt reaches the child as a session_message.
      const finished = `${sessionId}:researcher:${promptNumber}`;
      const running = `${sessionId}:explorer:${promptNumber}`;
      for (const [childId, title, task] of [
        [finished, "Researcher", "Survey the code"],
        [running, "Explorer", "Explore the history"],
      ]) {
        releasedChildren.set(childId, sessionId);
        update(sessionId, {
          sessionUpdate: "subagent_update", sessionId: childId, title, description: task,
          capabilities: { cancel: {} }, state: { state: "running" },
        });
        update(childId, {
          sessionUpdate: "session_message", messageId: `${childId}:prompt`,
          senderSessionId: sessionId, recipientSessionId: childId,
          content: [{ type: "text", text: `${task} please` }],
        });
      }
      textUpdate(finished, "agent_message_chunk", "Survey result", "survey-result");
      update(sessionId, {
        sessionUpdate: "subagent_update", sessionId: finished,
        state: { state: "idle", stopReason: "end_turn" },
      });
      textUpdate(sessionId, "agent_message_chunk", "Main delegation result", `main-${promptNumber}`);
    }
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }

  if (text.includes("smoke:agent-image")) {
    update(sessionId, {
      sessionUpdate: "agent_message_chunk",
      messageId: `agent-image-${promptNumber}`,
      content: { type: "image", mimeType: "image/png", data: encodedPng(60, 120).toString("base64") },
    });
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }

  if (text.includes("smoke:phone-file-link")) {
    for (let index = 0; index < 30; index++) {
      textUpdate(sessionId, "agent_message_chunk",
        `Section ${index}. ` + "A paragraph of chat history. ".repeat(18)
          + (index === 27 ? "\n\n[Read instructions](README.md)" : ""),
        `agent-${promptNumber}-${index}`);
    }
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }
  if (text.includes("smoke:file-viewer-layout")) {
    const downloadPath = text.split("\n")
      .find((line) => line.startsWith("download-file:"))?.slice("download-file:".length);
    update(sessionId, {
      sessionUpdate: "plan",
      entries: [
        { content: "Open the workspace README", priority: "high", status: "completed" },
        { content: "Inspect File Viewer layout", priority: "medium", status: "in_progress" },
        { content: "Return to Chat", priority: "low", status: "pending" },
      ],
    });
    textUpdate(
      sessionId,
      "agent_message_chunk",
      "Open [README.md](README.md) to inspect the file."
        + (downloadPath ? `\n\n[Build](<${downloadPath}>)` : ""),
      `agent-${promptNumber}`,
    );
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }
  if (text.includes("smoke:long-plan-layout")) {
    update(sessionId, {
      sessionUpdate: "plan",
      entries: [
        { content: "Establish the overall objective, boundaries, assumptions, and desired result for this demonstration task before beginning the work.", priority: "medium", status: "in_progress" },
        { content: "Gather the basic information and context needed to understand the demonstration task while distinguishing confirmed facts from assumptions.", priority: "medium", status: "pending" },
        { content: "Identify the expected dependencies, possible blockers, and decision points that could affect the order of work or require later validation.", priority: "medium", status: "pending" },
        { content: "Break the task into a simple sequence of steps, verify those steps remain feasible, and record meaningful progress as each step changes.", priority: "medium", status: "pending" },
        { content: "Perform the planned activities in sequence while keeping the remaining steps accurate when new information changes the original assumptions.", priority: "medium", status: "pending" },
        { content: "Review the completed work by checking whether the result satisfies the original objective and whether any important part remains unfinished.", priority: "medium", status: "pending" },
        { content: "Summarize the outcome of the demonstration, including what was completed, what was verified, and what limitations or follow-up actions remain.", priority: "medium", status: "pending" },
      ],
    });
    textUpdate(
      sessionId,
      "agent_message_chunk",
      "Long Plan rendered",
      `agent-${promptNumber}`,
    );
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }
  if (text.includes("smoke:navigation-long-message")) {
    textUpdate(
      sessionId,
      "agent_message_chunk",
      Array.from(
        { length: 240 },
        (_, index) => `Navigation performance paragraph ${index + 1}. This deliberately tall response exercises virtualized destination measurement.`,
      ).join("\n\n"),
      `agent-${promptNumber}`,
    );
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }
  if (text.includes("smoke:hold")) {
    textUpdate(sessionId, "agent_message_chunk", "Waiting for steering", `agent-${promptNumber}`);
    return;
  }
  if (text.includes("smoke:permission")) {
    await permissionScenario(sessionId, message, promptNumber);
    session.activePrompts.delete(String(message.id));
    return;
  }
  if (text.includes("smoke:question")) {
    const answer = await requestClient("elicitation/create", {
      sessionId,
      mode: "form",
      message: "Name the project",
      requestedSchema: {
        type: "object",
        properties: {
          projectName: {
            type: "string",
            title: "Project name",
            description: "Used only by the deterministic smoke scenario.",
            minLength: 1,
          },
        },
        required: ["projectName"],
      },
    });
    const value = answer?.action === "accept" ? answer.content?.projectName : "cancelled";
    textUpdate(sessionId, "agent_message_chunk", `Question result: ${value}`, `agent-${promptNumber}`);
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }
  if (text.includes("smoke:code-block-copy")) {
    textUpdate(
      sessionId,
      "agent_message_chunk",
      "Use `inline` first.\n\n```ts\nconst first = true;\n```\n\n```py\ndef second():\n    return 2\n```",
      `agent-${promptNumber}`,
    );
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }
  if (text.includes("smoke:wide-diagram")) {
    const diagram = [
      "┌─────┬──────┬───────┐   ┌─────┬───────┐   ┌─────┬───────┐",
      "│Shell│Client│Server │   │Shell│Server │   │Shell│Driver │",
      "├─────┴──────┴───────┤   ├─────┴───────┤   ├─────┴───────┤",
      "│ queue   events     │   │ queue       │   │ queue       │",
      "│ store              │←─→│ store       │   │ store       │",
      "├────────────────────┤   ├─────────────┤   ├─────────────┤",
      "│ Agent              │   │ Agent       │   │ Agent       │",
      "└────────────────────┘   └─────────────┘   └─────────────┘",
    ].join("\n");
    textUpdate(sessionId, "agent_message_chunk", `Three layouts:\n\n\`\`\`\n${diagram}\n\`\`\``, `agent-${promptNumber}`);
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }
  if (text.includes("smoke:footer-after-list")) {
    textUpdate(
      sessionId,
      "agent_message_chunk",
      "Two questions are still open:\n\n- **First:** a short item.\n- **Second:** should the reply's last line stay readable beside its duration and `deploy/local-web.env`?",
      `agent-${promptNumber}`,
    );
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }
  if (text.includes("smoke:mermaid-preview")) {
    textUpdate(
      sessionId,
      "agent_message_chunk",
      "```mermaid\nflowchart TD\n  A[Lost Robot Wakes Up] --> B{Battery Level?}\n  B -->|High| C[Explore the Moon]\n  B -->|Low| D[Search for Charger]\n  C --> E{Finds Signal?}\n  E -->|Yes| F[Contact Earth]\n  E -->|No| G[Build Giant Antenna]\n  D --> H[Recharge]\n  F --> I[Mission Complete]\n  G --> I\n  H --> C\n```",
      `agent-${promptNumber}`,
    );
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }
  if (text.includes("smoke:mermaid-streaming")) {
    textUpdate(
      sessionId,
      "agent_message_chunk",
      "```mermaid\nflowchart LR\n  A[Streaming] --> B[Complete]\n```",
      `agent-${promptNumber}`,
    );
    await released("mermaid-streaming");
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }
  if (text.includes("smoke:quote-selection")) {
    textUpdate(
      sessionId,
      "agent_message_chunk",
      "Start with [linked text](https://example.com) and `inline`.\n\n```ts\nconst selected = true;\nconst next = 2;\n```\n\nFinal paragraph ends here",
      `agent-${promptNumber}`,
    );
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }
  if (text.includes("smoke:streaming-link-click")) {
    textUpdate(
      sessionId,
      "agent_message_chunk",
      "[Streaming link](https://example.com)\n\nFirst paragraph.",
      `agent-${promptNumber}`,
    );
    await released("streaming-link-pressed");
    textUpdate(
      sessionId,
      "agent_message_chunk",
      "\n\nSecond paragraph arrives while the link is pressed.",
      `agent-${promptNumber}`,
    );
    await released("streaming-link-clicked");
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }
  if (text.includes("smoke:context-usage-curve")) {
    update(sessionId, {
      sessionUpdate: "usage_update",
      used: 31_000,
      size: 258_400,
      cost: { amount: 0.42, currency: "USD" },
    });
    textUpdate(sessionId, "agent_message_chunk", "Context usage rendered", `agent-${promptNumber}`);
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }
  if (text.includes("smoke:activity-row-spacing")) {
    const readToolCallId = `activity-read-${promptNumber}`;
    toolUpdate(sessionId, {
      sessionUpdate: "tool_call",
      toolCallId: readToolCallId,
      title: "Read activity fixture",
      kind: "read",
      status: "in_progress",
      rawInput: { path: "README.md" },
    });
    toolUpdate(sessionId, {
      sessionUpdate: "tool_call_update",
      toolCallId: readToolCallId,
      status: "completed",
      content: [{ type: "content", content: { type: "text", text: "fixture output" } }],
      rawOutput: { ok: true },
    });
    toolUpdate(sessionId, {
      sessionUpdate: "tool_call",
      toolCallId: `activity-empty-${promptNumber}`,
      title: "Wait for subagents",
      kind: "other",
      status: "completed",
    });
    textUpdate(sessionId, "agent_message_chunk", "Activity rows rendered", `agent-${promptNumber}`);
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }

  if (session.activePrompts.size > 1) {
    textUpdate(sessionId, "agent_message_chunk", `Steering received: ${text}`, `agent-${promptNumber}`);
    respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
    session.activePrompts.delete(String(message.id));
    return;
  }

  textUpdate(sessionId, "agent_thought_chunk", "Inspecting ", `thought-${promptNumber}`);
  await paceFrame();
  textUpdate(sessionId, "agent_thought_chunk", "the request", `thought-${promptNumber}`);
  toolUpdate(sessionId, {
    sessionUpdate: "tool_call",
    toolCallId: `tool-${promptNumber}`,
    title: "Read smoke fixture",
    kind: "read",
    status: "in_progress",
    rawInput: { path: "README.md" },
  });
  await paceFrame();
  toolUpdate(sessionId, {
    sessionUpdate: "tool_call_update",
    toolCallId: `tool-${promptNumber}`,
    status: "completed",
    content: [{ type: "content", content: { type: "text", text: "fixture output" } }],
    rawOutput: { ok: true },
  });
  textUpdate(sessionId, "agent_message_chunk", "Smoke ", `agent-${promptNumber}`);
  await paceFrame();
  textUpdate(sessionId, "agent_message_chunk", "answer", `agent-${promptNumber}`);
  const title = text === "smoke:long-title"
    ? "A deliberately long task title segment that remains readable in the compact hover preview. ".repeat(12).trim()
    : "Smoke task";
  update(sessionId, { sessionUpdate: "session_info_update", title });
  respond(message.id, { stopReason: "end_turn", userMessageId: message.params.messageId });
  session.activePrompts.delete(String(message.id));
}

async function permissionScenario(sessionId, message, promptNumber) {
  const toolCallId = `permission-tool-${promptNumber}`;
  toolUpdate(sessionId, {
    sessionUpdate: "tool_call",
    toolCallId,
    title: "npm test",
    kind: "execute",
    status: "pending",
    rawInput: { command: "npm test" },
  });
  const permission = requestClient("session/request_permission", {
    sessionId,
    toolCall: {
      toolCallId,
      title: "npm test",
      kind: "execute",
      status: "pending",
    },
    options: [
      { optionId: "allow-once", name: "Allow once", kind: "allow_once" },
      { optionId: "reject-once", name: "Reject", kind: "reject_once" },
    ],
  });

  // This update is deliberately sent after the request but before its response.
  // It guards the real race where a Task snapshot used to erase the live request.
  textUpdate(sessionId, "agent_thought_chunk", "Still evaluating permission", `thought-${promptNumber}`);
  textUpdate(sessionId, "agent_message_chunk", "Permission is still pending", `agent-${promptNumber}`);

  const result = await permission;
  const selected = result?.outcome?.outcome === "selected"
    ? result.outcome.optionId
    : "cancelled";
  toolUpdate(sessionId, {
    sessionUpdate: "tool_call_update",
    toolCallId,
    status: selected === "allow-once" ? "completed" : "failed",
    content: [{ type: "content", content: { type: "text", text: `permission:${selected}` } }],
  });
  textUpdate(sessionId, "agent_message_chunk", `Permission result: ${selected}`, `agent-${promptNumber}`);
  respond(message.id, {
    stopReason: selected === "cancelled" ? "cancelled" : "end_turn",
    userMessageId: message.params.messageId,
  });
}

function cancelSession(sessionId) {
  const parentId = releasedChildren.get(sessionId);
  if (parentId) {
    // A released-form child stops on its own cancel and reports it to its parent.
    update(parentId, {
      sessionUpdate: "subagent_update", sessionId,
      state: { state: "idle", stopReason: "cancelled" },
    });
    return;
  }
  const session = sessions.get(sessionId);
  if (!session) return;
  for (const prompt of session.activePrompts.values()) {
    prompt.cancelled = true;
    respond(prompt.id, { stopReason: "cancelled" });
  }
  session.activePrompts.clear();
}

function configOptions(currentValue) {
  return [{
    id: "test-mode",
    name: "Test mode",
    description: "Deterministic Agent behavior",
    type: "select",
    currentValue,
    options: [
      { value: "balanced", name: "Balanced" },
      { value: "verbose", name: "Verbose" },
    ],
  }];
}

function promptText(blocks = []) {
  return blocks
    .filter((block) => block?.type === "text")
    .map((block) => block.text)
    .join("\n");
}

function textUpdate(sessionId, kind, text, messageId) {
  update(sessionId, {
    sessionUpdate: kind,
    messageId,
    content: { type: "text", text },
  });
}

function toolUpdate(sessionId, payload) {
  update(sessionId, payload);
}

function update(sessionId, payload) {
  if (payload.sessionUpdate === "session_info_update" && payload.title && history.has(sessionId)) {
    history.get(sessionId).title = payload.title;
  }
  notify("session/update", { sessionId, update: payload });
}

function requestClient(method, params) {
  const id = `test-agent-${nextClientRequest++}`;
  write({ jsonrpc: "2.0", id, method, params });
  return new Promise((resolve, reject) => pendingClientRequests.set(id, { resolve, reject }));
}

function notify(method, params) {
  write({ jsonrpc: "2.0", method, params });
}

function respond(id, result) {
  write({ jsonrpc: "2.0", id, result });
}

function respondError(id, code, message) {
  write({ jsonrpc: "2.0", id, error: { code, message } });
}

function write(message) {
  process.stdout.write(`${JSON.stringify(message)}\n`);
}

function log(message) {
  process.stderr.write(`[test-acp-agent] ${message}\n`);
}

/** Paces streamed chunks into separate frames; tests wait on gates and outcomes. */
function paceFrame() {
  return new Promise((resolve) => setTimeout(resolve, 16)); // timing: data
}
