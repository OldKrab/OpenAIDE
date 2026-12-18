// @vitest-environment jsdom

import { afterEach, expect, it, vi } from "vitest";
import type { DeviceCollectionSnapshot, McpServerDefinition, WorktreeId, WorktreeRepositoryId, WorktreeSummary } from "@openaide/app-server-client";
import type { SkillSettingsDetails, SkillSettingsRecord } from "@openaide/app-shell-contracts";
import type { ProjectOption } from "../../state/composerOptions";
import * as frontendShell from "../../services/frontendShell";
import type { DesktopUpdateCapability, DesktopUpdateSnapshot, FrontendShell } from "../../services/frontendShell";
import { button, buttons, click, dialog, mountSettings, pageText, settle, type, unmount } from "./settingsTestSupport";
import type { WorktreeSettingsIntents } from "./worktreeSettingsModel";

afterEach(() => {
  unmount();
  vi.restoreAllMocks();
});

function useShell(shell: Partial<FrontendShell>) {
  vi.spyOn(frontendShell, "currentFrontendShell").mockReturnValue(shell as FrontendShell);
}

const row = (name: string) => [...document.querySelectorAll("li")].find((item) => item.querySelector("strong")?.textContent === name)!;

// MCP servers

const filesystem = {
  id: "mcp-files",
  label: "Filesystem",
  description: "Approved files",
  enabled: true,
  scope: { kind: "global" as const },
  transport: "stdio" as const,
  status: "configured" as const,
};
const filesystemDefinition = {
  id: "mcp-files",
  label: "Filesystem",
  description: "Approved files",
  enabled: true,
  scope: { kind: "global" },
  configuration: { transport: "stdio", commandLine: "/usr/bin/mcp serve", command: "/usr/bin/mcp", args: ["serve"], secretEnv: ["TOKEN"] },
} as McpServerDefinition;
const mcpState = (servers = [filesystem]) => ({
  activeTab: "mcp" as const,
  availableTabs: ["general" as const, "mcp" as const],
  loading: false,
  mcpServers: servers,
  mcpServersAvailability: "available" as const,
});

it("turns an MCP server off from the list", async () => {
  const onSetMcpServerEnabled = vi.fn();
  await mountSettings({ onSetMcpServerEnabled, state: mcpState() });

  await click("Filesystem enabled");

  expect(onSetMcpServerEnabled).toHaveBeenCalledWith("mcp-files", false);
});

it("opens an MCP server with its configuration and keeps stored secrets write-only", async () => {
  const onGetMcpServerDetails = vi.fn(async () => filesystemDefinition);
  await mountSettings({ onGetMcpServerDetails, state: mcpState() });

  await click("Open Filesystem");
  await settle();

  expect(onGetMcpServerDetails).toHaveBeenCalledWith("mcp-files");
  const page = document.querySelector('section[aria-label="MCP server details"]')!;
  expect(page.querySelector<HTMLInputElement>('input[aria-label="Command"]')?.value).toBe("/usr/bin/mcp serve");
  expect(page.querySelector<HTMLInputElement>('input[aria-label="Environment name"]')?.value).toBe("TOKEN");
  expect(page.querySelector<HTMLInputElement>('input[aria-label="Environment value"]')?.value).toBe("");
  // Nothing changed yet, so there is nothing to save.
  expect(buttons("Save")).toHaveLength(0);
  expect(buttons("Delete server…")).toHaveLength(1);
});

it("adds an MCP server and refuses a new secret that has no value", async () => {
  const onSaveMcpServer = vi.fn();
  await mountSettings({ onSaveMcpServer, state: mcpState([]) });

  await click("Add server");
  await type("Server name", "Filesystem");
  await type("Command", "/usr/bin/mcp serve");
  await click("Add variable");
  await type("Environment name", "TOKEN");
  await click("TOKEN is secret");
  await click("Add server");

  expect(onSaveMcpServer).not.toHaveBeenCalled();
  expect(document.querySelector('[role="alert"]')?.textContent).toContain("Enter a value for the new secret TOKEN");

  await type("Environment value", "s3cret");
  await click("Add server");

  expect(onSaveMcpServer).toHaveBeenCalledTimes(1);
  expect(onSaveMcpServer.mock.calls[0][0]).toMatchObject({
    server: { label: "Filesystem", configuration: { transport: "stdio", commandLine: "/usr/bin/mcp serve", secretEnv: ["TOKEN"] } },
    previous: undefined,
    secretValues: [{ field: "env", name: "TOKEN", value: "s3cret" }],
  });
});

