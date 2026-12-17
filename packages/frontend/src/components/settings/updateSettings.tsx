import { FlaskConical, RotateCw } from "lucide-react";
import { useState, useSyncExternalStore } from "react";
import type { ClientReplacementImpactResult } from "@openaide/app-server-client";
import { NotesContent, ReleaseNotes, UpdateReview } from "./UpdateReview";
import { updateOperation } from "./updateOperation";
import type {
  DesktopUpdateCapability,
  DesktopUpdateRestartResult,
  DesktopUpdateSnapshot,
} from "../../services/frontendShell";
import { SettingsButton, SettingsSwitch } from "./settingsKit";
import type { SettingsGroup, SettingsRow } from "./settingsModel";

const noSubscription = () => () => undefined;
const noSnapshot = () => undefined;

/** What the sidebar and the General section say while `updateWaiting` holds. */
export const updateWaitingLabel = "Update available";

/** The shell's updater state as it changes; undefined in a shell without an updater. */
export function useDesktopUpdateSnapshot(capability: DesktopUpdateCapability | undefined) {
  return useSyncExternalStore(
    capability?.subscribe ?? noSubscription,
    capability?.snapshot ?? noSnapshot,
    capability?.snapshot ?? noSnapshot,
  );
}

/** An update the user still has to act on: found, downloading, or downloaded and waiting for a restart. */
export function updateWaiting(snapshot: DesktopUpdateSnapshot | undefined) {
  return snapshot?.kind === "available" || snapshot?.kind === "downloading" || snapshot?.kind === "readyToUpdate";
}

/**
 * The installed version as one row whose status and action follow the native
 * updater's state. The shell owns the update lifecycle; this only renders it.
 */
