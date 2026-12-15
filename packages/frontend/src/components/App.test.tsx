import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ActivityStep, ChatMessage } from "@openaide/app-shell-contracts";
import { firstToolPath } from "../state/toolDetailsViewModel";
import { newTaskStatusLabel, relativeTime, taskWorkingStatusLabel } from "./taskSurfaceHelpers";

describe("new task surface", () => {
  it("reserves the New Task status for task-level progress", () => {
    expect(
      newTaskStatusLabel({
        openingNativeSession: true,
        submitting: false,
      }),
    ).toBe("Opening task");
    expect(
      newTaskStatusLabel({
        submitting: true,
      }),
    ).toBe("Starting task");
  });
});

describe("tool detail rendering helpers", () => {
  it("accepts tool details without optional location or content arrays", () => {
    const details = {
      input: {
        command: ["zsh", "-lc", "find . -iname '*readme*' -print"],
        cwd: "sample-workspace",
        fields: [],
      },
      output: {
        exit_code: 0,
        fields: [{ name: "status", value: { kind: "string", value: "completed" } }],
      },
    } as unknown as NonNullable<Extract<ActivityStep, { kind: "tool" }>["details"]>;

    expect(firstToolPath(details)).toBeUndefined();
  });

  it("falls back to input path when no explicit location exists", () => {
    const details = {
      input: {
        command: [],
        path: "/workspace/README.md",
        fields: [],
      },
      output: {
        fields: [],
      },
    } as unknown as NonNullable<Extract<ActivityStep, { kind: "tool" }>["details"]>;

    expect(firstToolPath(details)).toEqual({ path: "/workspace/README.md", line: undefined });
  });
});

describe("task working status label", () => {
  it("describes the latest concrete activity with state-aware wording", () => {
    expect(taskWorkingStatusLabel([], "active", false)).toBe("Starting");
    const progress = agentMessage("progress", "Checking");
    if (progress.message.kind !== "agent_message") throw new Error("Expected an Agent message");
    progress.message.phase = "commentary";
    expect(taskWorkingStatusLabel([progress], "active", false)).toBe("Working");
    progress.message.phase = "finalAnswer";
    expect(taskWorkingStatusLabel([progress], "active", false)).toBe("Writing response");
    expect(taskWorkingStatusLabel([runningToolActivity("m1", "npm test")], "active", false)).toBe("Running npm test");
    expect(taskWorkingStatusLabel([
      runningToolActivity("m2", "rg streaming packages/frontend", "npm test --workspace openaide-frontend"),
    ], "active", false)).toBe("Running npm test --workspace openaide-frontend");
    expect(taskWorkingStatusLabel([namedToolActivity("m3", "read", "README.md", "running")], "active", false)).toBe(
      "Reading README.md",
    );
    expect(taskWorkingStatusLabel([namedToolActivity("m4", "read", "README.md", "completed")], "active", false)).toBe(
      "Read README.md",
    );
    expect(taskWorkingStatusLabel([completedCommandAndThoughtActivity("m5")], "active", false)).toBe("Thought");
  });

  it("advances from a tool group to the active Agent response", () => {
    const activity = completedToolGroupActivity("m6");

    expect(taskWorkingStatusLabel([activity], "active", false)).toBe("Read README.md");
    expect(taskWorkingStatusLabel([activity, agentMessage("m7", "I found the cause.")], "active", false)).toBe(
      "Writing response",
    );
  });

  it("shows a standalone Thought as the latest active work", () => {
    expect(taskWorkingStatusLabel([thoughtMessage("m8")], "active", false)).toBe("Thinking");
  });

  it("starts a new turn instead of reusing work from before the latest user message", () => {
    const previousResponse = agentMessage("m8", "The first turn is complete.");
    const nextPrompt = userMessage("m9", "Now generate a prototype.");

    expect(taskWorkingStatusLabel([previousResponse, nextPrompt], "active", false)).toBe("Starting");
    expect(
      taskWorkingStatusLabel(
        [previousResponse, nextPrompt, namedToolActivity("m10", "read", "DESIGN.md", "running")],
        "active",
        false,
      ),
    ).toBe("Reading DESIGN.md");
  });

  it("yields the live footer to an in-progress Compaction row and drops the Tool that preceded it", () => {
    const tool = namedToolActivity("m11", "read", "DESIGN.md", "completed");

    expect(taskWorkingStatusLabel([tool, compactionMessage("m12", "in_progress")], "active", false)).toBeUndefined();
    expect(taskWorkingStatusLabel([tool, compactionMessage("m12", "completed")], "active", false)).toBe("Working");
    expect(taskWorkingStatusLabel([tool, compactionMessage("m12", "failed")], "active", false)).toBe("Working");
    expect(
      taskWorkingStatusLabel([tool, compactionMessage("m12", "completed"), thoughtMessage("m13")], "active", false),
    ).toBe("Thinking");
    expect(taskWorkingStatusLabel([tool, compactionMessage("m12", "in_progress")], "stopping", false)).toBe("Stopping");
  });

  it("does not expose ACP collaboration metadata while waiting for a subagent", () => {
    const label = taskWorkingStatusLabel([collaborationWaitActivity("m6")], "active", false);

    expect(label).toBe("Waiting for subagent");
    expect(label).not.toContain("senderThreadId");
    expect(label).not.toContain("inProgress");
  });

  it("keeps Shell sending state out of Chat and labels blocked states", () => {
    expect(taskWorkingStatusLabel([], "inactive", true)).toBeUndefined();
    expect(taskWorkingStatusLabel([], "waiting", false)).toBe("Permission needed");
    expect(taskWorkingStatusLabel([systemMessage("app-server-preparation")], "waiting", false)).toBe("Preparing task");
    expect(taskWorkingStatusLabel([], "inactive", false)).toBeUndefined();
    expect(taskWorkingStatusLabel([], "stopping", false)).toBe("Stopping");
  });

  it("identifies whole-session replacement in the live activity row", () => {
    expect(taskWorkingStatusLabel([], "active", false, { state: "syncing", generation: 1 })).toBe("Reloading session");
    expect(taskWorkingStatusLabel([], "inactive", false, { state: "updated", generation: 1 })).toBe("History updated");
  });
});

