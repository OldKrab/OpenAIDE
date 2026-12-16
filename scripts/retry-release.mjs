import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";

// GitHub counts the initial run as attempt 1. Manual retries also spend this budget.
const delays = [15, 30, 60, 120, 240, 480];
const acquisitionFailure = "The job was not acquired by Runner of type hosted even after multiple attempts";

function github(method, route) {
  const output = execFileSync("gh", ["api", "--method", method, `repos/${process.env.GITHUB_REPOSITORY}/${route}`], {
    encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], timeout: 30_000,
  });
  return output.trim() ? JSON.parse(output) : null;
}

/** Inspect a single completed attempt. Never rerun a whole release or follow a URL from a job. */
export function retryRelease({ call = github, now = Date.now(), expectedRunId, log = () => {} } = {}) {
  const started = performance.now();
  const fields = { operation: "release_runner_retry" };
  const emit = (outcome, extra = {}) => {
    const event = { ...fields, ...extra, outcome, duration_ms: Math.round(performance.now() - started) };
    log(event);
    return event;
  };
  const request = (stage, route, method = "GET") => {
    const start = performance.now();
    const record = (outcome) => log({
      ...fields, operation: "release_runner_request", stage, outcome,
      duration_ms: Math.round(performance.now() - start), error_kind: outcome === "failed" ? "github_api" : null,
    });
    record("started");
    try {
      const result = call(method, route);
      record("completed");
      return result;
    } catch {
      record("failed");
      emit("failed", { stage, error_kind: "github_api" });
      throw new Error(`Release retry failed during ${stage}`);
    }
  };
  const latest = () => request("latest", "actions/workflows/release.yml/runs?event=push&per_page=1").workflow_runs[0];
  emit("started");
  const run = latest();
  if (!run || (expectedRunId !== undefined && expectedRunId !== run.id)) return emit("superseded");
  const { id, run_attempt: attempt } = run;
  Object.assign(fields, { run_id: id, attempt });
  if (run.status !== "completed") return emit("running");
  if (run.conclusion === "success") return emit("success");
  if (run.event !== "push" || run.path !== ".github/workflows/release.yml" || run.conclusion !== "failure" ||
      !/^v\d+\.\d+\.\d+(-(alpha|beta|rc)\.\d+)?$/.test(run.head_branch) ||
      !Number.isSafeInteger(attempt) || attempt < 1 || attempt > delays.length + 1 ||
      !(now - Date.parse(run.created_at) < 48 * 60 * 60_000)) return emit("ineligible");

  const { jobs, total_count: count } = request("jobs", `actions/runs/${id}/attempts/${attempt}/jobs?per_page=100`);
  const incomplete = jobs.filter((job) => !["success", "skipped"].includes(job.conclusion));
  const [job] = incomplete;
  // Scheduled checks own the combined job. Only an explicitly selected run
  // can recover one of the separate Mac jobs from a pre-consolidation tag.
  const macJob = job?.name?.startsWith("artifacts / macos / ") ||
    (expectedRunId === id && /^artifacts \/ (server|desktop|vsix)-darwin-arm64 \/ /.test(job?.name));
  if (count !== jobs.length || incomplete.length !== 1 || job.run_attempt !== attempt ||
      job.conclusion !== "cancelled" || job.runner_id !== 0 || job.steps?.length !== 0 ||
      !job.labels?.includes("macos-15") || !macJob) {
    return emit("ineligible");
  }
  fields.job_id = job.id;
  const annotations = request("annotations", `check-runs/${job.id}/annotations?per_page=100`);
  const errors = annotations.filter((entry) => entry.annotation_level === "failure");
  if (errors.length !== 1 || errors[0].message !== acquisitionFailure) return emit("ineligible");
  if (attempt > delays.length) return emit("exhausted");
  const due = Date.parse(run.updated_at) + delays[attempt - 1] * 60_000;
  if (!Number.isFinite(due)) return emit("ineligible");
  if (now < due) return emit("waiting", { retry_at: new Date(due).toISOString() });

  // A maintainer may already have retried, or cut a newer tag, during the API reads.
  const current = latest();
  if (current?.id !== id || current.run_attempt !== attempt || current.status !== "completed" ||
      current.conclusion !== "failure") return emit("superseded");
  request("rerun", `actions/jobs/${job.id}/rerun`, "POST");
  return emit("retried");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const result = retryRelease({
    expectedRunId: process.env.RELEASE_RUN_ID ? Number(process.env.RELEASE_RUN_ID) : undefined,
    log: (event) => console.log(JSON.stringify(event)),
  });
  if (result.outcome === "exhausted" && process.env.RELEASE_RUN_ID) {
    console.error(`::error::Release run ${result.run_id} could not acquire a Mac after ${result.attempt} attempts. Automatic retries stopped.`);
    process.exitCode = 1;
  }
}
