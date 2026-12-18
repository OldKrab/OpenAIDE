import type { DeviceCollectionSnapshot, RemoteDeviceSummary } from "@openaide/app-server-client";
import { CodeXml, Info, Pencil, Laptop, Monitor, Plus, Power, Server, Smartphone, Trash2, Unlink, Wifi } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { RemoteDeviceIntents } from "../../intents/remoteDeviceIntents";
import { computerName, currentComputer, useComputers, type ComputersCapability, type ComputersSnapshot, type ShellComputer, type SshComputerStatus } from "../../services/computers";
import { computerSwitch, useComputerSwitch } from "../../services/computerSwitch";
import type { PhoneSshComputer } from "../../services/connectionSettings";
import { currentFrontendShell } from "../../services/frontendShell";
import { useDesktopUpdateSnapshot } from "./updateSettings";
import { APP_VERSION } from "../../services/appVersion";
import { ComputerDetails, hostGuidance, RenameComputer, useHostInfo } from "./computerDetails";
import { updateOperation } from "./updateOperation";
import { AddDeviceDialog, UseAnotherComputerDialog } from "./devicePairingDialogs";
import type { PhoneConnection } from "./phoneConnection";
import { useRelaySettings } from "./relaySettings";
import { settingsInfo } from "./settingsInfo";
import { AddSshComputerDialog, UpdateSshComputerDialog, useSshStatus } from "./sshComputers";
import { errorSentence, SettingsButton, SettingsConfirm, SettingsInlineError, SettingsNotice } from "./settingsKit";
import type { SettingsGroup, SettingsRow, SettingsRowAction, SettingsRowChoice, SettingsSection } from "./settingsModel";

export type RemoteSectionProps = {
  /** The section is on screen. */
  active?: boolean;
  deviceIntents?: RemoteDeviceIntents;
  devices?: DeviceCollectionSnapshot;
  phone?: PhoneConnection;
};

type Dialog =
  | { kind: "details" | "rename"; computer: ShellComputer }
  | { kind: "use-another-computer" }
  | { kind: "forget"; computer: ShellComputer }
  | { kind: "add-ssh" }
  | { kind: "update-ssh" }
  | { kind: "stop-ssh"; computer: ShellComputer }
  | { kind: "stop-phone-ssh"; computer: PhoneSshComputer }
  | { kind: "forget-phone-ssh"; computer: PhoneSshComputer }
  | { kind: "update-phone-ssh" }
  | { kind: "add-device"; computer: string }
  | { kind: "remove"; device: RemoteDeviceSummary };

/**
 * Both sides of remote use on one page (ADR-0081): which computer this shell uses,
 * ending in "Use another computer", and which devices use that computer, with
 * "Give another device access", and the relay those devices go through (ADR-0085).
 */
