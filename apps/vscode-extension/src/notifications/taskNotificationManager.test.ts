import { describe, expect, it, vi } from "vitest";
import type { TaskSummary } from "@openaide/app-server-client";
import {
  createTaskNotificationManager,
  type TaskNotificationEnvironment,
} from "./taskNotificationManager";

describe("VS Code Task notifications", () => {
  it("respects the client chosen when each event occurred", () => {
    const test = environment(Date.parse("2026-07-20T12:00:00.000Z"), "task-2");
    const manager = createTaskNotificationManager({ ...test.environment, notificationClientId: "here" });
    manager.reconcile([]);
    for (const client of ["elsewhere", "here"]) {
      const row = task(client, "finished", "2026-07-20T12:00:01.000Z");
      row.attention!.notificationClientId = client;
      manager.reconcile([row]);
    }
    expect(test.notifications).toHaveLength(1);
  });

  it("suppresses the startup backlog and shows a new unattended event", async () => {
    const test = environment(
      Date.parse("2026-07-20T12:00:00.000Z"),
      "task-2",
    );
    const manager = createTaskNotificationManager(test.environment);

    manager.reconcile([task("old-event", "finished", "2026-07-20T11:59:00.000Z")]);
    manager.reconcile([task("new-event", "needsAnswer", "2026-07-20T12:00:01.000Z")]);

    expect(test.notifications).toEqual([{
      message: "Task needs an answer: Review the implementation",
      action: "Open Task",
    }]);

    test.resolveNotification("Open Task");
    await Promise.resolve();
    expect(test.openTask).toHaveBeenCalledWith("task-1", "Review the implementation");
  });

  it("does not notify the active Task", () => {
    const test = environment(
      Date.parse("2026-07-20T12:00:00.000Z"),
      "task-1",
    );
    const manager = createTaskNotificationManager(test.environment);

    manager.reconcile([]);
    manager.reconcile([task("active-task-event", "finished", "2026-07-20T12:00:02.000Z")]);

    expect(test.notifications).toEqual([]);
  });

  it("does not notify later for an event that occurred while its Task was active", () => {
    const occurredAt = Date.parse("2026-07-20T12:00:01.000Z");
    const test = environment(Date.parse("2026-07-20T12:00:00.000Z"));
    const manager = createTaskNotificationManager(test.environment);

    manager.reconcile([]);
    test.setNow(Date.parse("2026-07-20T12:00:02.000Z"));
    test.setFocusedTask("task-2");
    manager.reconcile([task("focused-event", "finished", new Date(occurredAt).toISOString())]);

    expect(test.notifications).toEqual([]);
  });

  it("notifies when another Task was focused at the event occurrence time", () => {
    const test = environment(
      Date.parse("2026-07-20T12:00:00.000Z"),
      "task-2",
    );
    const manager = createTaskNotificationManager(test.environment);

    manager.reconcile([]);
    manager.reconcile([task("other-task-event", "finished", "2026-07-20T12:00:01.000Z")]);

    expect(test.notifications[0]?.message).toBe("Task finished: Review the implementation");
  });

  it("uses a workbench notification for another Task regardless of window focus", () => {
    const test = environment(
      Date.parse("2026-07-20T12:00:00.000Z"),
      "task-2",
    );
    const manager = createTaskNotificationManager(test.environment);

    manager.reconcile([]);
    manager.reconcile([task("background-event", "finished", "2026-07-20T12:00:02.000Z")]);

    expect(test.notifications).toEqual([{
      message: "Task finished: Review the implementation",
      action: "Open Task",
    }]);
  });

  it("keeps Agent output from expanding a Task notification", async () => {
    const test = environment(Date.parse("2026-07-20T12:00:00.000Z"), "task-2");
    const manager = createTaskNotificationManager(test.environment);
    const completed = task("verbose-title", "finished", "2026-07-20T12:00:01.000Z");
    const fullTitle = "Investigate what happened on Windows\n"
      + "and whose changes caused the test failures: "
      + "FAILED ".repeat(20);
    completed.title = { value: fullTitle };

    manager.reconcile([]);
    manager.reconcile([completed]);

    expect(test.notifications[0]?.message).toBe(
      "Task finished: Investigate what happened on Windows and whose changes caused the test failures…",
    );
    test.resolveNotification("Open Task");
    await Promise.resolve();
    expect(test.openTask).toHaveBeenCalledWith("task-1", fullTitle.trim());
  });

  it("accepts App Server epoch-millisecond attention timestamps", () => {
    const test = environment(1_784_505_208_000, "task-2");
    const manager = createTaskNotificationManager(test.environment);

    manager.reconcile([]);
    manager.reconcile([task("epoch-event", "finished", "1784505209618")]);

    expect(test.notifications[0]?.message).toBe("Task finished: Review the implementation");
  });

  it("delivers an event that occurred on another surface even if its Task becomes active first", () => {
    const test = environment(Date.parse("2026-07-20T12:00:00.000Z"), "task-2");
    const manager = createTaskNotificationManager(test.environment);

    manager.reconcile([]);
    test.setNow(Date.parse("2026-07-20T12:00:03.000Z"));
    test.setFocusedTask("task-1");
    manager.reconcile([task("unfocused-event", "failed", "2026-07-20T12:00:02.000Z")]);

    expect(test.notifications[0]?.message).toBe("Task failed: Review the implementation");
  });

  it("persists delivery receipts so another manager does not duplicate an event", () => {
    const test = environment(Date.parse("2026-07-20T12:00:00.000Z"), "task-2");
    const first = createTaskNotificationManager(test.environment);
    first.reconcile([]);
    first.reconcile([task("handled-event", "stopped", "2026-07-20T12:00:01.000Z")]);
    first.dispose();

    const second = createTaskNotificationManager(test.environment);
    second.reconcile([]);
    second.reconcile([task("handled-event", "stopped", "2026-07-20T12:00:01.000Z")]);

    expect(test.notifications).toHaveLength(1);
  });
});