export function useUpdateGroup(
  capability: DesktopUpdateCapability | undefined,
  /** Names what a forced update ends, such as open Terminals, which only App Server can count. */
  replacementImpact?: () => Promise<ClientReplacementImpactResult>,
): SettingsGroup | undefined {
  const snapshot = useDesktopUpdateSnapshot(capability);
  const [actionError, setActionError] = useState(false);
  const [deferredVersion, setDeferredVersion] = useState<string>();
  const [restartBlocker, setRestartBlocker] = useState<Exclude<DesktopUpdateRestartResult, "started">>();
  const [openTerminals, setOpenTerminals] = useState(0);
  if (!capability || !snapshot) return undefined;

  const run = async (operation: Parameters<typeof updateOperation>[0], action: () => Promise<void>) => {
    setActionError(false);
    try {
      await updateOperation(operation, action);
    } catch {
      setActionError(true);
    }
  };
  const restart = async (stopActiveWork = false) => {
    setActionError(false);
    try {
      const result = await updateOperation("install", () => capability.restartAndUpdate({ stopActiveWork }));
      setRestartBlocker(result === "started" ? undefined : result);
      if (result === "activeWork" && replacementImpact) {
        // Best effort: without the count the note still says that work will stop.
        setOpenTerminals((await updateOperation("impact", replacementImpact).catch(() => undefined))?.openTerminals ?? 0);
      }
    } catch {
      setActionError(true);
    }
  };
  const progress = snapshot.kind === "downloading" ? snapshot.progress : undefined;
  const offer = snapshot.offer;
  const ready = snapshot.kind === "readyToUpdate";
  const deferred = Boolean(offer && deferredVersion === offer.version);

  const row: SettingsRow = {
    id: "update",
    label: "OpenAIDE",
    keywords: "update version release restart download",
    leading: <span aria-hidden="true" className="settings-product-mark" />,
    description: updateDescription(snapshot, capability.installation),
    control: (
      <UpdateAction
        key={snapshot.kind === "available" ? snapshot.revision : snapshot.kind}
        capability={capability}
        clearRestartBlocker={() => setRestartBlocker(undefined)}
        deferred={deferred}
        onDefer={() => setDeferredVersion(offer?.version)}
        onResume={() => setDeferredVersion(undefined)}
        restart={restart}
        restartBlocker={restartBlocker}
        run={run}
        snapshot={snapshot}
      />
    ),
    error: actionError ? "OpenAIDE could not complete that update action. Try again." : undefined,
    below: (
      <>
        {progress ? (
          <progress
            aria-label={`Downloading OpenAIDE ${offer?.version ?? "update"}`}
            className="settings-progress"
            max={progress.totalBytes}
            value={progress.downloadedBytes}
          />
        ) : null}
        {ready && restartBlocker ? (
          <p className="settings-row-note" role="status">
            {restartBlocker === "activeWork"
              ? `OpenAIDE is still working. Updating now will stop active work before restarting.${openTerminals > 0 ? ` ${openTerminals} terminal${openTerminals === 1 ? "" : "s"} will close.` : ""}`
              : "Another OpenAIDE client is using this App Server. Close it before updating."}
          </p>
        ) : null}
        {snapshot.updatedVersion ? (
          <p className="settings-row-note">
            Updated to version {snapshot.updatedVersion}.{" "}
            <button onClick={() => void run("notes", () => capability.openReleaseNotes(snapshot.updatedVersion!))} type="button">
              View what&apos;s new
            </button>
          </p>
        ) : null}
        {ready && offer && !deferred ? (
          <details className="settings-ready-notes">
            <summary>Release notes</summary>
            <NotesContent notes={offer.notes} />
          </details>
        ) : null}
      </>
    ),
  };
  const rows = [row];
  if (snapshot.betaReleases !== undefined && snapshot.kind !== "unavailable") {
    // A choice made mid-check or mid-download would not apply to the running step.
    const busy = snapshot.kind === "checking" || snapshot.kind === "downloading" || snapshot.kind === "applying";
    rows.push({
      id: "beta-releases",
      label: "Beta releases",
      leading: <FlaskConical size={20} aria-hidden="true" />,
      keywords: "beta prerelease preview channel early",
      description: snapshot.betaReleases
        ? "Early updates may be less stable."
        : "Stable releases only",
      control: (
        <SettingsSwitch
          checked={snapshot.betaReleases}
          disabled={busy}
          label="Beta releases"
          onChange={(enabled) => void run("beta", () => capability.setBetaReleases(enabled))}
        />
      ),
    });
  }
  return { id: "updates", title: "App updates", rows };
}

function UpdateAction({
  capability,
  clearRestartBlocker,
  deferred,
  onDefer,
  onResume,
  restart,
  restartBlocker,
  run,
  snapshot,
}: {
  capability: DesktopUpdateCapability;
  clearRestartBlocker(): void;
  deferred: boolean;
  onDefer(): void;
  onResume(): void;
  restart(stopActiveWork?: boolean): Promise<void>;
  restartBlocker: Exclude<DesktopUpdateRestartResult, "started"> | undefined;
  run(operation: Parameters<typeof updateOperation>[0], action: () => Promise<void>): Promise<void>;
  snapshot: DesktopUpdateSnapshot;
}) {
  const [review, setReview] = useState(false);
  if (snapshot.kind === "unavailable") return null;
  if (snapshot.kind === "checking") return <SettingsButton disabled>Checking…</SettingsButton>;
  if (snapshot.kind === "downloading") {
    return <SettingsButton onClick={() => void run("cancel", capability.cancelDownload)}>Cancel</SettingsButton>;
  }
  if (snapshot.kind === "applying") return <SettingsButton disabled variant="primary">Applying…</SettingsButton>;
  if (snapshot.kind === "available" && snapshot.offer) {
    const offer = snapshot.offer;
    return (
      <>
        <SettingsButton onClick={() => setReview(true)} variant="primary">Update</SettingsButton>
        {review && (
          <UpdateReview
            title="Update OpenAIDE?"
            installed={snapshot.installedVersion}
            target={offer.version}
            size={formatBytes(offer.sizeBytes)}
            confirmLabel="Download update"
            onClose={() => setReview(false)}
            onConfirm={() => void run("download", capability.download)}
          >
            <p>{capability.installation === "systemInstaller"
              ? "After the download, choose Install update on this phone. Confirm in Android if prompted."
              : "After the download, choose when to restart OpenAIDE on this computer."} Work on other computers continues.</p>
            <ReleaseNotes notes={offer.notes} />
          </UpdateReview>
        )}
      </>
    );
  }
  if (snapshot.kind === "readyToUpdate") {
    if (deferred) return <SettingsButton onClick={onResume}>Show update</SettingsButton>;
    if (restartBlocker === "activeWork") {
      return (
        <>
          <SettingsButton onClick={clearRestartBlocker} variant="quiet">Cancel</SettingsButton>
          <SettingsButton icon={<RotateCw aria-hidden="true" size={14} />} onClick={() => void restart(true)} variant="primary">
            Stop work and update
          </SettingsButton>
        </>
      );
    }
    if (restartBlocker === "otherClients") return <SettingsButton onClick={() => void restart()}>Try again</SettingsButton>;
    return (
      <>
        <SettingsButton onClick={onDefer} variant="quiet">Not now</SettingsButton>
        <SettingsButton icon={<RotateCw aria-hidden="true" size={14} />} onClick={() => void restart()} variant="primary">
          {capability.installation === "systemInstaller" ? "Install update" : "Restart and update"}
        </SettingsButton>
      </>
    );
  }
  return (
    <SettingsButton onClick={() => void run("check", capability.check)}>
      {snapshot.kind === "failed" ? "Retry" : "Check now"}
    </SettingsButton>
  );
}