it("deletes an MCP server only after confirmation", async () => {
  const onDeleteMcpServer = vi.fn();
  await mountSettings({ onDeleteMcpServer, onGetMcpServerDetails: async () => filesystemDefinition, state: mcpState() });

  await click("Open Filesystem");
  await settle();
  await click("Delete server…");

  expect(onDeleteMcpServer).not.toHaveBeenCalled();
  await click("Delete server");
  await settle();

  expect(onDeleteMcpServer).toHaveBeenCalledWith(filesystemDefinition);
});

it("says when MCP configuration cannot be read", async () => {
  await mountSettings({ state: { ...mcpState([]), mcpServersAvailability: "unavailable" } });

  expect(pageText()).toContain("MCP settings unavailable");
  expect(buttons("Add server")).toHaveLength(0);
});

// Skills

const research: SkillSettingsRecord = {
  id: "skill-opaque",
  label: "Research",
  scope: "global",
  source_label: "User configuration",
  status: "valid",
  description: "Find primary sources",
  warnings: [],
  tags: [],
  last_scanned_at: "now",
};

it("opens a Skill with its description, file, and instructions, and folds long metadata", async () => {
  const details: SkillSettingsDetails = {
    generated_at: "now",
    skill: research,
    document: {
      name: "Research",
      description: "Find primary sources",
      additional_fields: ["license", "compatibility", "model", "context", "agent", "version", "author"].map((name) => ({ name, value: `${name} value` })),
      instructions: "# Workflow\n\nRead every source.",
      source: "---\nname: Research\n---\n# Workflow",
    },
  };
  const onGetSkillDetails = vi.fn(async () => details);
  await mountSettings({
    onGetSkillDetails,
    state: { activeTab: "skills", availableTabs: ["general", "skills"], loading: false, skills: [research], skillsAvailability: "available" },
  });

  await click("Open Research");
  await settle();

  expect(onGetSkillDetails).toHaveBeenCalledWith("skill-opaque");
  const page = document.querySelector('article[aria-label="Skill details"]')!;
  const headings = () => [...page.querySelectorAll("h2")].map((heading) => heading.textContent);
  // The file sits above the instructions so it is not below a long document.
  expect(headings()).toEqual(["Settings", "File", "Instructions"]);
  expect(page.textContent).toContain("Find primary sources");
  expect(page.textContent).toContain("SKILL.md");
  expect(page.textContent).toContain("Read every source.");
  expect(page.querySelectorAll("dt")).toHaveLength(5);

  await click("Show all 7");
  expect(page.querySelectorAll("dt")).toHaveLength(7);

  await click("Source");
  expect(page.querySelector("pre")?.textContent).toContain("name: Research");
});

// Worktrees

const project: ProjectOption = {
  label: "OpenAIDE",
  projectId: "project-1",
  projectWorktreeId: "project-root",
  workspaceRoot: "/work/OpenAIDE",
  worktreeRepositoryId: "repository-1",
} as ProjectOption;

function worktree(overrides: Partial<WorktreeSummary> = {}): WorktreeSummary {
  return {
    availability: "available",
    forgotten: false,
    head: { kind: "branch", name: "feature/search", commit: "53cbe91d" },
    isMain: false,
    linkedTaskCount: 1,
    name: "Search",
    ownership: "managed",
    path: "/work/OpenAIDE/.worktrees/search",
    runningTaskCount: 0,
    worktreeId: "search" as WorktreeId,
    ...overrides,
  } as WorktreeSummary;
}

function worktreeIntents(overrides: Partial<WorktreeSettingsIntents> = {}): WorktreeSettingsIntents {
  return {
    createWorktree: vi.fn(),
    openTask: vi.fn(),
    recreateWorktree: vi.fn(),
    refreshWorktrees: vi.fn(async () => undefined),
    removalPreflight: vi.fn(),
    removeWorktree: vi.fn(async () => undefined),
    ...overrides,
  } as WorktreeSettingsIntents;
}

const worktreeProps = (intents: WorktreeSettingsIntents, onNewTaskInWorktree = vi.fn()) => ({
  onNewTaskInWorktree,
  projects: [project],
  state: { activeTab: "worktrees" as const, loading: false },
  worktreeIntents: intents,
  worktreeRepositories: { "repository-1": { repositoryId: "repository-1" as WorktreeRepositoryId, revision: 1, worktrees: [worktree()] } },
});

