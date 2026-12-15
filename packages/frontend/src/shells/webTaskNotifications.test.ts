import { describe, expect, it, vi } from "vitest";
import type { TaskSummary } from "@openaide/app-shell-contracts";
import {
  createWebTaskNotificationManager,
  formatTaskNotificationDecision,
  type TaskNotificationDecision,
  type WebTaskNotificationEnvironment,
} from "./webTaskNotifications";

describe("Web Task notifications", () => {
  it("only the active client may present a completion, without claiming another tab's alert", () => {
    const other = testEnvironment({ focused: false, permission: "granted", enabled: true });
    const active = testEnvironment({ focused: false, permission: "granted", enabled: true });
    const publish = vi.fn();
    const background = createWebTaskNotificationManager({ ...other, notificationClientId: "other", publish });
    const foreground = createWebTaskNotificationManager({ ...active, notificationClientId: "active" });
    const row = task("finished-on-active", "finished");
    row.attention!.notification_client_id = "active";
    for (const manager of [background, foreground]) {
      manager.reconcile("root", []);
      manager.reconcile("root", [row]);
    }
    expect(other.notifications).toHaveLength(0);
    expect(publish).not.toHaveBeenCalledWith(expect.objectContaining({ type: "handled" }));
    expect(active.notifications).toHaveLength(1);
    background.reconcile("root", [task("after-idle", "finished")]);
    expect(other.notifications).toHaveLength(1);
  });

  it("uses the first authoritative task list as a silent startup baseline", () => {
    const environment = testEnvironment({ focused: false, permission: "granted", enabled: true });
    const manager = createWebTaskNotificationManager(environment);

    manager.reconcile("root-1", [task("attention-old", "finished")]);

    expect(environment.notifications).toHaveLength(0);
  });

  it("shows a new unattended event and opens its Task when clicked", () => {
    vi.useFakeTimers();
    try {
      const openTask = vi.fn();
      const focusWindow = vi.fn();
      const environment = testEnvironment({
        focused: false,
        permission: "granted",
        enabled: true,
        focusWindow,
        openTask,
      });
      const manager = createWebTaskNotificationManager(environment);
      manager.reconcile("root-1", []);

      manager.reconcile("root-1", [task("attention-1", "needsPermission")]);

      expect(environment.notifications).toHaveLength(1);
      expect(environment.notifications[0]).toMatchObject({
        title: "Permission needed",
        options: {
          body: "Implement notifications",
          icon: "/openaide.png",
          tag: "openaide-task-task-1",
        },
      });
      environment.notifications[0].click();
      vi.runAllTimers();
      expect(focusWindow).toHaveBeenCalledTimes(1);
      expect(openTask).toHaveBeenCalledWith("task-1", "Implement notifications");
      expect(environment.notifications[0].closed).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it("routes the notified Task before synchronously focusing the browser", () => {
    const activation: string[] = [];
    const environment = testEnvironment({
      focused: false,
      permission: "granted",
      enabled: true,
      focusWindow: () => { activation.push("focus"); },
      openTask: (taskId) => { activation.push(`open:${taskId}`); },
    });
    const manager = createWebTaskNotificationManager(environment);
    manager.reconcile("root-1", []);
    manager.reconcile("root-1", [task("attention-second", "finished")]);

    environment.notifications[0].click();

    expect(activation).toEqual(["open:task-1", "focus"]);
  });

  it("delivers App Server millisecond-epoch attention timestamps", () => {
    const environment = testEnvironment({ focused: false, permission: "granted", enabled: true });
    const manager = createWebTaskNotificationManager(environment);
    manager.reconcile("root-1", []);
    const completed = task("attention-epoch", "finished");
    completed.attention!.occurred_at = "1784116599266";

    manager.reconcile("root-1", [completed]);

    expect(environment.notifications).toHaveLength(1);
  });

  it("suppresses events that occur while any coordinated tab is focused", () => {
    const shared = sharedBrowserState();
    const firstEnvironment = testEnvironment({
      focused: true,
      permission: "granted",
      enabled: true,
      shared,
    });
    const secondEnvironment = testEnvironment({
      focused: false,
      permission: "granted",
      enabled: true,
      shared,
    });
    const first = createWebTaskNotificationManager(firstEnvironment);
    const second = createWebTaskNotificationManager(secondEnvironment);
    first.reconcile("root-1", []);
    second.reconcile("root-1", []);

    first.reconcile("root-1", [task("attention-1", "finished")]);
    second.reconcile("root-1", [task("attention-1", "finished")]);
    firstEnvironment.setFocused(false);
    second.reconcile("root-1", [task("attention-1", "finished")]);

    expect(firstEnvironment.notifications).toHaveLength(0);
    expect(secondEnvironment.notifications).toHaveLength(0);
  });

  it("deduplicates unattended delivery across coordinated tabs", () => {
    const shared = sharedBrowserState();
    const firstEnvironment = testEnvironment({ focused: false, permission: "granted", enabled: true, shared });
    const secondEnvironment = testEnvironment({ focused: false, permission: "granted", enabled: true, shared });
    const first = createWebTaskNotificationManager(firstEnvironment);
    const second = createWebTaskNotificationManager(secondEnvironment);
    first.reconcile("root-1", []);
    second.reconcile("root-1", []);

    first.reconcile("root-1", [task("attention-1", "finished")]);
    second.reconcile("root-1", [task("attention-1", "finished")]);

    expect(firstEnvironment.notifications.length + secondEnvironment.notifications.length).toBe(1);
  });

  it("delivers a reconnect event that occurred before the page gained focus", () => {
    const environment = testEnvironment({ focused: false, permission: "granted", enabled: true });
    const manager = createWebTaskNotificationManager(environment);
    manager.reconcile("root-1", []);

    environment.setNow("2026-07-15T10:00:01.000Z");
    environment.setFocused(true);
    manager.reconcile("root-1", [task("attention-1", "finished")]);

    expect(environment.notifications).toHaveLength(1);
  });

  it("suppresses a delayed event observed just after the page loses focus", () => {
    const environment = testEnvironment({ focused: true, permission: "granted", enabled: true });
    const manager = createWebTaskNotificationManager(environment);
    manager.reconcile("root-1", []);

    environment.setNow("2026-07-15T10:00:01.000Z");
    environment.setFocused(false);
    manager.reconcile("root-1", [task("attention-1", "finished")]);

    expect(environment.notifications).toHaveLength(0);
  });

  it("replaces and clears the current notification per Task", () => {
    const environment = testEnvironment({ focused: false, permission: "granted", enabled: true });
    const manager = createWebTaskNotificationManager(environment);
    manager.reconcile("root-1", []);
    manager.reconcile("root-1", [task("attention-1", "needsPermission")]);
    const first = environment.notifications[0];

    manager.reconcile("root-1", [task("attention-2", "failed")]);

    expect(first.closed).toBe(true);
    expect(environment.notifications[1]).toMatchObject({
      title: "Task failed",
      options: { body: "Implement notifications" },
    });
    manager.reconcile("root-1", [task(undefined)]);
    expect(environment.notifications[1].closed).toBe(true);
  });

  it("requests permission only when explicitly enabled and exposes blocked state", async () => {
    const environment = testEnvironment({ focused: false, permission: "default", enabled: false });
    const manager = createWebTaskNotificationManager(environment);
    expect(manager.getSettings()).toEqual({ status: "off" });

    environment.permissionRequestResult = "denied";
    await manager.setEnabled(true);

    expect(environment.requestPermission).toHaveBeenCalledTimes(1);
    expect(manager.getSettings()).toEqual({ status: "blocked" });
    await manager.setEnabled(false);
    expect(manager.getSettings()).toEqual({ status: "off" });
  });

  it("logs why each new event did or did not notify, without the Task title", async () => {
    const environment = testEnvironment({ focused: false, permission: "granted", enabled: true });
    const manager = createWebTaskNotificationManager(environment);
    manager.reconcile("root-1", [task("attention-backlog")]);

    manager.reconcile("root-1", [task("attention-shown", "needsAnswer")]);
    manager.reconcile("root-1", [task(undefined)]);
    environment.setFocused(true);
    manager.reconcile("root-1", [task("attention-focused")]);
    environment.setFocused(false);
    const early = task("attention-early");
    early.attention!.occurred_at = "2026-07-15T08:00:00.000Z";
    manager.reconcile("root-1", [early]);
    await manager.setEnabled(false);
    manager.reconcile("root-1", [task("attention-off")]);

    expect(environment.decisions.map(formatTaskNotificationDecision)).toEqual([
      "task_attention_notification outcome=baseline count=1",
      "task_attention_notification outcome=shown event_id=attention-shown reason=needsAnswer",
      "task_attention_notification outcome=withdrawn count=1 cause=superseded",
      "task_attention_notification outcome=suppressed event_id=attention-focused reason=finished cause=attended",
      "task_attention_notification outcome=suppressed event_id=attention-early reason=finished cause=beforeEnabled",
      "task_attention_notification outcome=suppressed event_id=attention-off reason=finished cause=off",
    ]);
    expect(JSON.stringify(environment.decisions)).not.toContain("Implement notifications");
  });
});

function task(
  eventId?: string,
  reason: NonNullable<TaskSummary["attention"]>["reason"] = "finished",
): TaskSummary {
  return {
    task_id: "task-1",
    project_id: "project-1",
    title: "Implement notifications",
    status: eventId ? "waiting" : "inactive",
    task_version: 1,
    message_history_version: 1,
    has_messages: true,
    unread: Boolean(eventId),
    pinned: false,
    attention: eventId ? {
      event_id: eventId,
      reason,
      occurred_at: "2026-07-15T10:00:00.000Z",
    } : undefined,
    created_at: "2026-07-15T09:00:00.000Z",
    updated_at: "2026-07-15T10:00:00.000Z",
    last_activity: "2026-07-15T10:00:00.000Z",
    agent_id: "codex",
    agent_name: "Codex",
    isolation: "local",
    workspace_root: "",
  };
}

type TestNotification = {
  title: string;
  options: NotificationOptions;
  closed: boolean;
  click(): void;
};

function sharedBrowserState() {
  const values = new Map<string, string>();
  const listeners = new Set<(message: unknown) => void>();
  return { values, listeners };
}

function testEnvironment({
  enabled,
  focusWindow = vi.fn(),
  focused,
  openTask = vi.fn(),
  permission,
  shared = sharedBrowserState(),
}: {
  enabled: boolean;
  focusWindow?: () => void;
  focused: boolean;
  openTask?: (taskId: string, title: string) => void;
  permission: NotificationPermission;
  shared?: ReturnType<typeof sharedBrowserState>;
}) {
  let currentFocused = focused;
  let currentPermission = permission;
  let currentTime = Date.parse("2026-07-15T09:30:00.000Z");
  const focusListeners = new Set<() => void>();
  const notifications: TestNotification[] = [];
  const requestPermission = vi.fn(async () => {
    currentPermission = environment.permissionRequestResult;
    return currentPermission;
  });
  if (enabled) {
    shared.values.set("openaide.desktopNotifications.enabled", "true");
    shared.values.set("openaide.desktopNotifications.enabledAt", "2026-07-15T09:00:00.000Z");
  }
  const decisions: TaskNotificationDecision[] = [];
  const environment: WebTaskNotificationEnvironment & {
    decisions: TaskNotificationDecision[];
    notifications: TestNotification[];
    permissionRequestResult: NotificationPermission;
    requestPermission: ReturnType<typeof vi.fn>;
    setFocused(focused: boolean): void;
    setNow(timestamp: string): void;
  } = {
    decisions,
    log: (decision) => { decisions.push(decision); },
    notifications,
    permissionRequestResult: permission,
    requestPermission,
    notificationIconUrl: "/openaide.png",
    storage: {
      getItem: (key) => shared.values.get(key) ?? null,
      setItem: (key, value) => shared.values.set(key, value),
      removeItem: (key) => shared.values.delete(key),
    },
    now: () => currentTime,
    isFocused: () => currentFocused,
    notificationPermission: () => currentPermission,
    requestNotificationPermission: requestPermission,
    notificationsSupported: () => true,
    showNotification(title, options, onClick) {
      const notification: TestNotification = {
        title,
        options,
        closed: false,
        click: onClick,
      };
      notifications.push(notification);
      return { close: () => { notification.closed = true; } };
    },
    focusWindow,
    openTask,
    subscribeFocus(listener) {
      focusListeners.add(listener);
      return () => focusListeners.delete(listener);
    },
    publish(message) {
      for (const listener of shared.listeners) listener(message);
    },
    subscribeMessages(listener) {
      shared.listeners.add(listener);
      return () => shared.listeners.delete(listener);
    },
    setFocused(nextFocused) {
      currentFocused = nextFocused;
      for (const listener of focusListeners) listener();
    },
    setNow(timestamp) {
      currentTime = Date.parse(timestamp);
    },
  };
  return environment;
}
