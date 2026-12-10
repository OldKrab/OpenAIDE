import { useSessionLifecycleDialog } from "./SessionLifecycleDialog";
import { useEffect, useRef, useState } from "react";
import {
  Archive,
  AlertCircle,
  ArrowLeft,
  Check,
  GitBranch,
  GitFork,
  Info,
  ListFilter,
  MoreHorizontal,
  Pencil,
  Pin,
  RotateCcw,
  Undo2,
  Trash2,
  X,
} from "lucide-react";
import type { TaskStatus, TaskSummary } from "@openaide/app-shell-contracts";
import { AgentIcon } from "./AgentIcon";
import { PopupMenu } from "./Popup";
import { useBackNavigation } from "./useBackNavigation";
import { useTouchLongPress } from "./useTouchLongPress";
import { SidebarRowActionSlot } from "./SidebarRowParts";
import { TaskStateSpinner } from "./TaskStateSpinner";
import { relativeTime } from "./taskSurfaceHelpers";
import { TaskPreviewDetails, taskPreviewContent, useSidebarTaskPreview } from "./SidebarTaskPreview";
import type { NativeSessionMutationState } from "../state/store";
import {
  SidebarArchiveOlderMenu,
  type ArchiveOlderTasksAction,
  useArchiveOlderMenu,
} from "./SidebarArchiveOlderMenu";

