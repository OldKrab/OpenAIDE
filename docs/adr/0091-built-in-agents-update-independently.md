# Built-in Agents update independently of OpenAIDE

**Accepted.** This changes the built-in launch, version selection and recovery rules in [ADR-0007](0007-codex-built-in-agent-lifecycle.md) and [ADR-0079](0079-built-in-agent-adapters-are-embedded-from-fork-submodules.md). The [implementation plan](../plans/independent-agent-updates.md) and [publication guide](../agent-releases.md) cover testing and rollout.

A new model can require a newer Codex runtime or Claude Agent SDK before it appears in the Agent's model list. Updating the adapter forks and merging their lockfiles only helps users who install another OpenAIDE build. We will keep exact dependency pins and move the release boundary to each built-in Agent. The goal is access within hours of a compatible vendor release. The Agent and the user's account still determine which models are available.

## What ships

OpenAIDE builds, tests and publishes stable integrations to the distribution-only `openaide-agents` GitHub repository. Each Agent has its own increasing release number. A new runtime with unchanged adapter code gets a new number. The vendor runtime version is what users see in Agent Settings.

| Built-in Agent | Integration contents | Runtime installed by npm |
| --- | --- | --- |
| Codex | Compiled Codex ACP fork and locked dependencies | `@openai/codex` |
| Claude Code | Compiled Claude ACP fork and locked dependencies | `@anthropic-ai/claude-agent-sdk` and its native runtime |
| OpenCode | Locked package with native ACP support | `opencode-ai` |

OpenCode now follows the same managed installation policy. The built-in launches the managed CLI in ACP mode. The user's system installation remains untouched. Custom Agents retain their own commands and update policies.

Each release is signed. App Server verifies the signature using an embedded public key before installing any downloaded integration. The signature covers the Agent identity, release number, compatibility requirement and exact payload, including the npm manifest and lockfile. App Server retains a tested embedded baseline for each Agent. First installation still requires Node.js, npm and access to the locked dependencies.

## How a release qualifies

OpenAIDE CI checks hourly for stable vendor releases, independently of changes to the forks. It also accepts adapter changes through the existing fork workflow. A candidate must pass adapter tests where applicable and integration tests through the real OpenAIDE App Server. Test the exact candidate that will ship, including installation, ACP initialization, model discovery, a turn, permission handling and session recovery. A failed check blocks publication and surfaces the failure to maintainers. Passing candidates publish automatically.

Each release declares `minimumOpenAideVersion`. Developers raise it explicitly when a change requires a newer App Server. CI exercises the oldest declared compatible release and the latest release. Compatibility between those endpoints is an assumption. Prefer negotiated ACP capabilities when adding optional features. The minimum applies to the App Server on the Computer running the Agent, regardless of the connected client's version.

## When users receive the update

App Server owns selection, installation and recovery on each Computer. It checks at startup and every six hours in the background. It updates only installed integrations. First explicit use selects the highest compatible stable release, using the embedded baseline if the distribution service is unavailable. An older App Server can skip incompatible releases and still receive the newest release it supports. A working installation remains usable when a check or download fails.

App Server validates and publishes a new installation beside the existing one under the managed install lock. Running processes keep their leases. Checking or installing an update never launches an Agent, extends its lifetime or interrupts work. The [ordinary idle rules](../task-chat-flow.md#agent-process-idle-retention) govern shutdown. The next launch selects the new installation. As sessions attach, App Server refreshes their Configuration Options from the Agent and publishes the model choices to connected clients. It preserves supported selections, drafts, history and Native Session bindings under the existing recovery rules.

Keep one previous working installation for automatic rollback. If the new release fails to launch or initialize, restore the working installation and exclude the failed release from automatic attempts. Authentication, missing prerequisites and ordinary prompt failures retain their own recovery paths. Never replay an accepted prompt or another work-producing operation. A transient update download failure can wait for the next check.

## What users see

Agent Settings shows the runtime version and one **Check for updates** action in the existing menu. A manual check runs the same selection and installation immediately. Successful updates are silent. When the current Agent still works, show a failed update or a required OpenAIDE upgrade only in Agent Settings. Keep blocking setup failures in the existing setup flow. There is no update toggle, channel selector or manual rollback control.

## Alternatives considered

- Following the latest npm version directly skips compatibility testing of the runtime and adapter together.
- Publishing Agent releases in the application repository can hide application updates from clients that inspect a limited release history. The [app updater](0087-app-updates-come-from-github-releases.md) stays independent.
- Maintaining a second compatibility numbering scheme would require tracking another version alongside each OpenAIDE release. The explicit minimum and two CI endpoints keep that work bounded.