it("reads worktrees again when the section is shown and starts a Task in one", async () => {
  const intents = worktreeIntents();
  const onNewTask = vi.fn();
  await mountSettings(worktreeProps(intents, onNewTask));
  await settle();

  expect(intents.refreshWorktrees).toHaveBeenCalledWith(project);
  expect(pageText()).toContain("OpenAIDE");

  await click("Open Search");
  expect(document.querySelector('article[aria-label="Worktree details"]')?.textContent).toContain("/work/OpenAIDE/.worktrees/search");
  await click("New task here");

  expect(onNewTask).toHaveBeenCalledWith(project, expect.objectContaining({ worktreeId: "search" }));
});

it("removes a worktree only after the App Server says it is safe and the user confirms", async () => {
  const intents = worktreeIntents({ removalPreflight: vi.fn(async () => ({ status: "safe" })) as never });
  await mountSettings(worktreeProps(intents));

  await click("Open Search");
  await click("Remove worktree…");
  await settle();

  expect(intents.removeWorktree).not.toHaveBeenCalled();
  expect(dialog("Remove worktree confirmation")?.textContent).toContain("The folder will be deleted.");
  await click("Remove");
  await settle();

  expect(intents.removeWorktree).toHaveBeenCalledTimes(1);
});

it("offers Worktrees only where the client can manage them", async () => {
  await mountSettings({ state: { activeTab: "general", loading: false } });

  expect(buttons("Worktrees")).toHaveLength(0);
});

// Remote

const phone = { deviceId: "device_1", name: "Phone", model: "Example 9", addedAtMs: 1_700_000_000_000, addedBy: "workstation" };

function deviceIntents() {
  return {
    cancelInvite: vi.fn(async () => undefined),
    createInvite: vi.fn(async () => ({ code: "OAI1ABCDEFGH", expiresAtMs: Date.now() + 600_000 })),
    remove: vi.fn(async () => undefined),
    replacementImpact: vi.fn(async () => ({ activeTurns: 0, pendingTaskRequests: 0, openTerminals: 0 })),
    setRelay: vi.fn(async () => ({ removedDevices: 0 })),
    relayPeople: vi.fn(async () => []),
    relayAddPerson: vi.fn(async (name: string, canManage: boolean) => ({ person: { name, canManage, thisComputer: false }, key: "https://relay.example/?token=k" })),
    relayRevokePerson: vi.fn(async () => undefined),
  };
}

const remoteState = (devices: DeviceCollectionSnapshot) => ({ activeTab: "remote" as const, devices, loading: false });

it("names the computer whose devices are listed and removes one after confirmation", async () => {
  const intents = deviceIntents();
  await mountSettings({ deviceIntents: intents, state: remoteState({ remoteAccess: "on", serverName: "workstation", devices: [phone] }) });

  expect([...document.querySelectorAll("h2")].map((heading) => heading.textContent)).toContain("Devices using workstation");
  expect(row("Phone").textContent).toContain("Offline");
  // Who the device is and when it was paired wait in its menu, with Remove.
  await click("Phone actions");
  expect(document.querySelector('[role="menu"]')?.textContent).toContain("Example 9");

  await click("Remove Phone");
  expect(intents.remove).not.toHaveBeenCalled();
  await click("Remove device");
  await settle();

  expect(intents.remove).toHaveBeenCalledWith("device_1");
});

it("adds a device with a single-use code, says where it goes, and withdraws the code on close", async () => {
  const intents = deviceIntents();
  const snapshot: DeviceCollectionSnapshot = { remoteAccess: "on", serverName: "workstation" };
  await mountSettings({ deviceIntents: intents, state: remoteState(snapshot) });

  await click("Give another device access");
  await settle();

  expect(intents.createInvite).toHaveBeenCalledOnce();
  const adding = dialog("Give another device access to workstation");
  expect(adding?.querySelector('[role="img"]')?.getAttribute("aria-label")).toBe("a new device uses workstation");
  expect(document.querySelector('[aria-label="Pairing code as a QR code"]')).not.toBeNull();
  expect(document.querySelector('[aria-label="Pairing code text"]')?.textContent).toBe("OAI1 ABCD EFGH");
  expect(adding?.querySelector(".settings-pairing-path")?.getAttribute("aria-label"))
    .toBe("On the other device: Settings, then Remote, then Use another computer, or the first screen of a new phone.");

  await mountSettings({ deviceIntents: intents, state: remoteState({ ...snapshot, devices: [phone] }) });
  expect(dialog("Give another device access to workstation")?.textContent).toContain("Phone can use workstation");

  await click("Done");
  expect(intents.cancelInvite).toHaveBeenCalled();
});

const studio = { id: "a".repeat(64), name: "Studio", current: false };

