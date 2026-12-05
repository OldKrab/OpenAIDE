import {
  FILE_VIEWER_OPEN,
  FILE_VIEWER_OPEN_FROM_HANDLE,
  FILE_VIEWER_REFRESH,
  FILE_VIEWER_RELEASE,
  type BackendConnection,
  type FileViewerHandleId,
  type FileViewerSnapshot,
  type ProjectId,
  type TaskId,
  type WorktreeId,
} from "@openaide/app-server-client";
import type {
  FileViewerContent,
  FileViewerContentResult,
  FileViewerDownloads,
  FileViewerDownloadResult,
} from "../services/frontendShell";

type FileViewerConnection = Pick<BackendConnection, "request">;

/** Download is explicit user intent; only the shell owns browser transfer/navigation. */
export async function downloadFileViewer(
  downloads: FileViewerDownloads,
  handle: string,
  label: string,
  signal: AbortSignal,
): Promise<FileViewerDownloadResult> {
  const operationId = crypto.randomUUID();
  const startedAt = performance.now();
  console.info(`file_viewer_download_started operation_id=${operationId} attempt=1`);
  let result: FileViewerDownloadResult = "unavailable";
  try {
    result = await downloads.save({ handle, label, operationId }, signal);
  } catch {
    // Shell/network errors are classified here; free-form error text never reaches diagnostics.
  }
  console.info(`file_viewer_download_completed operation_id=${operationId} attempt=1 outcome=${signal.aborted ? "cancelled" : result} duration_ms=${Math.round(performance.now() - startedAt)}`);
  return result;
}

/** Preview bytes are ephemeral presentation input; the shell enforces `maxBytes` before buffering. */
export async function readFileViewerContent(
  content: FileViewerContent,
  handle: string,
  maxBytes: number,
  signal: AbortSignal,
): Promise<FileViewerContentResult> {
  const operationId = crypto.randomUUID();
  const startedAt = performance.now();
  console.info(`file_viewer_content_read_started operation_id=${operationId} attempt=1`);
  let result: FileViewerContentResult = { kind: "unavailable" };
  try {
    result = await content.read({ handle, maxBytes, operationId }, signal);
  } catch {
    // Shell/network errors are classified here; free-form error text never reaches diagnostics.
  }
  const bytes = result.kind === "bytes" ? ` bytes=${result.bytes.byteLength}` : "";
  console.info(`file_viewer_content_read_completed operation_id=${operationId} attempt=1 outcome=${signal.aborted ? "cancelled" : result.kind}${bytes} duration_ms=${Math.round(performance.now() - startedAt)}`);
  return result;
}

/** Exactly one of Task and Project names the workspace; a worktree selects a sibling root. */
export type FileViewerScope = { taskId?: string; projectId?: string; worktreeId?: string };

export async function openFileViewer(
  connection: FileViewerConnection,
  scope: FileViewerScope,
  path: string,
  line?: number,
): Promise<FileViewerSnapshot> {
  return requestFileViewerSnapshot(connection, "open", FILE_VIEWER_OPEN, {
    ...(scope.taskId ? { taskId: scope.taskId as TaskId } : {}),
    ...(scope.projectId ? { projectId: scope.projectId as ProjectId } : {}),
    ...(scope.worktreeId ? { worktreeId: scope.worktreeId as WorktreeId } : {}),
    path,
    ...(line ? { line } : {}),
  }, {
    scope_kind: scope.worktreeId ? "worktree" : scope.taskId ? "task" : "project",
    ...(scope.taskId ? { task_id: scope.taskId } : {}),
    ...(scope.projectId ? { project_id: scope.projectId } : {}),
  });
}

export async function openFileViewerFromHandle(
  connection: FileViewerConnection,
  handle: string,
  href: string,
): Promise<FileViewerSnapshot> {
  return requestFileViewerSnapshot(connection, "open_from_handle", FILE_VIEWER_OPEN_FROM_HANDLE, {
    handle: handle as FileViewerHandleId,
    href,
  }, { handle_kind: "opaque" });
}

export async function refreshFileViewer(
  connection: FileViewerConnection,
  handle: string,
  line?: number,
): Promise<FileViewerSnapshot> {
  return requestFileViewerSnapshot(connection, "refresh", FILE_VIEWER_REFRESH, {
    handle: handle as FileViewerHandleId,
    ...(line ? { line } : {}),
  }, { handle_kind: "opaque" });
}

export async function releaseFileViewer(connection: FileViewerConnection, handle: string) {
  const operationId = crypto.randomUUID();
  const startedAt = performance.now();
  console.info(`file_viewer_release_started operation_id=${operationId}`);
  try {
    await connection.request(FILE_VIEWER_RELEASE, { handle: handle as FileViewerHandleId });
    console.info(
      `file_viewer_release_completed operation_id=${operationId} outcome=success duration_ms=${Math.round(performance.now() - startedAt)}`,
    );
  } catch (error) {
    console.warn(
      `file_viewer_release_completed operation_id=${operationId} outcome=failure error_kind=${errorKind(error)} duration_ms=${Math.round(performance.now() - startedAt)}`,
    );
    throw error;
  }
}

async function requestFileViewerSnapshot(
  connection: FileViewerConnection,
  operation: string,
  method: typeof FILE_VIEWER_OPEN | typeof FILE_VIEWER_OPEN_FROM_HANDLE | typeof FILE_VIEWER_REFRESH,
  params: object,
  fields: Record<string, string>,
): Promise<FileViewerSnapshot> {
  const operationId = crypto.randomUUID();
  const startedAt = performance.now();
  const extra = Object.entries(fields).map(([key, value]) => `${key}=${value}`).join(" ");
  console.info(`file_viewer_${operation}_started operation_id=${operationId} ${extra}`);
  try {
    const snapshot = await connection.request(method, params as never);
    console.info(
      `file_viewer_${operation}_completed operation_id=${operationId} ${extra} outcome=${snapshot.kind}${snapshot.error ? ` error_kind=${snapshot.error}` : ""} duration_ms=${Math.round(performance.now() - startedAt)}`,
    );
    return snapshot;
  } catch (error) {
    console.warn(
      `file_viewer_${operation}_completed operation_id=${operationId} ${extra} outcome=failure error_kind=${errorKind(error)} duration_ms=${Math.round(performance.now() - startedAt)}`,
    );
    throw error;
  }
}

function errorKind(error: unknown) {
  return error instanceof Error && error.name ? error.name : typeof error;
}
