// timing-file: mocked — drive the host health monitor without wall-clock waits.
import { EventEmitter } from "node:events";
import { PassThrough } from "node:stream";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { RuntimeProcess } from "./process";

const { spawn, warnUser } = vi.hoisted(() => ({
  spawn: vi.fn(),
  warnUser: vi.fn(),
}));

vi.mock("node:child_process", () => ({ spawn }));
vi.mock("vscode", () => ({
  workspace: { getConfiguration: () => ({ get: () => undefined }) },
  window: { showWarningMessage: warnUser },
}));

function handoff(kind: "localHttp" | "versionConflict", port: number) {
  const reply = { kind, endpointUrl: `http://127.0.0.1:${port}/probe`, authToken: "fixture" };
  spawn.mockImplementationOnce(() => {
    const child = Object.assign(new EventEmitter(), {
      stdin: new PassThrough(),
      stdout: new PassThrough(),
      stderr: new PassThrough(),
      unref: vi.fn(),
      kill: vi.fn(),
    });
    queueMicrotask(() => child.stdout.end(JSON.stringify(reply) + "\n"));
    return child;
  });
  return reply;
}

let runtime: RuntimeProcess;

beforeEach(() => {
  vi.useFakeTimers();
  spawn.mockReset().mockImplementation(() => { throw new Error("unexpected handoff"); });
  warnUser.mockReset().mockResolvedValue(undefined);
  runtime = new RuntimeProcess(
    { extensionUri: { fsPath: "." }, globalStorageUri: { fsPath: "." } } as never,
    { setLogFile: vi.fn(), info: vi.fn(), warn: vi.fn(), error: vi.fn() } as never,
  );
});

afterEach(() => {
  runtime.dispose();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

it("leaves another version running and recovers automatically once it exits", async () => {
  const first = handoff("localHttp", 31001);
  const other = handoff("versionConflict", 31002);
  const another = handoff("versionConflict", 31003);
  const next = handoff("localHttp", 31004);
  const changed = vi.fn();
  runtime.onAppServerConnectionChanged(changed);
  let live = other.endpointUrl;
  vi.stubGlobal("fetch", async (url: string) => ({ ok: url === live }));

  expect(await runtime.startAppServerConnection()).toEqual(first);
  await vi.advanceTimersByTimeAsync(60_000);
  expect(spawn).toHaveBeenCalledTimes(2);
  expect(spawn.mock.calls[0][1]).toEqual([]);
  expect(spawn.mock.calls[1][1]).toEqual(["--recover"]);
  expect(changed).not.toHaveBeenCalled();
  expect(warnUser).toHaveBeenCalledTimes(1);

  await expect(runtime.startAppServerConnection()).rejects.toThrow("Another version");
  live = another.endpointUrl;
  await vi.advanceTimersByTimeAsync(30_000);
  expect(spawn).toHaveBeenCalledTimes(3);
  expect(spawn.mock.calls[2][1]).toEqual(["--recover"]);
  expect(changed).not.toHaveBeenCalled();
  expect(warnUser).toHaveBeenCalledTimes(1);

  live = next.endpointUrl;
  await vi.advanceTimersByTimeAsync(30_000);
  expect(spawn).toHaveBeenCalledTimes(4);
  expect(changed).toHaveBeenCalledExactlyOnceWith(next);
  expect(await runtime.startAppServerConnection()).toEqual(next);
});

it("continues to recover after a crash when no other version is running", async () => {
  handoff("localHttp", 31001);
  const next = handoff("localHttp", 31002);
  const changed = vi.fn();
  runtime.onAppServerConnectionChanged(changed);
  vi.stubGlobal("fetch", async (url: string) => ({ ok: url === next.endpointUrl }));

  await runtime.startAppServerConnection();
  await vi.advanceTimersByTimeAsync(30_000);

  expect(spawn).toHaveBeenCalledTimes(2);
  expect(spawn.mock.calls[1][1]).toEqual(["--recover"]);
  expect(changed).toHaveBeenCalledExactlyOnceWith(next);
  expect(warnUser).not.toHaveBeenCalled();
});