export function useRemoteSection({ active = false, deviceIntents, devices, phone }: RemoteSectionProps): SettingsSection | undefined {
  const shell = currentFrontendShell();
  const capability = shell?.computers;
  const local = useDesktopUpdateSnapshot(shell?.desktopUpdates);
  const computers = useSettingsComputers(capability);
  const ssh = capability?.ssh;
  const sshStatus = useSshStatus(ssh);
  const [sshNotice, setSshNotice] = useState<string>();
  const [dialog, setDialog] = useState<Dialog>();
  const close = () => setDialog(undefined);
  const inUse = currentComputer(computers.snapshot);
  const phoneSsh = phone?.state?.sshComputers?.find((computer) => computer.current);
  const [updating, setUpdating] = useState(false);
  const updateSsh = async (action: () => Promise<void>) => {
    setUpdating(true);
    setSshNotice(undefined);
    try {
      await updateOperation("ssh_update", action);
    } catch {
      setSshNotice("Could not update OpenAIDE over SSH. Check the connection and try again.");
    } finally {
      setUpdating(false);
    }
  };
  const status = phone ? phone.state?.ssh ?? undefined : sshStatus;
  const host = useHostInfo(active, inUse, deviceIntents?.updateInfo, capability, status);
  const selected = dialog && (dialog.kind === "details" || dialog.kind === "rename")
    ? computers.snapshot?.computers.find(item => item.id === dialog.computer.id) : undefined;
  const remoteName = inUse ? computerName(inUse) : phoneSsh?.name;
  const device = computers.snapshot?.device === "phone" || phone ? "phone" : "computer";
  const here = `this ${device}`;
  const afterForget = device === "phone" && computers.snapshot?.thisDeviceReady === false
    ? " You’ll return to Connection to choose where to work."
    : ` Work moves to ${here}.`;
  // The App Server names itself; a browser tab on another machine is not "this computer".
  const owner = inUse?.alias || devices?.serverName || remoteName || here;
  const relay = useRelaySettings({ active, intents: deviceIntents, devices, owner });
  if (!capability && !deviceIntents) return undefined;

  const groups: SettingsGroup[] = [];
  if (capability) {
    groups.push(computersGroup(computers, phone, {
      onUseAnotherComputer: () => {
        if (capability.pair) setDialog({ kind: "use-another-computer" });
        else void computers.openPairing();
      },
      open: setDialog,
      sshStatus: status,
      host,
      localVersion: local?.installedVersion || APP_VERSION,
      canRename: Boolean(capability.rename),
      updating,
      sshNotice,
    }));
  }
  if (deviceIntents) {
    groups.push(devicesGroup(devices, owner, (next) => setDialog(next)));
    groups.push(...relay.groups);
  }

  return {
    id: "remote",
    label: "Remote",
    icon: Wifi,
    value: remoteName,
    attention: (inUse?.ssh || phoneSsh ? status?.updateAvailable : hostGuidance(host.info).target)
      ? "Update available" : undefined,
    groups,
    overlay: dialog || relay.overlay ? (
      <>
        {relay.overlay}
        {dialog?.kind === "rename" && selected && capability?.rename ? (
          <RenameComputer computer={selected} save={capability.rename} close={close} />
        ) : null}
        {dialog?.kind === "details" && selected ? (
          <ComputerDetails computer={selected} close={close} info={selected.current ? host.info : undefined}
            ssh={selected.current && selected.ssh ? status : undefined} />
        ) : null}
        {dialog?.kind === "use-another-computer" && capability?.pair ? (
          <UseAnotherComputerDialog
            device={device}
            devices={devices}
            onClose={close}
            onUseSsh={ssh ? () => setDialog({ kind: "add-ssh" }) : undefined}
            pair={capability.pair}
          />
        ) : null}
        {dialog?.kind === "forget" ? (
          <SettingsConfirm
            confirmLabel="Forget"
            detail={dialog.computer.ssh
              ? `This ${device} forgets it.${dialog.computer.current ? ` Work moves to ${here}.` : ""} OpenAIDE keeps running there until you stop it or no app uses it.`
              : `This ${device} stops connecting to it.${dialog.computer.current ? afterForget : ""} It stays in that computer's device list until you remove it there.`}
            label={`Forget ${computerName(dialog.computer)}?`}
            onClose={close}
            onConfirm={() => computers.forget(dialog.computer.id)}
            pendingLabel="Forgetting…"
            title={`Forget ${computerName(dialog.computer)}?`}
          />
        ) : null}
        {dialog?.kind === "add-ssh" && ssh ? <AddSshComputerDialog onClose={close} ssh={ssh} /> : null}
        {dialog?.kind === "update-ssh" && ssh && sshStatus ? (
          <UpdateSshComputerDialog
            computer={remoteName ?? "The SSH computer"}
            impact={deviceIntents?.replacementImpact}
            onClose={close}
            onUpdate={() => updateSsh(ssh.update)}
            status={sshStatus}
          />
        ) : null}
        {dialog?.kind === "stop-ssh" && ssh ? (
          <SettingsConfirm
            confirmLabel="Stop"
            detail={`OpenAIDE on ${dialog.computer.name} stops once no app is connected to it, ending work in progress there.${dialog.computer.current ? " This app stays connected until you switch away." : ""}`}
            label={`Stop OpenAIDE on ${dialog.computer.name}?`}
            onClose={close}
            onConfirm={async () => {
              const outcome = await ssh.stop(dialog.computer.id);
              setSshNotice(outcome === "notRunning"
                ? `OpenAIDE was not kept running on ${dialog.computer.name}.`
                : outcome === "stillRunning"
                  ? `OpenAIDE on ${dialog.computer.name} did not stop yet. Try again in a moment.`
                  : `OpenAIDE on ${dialog.computer.name} stops once no app is connected to it.`);
            }}
            pendingLabel="Stopping…"
            title={`Stop OpenAIDE on ${dialog.computer.name}?`}
          />
        ) : null}
        {dialog?.kind === "stop-phone-ssh" && phone ? (
          <SettingsConfirm
            confirmLabel="Stop"
            detail={`OpenAIDE on ${dialog.computer.name} stops once no app is connected to it, ending work in progress there.${dialog.computer.current ? " This phone stays connected until you switch away." : ""}`}
            label={`Stop OpenAIDE on ${dialog.computer.name}?`}
            onClose={close}
            onConfirm={() => phone.execute({ action: "stop_ssh", id: dialog.computer.id })}
            pendingLabel="Stopping…"
            title={`Stop OpenAIDE on ${dialog.computer.name}?`}
          />
        ) : null}
        {dialog?.kind === "forget-phone-ssh" && phone ? (
          <SettingsConfirm
            confirmLabel="Forget"
            detail={`This phone forgets it and its host key.${dialog.computer.current ? " Work moves to this phone." : ""} OpenAIDE keeps running there until you stop it or no app uses it.`}
            label={`Forget ${dialog.computer.name}?`}
            onClose={close}
            onConfirm={() => phone.execute({ action: "forget_ssh", id: dialog.computer.id })}
            pendingLabel="Forgetting…"
            title={`Forget ${dialog.computer.name}?`}
          />
        ) : null}
        {dialog?.kind === "update-phone-ssh" && phone?.state?.ssh ? (
          <UpdateSshComputerDialog
            computer={remoteName || "The SSH computer"}
            impact={deviceIntents?.replacementImpact}
            onClose={close}
            onUpdate={() => updateSsh(() => phone.execute({ action: "update_ssh" }))}
            status={phone.state.ssh}
          />
        ) : null}
        {dialog?.kind === "add-device" && deviceIntents ? (
          <AddDeviceDialog
            computer={dialog.computer}
            devices={devices?.devices ?? []}
            intents={deviceIntents}
            onClose={close}
            relayHost={devices?.ownRelay?.host}
          />
        ) : null}
        {dialog?.kind === "remove" && deviceIntents ? (
          <SettingsConfirm
            confirmLabel="Remove device"
            detail="It is disconnected now and must be paired again to return."
            label="Remove device confirmation"
            onClose={close}
            onConfirm={() => deviceIntents.remove(dialog.device.deviceId)}
            pendingLabel="Removing…"
            title={`Remove ${dialog.device.name}?`}
          />
        ) : null}
      </>
    ) : undefined,
  };
}

