// Build candidate dependencies separately from the committed embedded baseline.
// A tested integration.json is promoted byte-for-byte by an isolated signing job.
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify } from "node:crypto";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import semver from "semver";
import { exportCommit, formatJson, npm, recordedCommit, selectAdapters, stagedPaths } from "./embedded-adapters.mjs";

const agents = new Map([
  ["codex", ["@openai/codex", "codex-acp", "codex-acp"]],
  ["claude-code", ["@anthropic-ai/claude-agent-sdk", "claude-acp", "claude-agent-acp"]],
  ["opencode", ["opencode-ai", "opencode"]],
]);
export const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
const read = (file) => JSON.parse(readFileSync(file, "utf8"));
const write = (file, data) => writeFileSync(file, formatJson(data));

export function publicKey(key) {
  return createPublicKey(key).export({ format: "jwk" }).x;
}

export function receipt(manifest, key) {
  if (key.asymmetricKeyType !== "ed25519") throw new Error("Expected an Ed25519 signing key");
  const text = JSON.stringify(manifest);
  return { manifest: text, signature: sign(null, Buffer.from(text), key).toString("base64") };
}

function integration(agent, version) {
  const [dependency, folder, fork] = agents.get(agent);
  const policy = path.resolve("packages/app-shell-contracts/src/agentCatalog", folder);
  const scratch = mkdtempSync(path.join(tmpdir(), "openaide-agent-"));
  try {
    const pkg = read(path.join(policy, "package.json"));
    pkg.dependencies[dependency] = version;
    const packageJson = formatJson(pkg);
    writeFileSync(path.join(scratch, "package.json"), packageJson);
    copyFileSync(path.join(policy, "package-lock.json"), path.join(scratch, "package-lock.json"));
    npm(["install", "--package-lock-only", "--ignore-scripts", "--no-audit", "--no-fund"], scratch, "lock runtime");
    const packageLock = readFileSync(path.join(scratch, "package-lock.json"), "utf8");
    if (JSON.parse(packageLock).packages[`node_modules/${dependency}`]?.version !== version) throw new Error("Wrong runtime pin");
    const files = {};
    if (fork) {
      const [adapter] = selectAdapters([fork]);
      const paths = stagedPaths(adapter);
      const manifest = read(paths.manifest);
      if (manifest.commit !== recordedCommit(adapter) || manifest.commit !== pkg.openaideAdapter.commit) throw new Error("Rebuild the pinned adapter");
      for (const file of manifest.files) {
        const data = readFileSync(path.join(paths.packageDirectory, file.path));
        if (sha256(data) !== file.sha256) throw new Error("Adapter changed during packaging");
        files[file.path] = data.toString("base64");
      }
    }
    return Buffer.from(JSON.stringify({ packageJson, packageLock, files }));
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

function build(agent, version, minimum, release, dir) {
  if (!agents.has(agent) || !semver.valid(version) || semver.prerelease(version) || !semver.valid(minimum)
    || !Number.isSafeInteger(release) || release <= 0) throw new Error("Invalid integration identity");
  mkdirSync(dir, { recursive: true });
  const bytes = integration(agent, version);
  const pkg = JSON.parse(JSON.parse(bytes).packageJson);
  const manifest = { agent, release, runtimeVersion: version, minimumOpenAideVersion: minimum,
    adapterCommit: pkg.openaideAdapter?.commit, sha256: sha256(bytes) };
  writeFileSync(path.join(dir, "integration.json"), bytes);
  write(path.join(dir, "manifest.json"), manifest);
}

// Each test job generates its own trust root. No production credential is needed to test an install.
function fixture(dir) {
  const manifest = read(path.join(dir, "manifest.json"));
  const { privateKey } = generateKeyPairSync("ed25519");
  writeFileSync(path.join(dir, "test.pub"), Buffer.from(publicKey(privateKey), "base64url").toString("base64"));
  write(path.join(dir, manifest.agent + ".json"), [receipt(manifest, privateKey)]);
}

function qualifyFork(agent, dir) {
  const [dependency, , fork] = agents.get(agent);
  if (!fork) return;
  const [adapter] = selectAdapters([fork]);
  const temp = mkdtempSync(path.join(tmpdir(), "openaide-fork-"));
  try {
    const version = read(path.join(dir, "manifest.json")).runtimeVersion;
    exportCommit(adapter, recordedCommit(adapter), temp);
    npm(["install", "--ignore-scripts", "--save-exact", "--no-audit", "--no-fund", dependency + "@" + version], temp, "candidate fork");
    npm(["run", "build"], temp, "compile fork");
    npm(["run", agent === "codex" ? "test" : "test:run"], temp, "fork tests");
    if (agent === "codex") npm(["run", "test:integration"], temp, "native Codex tests");
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
}

async function plan(agent, minimum) {
  const [dependency, , fork] = agents.get(agent);
  const version = execFileSync("npm", ["view", dependency, "dist-tags.latest"], { encoding: "utf8" }).trim();
  if (!semver.valid(minimum) || !semver.valid(version) || semver.prerelease(version)) throw new Error("Expected stable vendor version and a valid App Server minimum");
  const response = await fetch(`https://raw.githubusercontent.com/OldKrab/openaide-agents/main/${agent}.json`);
  if (!response.ok) throw new Error("Cannot read distribution catalog");
  const entries = await response.json();
  const latest = entries.map((item) => JSON.parse(item.manifest)).sort((a,b) => b.release-a.release)[0];
  const commit = fork ? recordedCommit(selectAdapters([fork])[0]) : undefined;
  if (latest && semver.lt(version, latest.runtimeVersion)) throw new Error("Vendor version regressed");
  if (latest?.runtimeVersion === version && latest.adapterCommit === commit && latest.minimumOpenAideVersion === minimum) return;
  const number = (latest?.release ?? 0) + 1;
  if (!Number.isSafeInteger(number) || number < 1) throw new Error("Invalid release number");
  writeFileSync(process.env.GITHUB_OUTPUT, `version=${version}\nrelease=${number}\n`, { flag: "a" });
}

/**
 * App Server tags a candidate must pass: its declared minimum and the latest stable release.
 * While the minimum is a prerelease, the latest stable release can be older. That App Server
 * refuses the candidate by design, so testing it there could only fail.
 */
export function qualificationHosts(minimum, latestTag) {
  const latest = latestTag?.replace(/^v/, "");
  if (!semver.valid(minimum) || !semver.valid(latest)) throw new Error("Expected valid App Server versions");
  return semver.gt(latest, minimum) ? [`v${minimum}`, `v${latest}`] : [`v${minimum}`];
}

export function promote(agent, dir, repository, env = process.env) {
  const key = createPrivateKey(env.AGENT_SIGNING_KEY);
  const publicBytes = Buffer.from(publicKey(key), "base64url").toString("base64");
  if (publicBytes !== env.OPENAIDE_AGENT_PUBLIC_KEY) throw new Error("Wrong signing key");
  const file = path.join(repository, agent + ".json");
  const entries = read(file);
  const bytes = readFileSync(path.join(dir, "manifest.json"));
  const manifest = JSON.parse(bytes);
  const data = readFileSync(path.join(dir, "integration.json"));
  if (sha256(bytes) !== env.TESTED_MANIFEST || manifest.agent !== agent
    || manifest.sha256 !== sha256(data) || manifest.sha256 !== env.TESTED_SHA256
    || manifest.release !== entries.length + 1) throw new Error("Unexpected candidate");
  const signed = receipt(manifest, key);
  const verifier = createPublicKey(key);
  for (const [index, item] of [...entries, signed].entries()) {
    if (!verify(null, Buffer.from(item.manifest), verifier, Buffer.from(item.signature, "base64"))) throw new Error("Invalid receipt");
    const previous = JSON.parse(item.manifest);
    if (previous.agent !== agent || previous.release !== index + 1) throw new Error("Invalid catalog order");
  }
  write(file, [...entries, signed]);
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const [action, agent, dir, ...args] = process.argv.slice(2);
  if (!agents.has(agent)) throw new Error("Unknown managed Agent");
  switch (action) {
    case "plan": await plan(agent, dir); break;
    case "build": build(agent, args[0], args[1], Number(args[2]), dir); break;
    case "fixture": fixture(dir); break;
    case "test-fork": qualifyFork(agent, dir); break;
    case "hosts": console.log(qualificationHosts(dir, args[0]).join("\n")); break;
    case "promote": promote(agent, dir, args[0]); break;
    default: throw new Error("Expected plan, build, fixture, test-fork, hosts or promote");
  }
}