function desktopComputers(computers = [studio]) {
  const snapshot = { device: "computer" as const, computers };
  return {
    snapshot: () => snapshot,
    subscribe: () => () => undefined,
    pair: vi.fn().mockResolvedValue(undefined),
    use: vi.fn().mockResolvedValue("switched"),
    forget: vi.fn().mockResolvedValue(undefined),
  };
}

it("shows which computer the Desktop is connected to and switches to another", async () => {
  const computers = desktopComputers();
  useShell({ computers });
  await mountSettings({ state: { activeTab: "remote", loading: false } });
  await settle();

  expect(row("This computer").textContent).toContain("In use");
  // The computer in use is not pressable; every other row switches when pressed.
  expect(buttons("Use This computer")).toHaveLength(0);
  await click("Use Studio");
  await settle();

  expect(computers.use).toHaveBeenCalledWith(studio.id, expect.stringMatching(/^computer-switch-/));
});

it("shows a switch under way on its target only, with Cancel there", async () => {
  const computers = { ...desktopComputers(), use: vi.fn(() => new Promise<never>(() => undefined)), cancel: vi.fn(async () => undefined) };
  useShell({ computers });
  await mountSettings({ state: { activeTab: "remote", loading: false } });
  await settle();

  await click("Use Studio");
  await settle();

  expect(row("Studio").textContent).toContain("Connecting…");
  expect(row("This computer").textContent).not.toContain("In use");
  expect((button("Studio actions") as HTMLButtonElement).disabled).toBe(true);
  await click("Cancel");
  expect(computers.cancel).toHaveBeenCalled();
});

it("offers to set up a phone that cannot run its own workspace instead of switching to it", async () => {
  const snapshot = { device: "phone" as const, computers: [{ ...studio, current: true }], thisDeviceReady: false };
  const computers = { ...desktopComputers(), snapshot: () => snapshot };
  const execute = vi.fn(async () => undefined);
  const phoneState = { remote: true, paired: true, termux: false, permission: false, computer: studio.name, computers: [] };
  useShell({ computers, connectionSettings: { snapshot: () => phoneState, subscribe: () => () => undefined, execute } } as unknown as Partial<FrontendShell>);
  await mountSettings({ state: { activeTab: "remote", loading: false } });
  await settle();

  expect(row("This phone").textContent).toContain("Not set up");
  await click("Set up this phone");
  await settle();

  expect(execute).toHaveBeenCalledWith({ action: "phone_setup" });
  expect(computers.use).not.toHaveBeenCalled();
});

it.each([
  ["macos", "Apple Silicon DMG"],
  ["vscodeExtension", "Open Extensions in VS Code"],
  ["windows", "Settings → General"],
])("shows %s instructions and the exact release without a remote install action", async (installation, step) => {
  const computers = { ...desktopComputers([{ ...studio, current: true }]), rememberVersion: vi.fn(async () => undefined) };
  useShell({ computers });
  const updateInfo = vi.fn().mockResolvedValue({ installation, checked: true, installedVersion: "1.0.0", availableVersion: "1.1.0" });
  const intents = { ...deviceIntents(), updateInfo };
  await mountSettings({ deviceIntents: intents });
  expect(updateInfo).not.toHaveBeenCalled();
  await mountSettings({ deviceIntents: intents, state: { activeTab: "remote", loading: false } });
  await settle();
  expect(row("Studio").textContent).toContain("1.0.0 → 1.1.0");
  expect(computers.rememberVersion).toHaveBeenCalledWith(studio.id, "1.0.0");
  expect(buttons("Update")).toHaveLength(0);
  await click("How to update");
  expect(dialog("Studio")?.textContent).toContain(step);
  expect(dialog("Studio")?.querySelector("a")?.href).toBe("https://github.com/OldKrab/OpenAIDE/releases/tag/v1.1.0");
});

it("gives older paired computers general instructions without claiming they are current", async () => {
  useShell({ computers: desktopComputers([{ ...studio, current: true }]) });
  const updateInfo = vi.fn().mockRejectedValue(new Error("unsupported method"));
  await mountSettings({ deviceIntents: { ...deviceIntents(), updateInfo }, state: { activeTab: "remote", loading: false } });
  await settle();
  expect(row("Studio").textContent).toContain("app or extension on that computer");
  await click("How to update");
  expect(dialog("Studio")?.textContent).not.toContain("Up to date");
  expect(dialog("Studio")?.querySelector("a")?.href).toBe("https://github.com/OldKrab/OpenAIDE/releases");
});

