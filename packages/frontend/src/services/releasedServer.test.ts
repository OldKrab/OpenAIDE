import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, it } from "vitest";
import { CLIENT_INITIALIZE, NAVIGATION_SUBSCRIBE, type ClientInstanceId } from "@openaide/app-server-client";
import { initializeParamsForBootstrap } from "./backendInitialization";
import { navigationViewParams } from "../state/navigationViewParams";
import { actionsFromInitialSnapshot } from "../state/appServerInitialSnapshot";

// CI supplies the pinned release. Local tests can opt in without downloading a binary.
const binary = process.env.OPENAIDE_COMPAT_SERVER;
it.runIf(binary)("opens Task Navigation with the oldest supported App Server", () => {
  const root = mkdtempSync(join(tmpdir(), "openaide-compat-"));
  try {
    const bootstrap = { surface: "navigation", shell: { kind: "web", navigationMode: "project" } } as const;
    const input = [
      { method: CLIENT_INITIALIZE, params: initializeParamsForBootstrap(bootstrap, "compat" as ClientInstanceId) },
      { method: NAVIGATION_SUBSCRIBE, params: navigationViewParams({ projects: [], navigationHistoryLimits: {} }, bootstrap, "tasks") },
    ].map((request, id) => JSON.stringify({ jsonrpc: "2.0", id: String(id), ...request })).join("\n");
    const child = spawnSync(binary!, [], {
      cwd: root,
      env: {
        HOME: root,
        PATH: process.env.PATH,
        OPENAIDE_STORAGE_ROOT: join(root, "state"),
        OPENAIDE_APP_SERVER_PROTOCOL: "app-server-protocol",
      },
      input: input + "\n",
      encoding: "utf8",
      timeout: 30_000,
    });
    if (child.error) throw child.error;
    expect(child.status).toBe(0);
    const replies = child.stdout.trim().split("\n").map(line => JSON.parse(line));
    const reply = (id: string) => {
      const response = replies.find(message => message.id === id);
      expect(response?.error?.error?.code).toBeUndefined();
      return response.result.result;
    };
    const { snapshot } = reply("0");
    expect(snapshot.server.protocolVersion).toEqual({ major: 5, minor: 0 });
    expect(actionsFromInitialSnapshot(snapshot).actions).toContainEqual(expect.objectContaining({ type: "projects" }));
    expect(reply("1").frame).toBeDefined();
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