/** Show the version pair in place, moving the longer explanation into the review. */
function updateDescription(snapshot: DesktopUpdateSnapshot, installation: DesktopUpdateCapability["installation"]) {
  const { installedVersion: installed, kind, progress, offer } = snapshot;
  const versions = offer ? `${installed} → ${offer.version}` : installed;
  const installer = installation === "systemInstaller";
  if (kind === "available") return versions;
  if (kind === "downloading") {
    const percent = progress && progress.totalBytes > 0 ? Math.floor(progress.downloadedBytes * 100 / progress.totalBytes) : undefined;
    return percent === undefined ? "Downloading…" : `Downloading · ${percent}%`;
  }
  if (kind === "readyToUpdate") return versions + (installer ? " · OpenAIDE closes while it installs." : " · Ready to restart");
  if (kind === "applying") return installer ? "Confirm in the installer, then reopen OpenAIDE." : "OpenAIDE will reopen automatically.";
  if (kind === "failed") return [installed, updateErrorCopy(snapshot.error)].filter(Boolean).join(" · ");
  if (kind === "unavailable") {
    const reason = snapshot.unavailableReason === "developmentBuild"
      ? "Updates are disabled in development builds."
      : snapshot.unavailableReason === "unsupportedInstallation"
        ? "This installation must be updated with a new installer."
        : "Updates are not configured for this build.";
    return [installed, reason].filter(Boolean).join(" · ");
  }
  if (kind === "checking" || !snapshot.lastCheckedAtMs) return installed;
  return `${installed} · Up to date`;
}

function updateErrorCopy(error: DesktopUpdateSnapshot["error"]): string {
  if (error === "untrustedArtifact" || error === "invalidManifest") return "OpenAIDE could not verify the offered update.";
  if (error === "artifactTooLarge") return "The offered update is larger than OpenAIDE permits.";
  if (error === "insufficientSpace") return "Free some storage, then try again.";
  if (error === "incompleteUpdate") return "The previous update did not complete. Retry or download the installer.";
  if (error === "shutdownFailed") return "OpenAIDE could not stop its App Server cleanly. The update was not installed.";
  if (error === "unsupportedInstallation") return "Download a new installer to update this copy.";
  return "OpenAIDE could not reach or apply the update. Your current version is unchanged.";
}

function formatBytes(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  return `${Math.round(bytes / (1024 * 1024))} MB`;
}