it("renames locally by id, prevents blank names and restores the original", async () => {
  const saved = { ...studio, alias: "Office" };
  const rename = vi.fn().mockRejectedValueOnce(new Error("storage")).mockResolvedValue(undefined);
  const computers = { ...desktopComputers([saved]), rename };
  useShell({ computers });
  await mountSettings({ state: { activeTab: "remote", loading: false } });
  await click("Office actions");
  await click("Rename");
  expect((button("Save") as HTMLButtonElement).disabled).toBe(true);
  await type("Display name", "   ");
  expect((button("Save") as HTMLButtonElement).disabled).toBe(true);
  await type("Display name", "  Laptop  ");
  await click("Save");
  expect(rename).toHaveBeenCalledWith(studio.id, "Laptop");
  expect(dialog("Rename computer")?.textContent).toContain("Could not save");
  await click("Use original name “Studio”");
  await click("Save");
  expect(rename).toHaveBeenLastCalledWith(studio.id, "");
  expect(dialog("Rename computer")).toBeNull();
  expect(computers.use).not.toHaveBeenCalled();
});

it("explains that forgetting the active computer on an unready phone opens Connection", async () => {
  const snapshot = { device: "phone" as const, computers: [{ ...studio, current: true }], thisDeviceReady: false };
  const computers = { ...desktopComputers(), snapshot: () => snapshot };
  useShell({ computers });
  await mountSettings({ state: { activeTab: "remote", loading: false } });
  await settle();

  await click("Studio actions");
  await click("Forget Studio");
  const detail = dialog("Forget Studio?")?.textContent;
  expect(detail).toContain("Connection");
  expect(detail).not.toContain("Work moves");
  await click("Forget");
  expect(computers.forget).toHaveBeenCalledWith(studio.id);
});

it("forgets a paired computer only after saying what happens", async () => {
  const computers = desktopComputers([{ ...studio, current: true }]);
  useShell({ computers });
  await mountSettings({ state: { activeTab: "remote", loading: false } });
  await settle();

  await click("Studio actions");
  await click("Forget Studio");
  expect(computers.forget).not.toHaveBeenCalled();
  expect(document.querySelector('[role="dialog"]')?.textContent).toContain("Work moves to this computer");
  await click("Forget");
  await settle();

  expect(computers.forget).toHaveBeenCalledWith(studio.id);
});

it("ends the computers with Use another computer, which spends a pasted code and shows the shell's refusal", async () => {
  const computers = desktopComputers([studio]);
  computers.pair.mockRejectedValue("This is workstation's own code. Enter it on the device that should use workstation.");
  useShell({ computers });
  const serverKey = "c".repeat(64);
  await mountSettings({ state: remoteState({ remoteAccess: "on", serverName: "workstation", serverKey }) });
  await settle();

  const computerRows = [...document.querySelector('[aria-label="Use another computer"]')!.closest("ul")!.children];
  expect(computerRows.at(-1)?.textContent).toContain("Use another computer");
  await click("Use another computer");
  const entering = dialog("Use another computer");
  expect(entering?.querySelector('[role="img"]')?.getAttribute("aria-label")).toBe("This computer uses a computer");
  expect(entering?.querySelector(".settings-pairing-path")?.getAttribute("aria-label"))
    .toBe("Get the code on the computer: Settings, then Remote, then Give another device access");
  // A shell that cannot start OpenAIDE over SSH offers no way to.
  expect(buttons("Use a computer over SSH instead")).toHaveLength(0);
  expect((button("Connect") as HTMLButtonElement).disabled).toBe(true);
  await type("Code from the computer", "OAI1 ABCD");
  await click("Connect");
  await settle();

  // The shell is told which computer is in use, so it can refuse that computer's own code.
  expect(computers.pair).toHaveBeenCalledWith("OAI1 ABCD", { key: serverKey, name: "workstation" });
  expect(dialog("Use another computer")?.textContent).toContain("workstation's own code");
});

const devbox = { id: "b".repeat(64), name: "devbox", current: true, ssh: "me@devbox" };

function sshComputers(status = { computerId: devbox.id, runningVersion: "0.9.0", targetVersion: "1.0.0", updateAvailable: false, suggestLinger: false }) {
  return {
    hosts: vi.fn().mockResolvedValue(["devbox", "build-1"]),
    add: vi.fn().mockResolvedValue("switched"),
    status: vi.fn().mockResolvedValue(status),
    update: vi.fn().mockResolvedValue(undefined),
    stop: vi.fn().mockResolvedValue("stopped"),
  };
}

