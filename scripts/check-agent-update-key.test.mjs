import assert from "node:assert/strict";
import { generateKeyPairSync } from "node:crypto";
import test from "node:test";
import { requireAgentUpdateKey } from "./check-agent-update-key.mjs";

const { publicKey } = generateKeyPairSync("ed25519");
const raw = Buffer.from(publicKey.export({ format: "jwk" }).x, "base64url");

test("accepts the raw verification key the App Server embeds", () => {
  requireAgentUpdateKey(raw.toString("base64"));
});

test("rejects a release whose App Server would have updates disabled", () => {
  assert.throws(() => requireAgentUpdateKey(undefined), /not set/);
  // GitHub renders an unset variable as an empty string.
  assert.throws(() => requireAgentUpdateKey(""), /not set/);
  const der = publicKey.export({ type: "spki", format: "der" }).toString("base64");
  for (const value of [der, `${raw.toString("base64")}\n`, raw.subarray(1).toString("base64")]) {
    assert.throws(() => requireAgentUpdateKey(value), /32 raw Ed25519 bytes/);
  }
});