describe("relativeTime", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-05-23T12:00:00.000Z"));
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("formats runtime epoch-millisecond timestamps", () => {
    expect(relativeTime(String(Date.parse("2026-05-23T11:57:00.000Z")))).toBe("3m");
  });

  it("formats native session ISO timestamps", () => {
    expect(relativeTime("2026-05-23T10:00:00.000Z")).toBe("2h");
  });
});

function runningToolActivity(id: string, inputSummary: string, ...laterInputSummaries: string[]): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "activity",
    message_id: id,
    message: {
      kind: "activity",
      id,
      title: "exec_command",
      status: "running",
      created_at: "2026-05-17T00:00:00Z",
      collapsed: true,
      steps: [inputSummary, ...laterInputSummaries].map((summary) => ({
        kind: "tool" as const,
        name: "execute",
        status: "running" as const,
        input_summary: summary,
      })),
    },
  };
}

function namedToolActivity(
  id: string,
  name: string,
  inputSummary: string,
  status: "running" | "completed",
): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "activity",
    message_id: id,
    message: {
      kind: "activity",
      id,
      title: name,
      status: "running",
      created_at: "2026-05-17T00:00:00Z",
      collapsed: true,
      steps: [{ kind: "tool", name, status, input_summary: inputSummary }],
    },
  };
}

function completedCommandAndThoughtActivity(id: string): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "activity",
    message_id: id,
    message: {
      kind: "activity",
      id,
      title: "Commands",
      status: "completed",
      created_at: "2026-05-17T00:00:00Z",
      collapsed: true,
      steps: [
        { kind: "tool", name: "execute", status: "completed", input_summary: "npm test" },
        { kind: "thought", text: "Review the result." },
      ],
    },
  };
}

function completedToolGroupActivity(id: string): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "activity",
    message_id: id,
    message: {
      kind: "activity",
      id,
      title: "Investigated the live activity status",
      status: "completed",
      created_at: "2026-05-17T00:00:00Z",
      collapsed: true,
      steps: [
        { kind: "tool", name: "search", status: "completed", input_summary: "live activity" },
        { kind: "tool", name: "read", status: "completed", input_summary: "README.md" },
      ],
    },
  };
}

function agentMessage(id: string, text: string): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "agent_message",
    message_id: id,
    message: {
      kind: "agent_message",
      id,
      role: "agent",
      parts: [{ kind: "text", text }],
      created_at: "2026-05-17T00:00:01Z",
    },
  };
}

function compactionMessage(id: string, status: "in_progress" | "completed" | "failed"): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "compaction",
    message_id: id,
    message: { kind: "compaction", id, status, created_at: "2026-05-17T00:00:01Z" },
  };
}

function thoughtMessage(id: string): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "agent_message",
    message_id: id,
    message: {
      kind: "agent_message",
      id,
      role: "thought",
      parts: [{ kind: "text", text: "Check the current state." }],
      created_at: "2026-05-17T00:00:01Z",
    },
  };
}

function userMessage(id: string, text: string): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "user",
    message_id: id,
    message: {
      kind: "user",
      id,
      text,
      created_at: "2026-05-17T00:00:02Z",
    },
  };
}

function collaborationWaitActivity(id: string): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "activity",
    message_id: id,
    message: {
      kind: "activity",
      id,
      title: "wait",
      status: "running",
      created_at: "2026-05-17T00:00:00Z",
      collapsed: true,
      steps: [{
        kind: "tool",
        name: "other",
        status: "running",
        input_summary: "senderThreadId 019f4bed-64e2-77f3-922a-d787c1d99968, status inProgress",
      }],
    },
  };
}

function systemMessage(id: string): ChatMessage {
  return {
    cursor: id,
    identity: id,
    message_type: "interruption",
    message_id: id,
    message: {
      kind: "interruption",
      id,
      reason: "backend_unavailable",
      message: "Preparing",
      created_at: "2026-05-17T00:00:00Z",
      recoverable: false,
    },
  };
}