it("adds an SSH computer from Use another computer, by host, offering the hosts from the SSH configuration", async () => {
  const ssh = sshComputers();
  useShell({ computers: { ...desktopComputers([]), ssh } });
  await mountSettings({ state: { activeTab: "remote", loading: false } });
  await settle();

  // SSH is the rare way to use a computer, so it is not a row of its own.
  expect(buttons("Use a computer over SSH")).toHaveLength(0);
  await click("Use another computer");
  await click("Use a computer over SSH instead");
  await settle();
  expect(dialog("Use another computer")).toBeFalsy();
  expect(dialog("Use a computer over SSH")).toBeTruthy();
  expect([...document.querySelectorAll("#settings-ssh-hosts option")].map((option) => option.getAttribute("value"))).toEqual(["devbox", "build-1"]);
  expect((button("Add and connect") as HTMLButtonElement).disabled).toBe(true);
  await type("Host", " devbox ");
  await click("Add and connect");
  await settle();

  expect(ssh.add).toHaveBeenCalledWith("devbox", undefined);
});

it("names an SSH computer by its destination and stops OpenAIDE there only after confirmation", async () => {
  const ssh = sshComputers();
  useShell({ computers: { ...desktopComputers([devbox]), ssh } });
  await mountSettings({ state: { activeTab: "remote", loading: false } });
  await settle();

  expect(row("devbox").textContent).toContain("SSH · me@devbox");
  await click("devbox actions");
  await click("Stop OpenAIDE on devbox");
  expect(ssh.stop).not.toHaveBeenCalled();
  expect(dialog("Stop OpenAIDE on devbox?")?.textContent).toContain("ending work in progress");
  await click("Stop");
  await settle();

  expect(ssh.stop).toHaveBeenCalledWith(devbox.id);
  expect(pageText()).toContain("OpenAIDE on devbox stops once no app is connected to it.");
});

it("offers to update an older App Server on the SSH computer and lists what the update interrupts", async () => {
  const ssh = sshComputers({ computerId: devbox.id, runningVersion: "0.9.0", targetVersion: "1.0.0", updateAvailable: true, suggestLinger: true });
  useShell({ computers: { ...desktopComputers([devbox]), ssh } });
  const intents = {
    ...deviceIntents(),
    replacementImpact: vi.fn().mockResolvedValue({
      otherClients: [{ kind: "web", appVersion: "0.9.0", reconnecting: false }, { kind: "keeper", reconnecting: false }],
      activeTurns: 2,
      pendingTaskRequests: 1,
      openTerminals: 3,
    }),
  };
  await mountSettings({ deviceIntents: intents, state: { activeTab: "remote", loading: false } });
  await settle();

  expect(row("devbox").textContent).toContain("OpenAIDE 0.9.0 → 1.0.0");
  expect(pageText()).toContain("loginctl enable-linger");
  await click("Update");
  await settle();
  const update = dialog("Update OpenAIDE on devbox?")!;
  expect([...update.querySelectorAll("li")].map((item) => item.textContent)).toEqual([
    "OpenAIDE in a browser 0.9.0",
    "Agents working in 2 Tasks",
    "1 question waiting for an answer",
    "3 terminals will close",
  ]);
  expect(ssh.update).not.toHaveBeenCalled();
  await click("Update devbox");
  await settle();

  expect(ssh.update).toHaveBeenCalled();
});

function phoneShell(snapshot: object, listed: object[] = []) {
  const execute = vi.fn(async () => undefined);
  const list = { device: "phone" as const, computers: listed };
  const computers = { snapshot: () => list, subscribe: () => () => undefined, use: vi.fn(async () => "switched"), forget: vi.fn() };
  useShell({ connectionSettings: { snapshot: () => snapshot, subscribe: () => () => undefined, execute }, computers } as unknown as Partial<FrontendShell>);
  return Object.assign(execute, { computers });
}

const phoneDevbox = { id: "c".repeat(32), name: "devbox", destination: "me@devbox:2222", current: true };
const phoneLab = { id: "d".repeat(32), name: "lab", destination: "me@lab", current: false };

it("lists the phone's SSH computers beside paired ones, and leaves adding one to the phone's pairing screen", async () => {
  const execute = phoneShell({ remote: true, computer: "devbox", sshComputers: [phoneDevbox, phoneLab], sshAvailable: true, ssh: null });
  await mountSettings({ state: { activeTab: "remote", loading: false } });
  await settle();

  expect(row("devbox").textContent).toContain("SSH · me@devbox:2222");
  await click("Use lab");
  expect(execute).toHaveBeenCalledWith({ action: "use_ssh", id: phoneLab.id });
  expect(buttons("Use a computer over SSH")).toHaveLength(0);
});

