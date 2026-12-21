import assert from "node:assert/strict";
import { generateKeyPairSync, verify } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { promote, publicKey, qualificationHosts, sha256 } from "./agent-integration.mjs";

test("promotion binds the tested bytes and compatibility to one Agent and a continuous signed history", (t) => {
  const dir = mkdtempSync(path.join(tmpdir(), "agent-promotion-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const catalog = path.join(dir, "codex.json");
  const payload = path.join(dir, "integration.json");
  const manifest = path.join(dir, "manifest.json");
  const { privateKey, publicKey: verifier } = generateKeyPairSync("ed25519");
  const data = Buffer.from("candidate");
  const identity = { agent: "codex", release: 1, runtimeVersion: "1.0.0", minimumOpenAideVersion: "1.0.0", sha256: sha256(data) };
  const env = {
    AGENT_SIGNING_KEY: privateKey.export({ type: "pkcs8", format: "pem" }),
    OPENAIDE_AGENT_PUBLIC_KEY: Buffer.from(publicKey(privateKey), "base64url").toString("base64"),
    TESTED_SHA256: identity.sha256,
    TESTED_MANIFEST: sha256(JSON.stringify(identity)),
  };
  const publish = () => promote("codex", dir, dir, env);
  writeFileSync(catalog, "[]");
  writeFileSync(payload, data);
  writeFileSync(manifest, JSON.stringify({ ...identity, minimumOpenAideVersion: "0.0.0" }));
  assert.throws(publish, /Unexpected candidate/);
  writeFileSync(manifest, JSON.stringify(identity));
  writeFileSync(payload, "changed");
  assert.throws(publish, /Unexpected candidate/);
  writeFileSync(payload, data);
  assert.throws(() => promote("codex", dir, dir, { ...env, OPENAIDE_AGENT_PUBLIC_KEY: "" }), /Wrong signing key/);
  assert.equal(readFileSync(catalog, "utf8"), "[]");
  publish();
  const [first] = JSON.parse(readFileSync(catalog));
  assert.ok(verify(null, Buffer.from(first.manifest), verifier, Buffer.from(first.signature, "base64")));
  assert.throws(publish, /Unexpected candidate/);
  const next = JSON.stringify({ ...identity, release: 2 });
  writeFileSync(manifest, next);
  env.TESTED_MANIFEST = sha256(next);
  writeFileSync(catalog, JSON.stringify([{ ...first, signature: "" }]));
  assert.throws(publish, /Invalid receipt/);
  writeFileSync(catalog, JSON.stringify([first]));
  publish();
  assert.equal(JSON.parse(readFileSync(catalog)).length, 2);
});

test("qualifies on the latest stable App Server only when it can accept the candidate", () => {
  assert.deepEqual(qualificationHosts("0.12.1-beta.1", "v0.12.0"), ["v0.12.1-beta.1"]);
  assert.deepEqual(qualificationHosts("0.12.1-beta.1", "v0.12.1"), ["v0.12.1-beta.1", "v0.12.1"]);
  assert.deepEqual(qualificationHosts("0.12.1", "v0.13.0"), ["v0.12.1", "v0.13.0"]);
  assert.deepEqual(qualificationHosts("0.12.1", "v0.12.1"), ["v0.12.1"]);
  // A failed release lookup must stop qualification rather than drop a host.
  assert.throws(() => qualificationHosts("0.12.1", undefined), /valid App Server versions/);
});
