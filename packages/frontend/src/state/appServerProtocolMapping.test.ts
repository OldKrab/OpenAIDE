import { describe, expect, it } from "vitest";
import type {
  AgentId,
  NavigationGroupReplica,
  NavigationReplica,
  NavigationRow,
  ClientInstanceId,
  MessageId,
  ProjectId,
  RequestId,
  TaskSummary as ProtocolTaskSummary,
  TaskId,
  TaskSnapshot as ProtocolTaskSnapshot,
} from "@openaide/app-server-client";
import {
  createProtocolSubagentHistoryMapper,
  createProtocolTaskSnapshotMapper,
  AppServerCompatibilityError,
  mapProtocolConfigOptions,
  mapProtocolAgentCommands,
  mapProtocolTaskNavigation,
  mapProtocolTaskSnapshot,
  mapProtocolTaskSummary,
} from "./appServerProtocolMapping";
import { renderedChat } from "./chatPaging";

describe("App Server Protocol state mapping", () => {
  it("reports an actionable compatibility error for a previous task-list schema", () => {
    expect(() => mapProtocolTaskNavigation({ tasks: [] } as never)).toThrow(
      AppServerCompatibilityError,
    );
    expect(() => mapProtocolTaskNavigation({ tasks: [] } as never)).toThrow(
      "Reload the VS Code window",
    );
  });

  it("maps task navigation summaries into current frontend task summaries", () => {
    expect(mapProtocolTaskNavigation(replica([group("project-1", [
      taskRow(protocolSummary({ taskId: "task-1" as TaskId, status: "running" })),
      taskRow(protocolSummary({ taskId: "task-2" as TaskId, status: "waiting", unread: true })),
    ])]), mappingContext())).toMatchObject({
      tasks: [
        { task_id: "task-1", status: "active", agent_id: "codex", agent_name: "Codex", workspace_root: "" },
        { task_id: "task-2", status: "waiting", unread: true },
      ],
      warnings: [],
      requiresNativeSurface: false,
    });
  });

  it("keeps the server's group order, row order, counts and live flags without sorting", () => {
    const mapping = mapProtocolTaskNavigation(replica([
      group("project-b", [
        taskRow(protocolSummary({ taskId: "task-old" as TaskId, lastActivity: "1" })),
        taskRow(protocolSummary({ taskId: "task-new" as TaskId, lastActivity: "9" }), true),
      ], { total: 12, hidden: 10, undiscovered: true }),
      group("project-a", []),
    ]), mappingContext());

    expect(mapping.groups.map((entry) => entry.projectId)).toEqual(["project-b", "project-a"]);
    expect(mapping.groups[0]).toMatchObject({ total: 12, hidden: 10, undiscovered: true });
    expect(mapping.groups[0]?.rows.map((row) => row.kind === "task" && row.task.task_id))
      .toEqual(["task-old", "task-new"]);
    expect(mapping.groups[0]?.rows.map((row) => row.live)).toEqual([false, true]);
  });

  it("maps Native Session rows beside Task rows in the same group", () => {
    const mapping = mapProtocolTaskNavigation(replica([group("project-1", [
      {
        live: false,
        entry: {
          kind: "nativeSession",
          session: {
            reference: { agentId: "codex" as AgentId, sessionId: "native-1" },
            projectId: "project-1" as ProjectId,
            workspaceRoot: "/workspace/Project",
            title: "Cached",
            pinned: false,
          },
        },
      },
    ])]), mappingContext());

    expect(mapping.sessions).toMatchObject([{ agent_id: "codex", agent_name: "Codex", session_id: "native-1" }]);
    expect(mapping.groups[0]?.rows[0]).toMatchObject({ kind: "session", live: false });
  });

  it("maps a failed Project discovery without discarding saved rows", () => {
    const mapping = mapProtocolTaskNavigation(replica([group("project-1", [
      taskRow(protocolSummary({ taskId: "task-1" as TaskId })),
    ], { discovery: "failed" })]), mappingContext());

    expect(mapping.tasks.map((task) => task.task_id)).toEqual(["task-1"]);
    expect(mapping.refreshError).toBe("Agent history unavailable");
    expect(mapping.recoveryKind).toBe("launchFailed");
    expect(mapping.refreshing).toBe(false);
  });

  it("names the Agent that needs sign-in and offers recovery on Task Navigation", () => {
    const mapping = mapProtocolTaskNavigation(replica([group("project-1", [])]), {
      ...mappingContext(),
      agents: [{ agentId: "codex" as AgentId, label: "Codex", icon: "openai", status: "authRequired" as const }],
    });

    expect(mapping.refreshError).toBe("Codex needs sign-in. Sign in or disable Codex to continue.");
    expect(mapping.recoveryKind).toBe("authRequired");
    expect(mapping.recoveryAgentId).toBe("codex");
    expect(mapping.recoveryAgentLabel).toBe("Codex");
  });

  it("names the Agent that needs setup instead of a raw launch error", () => {
    const navigation = (agent: { status: "setupRequired" | "failed"; setupReason?: "nodeJsRequired" }) => mapProtocolTaskNavigation(
      replica([group("project-1", [], { discovery: "failed" })]),
      {
        ...mappingContext(),
        agents: [{ agentId: "opencode" as AgentId, label: "OpenCode", icon: "opencode", ...agent }],
      },
    );

    const nodeJs = navigation({ status: "setupRequired", setupReason: "nodeJsRequired" });
    expect(nodeJs.refreshError).toBe("OpenCode needs Node.js. Its sessions show here once it is set up.");
    expect(nodeJs.recoveryKind).toBe("nodeJsRequired");
    expect(nodeJs.recoveryAgentLabel).toBe("OpenCode");
    expect(navigation({ status: "setupRequired" }).refreshError)
      .toBe("OpenCode needs setup. Its sessions show here once it is set up.");
    expect(navigation({ status: "failed" }).refreshError).toBe("OpenCode history unavailable");
  });

  it("maps Project-scoped discovery as the loading state of that group", () => {
    const mapping = mapProtocolTaskNavigation(replica([
      group("project-loading", [], { discovery: "loading" }),
    ]), mappingContext());

    expect(mapping.groups[0]?.discovery).toBe("loading");
    expect(mapping.refreshing).toBe(true);
  });

  it("keeps background work distinct from running", () => {
    expect(mapProtocolTaskSummary(protocolSummary({ status: "background" }))).toMatchObject({
      status: "background",
    });
  });

  it("carries the live background commands of the active turn", () => {
    const { snapshot } = mapProtocolTaskSnapshot(protocolSnapshot({
      task: protocolSummary({ status: "background" }),
      backgroundCommands: [{
        commandId: "command-1",
        description: "npm run dev",
        kindLabel: "monitor",
        startedAt: "1760000000000",
        paused: true,
        canStop: true,
        stopFailed: true,
        toolCallId: "call-1",
      }],
    }));

    expect(snapshot.background_commands).toEqual([{
      command_id: "command-1",
      description: "npm run dev",
      kind_label: "monitor",
      started_at: "1760000000000",
      paused: true,
      can_stop: true,
      stop_failed: true,
      tool_call_id: "call-1",
    }]);
  });

  it("keeps stopping distinct from running", () => {
    expect(mapProtocolTaskSummary(protocolSummary({ status: "stopping" }))).toMatchObject({
      status: "stopping",
    });
  });

  it("maps task list activity separately from the persistence update timestamp", () => {
    expect(mapProtocolTaskSummary(protocolSummary({
      updatedAt: "2026-06-27T12:00:05.000Z",
      lastActivity: "2026-06-27T12:00:00.000Z",
    }))).toMatchObject({
      updated_at: "2026-06-27T12:00:05.000Z",
      last_activity: "2026-06-27T12:00:00.000Z",
    });
  });

  it("maps authoritative pin state and defaults legacy summaries to unpinned", () => {
    expect(mapProtocolTaskSummary(protocolSummary({ pinned: true }))).toMatchObject({
      pinned: true,
    });
    expect(mapProtocolTaskSummary(protocolSummary())).toMatchObject({
      pinned: false,
    });
  });

  it("maps explicit Task Attention without inferring it from status or unread", () => {
    expect(mapProtocolTaskSummary(protocolSummary({
      status: "waiting",
      unread: true,
      attention: {
        eventId: "attention-1",
        reason: "needsPermission",
        occurredAt: "2026-06-27T12:00:04.000Z",
      },
    }))).toMatchObject({
      attention: {
        event_id: "attention-1",
        reason: "needsPermission",
        occurred_at: "2026-06-27T12:00:04.000Z",
      },
    });
    expect(mapProtocolTaskSummary(protocolSummary({ status: "waiting", unread: true })).attention).toBeUndefined();
  });

  it("falls back to the update timestamp when task navigation omits last activity", () => {
    const summary: Partial<ProtocolTaskSummary> = protocolSummary({
      updatedAt: "2026-06-27T12:00:05.000Z",
    });
    delete summary.lastActivity;

    expect(mapProtocolTaskSummary(summary as ProtocolTaskSummary)).toMatchObject({
      updated_at: "2026-06-27T12:00:05.000Z",
      last_activity: "2026-06-27T12:00:05.000Z",
    });
  });

  it("keeps Tasks whose loaded history is empty: membership is App Server's decision", () => {
    const mapping = mapProtocolTaskNavigation(replica([group("project-1", [
      taskRow(protocolSummary({
        taskId: "task-empty" as TaskId,
        title: { value: "New task", source: "user" },
        status: "idle",
        hasMessages: false,
      })),
      taskRow(protocolSummary({
        taskId: "task-sent" as TaskId,
        title: { value: "Implement feature", source: "user" },
        status: "running",
        hasMessages: true,
      })),
    ])]), mappingContext());

    expect(mapping.tasks.map((task) => task.task_id)).toEqual(["task-empty", "task-sent"]);
  });

  it("uses lifecycle-specific presentation titles when App Server has no title", () => {
    expect(mapProtocolTaskSummary(protocolSummary({ title: null })).title).toBe("Untitled task");
    const newTask = mapProtocolTaskSnapshot(protocolSnapshot({
      lifecycle: "prepared",
      task: protocolSummary({ title: null }),
    })).snapshot;
    expect(newTask.task.title).toBe("New task");
    expect(newTask.lifecycle).toBe("prepared");
  });

  it("maps task snapshots into current frontend task snapshots", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      activeTurnStartedAt: "2026-07-13T00:00:00Z",
    }), mappingContext());
    const snapshot = mapping.snapshot;

    expect(snapshot.task).toMatchObject({
      task_id: "task-1",
      status: "active",
      agent_name: "Codex",
      workspace_root: "",
      task_version: 7,
      message_history_version: 7,
      has_messages: true,
    });
    expect(snapshot.chat).toMatchObject({
      task_id: "task-1",
      version: 7,
      has_before: true,
      has_messages: true,
      total_count: 3,
      start_cursor: "m:1",
      end_cursor: "m:3",
    });
    expect(snapshot.active_turn_started_at).toBe("2026-07-13T00:00:00Z");
    expect(snapshot.chat.items.map((item) => item.message)).toMatchObject([
      {
        kind: "user",
        text: "hello",
        created_at: "2026-06-27T12:00:00.000Z",
        attachments: [{ kind: "file", label: "README.md" }],
      },
      {
        kind: "agent_message",
        role: "agent",
        parts: [{ kind: "text", text: "world" }],
        created_at: "2026-06-27T12:00:00.000Z",
      },
      {
        kind: "activity",
        title: "Running tests",
        created_at: "2026-06-27T12:00:00.000Z",
        status: "error",
        collapsed: true,
        steps: [
          { kind: "command", command_label: "npm test", status: "error", exit_code: 1, output_preview: "failed" },
          {
            kind: "tool",
            tool_call_id: "tool-1",
            name: "edit",
            status: "completed",
            input_summary: "Editing files",
            detail_artifact_id: "artifact_1",
          },
        ],
      },
    ]);
    expect(snapshot.agent_config?.options).toEqual([
      expect.objectContaining({
        id: "model",
        current_value: { type: "id", value: "gpt-5" },
      }),
    ]);
    expect(snapshot.send_capability).toEqual({ state: "ready" });
    expect(snapshot.permission_policy).toBe("ask_every_time");
    expect(mapping.warnings).toEqual([]);
    expect(mapping.requiresNativeSurface).toBe(false);
  });

  it("maps the Task-owned auto-approve policy", () => {
    const snapshot = mapProtocolTaskSnapshot(protocolSnapshot({
      permissionPolicy: "autoApprove",
    })).snapshot;

    expect(snapshot.permission_policy).toBe("auto_approve");
  });

  it("preserves unchanged Chat row identity across focused text updates", () => {
    const mapSnapshot = createProtocolTaskSnapshotMapper();
    const initial = protocolSnapshot();
    const first = mapSnapshot(initial, mappingContext()).snapshot;
    const updatedAgent = {
      ...initial.chat.items[1]!,
      parts: [{ kind: "text" as const, text: "world continued" }],
    };
    const second = mapSnapshot({
      ...initial,
      revision: initial.revision + 1,
      chat: {
        ...initial.chat,
        items: [initial.chat.items[0]!, updatedAgent, initial.chat.items[2]!],
      },
    }, mappingContext()).snapshot;

    expect(second.chat.items[0]).toBe(first.chat.items[0]);
    expect(second.chat.items[1]).not.toBe(first.chat.items[1]);
    expect(second.chat.items[2]).toBe(first.chat.items[2]);
  });

  it("maps a Subagent History through the Task's row projection and identity cache", () => {
    const mapSnapshot = createProtocolTaskSnapshotMapper();
    const initial = protocolSnapshot();
    const mapped = mapSnapshot(initial, mappingContext()).snapshot;
    const mapHistory = createProtocolSubagentHistoryMapper(mapped.task.updated_at);
    const taskChat = mapped.chat;
    const history = (items: typeof initial.chat.items) => ({
      taskId: "task-1" as TaskId,
      subagentId: "subagent_1" as never,
      availability: "available" as const,
      chat: { items, hasMoreBefore: true, hasMessages: true },
      currentPlan: { entries: [{ content: "Run", priority: "high" as const, status: "inProgress" as const }] },
    });

    const first = mapHistory(history(initial.chat.items));
    // Same rows, same mapped messages as the Task's own Chat produces.
    expect(first.window.items.map((item) => item.message)).toEqual(taskChat.items.map((item) => item.message));
    expect(first.window.has_before).toBe(true);
    expect(first.window.start_cursor).toBe(first.window.items[0]?.cursor);
    expect(first.plan).toEqual({ entries: [{ content: "Run", priority: "high", status: "in_progress" }] });

    const updatedAgent = { ...initial.chat.items[1]!, parts: [{ kind: "text" as const, text: "more" }] };
    const second = mapHistory(history([initial.chat.items[0]!, updatedAgent, initial.chat.items[2]!]));
    expect(second.window.items[0]).toBe(first.window.items[0]);
    expect(second.window.items[1]).not.toBe(first.window.items[1]);
    expect(second.window.items[2]).toBe(first.window.items[2]);
  });

  it("keeps the ACP tool title as the visible fallback when tool input is absent", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      chat: {
        hasMoreBefore: false,
        hasMessages: true,
        items: [
          {
            messageId: "search-1" as MessageId,
            role: "agent",
            status: "complete",
            parts: [
              {
                kind: "activity",
                title: "Search for 'activityLabels' in frontend",
                status: "completed",
                steps: [{ kind: "tool", name: "search", status: "completed", permissionOutcomes: [] }],
              },
            ],
          },
        ],
      },
    }), mappingContext());

    expect(mapping.snapshot.chat.items[0].message).toMatchObject({
      kind: "activity",
      steps: [
        {
          kind: "tool",
          name: "search",
          input_summary: "Search for 'activityLabels' in frontend",
        },
      ],
    });
  });

  it("maps the Agent-owned subagent title and identity details", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      chat: {
        hasMoreBefore: false,
        hasMessages: true,
        items: [{
          messageId: "subagent-1" as MessageId,
          role: "agent",
          status: "complete",
          parts: [{
            kind: "activity",
            title: "Start subagent standards_review",
            status: "completed",
            steps: [{
              kind: "subagent",
              toolCallId: "call_start",
              title: "Start subagent standards_review",
              threadId: "thread_standards",
              rawPath: "/root/review/standards_review",
              activity: "started",
              name: "standards_review",
              path: ["review", "standards_review"],
              status: "completed",
              events: [],
            }],
          }],
        }],
      },
    }), mappingContext());

    expect(mapping.snapshot.chat.items[0].message).toMatchObject({
      kind: "activity",
      steps: [{
        kind: "subagent",
        tool_call_id: "call_start",
        title: "Start subagent standards_review",
        thread_id: "thread_standards",
        raw_path: "/root/review/standards_review",
        activity: "started",
        name: "standards_review",
        path: ["review", "standards_review"],
        status: "completed",
        events: [],
      }],
    });
  });

  it("maps execute presentation separately from execute identity", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      chat: {
        hasMoreBefore: false,
        hasMessages: true,
        items: [{
          messageId: "execute-1" as MessageId,
          role: "agent",
          status: "complete",
          parts: [{
            kind: "activity",
            title: "Run shell command",
            status: "completed",
            steps: [{
              kind: "tool",
              name: "execute",
              status: "completed",
              presentation: {
                actions: [
                  { kind: "skill", subjects: ["diagnosing-bugs"] },
                  {
                    kind: "search",
                    query: "skill",
                    scopes: ["packages/frontend/src/styles/settings-shell.css"],
                    target: "contents",
                  },
                ],
              },
              description: "Read the skill and find its styles",
              inputSummary: "sed -n ...",
              permissionOutcomes: [],
            }],
          }],
        }],
      },
    }), mappingContext());

    expect(mapping.snapshot.chat.items[0].message).toMatchObject({
      kind: "activity",
      steps: [{
        kind: "tool",
        name: "execute",
        description: "Read the skill and find its styles",
        presentation: {
          actions: [
            { kind: "skill", subjects: ["diagnosing-bugs"] },
            {
              kind: "search",
              query: "skill",
              scopes: ["packages/frontend/src/styles/settings-shell.css"],
              target: "contents",
            },
          ],
        },
      }],
    });
  });

  it("drops malformed execute presentation metadata", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      chat: {
        hasMoreBefore: false,
        hasMessages: true,
        items: [{
          messageId: "execute-invalid" as MessageId,
          role: "agent",
          status: "complete",
          parts: [{
            kind: "activity",
            title: "Run shell command",
            status: "completed",
            steps: [{
              kind: "tool",
              name: "execute",
              status: "completed",
              presentation: {
                actions: [{ kind: "read", subjects: [] }],
              },
              inputSummary: "cat PRODUCT.md",
              permissionOutcomes: [],
            }],
          }],
        }],
      },
    }), mappingContext());

    const message = mapping.snapshot.chat.items[0].message;
    expect(message.kind).toBe("activity");
    if (message.kind !== "activity") throw new Error("expected activity");
    expect(message.steps[0]).not.toHaveProperty("presentation");
  });

  it("keeps an announced Tool's placeholder title out of its input", () => {
    const step = (pending: boolean) => {
      const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
        chat: {
          hasMoreBefore: false,
          hasMessages: true,
          items: [{
            messageId: "execute-announced" as MessageId,
            role: "agent",
            status: "streaming",
            parts: [{
              kind: "activity",
              title: "Terminal",
              status: "running",
              steps: [{ kind: "tool", name: "execute", status: "running", permissionOutcomes: [], pending }],
            }],
          }],
        },
      }), mappingContext());
      const message = mapping.snapshot.chat.items[0].message;
      if (message.kind !== "activity") throw new Error("expected activity");
      return message.steps[0];
    };

    expect(step(true)).toMatchObject({ pending: true, status: "running" });
    expect(step(true)).not.toHaveProperty("input_summary", "Terminal");
    expect(step(false)).toMatchObject({ input_summary: "Terminal" });
    expect(step(false)).not.toHaveProperty("pending");
  });

  it("warns when a task references a project missing from the project collection", () => {
    const mapping = mapProtocolTaskNavigation(replica([group("project-1", [
      taskRow(protocolSummary({ taskId: "task-1" as TaskId })),
    ])]), { agents: mappingContext().agents, projects: [] });

    expect(mapping.warnings).toEqual([{ kind: "projectDisplayNotMapped", projectId: "project-1" }]);
  });

  it("uses known built-in Agent labels when the Agent collection is not available yet", () => {
    expect(mapProtocolTaskSummary(protocolSummary({ agentId: "codex" as AgentId })).agent_name).toBe("Codex");
    expect(mapProtocolTaskSummary(protocolSummary({ agentId: "opencode" as AgentId })).agent_name).toBe("OpenCode");
    expect(mapProtocolTaskSummary(protocolSummary({ agentId: "claude-code" as AgentId })).agent_name).toBe("Claude Code");
  });

  it("maps a stored attachment preview image into a chat image reference", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      chat: {
        hasMoreBefore: false,
        hasMessages: true,
        items: [
          {
            messageId: "user-image" as MessageId,
            role: "user",
            status: "complete",
            parts: [
              { kind: "text", text: "look" },
              {
                kind: "attachment",
                attachment: {
                  attachmentId: "attachment-image" as never,
                  kind: "embeddedSnapshot",
                  label: "diagram.png",
                  mediaType: "image/png",
                  sizeBytes: 5,
                  previewImageId: "a".repeat(64),
                },
              },
            ],
          },
        ],
      },
    }));

    expect(mapping.snapshot.chat.items[0].message).toMatchObject({
      kind: "user",
      attachments: [
        {
          id: "attachment-image",
          kind: "file",
          label: "diagram.png",
          payload: {
            imageId: "a".repeat(64),
            mimeType: "image/png",
            sizeBytes: 5,
          },
        },
      ],
    });
  });

  it("maps user image references into chat attachments without bytes", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      chat: {
        hasMoreBefore: false,
        hasMessages: true,
        items: [
          {
            messageId: "user-inline-image" as MessageId,
            role: "user",
            status: "complete",
            parts: [
              { kind: "text", text: "what do you see?" },
              {
                kind: "image",
                mediaType: "image/png",
                imageId: "b".repeat(64),
                sizeBytes: 5,
                dimensions: { width: 640, height: 480 },
              },
            ],
          },
        ],
      },
    }));

    expect(mapping.snapshot.chat.items[0].message).toMatchObject({
      kind: "user",
      text: "what do you see?",
      attachments: [
        {
          kind: "image",
          label: "Image",
          payload: {
            imageId: "b".repeat(64),
            mimeType: "image/png",
            sizeBytes: 5,
          },
        },
      ],
    });
    const message = mapping.snapshot.chat.items[0].message;
    // The reference is the whole payload: no inline bytes or data URL reach the Chat.
    expect(message.kind === "user" ? message.attachments?.[0]?.payload : undefined).toEqual({
      imageId: "b".repeat(64),
      mimeType: "image/png",
      sizeBytes: 5,
      width: 640,
      height: 480,
    });
  });

  it("maps a sent voice message to a stored audio reference and the Task's voice capability", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      inputCapabilities: { image: true, audio: true },
      chat: {
        hasMoreBefore: false,
        hasMessages: true,
        items: [
          {
            messageId: "user-voice" as MessageId,
            role: "user",
            status: "complete",
            parts: [
              { kind: "audio", mediaType: "audio/webm;codecs=opus", audioId: "c".repeat(64), sizeBytes: 4096 },
              { kind: "text", text: "and this file" },
            ],
          },
        ],
      },
    }));

    expect(mapping.snapshot.input_capabilities).toEqual({ image: true, audio: true });
    expect(mapping.snapshot.chat.items[0].message).toMatchObject({
      kind: "user",
      text: "and this file",
      attachments: [
        {
          kind: "audio",
          label: "Voice message",
          payload: { audioId: "c".repeat(64), mimeType: "audio/webm;codecs=opus", sizeBytes: 4096 },
        },
      ],
    });
    // An App Server that predates voice messages reports no capability: voice stays off.
    expect(mapProtocolTaskSnapshot(protocolSnapshot({ inputCapabilities: { image: true } as never })).snapshot.input_capabilities)
      .toEqual({ image: true, audio: false });
  });

  it("maps typed Agent content without exposing protocol objects", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      chat: {
        hasMoreBefore: false,
        hasMessages: true,
        items: [
          {
            messageId: "agent-image" as MessageId,
            role: "agent",
            status: "complete",
            parts: [{
              kind: "image",
              mediaType: "image/png",
              imageId: "c".repeat(64),
              sizeBytes: 5,
              dimensions: { width: 320, height: 200 },
              uri: "memory://diagram.png",
            }],
          },
          {
            messageId: "agent-resource" as MessageId,
            role: "agent",
            status: "complete",
            parts: [{
              kind: "resource",
              uri: "memory://notes.txt",
              mediaType: "text/plain",
              text: "Embedded notes",
            }],
          },
          {
            messageId: "agent-audio" as MessageId,
            role: "agent",
            status: "complete",
            parts: [{ kind: "unsupported", contentType: "audio", mediaType: "audio/wav" }],
          },
        ],
      },
    }));

    expect(mapping.snapshot.chat.items.map((item) => item.message)).toMatchObject([
      {
        kind: "agent_message",
        role: "agent",
        parts: [{
          kind: "image",
          media_type: "image/png",
          image_id: "c".repeat(64),
          size_bytes: 5,
          width: 320,
          height: 200,
          uri: "memory://diagram.png",
        }],
      },
      {
        kind: "agent_message",
        role: "agent",
        parts: [{
          kind: "resource",
          uri: "memory://notes.txt",
          media_type: "text/plain",
          text: "Embedded notes",
        }],
      },
      {
        kind: "agent_message",
        role: "agent",
        parts: [{ kind: "unsupported", content_type: "audio", media_type: "audio/wav" }],
      },
    ]);
  });

  it("keeps every ordered part of one mixed Agent message", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      chat: {
        hasMoreBefore: false,
        hasMessages: true,
        items: [{
          messageId: "agent-mixed" as MessageId,
          role: "agent",
          status: "complete",
          parts: [
            { kind: "text", text: "Before" },
            { kind: "resource", uri: "memory://result.txt", text: "Result" },
            { kind: "text", text: "After" },
            { kind: "unsupported", contentType: "audio", mediaType: "audio/wav" },
          ],
        }],
      },
    }));

    expect(mapping.snapshot.chat.items[0]?.message).toEqual({
      kind: "agent_message",
      id: "agent-mixed",
      role: "agent",
      parts: [
        { kind: "text", text: "Before" },
        {
          kind: "resource",
          uri: "memory://result.txt",
          name: undefined,
          title: undefined,
          description: undefined,
          media_type: undefined,
          size_bytes: undefined,
          text: "Result",
        },
        { kind: "text", text: "After" },
        { kind: "unsupported", content_type: "audio", media_type: "audio/wav", uri: undefined },
      ],
      created_at: "2026-06-27T12:00:00.000Z",
    });
  });

  it("maps task status and config options conservatively", () => {
    expect(mapProtocolTaskSummary(protocolSummary({ status: "idle" }))).toMatchObject({ status: "inactive" });
    expect(mapProtocolTaskSummary(protocolSummary({ status: "interrupted" }))).toMatchObject({ status: "failed" });
    expect(mapProtocolConfigOptions(protocolSnapshot().agentConfig, "codex")).toMatchObject({
      agent_id: "codex",
      status: "ready",
      options: [{ id: "model", category: "model", kind: "select", current_value: { type: "id", value: "gpt-5" }, values: [{ id: "gpt-5" }] }],
    });
  });

  it("accepts ACP category spelling from the task snapshot projection", () => {
    const mapped = mapProtocolConfigOptions({
      state: "ready",
      options: [
        {
          configId: "thinking" as never,
          label: "Thinking level",
          category: "thoughtLevel",
          kind: "select",
          currentValue: { type: "id", value: "high" },
          values: [{ value: "high", label: "High" }],
        },
      ],
    }, "cursor");

    expect(mapped.options[0]?.category).toBe("thought_level");
  });

  it("preserves unavailable and pending Configuration Option state", () => {
    expect(mapProtocolConfigOptions({ state: "unavailable" }, "codex")).toEqual({
      agent_id: "codex",
      status: "unavailable",
      options: [],
    });
    expect(mapProtocolConfigOptions({
      ...protocolSnapshot().agentConfig,
      state: "stale",
      pendingChange: {
        clientMutationId: "mutation-1" as never,
        configId: "model" as never,
        requestedValue: { type: "id", value: "gpt-5.1" },
      },
    }, "codex")).toMatchObject({
      status: "stale",
      pending_change: {
        mutation_id: "mutation-1",
        option_id: "model",
        requested_value: { type: "id", value: "gpt-5.1" },
      },
    });
    expect(mapProtocolAgentCommands({ state: "unavailable" }, "codex")).toBeUndefined();
  });

  it("keeps normal task preparation out of chat while preserving startup state", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      task: protocolSummary({ status: "idle" }),
      chat: { hasMoreBefore: false, hasMessages: false, items: [] },
      preparation: {
        kind: "preparing",
        steps: [{ kind: "creatingNativeSession", label: "Creating Agent session", status: "running" }],
      },
      sendCapability: {
        state: "loading",
        blockers: [{ kind: "taskPreparing", message: "Task Agent preparation is still running" }],
      },
    }));

    expect(mapping.snapshot.chat.items.map((item) => item.message.kind)).not.toContain("permission");
    expect(mapping.snapshot.task.status).toBe("active");
    expect(mapping.snapshot.send_capability).toEqual({
      state: "loading",
      blockers: [{ kind: "taskPreparing", message: "Task Agent preparation is still running" }],
    });
  });

  it("keeps lossy App Server-only state visible and reported", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      preparation: { kind: "blocked", blocker: { kind: "authRequired", message: "Sign in" }, actions: ["authenticate"] },
      agentCommands: { state: "loading" },
      sendCapability: { state: "blocked", blockers: [{ kind: "taskPreparing", message: "Still preparing" }] },
      recovery: { message: "Task detached", actions: ["continue"] },
      pendingRequests: [
        {
          requestId: "request-1" as RequestId,
          kind: "permission",
          title: "Allow command?",
          scope: { kind: "task", taskId: "task-1" as TaskId },
        },
        {
          requestId: "client-request-1" as RequestId,
          kind: "secret",
          title: "Secret",
          scope: { kind: "client", clientInstanceId: "client-1" as ClientInstanceId },
        },
      ],
    }));

    expect(mapping.snapshot.task.status).toBe("waiting");
    expect(mapping.snapshot.chat.items.map((item) => item.message)).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          kind: "interruption",
          message: "Task detached",
          recoverable: true,
        }),
      ]),
    );
    expect(mapping.snapshot.preparation).toEqual({
      kind: "blocked",
      blocker: { kind: "authRequired" },
    });
    expect(mapping.snapshot.chat.items.map((item) => item.message.kind)).not.toContain("permission");
    expect(mapping.snapshot.active_requests).toEqual([]);
    expect(mapping.warnings).toEqual(
      expect.arrayContaining([
        { kind: "pendingRequestsNeedNativeSurface", requestIds: ["request-1"] },
        { kind: "recoveryMappedToInterruption", actions: ["continue"] },
        { kind: "preparationNeedsNativeSurface", state: "blocked" },
        { kind: "sendCapabilityNeedsNativeSurface", state: "blocked" },
        { kind: "agentCommandsNeedNativeSurface", state: "loading" },
      ]),
    );
    expect(mapping.requiresNativeSurface).toBe(true);
    expect(mapping.snapshot.chat.items).not.toEqual(expect.arrayContaining([
      expect.objectContaining({ message_id: "app-server-preparation-blocked" }),
    ]));
  });

  it("maps task-scoped App Server permission snapshots to answerable permission cards", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      pendingRequests: [
        {
          requestId: "request-1" as RequestId,
          kind: "permission",
          title: "Allow command?",
          scope: { kind: "task", taskId: "task-1" as TaskId },
          permission: {
            title: "Allow command?",
            description: "Run command",
            scope: "workspace",
            risk: "writes files",
            toolCall: { id: "tool-1", title: "Shell command", kind: "execute" },
            options: [
              { optionId: "allow-once", name: "Allow", kind: "allowOnce" },
              { optionId: "allow-always", name: "Always allow", kind: "allowAlways" },
              { optionId: "reject-once", name: "Deny", kind: "rejectOnce" },
              { optionId: "reject-always", name: "Always deny", kind: "rejectAlways" },
            ],
          },
        },
      ],
    }));

    expect(mapping.snapshot.active_requests.map((item) => item.message)).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          kind: "permission",
          request_id: "request-1",
          app_server_request_id: "request-1",
          title: "Allow command?",
          description: "Run command",
          scope: "workspace",
          risk: "writes files",
          tool_call: { id: "tool-1", title: "Shell command", kind: "execute" },
          state: "pending",
          options: [
            { id: "allow-once", label: "Allow", kind: "allow_once" },
            { id: "allow-always", label: "Always allow", kind: "allow_always" },
            { id: "reject-once", label: "Deny", kind: "reject_once" },
            { id: "reject-always", label: "Always deny", kind: "reject_always" },
          ],
        }),
      ]),
    );
    expect(mapping.snapshot.chat.items.map((item) => item.message.kind)).not.toContain("permission");
    expect(mapping.snapshot.chat.items.map((item) => item.message.kind)).not.toContain("interruption");
    expect(mapping.warnings).not.toEqual(
      expect.arrayContaining([{ kind: "pendingRequestsNeedNativeSurface", requestIds: ["request-1"] }]),
    );
    expect(mapping.requiresNativeSurface).toBe(false);
  });

  it("maps saved permission outcomes onto their tool activity", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      chat: {
        hasMessages: true,
        items: [
          {
            messageId: "activity-1" as MessageId,
            role: "system",
            status: "complete",
            parts: [
              {
                kind: "activity",
                title: "Tool call",
                status: "completed",
                steps: [{
                  kind: "tool",
                  toolCallId: "call-1",
                  name: "execute",
                  status: "completed",
                  permissionOutcomes: [{
                    requestId: "server-request-1" as RequestId,
                    decision: "rejected",
                    optionId: "reject_once",
                    optionLabel: "Reject",
                    resolvedAt: "2026-01-01T00:00:02.000Z",
                  }],
                }],
              },
            ],
          },
        ],
      },
    }));

    expect(mapping.snapshot.chat.items[0].message).toMatchObject({
      kind: "activity",
      title: "Tool call",
      steps: [{
        kind: "tool",
        tool_call_id: "call-1",
        status: "completed",
        permission_outcomes: [{
          request_id: "server-request-1",
          decision: "rejected",
          option_id: "reject_once",
          option_label: "Reject",
          resolved_at: "2026-01-01T00:00:02.000Z",
        }],
      }],
    });
  });

  it("maps pending and resolved Questions through the typed chat seam", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      pendingRequests: [{
        requestId: "question-pending" as RequestId,
        kind: "question",
        title: "Question",
        scope: { kind: "task", taskId: "task-1" as TaskId },
        question: {
          message: "Choose a scope.",
          fields: [{ kind: "string", key: "name", title: "Name", required: true }],
        },
      }],
      chat: {
        hasMessages: true,
        items: [{
          messageId: "question-resolved" as MessageId,
          role: "system",
          status: "complete",
          parts: [{
            kind: "question",
            requestId: "question-resolved-request" as RequestId,
            message: "Choose a scope.",
            fields: [{
              kind: "singleSelect",
              key: "scope",
              title: "Scope",
              required: true,
              options: [{ value: "form", label: "Form only" }],
            }],
            state: "resolved",
            action: "submit",
            content: { scope: "form" },
          }],
        }],
      },
    }));

    expect(mapping.snapshot.chat.items.map((item) => item.message)).toEqual(expect.arrayContaining([
      expect.objectContaining({
        kind: "elicitation",
        request_id: "question-resolved-request",
        state: "resolved",
        answers: [{ field_id: "scope", label: "Scope", value: "Form only" }],
      }),
    ]));
    expect(mapping.snapshot.active_requests.map((item) => item.message)).toEqual([
      expect.objectContaining({
        kind: "elicitation",
        request_id: "question-pending",
        app_server_request_id: "question-pending",
        state: "pending",
      }),
    ]);
    expect(mapping.warnings).not.toEqual(
      expect.arrayContaining([{ kind: "pendingRequestsNeedNativeSurface", requestIds: ["question-pending"] }]),
    );
    expect(mapping.snapshot.active_requests.filter((item) => (
      item.message.kind === "elicitation" && item.message.request_id === "question-pending"
    ))).toHaveLength(1);
  });

  it("maps interrupted chat items to visible interruption rows", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      chat: {
        hasMessages: true,
        items: [
          {
            messageId: "agent-1" as MessageId,
            role: "agent",
            status: "interrupted",
            parts: [{ kind: "text", text: "Stopped while running." }],
          },
        ],
      },
    }));

    expect(mapping.snapshot.chat.items[0].message).toMatchObject({
      kind: "interruption",
      message: "Stopped while running.",
      recoverable: true,
    });
  });

  it("hides interrupted Working boilerplate after protocol mapping", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      chat: {
        hasMessages: true,
        items: [
          {
            messageId: "working" as MessageId,
            role: "system",
            status: "interrupted",
            parts: [{
              kind: "activity",
              title: "Working",
              status: "interrupted",
              steps: [{ kind: "text", text: "Started", level: "info" }],
            }],
          },
          {
            messageId: "stopped" as MessageId,
            role: "system",
            status: "interrupted",
            parts: [{ kind: "text", text: "Task was stopped." }],
          },
        ],
      },
    }));

    expect(renderedChat(mapping.snapshot, undefined).items.map((item) => item.message)).toEqual([
      expect.objectContaining({ kind: "interruption", message: "Task was stopped." }),
    ]);
  });

  it("requires native surface for pending requests even without other blockers", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      pendingRequests: [
        {
          requestId: "request-1" as RequestId,
          kind: "permission",
          title: "Allow command?",
          scope: { kind: "task", taskId: "task-1" as TaskId },
        },
      ],
    }));

    expect(mapping.requiresNativeSurface).toBe(true);
    expect(mapping.warnings).toEqual(
      expect.arrayContaining([{ kind: "pendingRequestsNeedNativeSurface", requestIds: ["request-1"] }]),
    );
  });

  it("preserves failed preparation status over send blocking", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      preparation: {
        kind: "failed",
        error: { code: "internal", message: "Preparation failed", recoverable: true },
        actions: ["retry"],
      },
      sendCapability: { state: "blocked", blockers: [{ kind: "taskPreparing", message: "Still preparing" }] },
    }));

    expect(mapping.snapshot.task.status).toBe("failed");
    expect(mapping.requiresNativeSurface).toBe(true);
  });

  it("does not surface active-turn send blocking as a user-facing task blocker", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      task: protocolSummary({ status: "running" }),
      sendCapability: { state: "blocked", blockers: [{ kind: "taskRunning", message: "Task is already running" }] },
    }));

    expect(mapping.snapshot.task.status).toBe("active");
    expect(mapping.snapshot.send_capability.blockers).toEqual([
      { kind: "taskRunning", message: "Task is already running" },
    ]);
    expect(mapping.snapshot.chat.items.map((item) => item.message)).not.toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          kind: "interruption",
          message: "Task is already running",
        }),
      ]),
    );
    expect(mapping.warnings).not.toEqual(
      expect.arrayContaining([{ kind: "sendCapabilityNeedsNativeSurface", state: "blocked" }]),
    );
  });

  it("does not render the normal starting-state send blocker in Chat", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      task: protocolSummary({ status: "starting" }),
      sendCapability: { state: "blocked", blockers: [{ kind: "taskRunning", message: "Task is already running" }] },
    }));

    expect(mapping.snapshot.send_capability.blockers).toEqual([
      { kind: "taskRunning", message: "Task is already running" },
    ]);
    expect(mapping.snapshot.chat.items.map((item) => item.message)).not.toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          kind: "interruption",
          message: "Task is already running",
        }),
      ]),
    );
  });

  it("maps standard ACP context and last-turn usage without private metadata", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      contextUsage: {
        usedTokens: 31_000,
        capacityTokens: 258_400,
        cost: { amount: "0.42", currency: "USD" },
        lastTurn: {
          totalTokens: 168_500,
          inputTokens: 1_700,
          outputTokens: 118,
          reasoningTokens: 14,
          cachedReadTokens: 166_700,
          cachedWriteTokens: 86,
        },
      },
    }));

    expect(mapping.snapshot.context_usage).toEqual({
      used_tokens: 31_000,
      capacity_tokens: 258_400,
      cost: { amount: "0.42", currency: "USD" },
      last_turn: {
        total_tokens: 168_500,
        input_tokens: 1_700,
        output_tokens: 118,
        reasoning_tokens: 14,
        cached_read_tokens: 166_700,
        cached_write_tokens: 86,
      },
    });
  });

  it("maps the current Agent Plan and its terminal Chat rows into product state", () => {
    const entries = [
      { content: "Inspect projection", priority: "high" as const, status: "completed" as const },
      { content: "Render plan", priority: "medium" as const, status: "inProgress" as const },
    ];
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      currentPlan: { entries },
      chat: {
        hasMessages: true,
        items: [{
          messageId: "completed-plan-1" as MessageId,
          role: "system",
          status: "complete",
          parts: [{
            kind: "completedPlan",
            entries: entries.map((entry) => ({ ...entry, status: "completed" as const })),
          }],
        }, {
          messageId: "closed-plan-1" as MessageId,
          role: "system",
          status: "complete",
          parts: [{ kind: "closedPlan", entries }],
        }],
      },
    }));

    expect(mapping.snapshot.current_plan).toEqual({
      entries: [
        { content: "Inspect projection", priority: "high", status: "completed" },
        { content: "Render plan", priority: "medium", status: "in_progress" },
      ],
    });
    expect(mapping.snapshot.chat.items[0]?.message).toEqual({
      kind: "completed_plan",
      id: "completed-plan-1",
      entries: [
        { content: "Inspect projection", priority: "high", status: "completed" },
        { content: "Render plan", priority: "medium", status: "completed" },
      ],
      created_at: "2026-06-27T12:00:00.000Z",
    });
    expect(mapping.snapshot.chat.items[1]?.message).toEqual({
      kind: "closed_plan",
      id: "closed-plan-1",
      entries: [
        { content: "Inspect projection", priority: "high", status: "completed" },
        { content: "Render plan", priority: "medium", status: "in_progress" },
      ],
      created_at: "2026-06-27T12:00:00.000Z",
    });
  });

  it("maps an Agent context compaction row without treating it as a user message", () => {
    const mapping = mapProtocolTaskSnapshot(protocolSnapshot({
      chat: {
        hasMessages: true,
        items: [{
          messageId: "acp:s:compaction:c1" as MessageId,
          role: "system",
          status: "streaming",
          parts: [{ kind: "compaction", status: "inProgress", summary: null, error: null }],
        }, {
          messageId: "acp:s:compaction:c2" as MessageId,
          role: "system",
          status: "complete",
          parts: [{ kind: "compaction", status: "completed", summary: "Goal: ship", error: null }],
        }],
      },
    }));

    expect(mapping.snapshot.chat.items[0]?.message).toEqual({
      kind: "compaction",
      id: "acp:s:compaction:c1",
      status: "in_progress",
      created_at: "2026-06-27T12:00:00.000Z",
    });
    expect(mapping.snapshot.chat.items[1]?.message).toMatchObject({
      kind: "compaction",
      status: "completed",
      summary: "Goal: ship",
    });
  });
});

