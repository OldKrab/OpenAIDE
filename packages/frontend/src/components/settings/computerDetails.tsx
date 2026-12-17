import type { DevicesUpdateInfoResult, HostInstallation } from "@openaide/app-server-client";
import { ExternalLink, RotateCcw } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { RemoteDeviceIntents } from "../../intents/remoteDeviceIntents";
import { computerName, type ComputersCapability, type ShellComputer, type SshComputerStatus } from "../../services/computers";
import { currentFrontendShell } from "../../services/frontendShell";
import { PopupDialog } from "../Popup";
import { SettingsButton, SettingsField, SettingsInlineError } from "./settingsKit";
import { updateOperation } from "./updateOperation";

type Report = { id: string; info?: DevicesUpdateInfoResult };

/** Only query the connected computer. Ignore late answers after a switch or leaving Remote. */
export function useHostInfo(active: boolean, current: ShellComputer | undefined, read: RemoteDeviceIntents["updateInfo"],
  capability: ComputersCapability | undefined, ssh?: SshComputerStatus) {
  const [report, setReport] = useState<Report>();
  const id = current?.ssh ? undefined : current?.id;
  const request = useRef(read);
  request.current = read;
  const supported = Boolean(read);
  useEffect(() => {
    if (!id || !supported) { setReport(undefined); return; }
    if (!active || !request.current) return;
    let live = true;
    void request.current().then(info => {
      if (live) setReport({ id, info });
    }).catch(() => {
      if (live) setReport({ id });
    });
    return () => { live = false; };
  }, [active, id, supported]);
  const info = report?.id === id ? report?.info : undefined;
  const version = current?.ssh ? ssh?.runningVersion : info?.installedVersion;
  const computerId = current?.id;
  const last = current?.lastVersion;
  useEffect(() => {
    const save = capability?.rememberVersion;
    if (computerId && save && version && version.length <= 128 && version !== last) {
      void updateOperation("remember_version", () => save(computerId, version)).catch(() => undefined);
    }
  }, [capability, computerId, version, last]);
  return { info, checking: Boolean(id && supported && report?.id !== id) };
}

const guidance = {
  macos: {
    label: "macOS",
    hint: "Install OpenAIDE from the DMG on your Mac.",
    check: "Check GitHub releases for a newer Mac version.",
    steps: ["On your Mac, download the Apple Silicon DMG from the release assets.",
      "Quit OpenAIDE. Open the DMG and replace OpenAIDE in Applications.", "Reopen OpenAIDE and reconnect here."],
  },
  windows: {
    label: "Windows",
    hint: "Update OpenAIDE on the PC.",
    check: "On the PC, check for updates in OpenAIDE → Settings → General.",
    steps: ["Switch away from this PC on other devices.", "On the PC, open OpenAIDE → Settings → General.",
      "Download the update and choose Restart and update. Reconnect after OpenAIDE reopens."],
  },
  vscodeExtension: {
    label: "VS Code",
    hint: "Update the OpenAIDE extension in VS Code.",
    check: "Check for OpenAIDE updates in VS Code → Extensions.",
    steps: ["Open Extensions in VS Code on the remote computer.", "Find OpenAIDE and select Update.",
      "Restart extensions if prompted, then reconnect here."],
  },
  other: {
    label: "Paired computer",
    check: "Check for updates in the OpenAIDE app or extension on that computer.",
    hint: "Update OpenAIDE on that computer.",
    steps: ["Use the same installation method you used to install OpenAIDE.", "Reopen OpenAIDE and reconnect here."],
  },
} satisfies Record<HostInstallation, { label: string; hint: string; check: string; steps: string[] }>;

/** Never use a remote-provided address to open a browser. */
function ReleaseLink({ version }: { version?: string }) {
  const url = "https://github.com/OldKrab/OpenAIDE/releases" + (version ? "/tag/v" + version : "");
  return (
    <a className="host-release" href={url} target="_blank" rel="noopener noreferrer" onClick={event => {
      const shell = currentFrontendShell();
      if (!shell?.recovery || event.ctrlKey || event.metaKey || event.shiftKey) return;
      event.preventDefault();
      const updates = shell.desktopUpdates;
      if (version && updates) {
        // Reuse the native release opener, including on Android WebViews that block popups.
        void updateOperation("notes", () => updates.openReleaseNotes(version)).catch(() => shell.recovery.openExternal(url));
      } else shell.recovery.openExternal(url);
    }}>
      {version ? `View v${version} on GitHub` : "GitHub releases"} <ExternalLink size={15} aria-hidden="true" />
    </a>
  );
}