type SettingsComputers = {
  snapshot: ComputersSnapshot | undefined;
  /** Id of the computer being switched to; "" stands for this device. */
  switching: string | undefined;
  /** The pending switch can still be ended. */
  cancellable: boolean;
  failed: { id: string; message: string } | undefined;
  use(id?: string): void;
  cancel(): void;
  forget(id: string): Promise<void>;
  openPairing(): Promise<void>;
};

/**
 * The shell owns the computers and applies a switch; the switch itself is the
 * one the Task navigation shows too, so both agree on what is connecting.
 */
function useSettingsComputers(capability: ComputersCapability | undefined): SettingsComputers {
  const snapshot = useComputers(capability);
  const switcher = capability ? computerSwitch(capability) : undefined;
  const switched = useComputerSwitch(switcher);
  const [pairFailed, setPairFailed] = useState<string>();
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  return {
    snapshot,
    switching: switched.pending,
    cancellable: switched.cancellable,
    failed: pairFailed ? { id: "pair", message: pairFailed } : switched.failed,
    use: (id) => {
      setPairFailed(undefined);
      void switcher?.request(id);
    },
    cancel: () => switcher?.cancel(),
    forget: async (id) => {
      if (!capability) return;
      try {
        await capability.forget(id);
      } catch (cause) {
        throw new Error(errorSentence(cause, "OpenAIDE could not forget that computer. Try again."));
      }
    },
    openPairing: async () => {
      setPairFailed(undefined);
      try {
        await capability?.openPairing?.();
      } catch (cause) {
        if (mounted.current) setPairFailed(errorSentence(cause, "Pairing could not open. Try again."));
      }
    },
  };
}

type ComputersView = {
  localVersion?: string;
  host: ReturnType<typeof useHostInfo>;
  updating: boolean;
  canRename: boolean;
  onUseAnotherComputer(): void;
  open(dialog: Dialog): void;
  /** The shell's report on the SSH Computer in use. */
  sshStatus: SshComputerStatus | undefined;
  /** The outcome of the last Stop. */
  sshNotice: string | undefined;
};

