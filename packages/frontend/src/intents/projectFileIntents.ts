import {
  FILE_VIEWER_LIST_DIRECTORY,
  FILE_VIEWER_SEARCH,
  FILE_VIEWER_CHANGES,
  FILE_VIEWER_DIFF,
  FILE_VIEWER_EXISTING_FILES,
  FILE_VIEWER_RESOLVE_REFERENCES,
  type BackendConnection,
  type ClientRequestId,
  type FileReferencesParams,
  type FileReferencesResult,
  type ProjectFilesParams,
  type ProjectFilesResult,
} from "@openaide/app-server-client";
export type ProjectFileOperation = "files" | "search" | "changes" | "diff" | "existing";
const methods = {
  existing: FILE_VIEWER_EXISTING_FILES,
  files: FILE_VIEWER_LIST_DIRECTORY,
  search: FILE_VIEWER_SEARCH,
  changes: FILE_VIEWER_CHANGES,
  diff: FILE_VIEWER_DIFF,
} as const;
/** Read-only Task Workspace intent. Backend owns root authorization, Git and result bounds.
 * Callers discard superseded results; the server bounds each scan and subprocess lifetime. */
export async function readProjectFiles(
  connection: Pick<BackendConnection, "request">,
  operation: ProjectFileOperation,
  params: ProjectFilesParams,
): Promise<ProjectFilesResult> {
  const id = crypto.randomUUID();
  const start = performance.now();
  console.info(`project_files_started operation=${operation} operation_id=${id} attempt=1`);
  try {
    const result = await connection.request(methods[operation], params, { clientRequestId: id as ClientRequestId });
    console.info(
      `project_files_completed operation=${operation} operation_id=${id} attempt=1 outcome=${result.error ? "failure" : "success"} error_kind=${result.error ?? "none"} truncated=${result.truncated} duration_ms=${Math.round(performance.now() - start)}`,
    );
    return result;
  } catch {
    console.warn(
      `project_files_completed operation=${operation} operation_id=${id} attempt=1 outcome=transport_failure duration_ms=${Math.round(performance.now() - start)}`,
    );
    throw new Error("Project files are unavailable. Try again when connected.");
  }
}

/**
 * Read-only intent: what the paths Chat found in Agent text name in a Task Workspace.
 * App Server bounds the references per request and the workspace listing behind them.
 */
export async function resolveFileReferences(
  connection: Pick<BackendConnection, "request">,
  params: FileReferencesParams,
): Promise<FileReferencesResult> {
  const id = crypto.randomUUID();
  const start = performance.now();
  console.info(`file_references_started operation_id=${id} attempt=1 requested_count=${params.references.length}`);
  try {
    const result = await connection.request(FILE_VIEWER_RESOLVE_REFERENCES, params, { clientRequestId: id as ClientRequestId });
    const found = result.references.filter((answer) => answer.total > 0).length;
    console.info(
      `file_references_completed operation_id=${id} attempt=1 outcome=${result.error ? "failure" : "success"} error_kind=${result.error ?? "none"} answered_count=${result.references.length} found_count=${found} truncated=${result.truncated} duration_ms=${Math.round(performance.now() - start)}`,
    );
    return result;
  } catch {
    console.warn(
      `file_references_completed operation_id=${id} attempt=1 outcome=transport_failure duration_ms=${Math.round(performance.now() - start)}`,
    );
    throw new Error("File references are unavailable. Try again when connected.");
  }
}
