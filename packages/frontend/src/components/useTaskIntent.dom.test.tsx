// @vitest-environment jsdom

import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import type { TaskSnapshot } from "@openaide/app-shell-contracts";
import { TASK_VISIT } from "@openaide/app-server-client";
import type { AppControllerBackendConnection } from "./appControllerBackendLifecycle";
import { NewTaskController } from "./newTaskController";
import { useTaskIntent } from "./useTaskIntent";

vi.mock("../services/frontendLifecycleTelemetry", () => ({ recordFrontendLifecycleEvent: vi.fn() }));

it("keeps a suspended lease asleep on focus but wakes it on explicit return", async () => {
  (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  const controller = new NewTaskController();
  const request = vi.fn(async () => ({}));
  const connection = { supports: () => true, request } as unknown as AppControllerBackendConnection;
  const shell = { kind: "desktop", navigationMode: "project" } as const;
  function Probe({ taskId }: { taskId?: string }) {
    useTaskIntent(connection, true, { surface: "task", shell, taskId }, controller);
    return <div className="composer"><textarea /></div>;
  }
  try {
    await act(async () => root.render(<Probe />));
    const editor = container.querySelector("textarea")!;
    editor.focus();
    expect(controller.preparationRequested()).toBe(false);
    await act(async () => { editor.dispatchEvent(new Event("input", { bubbles: true })); });
    expect(controller.preparationRequested()).toBe(true);
    const draft = { lifecycle: "prepared", task: { task_id: "draft" }, revision: 1 } as TaskSnapshot;
    await act(async () => { controller.updateSnapshot(draft); });
    expect(request).toHaveBeenLastCalledWith(TASK_VISIT, { taskId: "draft", intent: "visible" });
    await act(async () => root.render(<Probe taskId="existing" />));
    expect(request).toHaveBeenLastCalledWith(TASK_VISIT, { taskId: "draft", intent: "away" });
    await act(async () => {
      controller.updateSnapshot({ ...draft, preparation: { kind: "preparing", suspended: true }, revision: 2 });
    });
    document.dispatchEvent(new Event("visibilitychange"));
    expect(controller.preparationRequested()).toBe(false);
    await act(async () => root.render(<Probe />));
    expect(controller.preparationRequested()).toBe(true);
    expect(controller.currentTaskId()).toBe("draft");
  } finally {
    act(() => root.unmount());
    container.remove();
  }
});
