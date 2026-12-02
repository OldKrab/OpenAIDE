import { describe, expect, it, vi } from "vitest";
import type { AppServerSession } from "@openaide/app-server-client";
import type { DesktopUpdateSnapshot } from "../../../packages/frontend/src/services/frontendShell";
import { createDesktopUpdates } from "./desktopUpdates";

describe("Desktop update shell adapter", () => {
  it("keeps the newest full native snapshot", async () => {
    const initial = snapshot(2, "idle");
    let onSnapshot: ((event: { payload: DesktopUpdateSnapshot }) => void) | undefined;
    const invoke = vi.fn(async () => initial);
    const updates = createDesktopUpdates({
      invoke,
      listen: vi.fn(async (_event, handler) => {
        onSnapshot = handler as typeof onSnapshot;
        return () => undefined;
      }),
      openReleaseNotes: vi.fn(),
      reload: vi.fn(),
      session: fakeSession(),
    });
    await vi.waitFor(() => expect(updates.snapshot().revision).toBe(2));

    onSnapshot?.({ payload: snapshot(4, "available") });
    onSnapshot?.({ payload: snapshot(3, "failed") });

    expect(updates.snapshot().revision).toBe(4);
    expect(updates.snapshot().kind).toBe("available");
  });

  it("offers only fixed native commands", async () => {
    const invoke = vi.fn(async (command: string) => snapshot(command === "desktop_update_snapshot" ? 1 : 2, "idle"));
    const updates = createDesktopUpdates({
      invoke,
      listen: vi.fn(async () => () => undefined),
      openReleaseNotes: vi.fn(),
      reload: vi.fn(),
      session: fakeSession(),
    });
    await updates.check();
    await updates.download();
    await updates.cancelDownload();

    expect(invoke.mock.calls.map(([command]) => command)).toEqual([
      "desktop_update_snapshot",
      "desktop_check_for_update",
      "desktop_download_update",
      "desktop_cancel_update_download",
    ]);
    expect(invoke.mock.calls.every((call) => call.length === 1)).toBe(true);
  });

  it("saves the beta choice natively and publishes the snapshot it returns", async () => {
    const invoke = vi.fn(async (command: string) =>
      command === "desktop_set_beta_releases" ? { ...snapshot(5, "checking"), betaReleases: true } : snapshot(1, "idle"));
    const updates = createDesktopUpdates({
      invoke,
      listen: vi.fn(async () => () => undefined),
      openReleaseNotes: vi.fn(),
      reload: vi.fn(),
      session: fakeSession(),
    });
    await updates.setBetaReleases(true);

    expect(invoke).toHaveBeenLastCalledWith("desktop_set_beta_releases", { enabled: true });
    expect(updates.snapshot()).toMatchObject({ revision: 5, kind: "checking", betaReleases: true });
  });

  it("detaches the logical client before installer handoff", async () => {
    const session = fakeSession();
    const invoke = vi.fn(async () => snapshot(2, "applying"));
    const updates = createDesktopUpdates({
      invoke,
      listen: vi.fn(async () => () => undefined),
      openReleaseNotes: vi.fn(),
      reload: vi.fn(),
      session,
    });

    await updates.restartAndUpdate();

    expect(session.request).toHaveBeenCalledTimes(3);
    expect(session.close).toHaveBeenCalledOnce();
    expect(invoke).toHaveBeenLastCalledWith("desktop_install_update");
    expect(session.close.mock.invocationCallOrder[0]).toBeLessThan(
      invoke.mock.invocationCallOrder.at(-1) ?? Number.MAX_SAFE_INTEGER,
    );
  });

  it("stops this computer's App Server, not a paired computer's, while the paired one is in use", async () => {
    const session = fakeSession();
    const invoke = vi.fn(async (command: string, _args?: unknown) => (
      command === "desktop_update_prepare_local" ? { kind: "ready" } : snapshot(2, "applying")
    ) as DesktopUpdateSnapshot);
    const updates = createDesktopUpdates({
      invoke,
      listen: vi.fn(async () => () => undefined),
      openReleaseNotes: vi.fn(),
      ownsAppServer: false,
      reload: vi.fn(),
      session,
    });

    await expect(updates.restartAndUpdate({ stopActiveWork: true })).resolves.toBe("started");

    expect(session.request.mock.calls.map(([method]) => method)).toEqual(["client/detach"]);
    expect(session.close).toHaveBeenCalledOnce();
    expect(invoke.mock.calls.slice(1)).toEqual([
      ["desktop_update_prepare_local", { attemptId: expect.any(String), stopActiveWork: true }],
      ["desktop_update_finish_local", { attemptId: expect.any(String), commit: true }],
      ["desktop_install_update"],
    ]);
  });

  it("leaves everything running when this computer's App Server has work to confirm", async () => {
    const session = fakeSession();
    const invoke = vi.fn(async (command: string, _args?: unknown) => (
      command === "desktop_update_prepare_local" ? { kind: "blocked", reason: "activeWork" } : snapshot(2, "idle")
    ) as DesktopUpdateSnapshot);
    const updates = createDesktopUpdates({
      invoke,
      listen: vi.fn(async () => () => undefined),
      openReleaseNotes: vi.fn(),
      ownsAppServer: false,
      reload: vi.fn(),
      session,
    });

    await expect(updates.restartAndUpdate()).resolves.toBe("activeWork");

    expect(session.request).not.toHaveBeenCalled();
    expect(invoke.mock.calls.map(([command]) => command)).not.toContain("desktop_update_finish_local");
  });

  it("aborts this computer's App Server shutdown when it could not be committed", async () => {
    const session = fakeSession();
    const invoke = vi.fn(async (command: string, args?: unknown) => {
      if (command === "desktop_update_prepare_local") return { kind: "ready" } as never;
      if (command === "desktop_update_finish_local" && (args as { commit?: boolean }).commit) throw new Error("unreachable");
      return snapshot(2, "idle");
    });
    const updates = createDesktopUpdates({
      invoke,
      listen: vi.fn(async () => () => undefined),
      openReleaseNotes: vi.fn(),
      ownsAppServer: false,
      reload: vi.fn(),
      session,
    });

    await expect(updates.restartAndUpdate()).rejects.toThrow("unreachable");

    expect(invoke).toHaveBeenLastCalledWith("desktop_update_finish_local", { attemptId: expect.any(String), commit: false });
    expect(session.request).not.toHaveBeenCalled();
  });

  it("continues installer handoff when the final detach response is lost during shutdown", async () => {
    vi.useFakeTimers();
    try {
      const session = fakeSession();
      session.request.mockImplementation(async (method: string) => {
        if (method === "client/updateShutdownPrepare") return { kind: "ready" };
        if (method === "client/detach") return new Promise(() => undefined);
        return {};
      });
      const invoke = vi.fn(async () => snapshot(2, "applying"));
      const updates = createDesktopUpdates({
        invoke,
        listen: vi.fn(async () => () => undefined),
        openReleaseNotes: vi.fn(),
        reload: vi.fn(),
        session,
      });

      const handoff = updates.restartAndUpdate();
      await vi.runAllTimersAsync();

      await expect(Promise.race([
        handoff,
        Promise.resolve("stalled" as const),
      ])).resolves.toBe("started");
      expect(session.close).toHaveBeenCalledOnce();
      expect(invoke).toHaveBeenCalledWith("desktop_install_update");
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not detach when active work requires confirmation", async () => {
    const session = fakeSession();
    session.request.mockImplementationOnce(async () => ({
      kind: "blocked",
      reason: "activeWork",
    }));
    const invoke = vi.fn(async () => snapshot(2, "readyToUpdate"));
    const updates = createDesktopUpdates({
      invoke,
      listen: vi.fn(async () => () => undefined),
      openReleaseNotes: vi.fn(),
      reload: vi.fn(),
      session,
    });

    await expect(updates.restartAndUpdate()).resolves.toBe("activeWork");

    expect(session.close).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalledWith("desktop_install_update");
  });
});

function snapshot(
  revision: number,
  kind: DesktopUpdateSnapshot["kind"],
): DesktopUpdateSnapshot {
  return {
    revision,
    installedVersion: "1.0.0",
    kind,
    offer: kind === "available"
      ? { version: "1.1.0", notes: "Fixes", sizeBytes: 10 }
      : undefined,
  };
}

function fakeSession() {
  return {
    request: vi.fn(async (method: string) => method === "client/updateShutdownPrepare"
      ? { kind: "ready" }
      : {}),
    close: vi.fn(async () => undefined),
  } as unknown as AppServerSession & {
    request: ReturnType<typeof vi.fn>;
    close: ReturnType<typeof vi.fn>;
  };
}
