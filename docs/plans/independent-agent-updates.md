# Independent Agent updates

[ADR-0091](../adr/0091-built-in-agents-update-independently.md) records the accepted design. The implementation is in this repository. [Production activation](../agent-releases.md) requires the distribution repository, signing configuration and first updater-capable stable release. The phases below describe the implementation and verification targets. The end-to-end test is a new model appearing on an unchanged OpenAIDE installation after a runtime-only release.

The [candidate builder](../../scripts/agent-integration.mjs) reuses the embedded adapter output and creates a separate candidate lockfile. The [qualification harness](../../scripts/qualify-agent.mjs) runs in its own release workflow. Agent details currently have no overflow menu, so the single update action appears with the runtime in the existing Launch section.

## 1. Make an integration reproducible outside an app build

- Extend the [adapter build](../../scripts/build-adapters.mjs) and [lockfile generator](../../scripts/adapter-lockfile.mjs) to take a candidate runtime pin independently of the adapter commit. Produce the compiled adapter, npm manifest, exact lockfile and file digests once. Add the managed OpenCode package and ACP entrypoint without introducing another fork.
- Define a signed release manifest and a way to enumerate older releases per Agent. Include the release number, runtime version, adapter revision where applicable, `minimumOpenAideVersion` and payload digest. Preserve the same identity for an embedded copy of the same release. Keep publication credentials outside candidate builds and tests.
- Specify how App Server compares its own release version, including prereleases, with the minimum. Use explicit version fixtures for development builds. Keep selection independent of the App Shell and of the App Server Protocol version.

**Verify** two builds from the same fork commit with different runtime pins produce distinct installation identities. Test that a newer incompatible release leaves an older compatible release discoverable, even after many intervening releases of another Agent. Reject tampering, wrong-Agent substitutions and untrusted signatures before executing downloaded code.

## 2. Install and recover locally

- Extend the [managed provisioner](../../openaide-rs/app-server/src/agent/managed_acp_provisioner.rs) and [runtime definitions](../../openaide-rs/app-server/src/agent/managed_acp_provisioner/runtime.rs). Resolve embedded and verified downloaded packages through one validation and installation path. Use the release identity for the immutable directory. Preserve existing installations and leases during migration.
- Stage installation under the existing per-Agent lock, validate the entrypoint and native runtime, then publish atomically. Keep durable selection and rollback state per Agent. Distinguish a staged release from a working one until launch and ACP initialization succeed. Retain the previous working installation and every leased directory during pruning.
- Replace the built-in OpenCode system command and unpinned npm fallback with the managed launch. Preserve Agent identity, user-managed installations, Custom Agents and existing session history. Check platform-specific launchers, including Windows and the Android/Termux provisioning path.
- On a new release's launch or initialization failure, record the failed release, restore the previous working selection and prevent repeated automatic attempts across restarts. Cover first use without a prior working install using the embedded baseline. Keep missing prerequisites, authentication and prompt errors separate. Preserve an actionable setup failure if no working integration is available.

**Verify** interrupted installs, concurrent App Servers, stale completion from an older launch, rollback after restart and pruning under a live lease. Exercise an existing OpenCode session and an untouched Custom Agent. Check that no recovery path duplicates a prompt.

## 3. Schedule updates and refresh model choices

- Add App Server checks at startup and every six hours. Coalesce manual and scheduled demand. Limit automatic downloads to installed Agents. Resolve an uninstalled Agent on first explicit use. Preserve a working release on failed checks and retry transient failures at the next scheduled check.
- Keep the [process lifetime rules](../task-chat-flow.md#agent-process-idle-retention) unchanged. Use the current process until it exits. Select the new installation when the pool next needs to launch. Keep the previous process's model choices until the new session reports its own catalog. Refresh attached Tasks and Prepared Tasks through normal session setup and publication.
- Exercise the update path against a local release source with signed test fixtures and no production publishing credentials.

**Verify** with a controlled clock and process identifiers. Stage an update during a running turn, continue through a pending permission and background work, then allow ordinary idle expiry. Periodic discovery, Account Limits reads and update checks must leave the stopped process stopped. On the next session attachment, verify the runtime version, the new model in the picker, a retained supported selection, draft text and history. Also cover a removed model using existing Configuration Option recovery.

## 4. Expose one action across App Shells

- Extend Agent Settings details with the runtime version and actionable update failure or minimum-version information. Add **Check for updates** to the existing menu for managed Agents. Use the same App Server operation for a manual retry. Keep successful background updates silent.
- Regenerate protocol bindings with `npm run protocol:generate`. Run `npm run protocol:check` and `npm run protocol:check-version`. Follow the [Frontend guide](../../packages/frontend/AGENTS.md) for shared UI and tests.

**Verify** from two clients on one Computer. A manual check bypasses the scheduled wait, concurrent checks share one install, and both clients receive the result. A failed download leaves the Composer usable. A newer incompatible release explains the required OpenAIDE version in Settings. A Custom Agent has no managed update action.

## 5. Qualify and distribute releases

- Extend the [adapter workflow](../../.github/workflows/update-adapter.yml) with hourly vendor detection and a path for runtime-only changes. Feed fork changes and vendor changes into the same candidate checks. Reuse each fork's tests with the candidate dependencies. Exercise OpenCode's native ACP interface directly.
- Expand the [packaged Codex smoke test](../../scripts/smoke-packaged-codex-acp.mjs) to cover all three integrations. Test the candidate through the actual managed installer on the oldest declared compatible App Server and the latest release. Run real runtimes against controlled provider responses where possible. Require evidence of model discovery, selection, a turn, permission resolution and session resume. An authentication error alone cannot establish compatibility.
- Bootstrap the first updater-capable OpenAIDE release with embedded baselines and the verification key. Use that release as the first minimum. Earlier installations need one application upgrade. Confirm release archives and the platform installers can run the tests before enabling automatic publication.
- Publish the tested bytes to `openaide-agents` only after all required checks pass. Serialize release numbering per Agent. Verify the published signature and payload. A failed candidate remains unpublished with a maintainer-visible failure. Keep application releases and the distribution repository separate.

**Verify** a failing candidate cannot publish. Then publish a signed fixture to a test destination and repeat the runtime-only update on an unchanged App Server. Confirm an interrupted download, an unavailable distribution service and an incompatible release all preserve access to a usable integration.

## Diagnostics and evidence

Follow the [testing guide](../testing.md) in every phase. Record structured start and terminal events for check, download, verification, installation, launch, initialization and rollback. Carry a safe operation identifier across boundaries with Agent identity, release number, outcome, elapsed time, attempt count and classified error. Record waits for the installation lock and selection changes. Keep routine polling quiet. Exclude content, credentials, paths, URLs and raw provider or npm output. Assert the event sequence for success, rejection, deferred activation and rollback with an injectable logger.