export function SidebarTaskRow({
  activeTaskId,
  agentIcon,
  canFork = false,
  onDeleteSession,
  forkMutation,
  onArchiveTask,
  onArchiveOlderTasks,
  onForkTask,
  onOpenTask,
  onRestoreTask,
  onSetTaskPinned,
  onSetTaskTitle,
  showArchived,
  task,
}: {
  activeTaskId?: string;
  agentIcon?: import("@openaide/app-shell-contracts").AgentIconId;
  canFork?: boolean;
  onDeleteSession?: import("../intents/sessionDeletionIntent").DeleteSessionAction;
  forkMutation?: NativeSessionMutationState;
  onArchiveTask: (taskId: string) => void;
  onArchiveOlderTasks?: ArchiveOlderTasksAction;
  onForkTask?: (taskId: string) => void;
  onOpenTask: (taskId: string) => void;
  onRestoreTask: (taskId: string) => void;
  onSetTaskPinned?: (taskId: string, pinned: boolean) => Promise<void>;
  onSetTaskTitle?: (
    taskId: string,
    title: { kind: "user"; value: string } | { kind: "automatic" },
  ) => Promise<void>;
  showArchived: boolean;
  task: TaskSummary;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [editingTitle, setEditingTitle] = useState(false);
  const [titleDraft, setTitleDraft] = useState(task.title);
  const [titleError, setTitleError] = useState<string>();
  const [titleSaving, setTitleSaving] = useState(false);
  const [pinSaving, setPinSaving] = useState(false);
  const [pinError, setPinError] = useState<string>();
  const rowRef = useRef<HTMLDivElement>(null);
  const preview = useSidebarTaskPreview();
  const title = task.title || "Untitled task";
  const archiveOlder = useArchiveOlderMenu({
    cutoff: { kind: "task", taskId: task.task_id as import("@openaide/app-server-client").TaskId },
    onArchiveOlderTasks,
  });
  const lifecycle = useSessionLifecycleDialog({
    title, target: { kind: "task", taskId: task.task_id as import("@openaide/app-server-client").TaskId },
    onArchive: () => onArchiveTask(task.task_id), onDelete: onDeleteSession,
  });
  const actionLabel = showArchived ? "Restore task" : "Archive task";
  const forkPending = forkMutation?.action === "fork" && forkMutation.state === "pending";
  const openTask = () => {
    preview?.dismiss();
    onOpenTask(task.task_id);
  };
  const runAction = () => {
    setMenuOpen(false);
    setDetailsOpen(false);
    if (showArchived) {
      onRestoreTask(task.task_id);
    } else {
      lifecycle.archive();
    }
  };
  const beginRename = () => {
    setMenuOpen(false);
    setDetailsOpen(false);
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
    if (!onSetTaskTitle || titleSaving) return;
    setTitleSaving(true);
    setTitleError(undefined);
    try {
      await onSetTaskTitle(task.task_id, { kind: "user", value: titleDraft });
      setEditingTitle(false);
    } catch (error) {
      setTitleError(error instanceof Error ? error.message : "Unable to rename task.");
    } finally {
      setTitleSaving(false);
    }
  };
  const resetTitle = async () => {
    if (!onSetTaskTitle || titleSaving) return;
    setMenuOpen(false);
    setTitleSaving(true);
    setTitleError(undefined);
    try {
      await onSetTaskTitle(task.task_id, { kind: "automatic" });
    } catch (error) {
      setTitleError(error instanceof Error ? error.message : "Unable to reset task title.");
    } finally {
      setTitleSaving(false);
    }
  };
  const setPinned = async () => {
    if (!onSetTaskPinned || pinSaving) return;
    setMenuOpen(false);
    setDetailsOpen(false);
    setPinSaving(true);
    setPinError(undefined);
    try {
      await onSetTaskPinned(task.task_id, !task.pinned);
    } catch (error) {
      setPinError(error instanceof Error ? error.message : `Unable to ${task.pinned ? "unpin" : "pin"} task.`);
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
    if (open) {
      // A task menu owns this row until it closes; discard any preview dwell.
      preview?.dismiss();
    } else {
      setDetailsOpen(false);
      archiveOlder.reset();
    }
    setMenuOpen(open);
  };
  // Touch opens the same menu with a long press; phones hide the per-row button.
  const longPress = useTouchLongPress(() => changeMenuOpen(true), !editingTitle);
  return (
    <div
      className={`task-row task-product-row ${task.task_id === activeTaskId ? "selected" : ""}`}
      data-menu-open={menuOpen || undefined}
      // The Project motion finds a row that changed place by this (ProjectGroupMotion).
      data-task-id={task.task_id}
      {...longPress}
      onPointerLeave={(event) => preview?.leave(event.relatedTarget)}
      onPointerMove={(event) => {
        longPress.onPointerMove(event);
        if (!menuOpen && rowRef.current) preview?.enter(taskPreviewContent(task), rowRef.current);
      }}
      ref={rowRef}
      role="listitem"
    >
      {editingTitle ? (
        <form
          className="task-rename-form"
          onSubmit={(event) => {
            event.preventDefault();
            void saveTitle();
          }}
        >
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
      ) : (
        <button
          className="task-open"
          onFocus={() => !menuOpen && rowRef.current && preview?.enter(taskPreviewContent(task), rowRef.current, true)}
          onClick={openTask}
          type="button"
        >
        <span
          aria-label={`Agent: ${task.agent_name}`}
          className="task-agent-icon"
          role="img"
          title={task.agent_name}
        >
          <AgentIcon agentId={task.agent_id} agentName={task.agent_name} icon={agentIcon} size={12} />
        </span>
        <span className="task-row-body">
          <span className="task-title">{title}</span>
          <TaskTrailingMeta
            forkMutation={forkMutation}
            pinned={task.pinned}
            pinSaving={pinSaving}
            status={task.status}
            timestamp={task.last_activity}
            unread={task.unread}
            worktreeName={task.worktree_id ? task.worktree_name ?? "Worktree" : undefined}
          />
        </span>
        </button>
      )}
      {lifecycle.dialog}
      <SidebarRowActionSlot>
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
              className="task-row-action"
              title={menuOpen ? undefined : "Task actions"}
              type="button"
              aria-label={`Task actions for ${title}`}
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
              <TaskPreviewDetails content={taskPreviewContent(task)} />
            </div>
          </> : <>
            <button className="task-row-details-action" onClick={() => setDetailsOpen(true)} type="button" role="menuitem"><Info size={13} />Task details</button>
            {onSetTaskTitle && !showArchived ? (
              <button onClick={beginRename} type="button" role="menuitem"><Pencil size={13} />Rename task</button>
            ) : null}
            {onSetTaskTitle && !showArchived && task.title_source === "user" ? (
              <button onClick={() => void resetTitle()} type="button" role="menuitem"><Undo2 size={13} />Reset to Agent title</button>
            ) : null}
            {onSetTaskPinned && !showArchived ? (
              <button disabled={pinSaving} onClick={() => void setPinned()} type="button" role="menuitem">
                <Pin size={13} />{task.pinned ? "Unpin task" : "Pin task"}
              </button>
            ) : null}
            {canFork && onForkTask && !showArchived ? (
              <button
                disabled={forkPending}
                onClick={() => {
                  setMenuOpen(false);
                  setDetailsOpen(false);
                  onForkTask(task.task_id);
                }}
                type="button"
                role="menuitem"
              >
                <GitFork size={13} />{forkPending ? "Forking…" : "Fork session"}
              </button>
            ) : null}
            <button onClick={runAction} type="button" role="menuitem">
              {showArchived ? <RotateCcw size={13} /> : <Archive size={13} />}
              {actionLabel}
            </button>
            {onArchiveOlderTasks && !showArchived ? <>
              <span className="oa-popup-menu-separator" role="separator" />
              <button
                onClick={() => {
                  setDetailsOpen(false);
                  preview?.dismiss();
                  void archiveOlder.begin();
                }}
                type="button"
                role="menuitem"
              >
                <ListFilter size={13} />Archive older tasks…
              </button>
            </> : null}
{onDeleteSession ? <button className="danger" onClick={() => { setMenuOpen(false); preview?.dismiss(); lifecycle.delete(); }} type="button" role="menuitem"><Trash2 size={13} />Delete session…</button> : null}
          </>}
        </PopupMenu>
      </SidebarRowActionSlot>
      {!editingTitle && titleError ? (
        <small className="task-title-error" role="alert">{titleError}</small>
      ) : null}
      {pinError ? <small className="task-pin-error" role="alert">{pinError}</small> : null}
    </div>
  );
}

function TaskTrailingMeta({
  forkMutation,
  pinned,
  pinSaving,
  status,
  timestamp,
  unread,
  worktreeName,
}: {
  forkMutation?: NativeSessionMutationState;
  pinned: boolean;
  pinSaving: boolean;
  status: TaskStatus;
  timestamp?: string;
  unread: boolean;
  worktreeName?: string;
}) {
  return (
    <span className="task-trailing-meta">
      {forkMutation?.action === "fork" ? (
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
      ) : null}
      {pinned ? (
        <span aria-label="Pinned" className="task-pin-marker" role="img" title="Pinned">
          <Pin size={12} />
        </span>
      ) : null}
      {pinSaving ? (
        <span
          aria-label={pinned ? "Unpinning task" : "Pinning task"}
          className="task-trailing-indicator task-pin-pending"
          role="img"
        >
          <TaskStateSpinner />
        </span>
      ) : null}
      {worktreeName ? <span aria-label={`Worktree: ${worktreeName}`} className="task-worktree-marker" role="img" title={`Worktree: ${worktreeName}`}><GitBranch size={12} /></span> : null}
      <TaskStateOrAge status={status} timestamp={timestamp} unread={unread} />
    </span>
  );
}

function forkMutationLabel(mutation: NativeSessionMutationState) {
  if (mutation.state === "pending") return "Forking";
  if (mutation.state === "created") return mutation.error ? "Created; cleanup failed" : "Fork created";
  if (mutation.state === "unknown") return "Check sessions";
  return "Fork failed";
}

function TaskStateOrAge({ status, timestamp, unread }: { status: TaskStatus; timestamp?: string; unread: boolean }) {
  // Runtime state takes the age slot. Active work is live by definition, so stale
  // persisted unread data must never add a second indicator to the spinner.
  if (status === "active" || status === "stopping") {
    const label = status === "stopping" ? "Stopping" : "In progress";
    return (
      <span aria-label={label} className="task-trailing-indicator" role="img" title={label}>
        <TaskStateSpinner />
      </span>
    );
  }
  if (status === "background") {
    // The Agent's answer is readable while its commands run on, so unread stays visible here.
    const label = unread ? "Background, unread" : "Background";
    return (
      <span aria-label={label} className="task-trailing-indicator" role="img" title={label}>
        <TaskStateSpinner slow />
        {unread ? <span className="task-state-unread-badge" /> : null}
      </span>
    );
  }
  if (status === "waiting") {
    const label = unread ? "Waiting, unread" : "Waiting";
    return (
      <span aria-label={label} className="task-trailing-indicator" role="img" title={label}>
        <span className="task-state-pause" />
        {unread ? <span className="task-state-unread-badge" /> : null}
      </span>
    );
  }
  if (status === "failed") {
    const label = unread ? "Failed, unread" : "Failed";
    return (
      <span aria-label={label} className="task-trailing-indicator" role="img" title={label}>
        <span className="task-state-error">!</span>
        {unread ? <span className="task-state-unread-badge" /> : null}
      </span>
    );
  }
  if (unread) {
    return (
      <span aria-label="Unread" className="task-trailing-indicator" role="img" title="Unread">
        <span className="task-state-unread-dot" />
      </span>
    );
  }
  const age = timestamp ? relativeTime(timestamp) : "";
  return age ? (
    <span className="task-meta-age" title={`Last activity: ${timestamp}`}>
      {age}
    </span>
  ) : null;
}