export function hostGuidance(info?: DevicesUpdateInfoResult) {
  const version = info?.availableVersion;
  const target = info?.checked && version && /^\d+\.\d+\.\d+$/.test(version) ? version : undefined;
  const kind = info?.installation ?? "other";
  const guide = Object.hasOwn(guidance, kind) ? guidance[kind] : guidance.other;
  return { ...guide, target, current: info?.checked && !version };
}

export function ComputerDetails({ computer, info, ssh, close }: {
  computer: ShellComputer; info?: DevicesUpdateInfoResult; ssh?: SshComputerStatus; close(): void;
}) {
  const name = computerName(computer);
  const guide = hostGuidance(info);
  const product = computer.ssh ? "OpenAIDE App Server" : info?.installation === "vscodeExtension" ? "OpenAIDE extension" : "OpenAIDE";
  const version = computer.current ? ssh?.runningVersion ?? info?.installedVersion : computer.lastVersion;
  return (
    <PopupDialog open label={name} className="settings-confirm update-review" onOpenChange={open => { if (!open) close(); }}>
      <header><h2>{name}</h2></header>
      <div className="update-versions">{computer.ssh ? `SSH · ${computer.ssh}` : guide.label}</div>
      {version && <p>{computer.current ? "Installed" : "Last seen"} · {product} {version}</p>}
      <div className="host-steps">
        {computer.ssh ? <p>{ssh?.updateAvailable
          ? `Update the App Server${ssh.targetVersion ? " to " + ssh.targetVersion : ""} from this computer’s row in Remote.`
          : ssh ? "No App Server update is available from this device." : "Connect to this computer to see available App Server updates in Remote."}</p>
          : guide.current ? <strong>Up to date</strong>
          : guide.target ? <>
            <strong>Update {product} to {guide.target}</strong>
            <ReleaseLink version={guide.target} />
            <ol>{guide.steps.map(step => <li key={step}>{step}</li>)}</ol>
          </> : <>
            <strong>Where to check</strong>
            <p>{guide.check}</p>
            <ReleaseLink />
          </>}
      </div>
      <footer><SettingsButton variant="primary" onClick={close}>Done</SettingsButton></footer>
    </PopupDialog>
  );
}

export function RenameComputer({ computer, save, close }: {
  computer: ShellComputer; save(id: string, next: string): Promise<void>; close(): void;
}) {
  const name = computerName(computer);
  const original = computer.name || "Remote computer";
  const [value, setValue] = useState(name);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const next = value.trim();
  const disabled = busy || !next || next === name;
  const submit = async () => {
    if (disabled) return;
    setBusy(true);
    setFailed(false);
    try {
      await updateOperation("rename", () => save(computer.id, next === original ? "" : next));
      close();
    } catch {
      setFailed(true);
      setBusy(false);
    }
  };
  return (
    <PopupDialog className="settings-confirm update-review" label="Rename computer" open
      onOpenChange={open => { if (!open && !busy) close(); }}>
      <header><h2>Rename computer</h2></header>
      <form id="rename-computer" onSubmit={event => { event.preventDefault(); void submit(); }}>
        <SettingsField label="Display name" hint="Only changes how this computer appears on this device.">
          <input autoFocus autoComplete="off" maxLength={128} spellCheck={false} enterKeyHint="done" aria-label="Display name"
            disabled={busy} value={value} onFocus={event => event.currentTarget.select()} onChange={event => setValue(event.target.value)} />
        </SettingsField>
        {name !== original && <button disabled={busy} type="button" className="restore-name" onClick={() => setValue(original)}>
          <RotateCcw size={14} />Use original name “{original}”
        </button>}
        {failed && <SettingsInlineError>Could not save this name. Try again.</SettingsInlineError>}
      </form>
      <footer>
        <SettingsButton disabled={busy} onClick={close}>Cancel</SettingsButton>
        <button type="submit" form="rename-computer" className="settings-action primary" disabled={disabled}>Save</button>
      </footer>
    </PopupDialog>
  );
}
