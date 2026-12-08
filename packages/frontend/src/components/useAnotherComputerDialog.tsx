import type { DeviceCollectionSnapshot } from "@openaide/app-server-client";
import { useState, type ReactNode } from "react";
import type { ComputersCapability } from "../services/computers";
import { UseAnotherComputerDialog } from "./settings/devicePairingDialogs";
import { AddSshComputerDialog } from "./settings/sshComputers";

/**
 * "Use another computer", the computer switcher's last item (ADR-0081), opened where
 * the switcher is. A shell that takes a code in place gets the same dialog as Settings,
 * with its link to the SSH form when the shell can start OpenAIDE over SSH; a shell with
 * its own pairing screen opens that screen; otherwise Settings › Remote opens, where the
 * Computers list ends with the same action.
 */
export function useAnotherComputerDialog({
  capability,
  device,
  devices,
  openSettings,
}: {
  capability: ComputersCapability | undefined;
  device: "computer" | "phone";
  devices: DeviceCollectionSnapshot | undefined;
  openSettings: () => void;
}): { open: () => void; dialog: ReactNode } {
  const [shown, setShown] = useState<"code" | "ssh">();
  const pair = capability?.pair;
  const ssh = capability?.ssh;
  const close = () => setShown(undefined);
  return {
    open: () => {
      if (pair) setShown("code");
      // Settings shows why the shell's own screen did not open, and offers it again.
      else if (capability?.openPairing) void capability.openPairing().catch(openSettings);
      else openSettings();
    },
    dialog: shown === "code" && pair ? (
      <UseAnotherComputerDialog
        device={device}
        devices={devices}
        onClose={close}
        onUseSsh={ssh ? () => setShown("ssh") : undefined}
        pair={pair}
      />
    ) : shown === "ssh" && ssh ? <AddSshComputerDialog onClose={close} ssh={ssh} /> : null,
  };
}
