import { useSessionLifecycleDialog } from "./SessionLifecycleDialog";
import { AlertCircle, Archive, ArrowLeft, Check, GitFork, Info, ListFilter, MoreHorizontal, Pencil, Pin, RotateCcw, Trash2, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { AgentListedSession } from "@openaide/app-shell-contracts";
import { AgentIcon } from "./AgentIcon";
import { PopupMenu } from "./Popup";
import { useBackNavigation } from "./useBackNavigation";
import { useTouchLongPress } from "./useTouchLongPress";
import { SidebarRowActionSlot } from "./SidebarRowParts";
import { TaskStateSpinner } from "./TaskStateSpinner";
import { nativeSessionTitle, relativeTime } from "./taskSurfaceHelpers";
import { AgentHistoryPreviewDetails, useSidebarTaskPreview } from "./SidebarTaskPreview";
import {
  SidebarArchiveOlderMenu,
  type ArchiveOlderTasksAction,
  useArchiveOlderMenu,
} from "./SidebarArchiveOlderMenu";

export function SidebarNativeSessionRow({
  archived,
  agentIcon,
  canFork = false,
  onDeleteSession,
  mutation,
  nativeSessionAgentId,
  nativeSessionAgentName,
  nativeSessionsAdoptingSessionId,
  onArchiveNativeSession,
  onArchiveOlderNativeSessions,
  onForkNativeSession,
  onOpenNativeSession,
  onRestoreNativeSession,
  onSetNativeSessionPinned,
  onSetNativeSessionTitle,
  session,
}: {
  archived: boolean;
  agentIcon?: import("@openaide/app-shell-contracts").AgentIconId;
  canFork?: boolean;
  onDeleteSession?: import("../intents/sessionDeletionIntent").DeleteSessionAction;
  mutation?: import("../state/store").NativeSessionMutationState;
  nativeSessionAgentId: string;
  nativeSessionAgentName: string;
  nativeSessionsAdoptingSessionId?: string;
  onArchiveNativeSession: (session: AgentListedSession) => void;
  onArchiveOlderNativeSessions?: ArchiveOlderTasksAction;
  onForkNativeSession?: (session: AgentListedSession) => void;
  onOpenNativeSession: (session: AgentListedSession) => void;
  onRestoreNativeSession: (session: AgentListedSession) => void;
  onSetNativeSessionPinned?: (session: AgentListedSession, pinned: boolean) => Promise<void>;
  onSetNativeSessionTitle?: (session: AgentListedSession, title: string) => Promise<void>;
  session: AgentListedSession;
}) {
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const [editingTitle, setEditingTitle] = useState(false);
  const [titleDraft, setTitleDraft] = useState(nativeSessionTitle(session));
  const [titleError, setTitleError] = useState<string>();
  const [titleSaving, setTitleSaving] = useState(false);
  const [pinSaving, setPinSaving] = useState(false);
  const [pinError, setPinError] = useState<string>();
  const rowRef = useRef<HTMLDivElement>(null);
  const preview = useSidebarTaskPreview();
  const adopting = nativeSessionsAdoptingSessionId === session.session_id;
  const pending = mutation?.state === "pending";
  const forkMutation = mutation?.action === "fork" ? mutation : undefined;
  const forkPending = forkMutation?.state === "pending";
  const lifecyclePending = pending && !forkPending;
  const title = nativeSessionTitle(session);
  const archiveOlder = useArchiveOlderMenu({
    cutoff: {
      kind: "nativeSession",
      agentId: (session.agent_id ?? nativeSessionAgentId) as import("@openaide/app-server-client").AgentId,
      nativeSessionId: session.session_id,
    },
    onArchiveOlderTasks: onArchiveOlderNativeSessions,
  });
  const lifecycle = useSessionLifecycleDialog({
    title, target: { kind: "nativeSession", agentId: (session.agent_id ?? nativeSessionAgentId) as import("@openaide/app-server-client").AgentId, nativeSessionId: session.session_id },
    onArchive: () => onArchiveNativeSession(session), onDelete: onDeleteSession,
  });
  const timestamp = session.last_activity ?? session.updated_at;
  const age = timestamp ? relativeTime(timestamp) : "";

  const closeMenu = () => {
    setDetailsOpen(false);
    setMenuOpen(false);
  };
  const openSession = () => {
    if (archived) return;
    closeMenu();
    preview?.dismiss();
    onOpenNativeSession(session);
  };
  const archiveSession = () => {
    closeMenu();
    preview?.dismiss();
    lifecycle.archive();
  };
  const beginRename = () => {
    closeMenu();
    setTitleDraft(title);
    setTitleError(undefined);
    setEditingTitle(true);
  };
  const cancelRename = () => {
    if (titleSaving) return;
    setEditingTitle(false);
    setTitleError(undefined);
  };
  // The platform Back action cancels an open rename, as Escape does, before the drawer closes.
  useBackNavigation(editingTitle, cancelRename);
  const saveTitle = async () => {
    if (!onSetNativeSessionTitle || titleSaving) return;
    setTitleSaving(true);
    setTitleError(undefined);
    try {
      await onSetNativeSessionTitle(session, titleDraft);
      setEditingTitle(false);
    } catch (error) {
      setTitleError(error instanceof Error ? error.message : "Unable to rename task.");
    } finally {
      setTitleSaving(false);
    }
  };
  const setPinned = async () => {
    if (!onSetNativeSessionPinned || pinSaving) return;
    closeMenu();
    setPinSaving(true);
    setPinError(undefined);
    try {
      await onSetNativeSessionPinned(session, !session.pinned);
    } catch (error) {
      setPinError(error instanceof Error ? error.message : `Unable to ${session.pinned ? "unpin" : "pin"} task.`);
    } finally {
      setPinSaving(false);
    }
  };
  useEffect(() => {
    if (!pinError) return undefined;
    const timeout = setTimeout(() => setPinError(undefined), 5_000);
    return () => clearTimeout(timeout);
  }, [pinError]);
  const changeMenuOpen = (open: boolean) => {
    if (open) preview?.dismiss();
    else {
      setDetailsOpen(false);
      archiveOlder.reset();
    }
    setMenuOpen(open);
  };
  // Touch opens the same menu with a long press; phones hide the per-row button.
  const longPress = useTouchLongPress(() => changeMenuOpen(true), !editingTitle && !adopting && !lifecyclePending);

  return (
    <div
      className="task-row external-session-row"
      // The Project motion finds a row that changed place by these (ProjectGroupMotion).
      data-agent-id={session.agent_id ?? nativeSessionAgentId}
      data-session-id={session.session_id}
      data-archived-native-session={archived || undefined}
      data-menu-open={menuOpen || undefined}
      {...longPress}
      // The menu is a portal but belongs to this row, so a pointer reaching it across the gap below
      // the row enters the row again: an open menu owns the row and no preview may start.
      onPointerEnter={() => !menuOpen && rowRef.current && preview?.enter(previewContent(), rowRef.current)}
      onPointerLeave={(event) => preview?.leave(event.relatedTarget)}
      ref={rowRef}
      role="listitem"
    >
      {editingTitle ? (
        <form className="task-rename-form" onSubmit={(event) => { event.preventDefault(); void saveTitle(); }}>
          <input
            aria-label={`Rename ${title}`}
            autoFocus
            disabled={titleSaving}
            maxLength={200}
            onChange={(event) => {
              setTitleDraft(event.target.value);
              setTitleError(undefined);
            }}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.preventDefault();
                cancelRename();
              }
            }}
            value={titleDraft}
          />
          <button aria-label="Save task title" disabled={titleSaving} type="submit"><Check size={13} /></button>
          <button aria-label="Cancel task rename" disabled={titleSaving} onClick={cancelRename} type="button"><X size={13} /></button>
          {titleError ? <small role="alert">{titleError}</small> : null}
        </form>
      ) : archived ? (
        <div className="task-open" aria-label={`Archived Native Session: ${title}`}>
          {sessionContent()}
        </div>
      ) : (
        <button
          aria-label={`Open ${title}`}
          className="task-open"
          disabled={adopting || lifecyclePending}
          onFocus={() => !menuOpen && rowRef.current && preview?.enter(previewContent(), rowRef.current, true)}
          onClick={openSession}
          type="button"
        >
          {sessionContent()}
        </button>
      )}
      {lifecycle.dialog}
      <SidebarRowActionSlot>
        {<span className="external-session-details-actions">
            <PopupMenu
              anchorRef={rowRef}
              className="task-row-menu"
              motion="pop"
              label={`Task actions for ${title}`}
              onBack={archiveOlder.state.kind !== "idle" ? archiveOlder.reset : detailsOpen ? () => setDetailsOpen(false) : undefined}
              onOpenChange={changeMenuOpen}
              open={menuOpen}
              trigger={(triggerProps) => (
                <button
                  {...triggerProps}
                  aria-label={`Task actions for ${title}`}
                  className="task-row-action"
                  disabled={adopting || lifecyclePending}
                  title={adopting ? "Opening task" : menuOpen ? undefined : "Task actions"}
                  type="button"
                >
                  <MoreHorizontal size={14} />
                </button>
              )}
            >
              {archiveOlder.state.kind !== "idle" ? (
                <SidebarArchiveOlderMenu
                  onApply={() => void archiveOlder.apply()}
                  onBack={archiveOlder.reset}
                  state={archiveOlder.state}
                  title={title}
                />
              ) : detailsOpen ? <>
                <button onClick={() => setDetailsOpen(false)} type="button" role="menuitem"><ArrowLeft size={13} />Task actions</button>
                <div className="task-row-details">
                  <AgentHistoryPreviewDetails content={previewContent()} explainSource={false} />
                </div>
              </> : <>
                <button className="task-row-details-action" onClick={() => setDetailsOpen(true)} type="button" role="menuitem"><Info size={13} />Task details</button>
                {!archived && onSetNativeSessionTitle ? (
                  <button onClick={beginRename} type="button" role="menuitem"><Pencil size={13} />Rename task</button>
                ) : null}
                {!archived && onSetNativeSessionPinned ? (
                  <button disabled={pinSaving} onClick={() => void setPinned()} type="button" role="menuitem">
                    <Pin size={13} />{session.pinned ? "Unpin task" : "Pin task"}
                  </button>
                ) : null}
                {!archived && canFork && onForkNativeSession ? (
                  <button
                    disabled={forkPending}
                    onClick={() => {
                      closeMenu();
                      preview?.dismiss();
                      onForkNativeSession(session);
                    }}
                    type="button"
                    role="menuitem"
                  >
                    <GitFork size={13} />{forkPending ? "Forking…" : "Fork session"}
                  </button>
                ) : null}
                {archived ? <button onClick={() => { closeMenu(); onRestoreNativeSession(session); }} type="button" role="menuitem"><RotateCcw size={13} />Restore task</button> : <button onClick={archiveSession} type="button" role="menuitem"><Archive size={13} />Archive task</button>}
                {!archived && onArchiveOlderNativeSessions ? <>
                  <span className="oa-popup-menu-separator" role="separator" />
                  <button
                    onClick={() => {
                      setDetailsOpen(false);
                      preview?.dismiss();
                      void archiveOlder.begin();
                    }}
                    type="button"
                    role="menuitem"
                  ><ListFilter size={13} />Archive older tasks…</button>
                </> : null}
{onDeleteSession ? <button className="danger" onClick={() => { setMenuOpen(false); preview?.dismiss(); lifecycle.delete(); }} type="button" role="menuitem"><Trash2 size={13} />Delete session…</button> : null}
              </>}
            </PopupMenu>
          </span>}
      </SidebarRowActionSlot>
      {!editingTitle && titleError ? <small className="task-title-error" role="alert">{titleError}</small> : null}
      {pinError ? <small className="task-pin-error" role="alert">{pinError}</small> : null}
    </div>
  );

  // Called, not mounted as a component: a component type declared in render is new on every
  // render, so each render would replace the row's DOM. Under a resting pointer the browser then
  // re-fires pointer events on the new nodes, which re-enters the hover preview, which
  // re-renders the row; and a click whose mousedown node was replaced is never dispatched.
  function sessionContent() {
    return <>
      <span aria-label={`Agent: ${nativeSessionAgentName}`} className="task-agent-icon" role="img" title={nativeSessionAgentName}>
        <AgentIcon agentId={nativeSessionAgentId} agentName={nativeSessionAgentName} icon={agentIcon} size={12} />
      </span>
      <span className="task-row-body">
        <span className="task-title">{title}</span>
        <span className="task-trailing-meta">
          {forkMutation ? (
            <span
              aria-label={forkMutationLabel(forkMutation)}
              className={forkMutation.state === "failed" || forkMutation.state === "unknown" || forkMutation.error
                ? "native-session-mutation-error"
                : "task-trailing-indicator"}
              role="status"
              title={forkMutation.error}
            >
              {forkMutation.state === "pending" ? <TaskStateSpinner />
                : forkMutation.state === "created" && !forkMutation.error ? <Check size={12} />
                  : <AlertCircle size={12} />}
              <span>{forkMutationLabel(forkMutation)}</span>
            </span>
          ) : mutation?.state === "failed" ? (
            <span
              aria-label={mutation.error ?? "Native Session archive failed"}
              className="native-session-mutation-error"
              role="img"
              title={mutation.error}
            >
              <AlertCircle size={12} />
              <span>{mutation.action === "restore" ? "Restore failed" : "Archive failed"}</span>
            </span>
          ) : lifecyclePending ? (
            <span
              aria-label={mutation.action === "restore" ? "Restoring Native Session" : "Archiving Native Session"}
              className="task-trailing-indicator"
              role="img"
            >
              <TaskStateSpinner />
            </span>
          ) : archived ? (
            <span className="native-session-archive-label">Native Session</span>
          ) : adopting ? (
            <span aria-label="Opening task" className="task-trailing-indicator" role="img" title="Opening task">
              <TaskStateSpinner />
            </span>
          ) : session.pinned ? (
            <span aria-label="Pinned" className="task-pin-marker" role="img" title="Pinned"><Pin size={12} /></span>
          ) : pinSaving ? (
            <span aria-label="Pinning task" className="task-trailing-indicator task-pin-pending" role="img"><TaskStateSpinner /></span>
          ) : age ? (
            <span className="task-meta-age" title={`Last activity: ${timestamp}`}>
              {age}
            </span>
          ) : null}
        </span>
      </span>
    </>;
  }

  function previewContent() {
    return {
      agentName: nativeSessionAgentName,
      kind: "agent_history" as const,
      state: age,
      title,
      workspaceLabel: session.cwd,
    };
  }
}

function forkMutationLabel(mutation: import("../state/store").NativeSessionMutationState) {
  if (mutation.state === "pending") return "Forking";
  if (mutation.state === "created") return mutation.error ? "Created; cleanup failed" : "Fork created";
  if (mutation.state === "unknown") return "Check sessions";
  return "Fork failed";
}