function computersGroup(computers: SettingsComputers, phone: PhoneConnection | undefined, view: ComputersView): SettingsGroup {
  const snapshot = computers.snapshot;
  const list = snapshot?.computers ?? [];
  // The phone lists its SSH Computers with the other computers as `ssh:<id>`, so the
  // switch connects to them first (ADR-0070); their Stop and Forget stay phone commands.
  // A phone app from before that lists them only in its Settings state; those get rows below.
  const allPhoneSsh = phone?.state?.sshComputers ?? [];
  const phoneSshFor = (computer: ShellComputer) => allPhoneSsh.find((ssh) => `ssh:${ssh.id}` === computer.id);
  const phoneSsh = allPhoneSsh.filter((ssh) => !list.some((computer) => computer.id === `ssh:${ssh.id}`));
  const remote = list.some((computer) => computer.current) || phoneSsh.some((computer) => computer.current);
  const pending = computers.switching;
  const busy = view.updating || pending !== undefined || Boolean(phone?.busy);
  const onPhone = snapshot?.device === "phone";
  const here = onPhone ? "This phone" : "This computer";
  const rows: SettingsRow[] = [];
  // Like the Computers sheet, a switch shows one signal, on its target: the ring and "Connecting…"
  // there, and neither the check nor "In use" on the computer being left.
  const choice = (id: string, name: string, current: boolean, onChoose: () => void): SettingsRowChoice => ({
    label: `Use ${name}`,
    state: pending === id ? "pending" : pending === undefined && current ? "chosen" : "available",
    onChoose,
  });
  const described = (kind: string | undefined, state: SettingsRowChoice["state"]) =>
    state === "pending" ? "Connecting…" : kind;
  const updateButton = (current: boolean) => current && view.sshStatus?.updateAvailable ? (
    <SettingsButton disabled={busy} onClick={() => view.open({ kind: phone ? "update-phone-ssh" : "update-ssh" })} variant="primary">
      {view.updating ? "Updating…" : "Update"}
    </SettingsButton>
  ) : undefined;
  const sshDescription = (current: boolean, destination: string) => {
    const status = current ? view.sshStatus : undefined;
    if (!status?.updateAvailable) return `SSH · ${destination}` + (status ? ` · ${status.runningVersion}` : "");
    return `SSH · OpenAIDE ${status.runningVersion}` + (status.targetVersion ? ` → ${status.targetVersion}` : "");
  };
  const cancelButton = (id: string) => pending === id && computers.cancellable
    ? <SettingsButton onClick={() => computers.cancel()} variant="quiet">Cancel</SettingsButton>
    : undefined;
  const stopAction = (name: string, onSelect: () => void): SettingsRowAction => ({
    label: "Stop OpenAIDE",
    ariaLabel: `Stop OpenAIDE on ${name}`,
    icon: <Power aria-hidden="true" />,
    onSelect,
  });
  const forgetAction = (name: string, onSelect: () => void): SettingsRowAction => ({
    label: "Forget",
    ariaLabel: `Forget ${name}`,
    icon: <Unlink aria-hidden="true" />,
    danger: true,
    onSelect,
  });
  if (snapshot) {
    // A phone that cannot run its own workspace yet is set up first; switching would only fail.
    const setUpFirst = remote && snapshot.thisDeviceReady === false && Boolean(phone);
    const thisChoice = choice("", here, !remote, () => computers.use());
    rows.push({
      id: onPhone ? "this-phone" : "this-computer",
      label: here,
      description: setUpFirst ? "Not set up · Runs in Termux" : described([onPhone ? "Runs in Termux" : undefined, view.localVersion].filter(Boolean).join(" · "), thisChoice.state),
      keywords: onPhone ? "phone local termux connect switch" : "computer remote connect switch pc local",
      leading: onPhone ? <Smartphone aria-hidden="true" size={18} strokeWidth={1.6} /> : <Monitor aria-hidden="true" size={18} strokeWidth={1.6} />,
      error: computers.failed?.id === "" ? computers.failed.message : undefined,
      disabled: busy,
      choice: setUpFirst ? undefined : thisChoice,
      control: setUpFirst
        ? <SettingsButton ariaLabel={`Set up ${here.toLowerCase()}`} disabled={busy} onClick={() => void phone?.execute({ action: "phone_setup" })}>Set up</SettingsButton>
        : cancelButton(""),
    });
  }
  for (const computer of list) {
    const name = computerName(computer);
    const picked = choice(computer.id, name, computer.current, () => computers.use(computer.id));
    const source = phoneSshFor(computer);
    const onPhoneSsh = source && { ...source, name };
    const named = { ...computer, name };
    const info = computer.current ? view.host.info : undefined;
    const guide = hostGuidance(info);
    const details = () => view.open({ kind: "details", computer });
    const actions: SettingsRowAction[] = [];
    if (view.canRename) actions.push({ label: "Rename", icon: <Pencil />, onSelect: () => view.open({ kind: "rename", computer }) });
    actions.push({ label: "Computer details", icon: <Info />, onSelect: details });
    const Icon = computer.ssh ? Server : info?.installation === "vscodeExtension" ? CodeXml : info?.installation === "windows" ? Monitor : Laptop;
    const version = info?.installedVersion ? ` · OpenAIDE ${info.installedVersion}`
      : !computer.current && computer.lastVersion ? ` · Last seen ${computer.lastVersion}` : "";
    const paired = guide.label + version + (guide.target ? ` → ${guide.target}` : "");
    rows.push({
      id: `computer-${computer.id}`,
      label: name,
      description: described(computer.ssh ? sshDescription(computer.current, computer.ssh) + (!computer.current ? version : "") : paired, picked.state),
      keywords: "computer remote connect switch rename update version details " + (computer.ssh ? "ssh server linux " + computer.ssh : "pc"),
      leading: <Icon aria-hidden="true" size={21} strokeWidth={1.6} />,
      below: !computer.ssh && picked.state === "chosen" && !guide.current ? (
        <p className="host-guidance">
          {view.host.checking ? "Checking for updates…" : <>
            {guide.target ? guide.hint : guide.check} <button type="button" onClick={details}>How to update</button>
          </>}
        </p>
      ) : undefined,
      error: computers.failed?.id === computer.id ? computers.failed.message : undefined,
      disabled: busy,
      choice: picked,
      control: cancelButton(computer.id) ?? (computer.ssh ? updateButton(computer.current) : undefined),
      menu: {
        label: `${name} actions`,
        disabled: busy,
        groups: [
          actions,
          computer.ssh ? [stopAction(name, () => view.open(onPhoneSsh ? { kind: "stop-phone-ssh", computer: onPhoneSsh } : { kind: "stop-ssh", computer: named }))] : [],
          [forgetAction(name, () => view.open(onPhoneSsh ? { kind: "forget-phone-ssh", computer: onPhoneSsh } : { kind: "forget", computer }))],
        ],
      },
    });
  }
  for (const computer of phoneSsh) {
    // An older phone app switches to these itself, so it shows no ring while it connects.
    const picked = choice(`ssh:${computer.id}`, computer.name, computer.current, () => void phone?.execute({ action: "use_ssh", id: computer.id }));
    rows.push({
      id: `ssh-${computer.id}`,
      label: computer.name,
      description: described(sshDescription(computer.current, computer.destination), picked.state),
      control: updateButton(computer.current),
      keywords: "computer remote connect switch ssh server linux",
      leading: <Server aria-hidden="true" size={18} strokeWidth={1.6} />,
      disabled: busy,
      choice: picked,
      menu: {
        label: `${computer.name} actions`,
        disabled: busy,
        groups: [
          [stopAction(computer.name, () => view.open({ kind: "stop-phone-ssh", computer }))],
          [forgetAction(computer.name, () => view.open({ kind: "forget-phone-ssh", computer }))],
        ],
      },
    });
  }
  const state = phone?.state;
  // The one way to add a computer closes the list, so the list reads as the computers this device
  // can use (ADR-0081). Few people start OpenAIDE over SSH, so that way is a link inside this
  // action's dialog (or the phone's pairing screen) rather than a second row. The row waits while
  // a switch is under way, like every other row's press.
  if (snapshot) {
    rows.push({
      id: "use-another-computer",
      label: "Use another computer",
      keywords: "pair code connect remote computer add ssh host server linux",
      leading: <Plus aria-hidden="true" size={18} strokeWidth={1.6} />,
      onOpen: view.onUseAnotherComputer,
      openLabel: "Use another computer",
      action: true,
      disabled: busy,
    });
  }
  const pairFailed = computers.failed?.id === "pair" ? computers.failed.message : undefined;
  const loadError = snapshot?.error;
  const current = list.find((computer) => computer.current && computer.ssh) ?? phoneSsh.find((computer) => computer.current);
  const sshStatus = current ? (phone ? state?.ssh ?? undefined : view.sshStatus) : undefined;
  return {
    id: "connected-to",
    title: "Connected to",
    info: settingsInfo.connectedTo,
    notice: (
      <>
        {loadError ? <SettingsInlineError>{loadError}</SettingsInlineError> : null}
        {pairFailed ? <SettingsInlineError>{pairFailed}</SettingsInlineError> : null}
        {state?.remote && state.notice ? <SettingsNotice>{state.notice}</SettingsNotice> : null}
        {state?.sshNotice ? <SettingsNotice>{state.sshNotice}</SettingsNotice> : null}
        {view.sshNotice ? <SettingsNotice>{view.sshNotice}</SettingsNotice> : null}
        {sshStatus?.suggestLinger && current ? (
          <SettingsNotice>
            OpenAIDE on {current.name} stops when you log out there. Run <code>loginctl enable-linger</code> on {current.name} to keep it running.
          </SettingsNotice>
        ) : null}
        {phone?.error ? <SettingsInlineError>{phone.error}</SettingsInlineError> : null}
      </>
    ),
    empty: loadError || phone?.error ? undefined : "Loading…",
    rows,
  };
}