function protocolSnapshot(overrides: Partial<ProtocolTaskSnapshot> = {}): ProtocolTaskSnapshot {
  return {
    task: protocolSummary({ status: "preparing" }),
    lifecycle: "open",
    permissionPolicy: "askEveryTime",
    revision: 7,
    preparation: { kind: "ready" },
    agentConfig: {
      state: "ready",
      options: [
        {
          configId: "model" as never,
          label: "Model",
          category: "model",
          kind: "select",
          currentValue: { type: "id", value: "gpt-5" },
          values: [{ value: "gpt-5", label: "GPT-5" }],
        },
      ],
    },
    agentCommands: { state: "ready", commands: [] },
    sendCapability: { state: "ready" },
    historySync: { state: "idle", generation: 0 },
    chat: {
      hasMoreBefore: true,
      hasMessages: true,
      startCursor: "m:1" as MessageId,
      endCursor: "m:3" as MessageId,
      items: [
        {
          messageId: "user-1" as MessageId,
          role: "user",
          status: "complete",
          parts: [
            { kind: "text", text: "hello" },
            {
              kind: "attachment",
              attachment: {
                attachmentId: "attachment-1" as never,
                kind: "fileReference",
                label: "README.md",
              },
            },
          ],
        },
        {
          messageId: "agent-1" as MessageId,
          role: "agent",
          status: "streaming",
          parts: [{ kind: "text", text: "world" }],
        },
        {
          messageId: "activity-1" as MessageId,
          role: "agent",
          status: "complete",
          parts: [
            {
              kind: "activity",
              title: "Running tests",
              status: "failed",
              steps: [
                {
                  kind: "command",
                  commandLabel: "npm test",
                  status: "failed",
                  exitCode: 1,
                  outputPreview: "failed",
                },
                {
                  kind: "tool",
                  toolCallId: "tool-1" as RequestId,
                  name: "edit",
                  status: "completed",
                  inputSummary: "Editing files",
                  detailArtifactId: "artifact_1",
                  permissionOutcomes: [],
                },
              ],
            },
          ],
        },
      ],
    },
    ...overrides,
    subagents: overrides.subagents ?? { totalCount: 0, runningCount: 0, attentionCount: 0, available: true },
    messageQueue: overrides.messageQueue ?? { revision: 0, items: [] },
  };
}

