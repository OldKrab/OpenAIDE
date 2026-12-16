import assert from "node:assert/strict";
import test from "node:test";
import { retryRelease } from "./retry-release.mjs";

const now = Date.parse("2026-12-16T18:00:00Z"); // timing: data — fixed release attempt timestamp
const ago = (minutes) => new Date(now - minutes * 60_000).toISOString();
const denied = "The job was not acquired by Runner of type hosted even after multiple attempts";

function fixture() {
  const run = {
    id: 12, run_attempt: 2, event: "push", status: "completed", conclusion: "failure",
    path: ".github/workflows/release.yml", head_branch: "v0.12.0-beta.9",
    created_at: ago(120), updated_at: ago(30),
  };
  const job = {
    id: 34, run_attempt: 2, conclusion: "cancelled", runner_id: 0, steps: [],
    labels: ["macos-15"], name: "artifacts / macos / Build darwin-arm64 App Server",
  };
  const jobs = [job, { conclusion: "success" }, { conclusion: "skipped" }];
  const annotations = [{ annotation_level: "failure", message: denied }];
  const writes = [];
  const events = [];
  const call = (method, route) => {
    if (method === "POST") return writes.push(route);
    if (route.startsWith("actions/workflows/release.yml/runs?")) return { workflow_runs: [run] };
    if (route === `actions/runs/12/attempts/${run.run_attempt}/jobs?per_page=100`) {
      return { jobs, total_count: jobs.length };
    }
    if (route === "check-runs/34/annotations?per_page=100") return annotations;
    throw new Error("Unexpected request");
  };
  const check = (options) => retryRelease({ call, now, log: (event) => events.push(event), ...options });
  return { run, job, jobs, annotations, writes, events, check, call };
}

test("only a confirmed unassigned macOS job is retried, after the delay for that attempt", () => {
  for (const [index, minutes] of [15, 30, 60, 120, 240, 480].entries()) {
    const { run, job, writes, check } = fixture();
    run.run_attempt = job.run_attempt = index + 1;
    run.updated_at = ago(minutes - 1);
    assert.equal(check().outcome, "waiting");
    assert.deepEqual(writes, []);
    run.updated_at = ago(minutes);
    assert.equal(check().outcome, "retried");
    assert.deepEqual(writes, ["actions/jobs/34/rerun"]);
  }
});

test("only a watcher pinned to an older release may recover its separate Mac jobs", () => {
  const { job, check, writes } = fixture();
  job.name = "artifacts / server-darwin-arm64 / Build darwin-arm64 App Server";
  assert.equal(check().outcome, "ineligible");
  assert.equal(check({ expectedRunId: 12 }).outcome, "retried");
  assert.deepEqual(writes, ["actions/jobs/34/rerun"]);
});

test("the seventh confirmed acquisition failure signals exhaustion without another retry", () => {
  const { run, job, check, writes } = fixture();
  run.run_attempt = job.run_attempt = 7;
  assert.equal(check().outcome, "exhausted");
  assert.deepEqual(writes, []);
});

test("stop on exhausted, superseded or stale releases and ambiguous or unrelated failures", () => {
  for (const change of [
    ({ run }) => { run.run_attempt = 7; },
    ({ run }) => { run.status = "in_progress"; },
    ({ run }) => { run.conclusion = "cancelled"; },
    ({ run }) => { run.event = "pull_request"; },
    ({ run }) => { run.head_branch = "main"; },
    ({ run }) => { run.created_at = ago(3 * 24 * 60); },
    ({ job }) => { job.runner_id = 42; },
    ({ job }) => { job.steps = [{ conclusion: "failure" }]; },
    ({ job }) => { job.conclusion = "failure"; },
    ({ job }) => { job.labels = ["ubuntu-24.04"]; },
    ({ job }) => { job.run_attempt = 1; },
    ({ jobs }) => { jobs.push({ conclusion: "failure" }); },
    ({ annotations }) => { annotations[0].message = "Cancelled by user"; },
    ({ annotations }) => { annotations[0].annotation_level = "notice"; },
  ]) {
    const f = fixture();
    change(f);
    f.check();
    assert.deepEqual(f.writes, [], change.toString());
  }
  const f = fixture();
  f.check({ expectedRunId: 11 });
  assert.deepEqual(f.writes, []);
});

test("a concurrent retry or new tag invalidates the decision before submission", () => {
  const { run, check, call, writes } = fixture();
  let lookups = 0;
  check({ call(method, route) {
    if (route.startsWith("actions/workflows/") && ++lookups > 1) return { workflow_runs: [{ ...run, id: 13 }] };
    return call(method, route);
  } });
  assert.equal(lookups, 2);
  assert.deepEqual(writes, []);
});

test("failed API calls expose the stage without leaking command output", () => {
  const { check, call, events } = fixture();
  assert.throws(() => check({ call(method, route) {
    if (method === "POST") throw new Error("sensitive error");
    return call(method, route);
  } }), /rerun/);
  assert.equal(events.at(-1).outcome, "failed");
  assert.equal(events.at(-1).stage, "rerun");
  assert.doesNotMatch(JSON.stringify(events), /sensitive/);
});
