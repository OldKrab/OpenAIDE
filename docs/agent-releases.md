# Publishing built-in Agent integrations

[ADR-0091](adr/0091-built-in-agents-update-independently.md) describes what users receive. The [hourly workflow](../.github/workflows/agent-releases.yml) checks stable npm versions and the pinned adapter commits on `main`. Each Agent has a separate [qualification and signing workflow](../.github/workflows/agent-release.yml). A manual dispatch runs the same checks.

## First release

1. Create the public distribution repository `OldKrab/openaide-agents`. Use `main` as its default branch and enable immutable releases. Initialize `codex.json`, `claude-code.json` and `opencode.json` on that branch with an empty JSON array in each file.
2. Generate a dedicated Ed25519 key pair offline. Store the private PKCS#8 PEM as the OpenAIDE Actions secret `AGENT_SIGNING_KEY`. Set the Actions variable `OPENAIDE_AGENT_PUBLIC_KEY` to the standard base64 encoding of the **32 raw verification bytes**. Keep the private key out of builds, logs, artifacts and source control.
3. Set the OpenAIDE Actions secret `AGENT_DISTRIBUTION_TOKEN` to a token restricted to that repository with read and write access to contents. Only the publication step needs this token.
4. Ship a stable OpenAIDE build with the verification key and the embedded baselines. Verify the packaged App Server on each supported platform. The release workflow stops before building when `OPENAIDE_AGENT_PUBLIC_KEY` is missing or malformed. Developer builds without a valid 32-byte key use only the embedded baselines and log `agent_updates_disabled` at startup. Earlier App Servers need this one application upgrade.
5. Once that release is available, set the OpenAIDE Actions variable `AGENT_RELEASE_MINIMUMS` to a JSON object with keys `codex`, `claude-code` and `opencode`. Use the first updater-capable App Server version for each value, without a leading `v`. Leaving the variable unset disables publication. The values are OpenAIDE versions, independent of the vendor versions and the monotonically increasing per-Agent release numbers.
6. Dispatch **Check stable Agent integrations** on `main`. Verify the three signed catalogs and the corresponding immutable assets. On the same App Server build, check that Agent Settings reports the staged version and a newly launched session sees the updated model choices.

The App Server compares its stamped Cargo package version with each signed minimum using SemVer. A prerelease precedes the corresponding stable version. Raise an Agent's minimum only when a newer App Server is required. CI runs the candidate against the declared minimum and latest stable tags, once when they coincide. It skips a latest stable release older than the minimum, which happens while the minimum is a prerelease. Each tag must contain the qualification harness. Keep the release assets and catalogs for older installations available.

## Local qualification

Use an empty temporary directory, a stable vendor version, and an App Server built from the source tree. Source builds use version `0.0.0`. The example below exercises the embedded Codex pin as an independent release. The test transport and temporary verification key are available only in the Rust test binary.

```sh
npm ci --ignore-scripts
npm run adapters:check
npm run build:adapters
candidate="$(mktemp -d)"
version="$(node -p 'require("./packages/app-shell-contracts/src/agentCatalog/codex-acp/package.json").dependencies["@openai/codex"]')"
node scripts/agent-integration.mjs build codex "$candidate" "$version" 0.0.0 1
node scripts/agent-integration.mjs fixture codex "$candidate"
node scripts/agent-integration.mjs test-fork codex "$candidate"
binary="$(cargo test --locked -p openaide-app-server --lib --no-run --message-format=json |
  jq -r 'select(.executable != null and .profile.test) | .executable')"
node scripts/qualify-agent.mjs "$candidate" "$binary"
```

Qualification uses real native executables and loopback provider responses in an isolated home. The App Server must install the signed candidate, discover and select a model, handle a permission request during a turn and recover session history. Account entitlements and the live vendor catalog remain outside this test. Android's Termux bootstrap supplies platform-specific Codex and Claude executables separately. A newer integration alone cannot upgrade those external executables. OpenCode requires a native package for the host platform.

## Recovery

A failed qualification leaves the catalog unchanged. If publication stops after the immutable asset is uploaded, a rerun can finish only if the downloaded asset matches the tested digest. Investigate a mismatch before publishing. Never overwrite an existing release. The publisher verifies catalog signatures and checks the prior catalog against the current GitHub file before appending a signed entry.

App Server diagnostics group checks, validation, downloads and installation by operation ID. Activation and rollback identify the Agent and release number. After a failed initialization the next launch uses the last working release or embedded baseline. Publish a higher release number to replace a rejected release. A failed transfer can retry on the next check.