function devicesGroup(
  devices: DeviceCollectionSnapshot | undefined,
  owner: string,
  open: (dialog: Dialog) => void,
): SettingsGroup {
  const paired = devices?.devices ?? [];
  const rows = paired.map((device): SettingsRow => {
    const connection = device.connection ?? undefined;
    // The row says whether the device can reach this computer now; who it is and when it was
    // paired wait in its menu.
    const model = device.model && device.model !== device.name ? device.model : undefined;
    const added = `Paired ${formatMoment(device.addedAtMs)}${device.addedBy ? ` from ${device.addedBy}` : ""}`;
    return {
      id: device.deviceId,
      label: device.name,
      description: connection ? undefined : device.lastSeenAtMs ? `Last seen ${formatMoment(device.lastSeenAtMs)}` : "Not connected yet",
      keywords: `phone device pair ${device.model ?? ""}`,
      leading: <Smartphone aria-hidden="true" size={18} strokeWidth={1.6} />,
      status: connection
        ? { tone: "ok", text: `Connected · ${connection.path === "direct" ? "direct" : "relay"}` }
        : { tone: "off", text: "Offline" },
      statusInline: true,
      menu: {
        label: `${device.name} actions`,
        details: [model, added].filter(Boolean).join(" · "),
        groups: [[{
          label: "Remove",
          ariaLabel: `Remove ${device.name}`,
          icon: <Trash2 aria-hidden="true" />,
          danger: true,
          onSelect: () => open({ kind: "remove", device }),
        }]],
      },
    };
  });
  if (devices) {
    // Last, as "Use another computer" closes the computers: the list reads as the devices, then the way to add one.
    rows.push({
      id: "add-device",
      label: "Give another device access",
      keywords: "add a device pair code phone allow",
      leading: <Plus aria-hidden="true" size={18} strokeWidth={1.6} />,
      onOpen: () => open({ kind: "add-device", computer: owner }),
      openLabel: "Give another device access",
      action: true,
    });
  }
  return {
    id: "devices",
    title: `Devices using ${owner}`,
    info: settingsInfo.devices,
    notice: devices?.remoteAccess === "failed" ? (
      <SettingsInlineError>Remote access could not start, so paired devices cannot connect. Check the network and restart OpenAIDE.</SettingsInlineError>
    ) : devices?.remoteAccess === "starting" ? <SettingsNotice>Starting remote access…</SettingsNotice>
      // Said here because the pairing dialog does not: the first device turns remote access on.
      : devices?.remoteAccess === "off" ? <SettingsNotice>Remote access is off until you give a device access.</SettingsNotice> : undefined,
    empty: "Loading…",
    rows,
  };
}

/** A moment in this year leaves the year out: "Dec 2, 23:19". */
function formatMoment(timestampMs: number) {
  const moment = new Date(timestampMs);
  const thisYear = moment.getFullYear() === new Date().getFullYear();
  return moment.toLocaleString(undefined, thisYear
    ? { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }
    : { dateStyle: "medium", timeStyle: "short" });
}