function task(
  eventId: string,
  reason: NonNullable<TaskSummary["attention"]>["reason"],
  occurredAt: string,
): TaskSummary {
  return {
    taskId: "task-1" as TaskSummary["taskId"],
    projectId: "project-1" as TaskSummary["projectId"],
    agentId: "codex" as TaskSummary["agentId"],
    title: { value: "Review the implementation" },
    status: "idle",
    updatedAt: occurredAt,
    lastActivity: occurredAt,
    unread: true,
    attention: { eventId, reason, occurredAt },
    hasMessages: true,
  };
}

function environment(
  initialNow: number,
  initialFocusedTaskId: string | undefined = "task-1",
) {
  let focusedTaskId = initialFocusedTaskId;
  let now = initialNow;
  let resolveNotification: (selection: string | undefined) => void = () => undefined;
  const focusedTaskListeners = new Set<(taskId: string | undefined) => void>();
  const handled = new Set<string>();
  const notifications: Array<{ message: string; action: string }> = [];
  const openTask = vi.fn();
  const environment: TaskNotificationEnvironment = {
    now: () => now,
    focusedTaskId: () => focusedTaskId,
    readHandledEventIds: () => [...handled],
    rememberHandledEventIds: (eventIds) => {
      handled.clear();
      for (const eventId of eventIds) handled.add(eventId);
    },
    showNotification(message, action) {
      notifications.push({ message, action });
      return new Promise((resolve) => {
        resolveNotification = resolve;
      });
    },
    openTask,
    subscribeFocusedTask(listener) {
      focusedTaskListeners.add(listener);
      return () => focusedTaskListeners.delete(listener);
    },
  };
  return {
    environment,
    notifications,
    openTask,
    resolveNotification: (selection: string | undefined) => resolveNotification(selection),
    setNow(next: number) {
      now = next;
    },
    setFocusedTask(taskId: string | undefined) {
      focusedTaskId = taskId;
      for (const listener of focusedTaskListeners) listener(focusedTaskId);
    },
  };
}
