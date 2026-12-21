// Stops a release whose App Server could never update its built-in Agents (ADR-0091).
// The App Server treats an unusable key as "updates disabled", so the build itself succeeds.
import { pathToFileURL } from "node:url";

const KEY_BYTES = 32;

/** Accepts only the canonical base64 form that the App Server and the signing job compare. */
export function requireAgentUpdateKey(value) {
  if (!value) throw new Error("The Actions variable OPENAIDE_AGENT_PUBLIC_KEY is not set");
  const bytes = Buffer.from(value, "base64");
  if (bytes.length !== KEY_BYTES || bytes.toString("base64") !== value) {
    throw new Error(`OPENAIDE_AGENT_PUBLIC_KEY must be standard base64 of ${KEY_BYTES} raw Ed25519 bytes`);
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  requireAgentUpdateKey(process.env.OPENAIDE_AGENT_PUBLIC_KEY);
  console.log("Agent update verification key is present.");
}