it("switches to a phone's SSH computer it lists with the others, and stops it through the phone", async () => {
  const listed = [
    { id: `ssh:${phoneDevbox.id}`, name: "devbox", ssh: phoneDevbox.destination, current: true },
    { id: `ssh:${phoneLab.id}`, name: "lab", ssh: phoneLab.destination, current: false },
  ];
  const execute = phoneShell({ remote: true, computer: "devbox", sshComputers: [phoneDevbox, phoneLab], sshAvailable: true, ssh: null }, listed);
  await mountSettings({ state: { activeTab: "remote", loading: false } });
  await settle();

  await click("lab actions");
  expect(buttons("Stop OpenAIDE on lab")).toHaveLength(1);
  await click("Stop OpenAIDE on lab");
  await click("Stop");
  await settle();
  expect(execute).toHaveBeenCalledWith({ action: "stop_ssh", id: phoneLab.id });
  await click("Use lab");
  expect(execute.computers.use).toHaveBeenCalledWith(`ssh:${phoneLab.id}`, expect.any(String));
  expect(execute).not.toHaveBeenCalledWith({ action: "use_ssh", id: phoneLab.id });
});

it("stops and updates the phone's SSH computer only after their warnings", async () => {
  const execute = phoneShell({
    remote: true, computer: "devbox", sshComputers: [phoneDevbox], sshAvailable: true,
    ssh: { runningVersion: "0.9.0", updateAvailable: true, suggestLinger: false }, sshNotice: "",
  });
  const intents = { ...deviceIntents(), replacementImpact: vi.fn().mockResolvedValue({ otherClients: [], activeTurns: 1, pendingTaskRequests: 0 }) };
  await mountSettings({ deviceIntents: intents, state: { activeTab: "remote", loading: false } });
  await settle();

  await click("devbox actions");
  await click("Stop OpenAIDE on devbox");
  expect(execute).not.toHaveBeenCalledWith({ action: "stop_ssh", id: phoneDevbox.id });
  await click("Stop");
  await settle();
  expect(execute).toHaveBeenCalledWith({ action: "stop_ssh", id: phoneDevbox.id });

  expect(row("devbox").textContent).toContain("OpenAIDE 0.9.0");
  await click("Update");
  await settle();
  expect(dialog("Update OpenAIDE on devbox?")?.textContent).toContain("Agents working in 1 Task");
  await click("Update devbox");
  await settle();
  expect(execute).toHaveBeenCalledWith({ action: "update_ssh" });
});

// General: Desktop runtime and updates

it("switches where Agents run and leaves the environment in use alone", async () => {
  const select = vi.fn(async () => undefined);
  useShell({ desktopRuntime: { snapshot: () => ({ active: { kind: "native" }, wslDistros: ["Ubuntu"] }), select } });
  await mountSettings();

  expect(row("Windows").textContent).toContain("In use");
  expect(buttons("Use Windows")).toHaveLength(0);
  await click("Use WSL");

  expect(select).toHaveBeenCalledWith({ kind: "wsl", distro: "Ubuntu" });
});

it("hides the runtime choice while a paired computer does the work", async () => {
  useShell({
    desktopRuntime: { snapshot: () => ({ active: { kind: "native" }, wslDistros: ["Ubuntu"] }), select: vi.fn() },
    computers: desktopComputers([{ ...studio, current: true }]),
  });
  await mountSettings();

  expect(pageText()).not.toContain("Agents run in");
});

function updates(initial: DesktopUpdateSnapshot) {
  let snapshot = initial;
  const listeners = new Set<() => void>();
  const capability: DesktopUpdateCapability = {
    snapshot: () => snapshot,
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    check: vi.fn(async () => undefined),
    download: vi.fn(async () => undefined),
    cancelDownload: vi.fn(async () => undefined),
    restartAndUpdate: vi.fn(async () => "started" as const),
    openReleaseNotes: vi.fn(async () => undefined),
    setBetaReleases: vi.fn(async () => undefined),
  };
  return capability;
}

it("names a waiting update on the General row, and nothing once it is done", async () => {
  const generalRow = () => document.getElementById("settings-section-general")!;
  useShell({ desktopUpdates: updates({ revision: 2, installedVersion: "1.0.0", kind: "downloading", offer: { version: "1.1.0", notes: "", sizeBytes: 10 }, progress: { downloadedBytes: 1, totalBytes: 10 } }) });
  await mountSettings({ state: { activeTab: "troubleshooting", loading: false } });

  expect(generalRow().querySelector(".settings-nav-attention")?.textContent).toBe("Update available");
  unmount();

  useShell({ desktopUpdates: updates({ revision: 3, installedVersion: "1.1.0", kind: "idle" }) });
  await mountSettings();

  expect(generalRow().querySelector("small")).toBeNull();
});