function protocolSummary(overrides: Partial<ProtocolTaskSummary> = {}): ProtocolTaskSummary {
  return {
    taskId: "task-1" as TaskId,
    projectId: "project-1" as ProjectId,
    agentId: "codex" as AgentId,
    lifecycle: "open",
    title: { value: "Task", source: "user" },
    status: "idle" as const,
    updatedAt: "2026-06-27T12:00:00.000Z",
    lastActivity: "2026-06-27T12:00:00.000Z",
    unread: false,
    hasMessages: true,
    workspaceAvailable: true,
    ...overrides,
  };
}

function mappingContext() {
  return {
    agents: [{ agentId: "codex" as AgentId, label: "Codex", icon: "openai", status: "connected" as const }],
    projects: [{ projectId: "project-1" as ProjectId, label: "App", workspaceRoot: "/workspace/App", available: true }],
  };
}

function replica(groups: NavigationGroupReplica[]): NavigationReplica {
  return { section: "tasks", revision: 1, groups };
}

function taskRow(task: ProtocolTaskSummary, live = false): NavigationRow {
  return { live, entry: { kind: "task", task } };
}

function group(
  projectId: string,
  rows: NavigationRow[],
  overrides: Partial<NavigationGroupReplica> = {},
): NavigationGroupReplica {
  const ids = rows.map((_, index) => `row-${index}`);
  return {
    projectId: projectId as ProjectId,
    projectLabel: "Project",
    order: ids,
    rowsById: Object.fromEntries(rows.map((row, index) => [ids[index]!, row])),
    total: rows.length,
    hidden: 0,
    undiscovered: false,
    discovery: "settled",
    ...overrides,
  };
}
