import type { ReactNode } from "react";
import { useAppSidebarShown } from "./AppSidebarFrame";
import { computerName, currentComputer, type ComputersSnapshot } from "../services/computers";
import { useComputerSwitch, type ComputerSwitch, type ComputerSwitchState } from "../services/computerSwitch";
import type { ConnectionProblem } from "../services/connectionProblem";
import { ConnectionPage, thisDevice } from "./ConnectionPage";
import { ConnectionProblemView, connectionComputerFor } from "./ConnectionProblemView";

/**
 * A switch in progress or refused (ADR-0070) takes the main surface, so the wait and its
 * outcome are a page, not a popup row. The computer in use keeps running underneath until
 * the new one answers; Cancel and Back return to it. A refusal's copy can send the user to
 * Connection settings, so the page offers that too when the shell has it.
 */
export function ComputerSwitchPage({ onOpenSettings, snapshot, state, switcher }: {
  onOpenSettings?: () => void;
  snapshot: ComputersSnapshot | undefined;
  state: ComputerSwitchState;
  switcher: ComputerSwitch;
}) {
  const target = state.pending ?? state.failed?.id ?? "";
  const name = targetName(snapshot, target);
  const inUse = snapshot ? currentComputer(snapshot) : undefined;
  const here = inUse ? computerName(inUse) : snapshot?.device === "phone" ? "this phone" : "this computer";
  // Switching to this device links the app to the device's own workspace, not the device to itself.
  const ends = target
    ? { here: thisDevice(snapshot?.device), there: { label: capitalize(name), kind: "computer" } as const }
    : { here: { label: "This app", kind: "app" } as const, there: thisDevice(snapshot?.device) };
  if (state.failed) {
    return (
      <ConnectionPage
        {...ends}
        actions={(
          <>
            <button className="connection-primary" onClick={() => void switcher.request(target || undefined).catch(() => undefined)} type="button">Try again</button>
            {onOpenSettings ? <button className="connection-secondary" onClick={() => { switcher.dismiss(); onOpenSettings(); }} type="button">Connection settings</button> : null}
            <button className="connection-secondary" onClick={() => switcher.dismiss()} type="button">Back to {here}</button>
          </>
        )}
        label="Switching computers"
        line={state.failed.message}
        link="broken"
        title={`Can’t switch to ${name}`}
      />
    );
  }
  return (
    <ConnectionPage
      {...ends}
      actions={state.cancellable ? <button className="connection-secondary" onClick={() => switcher.cancel()} type="button">Cancel</button> : undefined}
      busy
      label="Switching computers"
      line={`You stay on ${here} until it answers.`}
      link="waiting"
      title={`Connecting to ${name}`}
    />
  );
}

/**
 * The web workbench's main surface while no Task can be shown: a switch, then a connection
 * problem, then the Task surface. A switch shows as a page only while the navigation is out of
 * sight; otherwise the navigation shows the wait and the failure (`ComputerSwitchStatus`) and the
 * Task stays on screen (ADR-0070).
 */
export function WorkbenchConnectionSurface({ appServerError, appServerProblem, children, drawerOpen, onOpenSettings, onRetry, serverName, snapshot, switcher }: {
  appServerError?: string;
  appServerProblem?: ConnectionProblem;
  children: ReactNode;
  /** Whether the phone's navigation drawer is open; absent at desktop sizes, where the sidebar decides. */
  drawerOpen?: boolean;
  onOpenSettings?: () => void;
  onRetry: () => void;
  serverName?: string;
  snapshot: ComputersSnapshot | undefined;
  switcher: ComputerSwitch | undefined;
}) {
  const state = useComputerSwitch(switcher);
  const switching = state.pending !== undefined || state.failed !== undefined;
  const sidebarShown = useAppSidebarShown();
  const navigationShown = drawerOpen ?? sidebarShown;
  if (switching && switcher && !navigationShown) return <ComputerSwitchPage onOpenSettings={onOpenSettings} snapshot={snapshot} state={state} switcher={switcher} />;
  if (!appServerError) return <>{children}</>;
  const others = switcher && snapshot ? otherPlaces(snapshot) : [];
  return (
    <ConnectionProblemView
      device={snapshot?.device}
      message={appServerError}
      onRetry={onRetry}
      onUse={others.length && switcher ? (id) => void switcher.request(id || undefined).catch(() => undefined) : undefined}
      computer={connectionComputerFor(snapshot, serverName)}
      computers={others}
      problem={appServerProblem}
    />
  );
}

/**
 * The phone header's title while this surface covers the Task, so the bar does not name a
 * Task that is not on screen; undefined while the Task shows.
 */
export function connectionSurfaceTitle(state: ComputerSwitchState, appServerError: string | undefined) {
  if (state.pending !== undefined || state.failed !== undefined) return "Switching computers";
  return appServerError ? "Not connected" : undefined;
}

/**
 * The workbench Tasks list's error while the connection page covers the main surface: the page
 * says why, so the list only says it is not connected instead of repeating the raw refusal.
 */
export function connectionSurfaceTaskListError(appServerError: string | undefined, taskListError: string | undefined) {
  return appServerError ? "Not connected" : taskListError;
}

/** Every place except the one in use; "" is this device. */
function otherPlaces(snapshot: ComputersSnapshot) {
  const inUse = currentComputer(snapshot);
  const here = { id: "", label: snapshot.device === "phone" ? "This phone" : "This computer" };
  return [
    ...(inUse ? [here] : []),
    ...snapshot.computers.filter((computer) => !computer.current).map((computer) => ({ id: computer.id, label: computerName(computer) })),
  ];
}

function targetName(snapshot: ComputersSnapshot | undefined, id: string) {
  if (!id) return snapshot?.device === "phone" ? "this phone" : "this computer";
  const computer = snapshot?.computers.find((candidate) => candidate.id === id);
  return computer ? computerName(computer) : "the computer";
}

function capitalize(text: string) {
  return text.charAt(0).toUpperCase() + text.slice(1);
}