it("downloads an available update and shows its release notes", async () => {
  const capability = updates({ revision: 2, installedVersion: "1.0.0", kind: "available", offer: { version: "1.1.0", notes: "## Faster startup", sizeBytes: 42 * 1024 * 1024 } });
  useShell({ desktopUpdates: capability });
  await mountSettings();

  expect(row("OpenAIDE").textContent).toContain("1.0.0 → 1.1.0");
  await click("Update");
  expect(capability.download).not.toHaveBeenCalled();
  expect(dialog("Update OpenAIDE?")?.textContent).toContain("42 MB");
  await click("Release notes");
  expect(dialog("Update OpenAIDE?")?.textContent).toContain("Faster startup");
  await click("Download update");

  expect(capability.download).toHaveBeenCalledOnce();
});

it("keeps a ready update one click away after Not now", async () => {
  const capability = updates({ revision: 3, installedVersion: "1.0.0", kind: "readyToUpdate", offer: { version: "1.1.0", notes: "Fixes", sizeBytes: 10 } });
  useShell({ desktopUpdates: capability });
  await mountSettings();

  await click("Not now");

  expect(buttons("Show update")).toHaveLength(1);
  expect(capability.restartAndUpdate).not.toHaveBeenCalled();
});

it("asks before an update stops active work", async () => {
  const capability = updates({ revision: 3, installedVersion: "1.0.0", kind: "readyToUpdate", offer: { version: "1.1.0", notes: "Fixes", sizeBytes: 10 } });
  vi.mocked(capability.restartAndUpdate).mockResolvedValueOnce("activeWork").mockResolvedValueOnce("started");
  useShell({ desktopUpdates: capability });
  const intents = { ...deviceIntents(), replacementImpact: vi.fn(async () => ({ activeTurns: 1, pendingTaskRequests: 0, openTerminals: 2 })) };
  await mountSettings({ deviceIntents: intents });

  await click("Restart and update");
  await settle();
  expect(pageText()).toContain("OpenAIDE is still working.");
  expect(pageText()).toContain("2 terminals will close.");

  await click("Stop work and update");
  await settle();

  expect(capability.restartAndUpdate).toHaveBeenNthCalledWith(2, { stopActiveWork: true });
});

it("hands a ready update to the system installer instead of restarting", async () => {
  const capability = { ...updates({ revision: 3, installedVersion: "1.0.0", kind: "readyToUpdate", offer: { version: "1.1.0", notes: "Fixes", sizeBytes: 10 } }), installation: "systemInstaller" as const };
  useShell({ desktopUpdates: capability });
  await mountSettings();

  expect(row("OpenAIDE").textContent).toContain("OpenAIDE closes while it installs.");
  expect(buttons("Restart and update")).toHaveLength(0);
  await click("Install update");

  expect(capability.restartAndUpdate).toHaveBeenCalledOnce();
});

it("explains why a development build cannot update", async () => {
  useShell({ desktopUpdates: updates({ revision: 1, installedVersion: "1.0.0", kind: "unavailable", unavailableReason: "developmentBuild" }) });
  await mountSettings();

  expect(row("OpenAIDE").textContent).toContain("development builds");
});

it("turns beta releases on from the Updates group", async () => {
  const capability = updates({ revision: 1, installedVersion: "1.0.0", kind: "idle", betaReleases: false });
  useShell({ desktopUpdates: capability });
  await mountSettings();

  const beta = row("Beta releases");
  expect(beta.textContent).toContain("Stable releases only");
  await click("Beta releases");

  expect(capability.setBetaReleases).toHaveBeenCalledWith(true);
});

it("holds the beta choice while a download runs and hides it when updates are off", async () => {
  useShell({ desktopUpdates: updates({ revision: 1, installedVersion: "1.0.0", kind: "downloading", betaReleases: true, offer: { version: "1.1.0-beta.1", notes: "", sizeBytes: 10 }, progress: { downloadedBytes: 1, totalBytes: 10 } }) });
  await mountSettings();
  expect(row("Beta releases").querySelector<HTMLButtonElement>("[role=switch]")?.disabled).toBe(true);
  unmount();

  useShell({ desktopUpdates: updates({ revision: 1, installedVersion: "1.0.0", kind: "unavailable", unavailableReason: "developmentBuild", betaReleases: false }) });
  await mountSettings();
  expect(pageText()).not.toContain("Beta releases");
});
