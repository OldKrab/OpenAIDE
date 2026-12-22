# Changelog

## 0.12.1 - 2026-12-22

### Agents
- Built-in Codex, Claude Code and OpenCode now update on their own. OpenAIDE 0.12.0 included this feature, but updates were not switched on. OpenAIDE checks at startup and every six hours, and uses the new version the next time the Agent starts.
- This release includes newer versions of Codex and Claude Code. Claude Code now lists Opus 5.6 and Sonnet 5.6.

### Android
- Forget the active computer without setting up Termux first.

## 0.12.0 - 2026-12-17

### Upgrading from 0.11.0
- **Update your phone, desktop app and every computer you connect to together.** OpenAIDE 0.12.0 uses App Server Protocol 5.7. It cannot connect to 0.11.0, which uses Protocol 3.0. If a connection fails, check the two versions shown on the connection page.
- Setting, changing or clearing a computer’s relay removes its paired devices. Pair them again using the new code.

### Remote access
- Connect to other computers from the Web App. Each browser tab remembers its own computer when you reload it.
- To pair, open **Settings → Remote → Give another device access** on the computer. Choose **Use another computer** on the connecting device and scan or enter the code.
- See whether a device is connected directly, through a relay or offline. You can also [run your own Linux relay](https://github.com/OldKrab/OpenAIDE/blob/v0.12.0/docs/own-relay.md) and manage access from Settings.

### Chat and Composer
- Record up to 10 minutes of audio on supported devices with a compatible model. Listen back and add text before sending. Recording is unavailable in VS Code.
- Attach photos while you write. Press Send during an upload and the message goes out when the upload finishes. Chat loads smaller previews and opens the original on demand.
- Open files, line numbers and folders from Agent replies. Pick from matching files when a name is ambiguous, wrap long code lines and return to your reading position after switching Tasks.

### Tasks and Agents
- Swipe right anywhere on a phone to open the Task drawer. The sidebar brings active, unread and waiting work to the top. When several devices are active, Task alerts go to the one you used most recently.
- Built-in Codex, Claude Code and OpenCode can update independently of OpenAIDE. Check Codex usage limits and reset times in the Composer when available.
- Idle Agents can stop to free resources. A Task stays active while a Subagent is working, and questions stay open until you answer.

### Updates
- Windows and Android check GitHub Releases for updates. Review local updates in **Settings → General**, where you can also opt in to beta releases.
- Give your computer a display name and check **Settings → Remote** for help updating a connected computer.

## 0.11.0 - 2026-11-08

### Computers
- Switch between this device, paired computers, and SSH Computers from the switcher in Task navigation. A switch connects before it leaves and can be cancelled, keeps this device's Tasks running, keeps draft text, and returns to each computer's last Task.
- Run OpenAIDE on a Linux computer you reach over SSH, without an App Shell there: Desktop and the Android app install, start, and update its App Server. Add one in Settings → Remote.
- Get notifications for this device's Tasks while another computer is in use, and for a paired computer's Tasks while the Android app is hidden. Turn them on or off in Settings → General.
- Say which computer can't be used and why: it can't be reached, it needs an update, or this app does. The page offers Try again and Switch computer. On Android it tells an offline phone from a computer that doesn't answer, shows when the computer last connected, and offers the other computers.
- Fix a paired computer that devices could not reach through the relay for hours, and stop a brief reconnect from moving the Composer.

### Project files
- Open Project files beside Chat, with Changes and Files views, added and removed line counts, a chip for choosing a worktree, and a comparison with uncommitted work or the default branch. On a narrow window the panel covers Chat.
- Browse a Project's files without a Task from Browse files in its menu, and send the comments made there with Ask in a new Task.
- Quote or comment on selected lines of a diff or file; the comment goes into the draft.
- Find a file by name with Ctrl/Cmd+P, best matches first, and search file contents with Ctrl/Cmd+Shift+F.

### Task and Chat
- Copy inline code with one tap. Inline code links to a file only when the Task's workspace has that file.
- Load Chat images as they are shown, with space reserved at their size so Chat no longer shifts.
- Restore the Subagents of a session loaded from history, group a Subagent's history like Chat, and name Subagents by their delegated task.
- Keep a Task in progress while a Workflow runs.
- Show a tool the Agent has announced as being prepared, not running; reapply a Task's chosen options after its session is restored; and keep the message rail on the message you jumped to.
- Render JPEG 2000 images and CJK text in PDFs.
- Resume an open Task after a reconnect without reloading it, and stop Project list refreshes from delaying Task updates.

### Phone
- Keep the Task bar to Project files and the Plan, with everything else in one ⋯ menu.
- Back steps out of what is open before it leaves the screen: dialogs, menus, the Composer's command and file lists, the New worktree form, Agent sign-in steps, line comments, and inline renames.
- Float the Composer as a card on the keyboard. Taps around it keep the keyboard open, and closing the keyboard releases it.
- Attach images through the system photo picker, and reorder attachments with a long press.
- Setup repairs a Termux Node.js that cannot start, can open while another computer is in use, and says why Back waits during a step.
- Share diagnostics as a named file.

### Agents
- Say when an Agent's command is missing or it needs Node.js, and name the Agent that needs setup in the Tasks list.
- Wait longer between restarts of an Agent that keeps exiting at startup, and refuse a Codex runtime installed without its native package.
- Update Claude Code's ACP adapter to 1.10.1 and the managed Codex ACP runtime to 2.2.4.

### Upgrading
- Update every paired phone and computer: 0.11.0 uses App Server Protocol 3.0 and cannot connect to 0.10 or earlier. The connection page says which side needs the update.
- Opening a Task moves its Chat images into the Task's own files. After that, 0.10 and earlier cannot open the Task; Tasks not opened in 0.11.0 stay readable.
- From 0.11.0, a version that finds a Task saved by a newer one rebuilds its Chat from the Agent's session instead of failing to open it.

## 0.10.1 - 2026-10-20

### Agents
- Install Claude Code once into OpenAIDE's own storage, the way Codex is installed, and show "Installing the Claude Code integration…" while it downloads. This fixes Claude Code failing to start on every launch after a first start was interrupted while npm installed it.
- Keep an Agent that is still installing through a slow first start instead of stopping it, and repair a broken npx cache entry left by an interrupted install.
- Record why an Agent process ended — exit code, whether it initialized, and why App Server stopped it — in logs and support exports.

### Android
- Update the app from the newest stable release: a notification announces a new version, and Settings → General → Updates downloads, verifies, and installs it.

## 0.10.0 - 2026-10-19

### Remote Devices
- Pair a phone or another computer by Pairing Code instead of an address, reverse proxy, and password. Devices connect by key over iroh, directly when the networks allow it and through public relays otherwise; Settings → Remote explains what the relays can see.
- Use OpenAIDE on another computer from the Desktop app: pair it in Settings → Remote and choose where agents work.
- Keep a computer without a window reachable with `openaide-app-server remote`, which also shows Pairing Codes as text and QR codes, lists and removes devices, and stops cleanly under a service manager.
- Install the App Server on a Linux computer without an App Shell from the new `openaide-app-server-linux-x64-0.10.0.tar.gz` archive, with a guide for pairing and running it as a systemd user service.
- Show Reconnecting in an open Task when the App Server stops answering, and show the current state at once when a suspended page returns.

### Android
- Connect to a computer by scanning or pasting its Pairing Code, or by showing the phone's own code. The app keeps several paired computers and switches between them.
- Run This phone with the App Server in Termux and the interface bundled in the APK, without a Node Web Shell. Local work needs Codex or Claude installed in Termux.
- Notify when a Task on this phone needs attention, and open that Task from the notification.
- Save workspace downloads, such as File Viewer files and log exports, to Downloads.
- Take a photo for the Composer from the new Take photo action; Attach images no longer asks for camera access.
- Reconnect to the computer at once when the app returns to the screen.
- Export one phone log that includes connection attempts, separate from the computer's logs.

### Desktop
- Notify when a Task needs attention, on by default, and open the Task from the notification.
- Attach files and drop them onto a Task.
- Preview PDF files in the File Viewer.
- Keep the App Server running while the app is open in the background, so running Tasks and paired devices are not dropped.
- Start with a WSL environment even when a shell startup file asks for input, and show why startup failed when it does.
- On macOS, set the work surface below the window chrome and move it as a Task opens or closes. The installer window no longer cuts off its labels and lists the steps to open an app that is not notarized.

### Settings
- Reorganize Settings into General, Agents, MCP servers, Skills, Worktrees, Remote, and Troubleshooting, with one search across every section.
- Show developer tools in Troubleshooting without an unlock gesture.

### Task and Chat
- Keep every Project and its running, waiting, unread, pinned, and open Tasks visible in the sidebar, with a fixed number of history rows per Project.
- Name the Agent in an open Task at every width, and offer sign-in when a signed-out Agent refuses a prompt.
- Show the Agent's own reason when it ends a turn with an error.
- Stop a running Subagent from its header, and count Monitors and commands a Subagent leaves running as Background work.
- Offer Quote after a touch selection, and stop a sent or deleted Quote from reappearing after a Subagent history is inspected.
- Remove the account limits label that appeared at every ten-percent step; the meters and their readouts remain.
- Fix narrow layouts: no sideways scrolling in Chat, full-width text beside Copy, long Subagent names, and step durations on touch only while a step is open.
- Keep an open menu anchored while the Agent applies a changed option, and open Tasks faster while session history refreshes.

### Agents
- Update Claude Code's ACP adapter to 1.7.0 and the managed Codex ACP runtime to 2.1.0.

### Upgrading
- Android connections set up with an address and password are reset; pair the computer again from Settings → Remote. HTTP Basic sign-in, Reconnect Termux, and Start after reboot are removed.
- This phone needs the matching runtime, offered by setup after the update. The runtime asset is now `openaide-app-server-android-arm64-0.10.0.tar.gz`, and the APK supports ARM64 phones only.

## 0.9.0 - 2026-10-10

### Background work
- Keep a Task's turn open while a background command the Agent started is still running, instead of showing the Task as idle.
- Show a Task held by background work as Background, with its own Navigation glyph, header label, and Stop label.
- List the running background commands in Chat and stop them one at a time; stopping the last one finishes the turn.
- Settle a held turn after a follow-up message or a stopped command instead of leaving the Task running.

### Account limits and context usage
- Show Claude account limits as meters on the Composer corner, draining as each window is used and warning when a window drains faster than its time passes.
- Refresh account limits when a Task opens and when the window regains focus, without waiting for a turn.
- Show limit names and the percentage left on hover, and keep them visible on touch layouts; the details panel marks the remaining time on each bar.
- Give the context meter the same hover readout, placed beside the Composer when there is room.
- Show context usage on a new Task before its first prompt.

### Task and Chat
- Show a turn's duration beside Copy on its closing answer, send times on User messages on hover, and step durations on hover.
- Show a live waiting time on pending Permissions and Questions, and how long a finished compaction took.
- Stop replaying live text when a running Task is reopened.
- Show slash commands on a new Task as soon as the Agent publishes them.
- Fix New Task staying on "Connecting" after an Agent retry.
- Spin running-task indicators in Navigation in phase.

### Subagents
- Show Agent-reported details such as agent type, model, and reasoning effort for the selected Subagent history.
- Open a Claude Subagent history with the prompt it was delegated.
- Keep the Main Agent scroll position while a Subagent is inspected.

### Agents
- Launch Claude Code through the OpenAIDE-maintained ACP adapter, updated to 1.5.0.

## 0.8.0 - 2026-10-06

### Task and Chat
- Show an in-progress Agent session compaction as the live indicator, animating in place with the elapsed time; a finished compaction is a hairline divider whose summary expands into a framed block.
- Title command rows with the Agent's own description of the command.
- Show Claude's Skill tool as a skill activation, including the arguments passed to the skill.
- Keep a drag-selection in place when the pointer leaves the Chat rows instead of jumping to the start of the list.
- Keep the reader's position when they scroll while Chat is following the latest message.
- Keep a Task's activity time when its session history is reloaded, so opening an old Task no longer moves it to the top of Navigation.

### Composer
- Reorder unsent attachments by dragging a tile, by the touch grip, or with arrow keys.
- Accept files dropped anywhere on the Task or New Task surface, highlighting the Composer during the drag.
- Show file attachments as cards with a kind icon and caption, and Image tiles at their own proportions.
- Stop Fit from enlarging a raster Image past its own pixels in the opened preview.

### File Viewer
- Preview PDF files in a sandboxed viewer with scrolling, zoom, and selectable text.

### Agents
- Always retry a new session on a fresh process when the Agent process ended during the request.
- Update the Claude Agent ACP adapter to 0.85.1.

## 0.7.0 - 2026-10-06

### Agents
- Add Claude Code as a built-in Agent with shared terminal authentication.
- Steer a running Agent with a follow-up message when the Agent supports ACP steering, falling back to the existing prompt queue otherwise.
- Show summarized thinking from recent Claude models instead of an empty reasoning block.
- Enable native Codex subagents by default and update the managed Codex ACP runtime to 2.0.0.
- Return to the Agents list after creating a Custom Agent, and stop an Agent's process when it is disabled so re-enabling starts a fresh one.

### Task and Chat
- Schedule messages to be sent to a Task later.
- Show Agent session compaction as a quiet divider row with a collapsible summary instead of a replayed User message.
- Pace live Agent text to its arrival rhythm so the reveal keeps moving between batches instead of stalling.
- Archive Tasks without a confirmation dialog; archived Tasks stay restorable and Delete still confirms.
- Stop Tasks from demanding a reload and jumping to the top of the sidebar after OpenAIDE's own session operations.
- Recover a Task reload after its Agent process has idle-exited instead of leaving stale options.
- Restore the Chat scroll position correctly after returning to the latest message.
- Align Chat rows with the Composer edges, and report "found so far" while a sidebar search still has pages to load.
- Preserve reasoning Tool titles and keep Agent output that arrives just before a session closes.

### Connection and performance
- Carry the App Server connection over WebSocket where available, delivering updates as soon as they exist, with the HTTP carrier as fallback.
- Keep Task Navigation subscriptions stable across route changes and improve native session discovery.
- Keep the list-only Agent process warm for six minutes to avoid repeated cold starts.
- Recover Desktop after system resume.

## 0.6.1 - 2026-09-16

### Desktop reliability
- Keep Desktop Quit responsive when the App Server cannot detach, including a repeated Cmd+Q force request and a native macOS fallback.
- Load the login shell PATH for the macOS App Server so Codex setup finds npm instead of reporting missing Node.js.
- Report npm launch failures distinctly during Codex setup, keeping Node.js guidance only for genuinely missing npm.
- Reconcile Agent session discovery once per readiness so setup failures stop re-triggering catalog refresh.

### Task and Chat
- Propagate Task permission policy deltas so the auto-approve control no longer flips and reverts.
- Offer retry when a Task session is open elsewhere instead of dead-ending.
- Show the file name in Tool titles for camelCase/snake_case path arguments instead of a raw argument dump.
- Center the macOS Task title in the window chrome.

### macOS packaging
- Ship a Finder-styled DMG background and refresh generated Tauri ACL schemas.

## 0.6.0 - 2026-09-15

Release v0.6.0

### Android
- Use OpenAIDE on Android with a local Termux workspace or an authenticated remote HTTPS server.
- Set up connections through guided onboarding and Settings, with version-matched, checksum-verified Termux runtime installation.
- Keep active local work protected while the screen is locked, and release wake protection when idle. Android and vendor process restrictions still apply.
- Attach images and use mobile-friendly header actions, message navigation, context details, and Back navigation.

### Reliability and workspace improvements
- Recover suspended or restarted connections without replaying messages, preserve in-memory drafts, and make Retry restore failed connections.
- Delete Tasks and discovered sessions through compatible Agents, with explicit failure recovery and history reconciliation.
- Keep history-discovery failures separate from Agent availability.
- Open local Markdown image references in File Viewer, check for Desktop updates on startup, and keep window controls accessible during startup.

### Android installation
- Download `openaide-android-0.6.0.apk`. Local execution requires Termux on an ARM64 phone; the app does not embed its own execution environment.
- The matching `openaide-termux-arm64.tar.gz` runtime is included in this release. Existing runtime updates are staged for manual application rather than replacing running work.

## 0.5.4 - 2026-09-10

OpenAIDE 0.5.4

### Project files

- Browse project files, search filenames and content, and inspect working-tree changes from a dedicated Files destination in Web and Desktop.
- Quote selected source or diff lines into the Composer while preserving your conversation and unsent draft.
- Download files from the Web File Viewer, including unsupported previews, and inspect large images with bounded previews, zoom, and original-file downloads.

### Chat images

- Keep Markdown images within proportional thumbnails and open them in the shared image preview with zoom and dismissal controls.

### Agent reliability

- Show live session options while saved preferences are applied, and hide obsolete options until the Agent supplies its current catalog.
- Improve Codex subagent follow-ups, lifecycle handling, and interaction markers for custom adapters.
- Release idle Agent processes after discovery or session work, recover them on demand, and prevent unanswered discovery requests from retaining processes indefinitely.

### Maintenance

- Update diagram rendering, icons, desktop file opening, build tooling, Rust dependencies, and release actions.
- Stabilize Chat layout smoke tests by waiting for navigation and Plan readiness before measuring geometry, and session capabilities before attaching files.

## 0.5.3 - 2026-09-09

OpenAIDE 0.5.3

### Project files

- Browse project files, search filenames and content, and inspect working-tree changes from a dedicated Files destination in Web and Desktop.
- Quote selected source or diff lines into the Composer while preserving your conversation and unsent draft.
- Download files from the Web File Viewer, including unsupported previews, and inspect large images with bounded previews, zoom, and original-file downloads.

### Agent reliability

- Show live session options while saved preferences are applied, and hide obsolete options until the Agent supplies its current catalog.
- Improve Codex subagent follow-ups, lifecycle handling, and interaction markers for custom adapters.
- Release idle Agent processes after discovery or session work, recover them on demand, and prevent unanswered discovery requests from retaining processes indefinitely.

### Maintenance

- Update diagram rendering, icons, desktop file opening, build tooling, Rust dependencies, and release actions.
- Stabilize Chat layout smoke tests by waiting for navigation and Plan readiness before measuring geometry.

## 0.5.2 - 2026-09-07

OpenAIDE 0.5.2

### Fixes

- Reopen Codex conversations with old malformed history records when a later complete permission snapshot is available, preserving the saved restrictions.
- Recover empty prepared Codex sessions after restart without requiring a manual retry.
- Fix desktop diagnostics export getting stuck after choosing a destination.
- Avoid delaying reuse of a live session while background session discovery is running.

### Diagnostics

- Capture failed ACP session responses in opt-in traces and retain safe operation, error-code, and failure-classification metadata in support exports.
- Record native permission-history recovery outcomes to make future failures easier to diagnose.

## 0.5.1 - 2026-09-06

OpenAIDE 0.5.1

### Agents and sessions

- Sign in and out using supported ACP Agent authentication methods across OpenAIDE apps.
- Update built-in Codex support for Astra models and Agent-generated Task titles.
- Preserve native Codex model, reasoning effort, and permissions when reopening or adopting sessions. Unsupported custom permission profiles now stop with an explicit error instead of changing access.

### Chat and navigation

- Jump between User messages with the Chat navigator, with smoother scrolling and fixes for blank frames and narrow-screen layout.
- Keep the composer usable with many attachments, and preserve drafts and queued attachments through Settings, retries, and interrupted work.
- Clarify Task status and activity summaries, keep Plan clear of message navigation, and repair diagnostics navigation.

### Reliability and safety

- Recover interrupted Task and Chat writes, migrate older histories without discarding messages or tool details, and reduce child-history write overhead.
- Fix Agent configuration deadlocks, cancellation and reconnect races, and repeated discovery failures while signed out.
- Tighten filesystem and process cleanup boundaries, improve credential-storage reliability, and fix Windows App Server file locking during reinstall.

## 0.4.8 - 2026-09-02

### Authentication

- Restored Codex browser sign-in and made failed or expired authentication recover cleanly.
- Agent Settings now verifies Codex authentication against the running agent, including in packaged builds.

### Reliability

- Prevented overlapping Desktop support exports and fixed save dialogs or downloads that could stall.
- Fixed stale history-update notices after streamed Task output.
- Kept stdio agent connections alive when activity arrives between health checks.

## 0.4.7 - 2026-09-01

### Interface

- Redesigned Settings with clearer General and Agents pages, refreshed preference descriptions, and improved navigation across app shells.
- Support exports now use native save dialogs on Desktop and VS Code, remember the last folder, and confirm that diagnostics were saved before offering to open a bug report.

### Reliability

- Fixed legacy Codex subagent interactions that could terminate an otherwise healthy Task.
- Fixed concurrent Codex setup on Windows so another OpenAIDE instance waits for installation to finish instead of failing.

## 0.4.6 - 2026-09-01

### Desktop updates

- Fixed View what’s new after an update so it opens the release page in the default browser and reports failures instead of doing nothing.
- Made links in in-app release notes clickable and opened them outside OpenAIDE.

## 0.4.5 - 2026-09-01

### Interface

- Corrected the alignment of the Fast mode indicator in the composer.

### Packaging

- Improved Linux extension portability by sharing one static App Server build between standard Linux and WSL.
- Reduced release packaging delays by allowing each platform package to start as soon as its required App Server is ready.

## 0.4.4 - 2026-08-31

### Desktop updates

- Fixed Restart and update so installer handoff continues when the App Server closes before its final detach response reaches the Desktop UI.
- Simplified Windows and macOS desktop download filenames.

## 0.4.3 - 2026-08-31

### Desktop updates

- Enabled the first production Windows in-app update path for installations running OpenAIDE Desktop 0.4.2.

## 0.4.2 - 2026-08-31

### Desktop updates

- Fixed Windows release packaging so updater-enabled installers include the configured update identity and can publish signed update artifacts.

## 0.4.1 - 2026-08-31

### Desktop updates

- OpenAIDE Desktop on Windows can now detect signed application updates, show release notes, download the installer, and request a restart to finish updating.
- Improved packaged Windows Codex startup, path handling, task recovery, diagnostic downloads, title-bar interactions, and live Codex installation status.
- Prepared Windows and macOS desktop artifacts for the free code-signing path while preserving explicit trust labels for unsigned or unnotarized downloads.

### Agents and tasks

- Added native ACP subagent histories and follow-up support.
- Fixed custom Agent label reconciliation, task-navigation refresh loops, collapsed-sidebar restoration, and first-click auto-approval behavior.
- Improved Composer feedback when configuration changes and adjusted task-navigation limits for larger projects.

## 0.4.0 - 2026-08-27

### Features

- Preview and archive older Project Tasks in bulk while protecting pinned, active, queued, pending-request, and open-elsewhere Tasks.
- Rename and pin unadopted Native Sessions, preserving that metadata when they become Tasks.

### Bug Fixes

- Preserve the selected Project across VS Code New Task panels without letting stale panels overwrite the App Server default.
- Keep the built-in Codex launcher available when legacy Custom Agent data uses its reserved identifier.
- Recover Prepared Task sessions before changing Agent options, with immediate loading, failure, attachment, and retry feedback in Composer.
- Preserve first-send attachments when workspace paths resolve to the same canonical Project.
- Keep the built-in Codex launcher available when legacy Custom Agent data uses its reserved identifier.
- Preserve first-send attachments when workspace paths resolve to the same canonical Project.
- Keep active Native Sessions attached when ACP session discovery times out.
- Keep Task permission controls available while unrelated global state recovers.
- Save Support Export bundles correctly from VS Code.
- Prevent wrapped Agent Plan entries from overlapping.

### Chores

- Allow manual artifact builds to target one VSIX platform while release builds continue to cover every platform.
- Strengthen Linux VSIX packaging gates and the bundled Codex startup smoke test.

**Full Changelog**: https://github.com/OldKrab/OpenAIDE/compare/v0.3.0...v0.4.0

## 0.3.0 - 2026-08-19

### Features

- Open Agent file references in an in-Task viewer on Web and Desktop, with source highlighting and one-click line quotes into Chat.
- Browse folders directly when adding a Web project.
- Choose a per-Task permission policy that can automatically approve safe one-time Agent requests.
- Export selected recent session diagnostics from Settings, with sensitive Agent artifacts kept opt-in.

### Bug Fixes

- Keep the routed Task's Chat visible after an App Server reconnect.
- Preserve Agent response boundaries around User messages and permission requests.
- Keep steered Tasks active while the replacement Agent response is still running.
- Deliver queued Web uploads after their source files move into App Server-managed storage.
- Keep the File Viewer and line quoting usable on narrow Task pages.
- Reflect live Agent connection status in Settings.

### Chores

- Capture production-safe ACP process exit metadata for support diagnostics.
- Generate release notes at release time and reuse them for the changelog and GitHub Release.

**Full Changelog**: https://github.com/OldKrab/OpenAIDE/compare/v0.2.5...v0.3.0

## 0.2.5 - 2026-08-18

### Bug Fixes

- Batch streamed Agent text durability so long responses remain responsive.
- Preserve ordered live Chat updates while coalescing streamed text writes.
- Keep prepared Tasks aligned with the current Agent configuration at startup.
- Render Cursor ACP tool activity with the correct structured details.

## 0.2.4 - 2026-08-17

### Bug Fixes

- Recover shared ACP agents when their process exits during session startup.
- Persist the ACP developer trace setting across App Server restarts.
- Add metadata-only diagnostics for ACP connection, initialization, requests, and options.

## 0.2.3 - 2026-08-17

### Bug Fixes

- Restore the VS Code Developer settings unlock after a webview reload.
- Remember the latest New Task Agent selection as the next default.

## 0.2.2 - 2026-08-17

### Bug Fixes

- Recover agent startup after an ACP session times out by replacing the unresponsive shared process before retrying.

### Chores

- Harden release-note validation and canonical release checks.

## 0.2.1 - 2026-08-17

### Features

- Add the native Desktop App for Windows and macOS, with self-contained preview installers and Windows WSL runtime support.
- Use an OpenAIDE-owned Codex ACP adapter with a pinned fork release for reproducible agent launches.
- Share task, settings, and shell behavior across the VS Code, web, and desktop surfaces.

### Bug Fixes

- Harden ACP session recovery, Agent configuration lifecycle, and Native Session persistence across reloads and attachment recovery.
- Persist project state and prepared-Task transitions safely across repeated writes.
- Fix worktree path copy placement and desktop packaging and startup behavior.

### Chores

- Validate exact-version VSIX and desktop artifacts, including bundled App Server startup, WSL packaging, and platform smoke tests.
- Align supported Node, Rust, VS Code, and packaging toolchains.

## 0.1.3 - 2026-08-14

### Fixes

- Serialize New Task prepared-task replacement and release stale late acquires before switching context.

## 0.1.2 - 2026-08-14

### Fixes

- Prevent custom-agent replacement saves from hanging while stale prepared tasks are cleaned up.
- Expose Cursor ACP model, thinking effort, and fast-mode controls in the task composer.

## 0.1.1 - 2026-08-14

### Bug Fixes

- Prevent a failed custom Agent command from freezing the Settings page.
- Keep broken Agents editable and deletable while their status is checked.
- Refresh only the changed Agent and clean stale prepared Tasks after Agent changes.

## 0.1.0 - 2026-08-12

### Features

- Render Mermaid diagrams directly in Agent Chat with reliable diagram inspection.
- Add copy actions to Markdown quotes while preserving their Markdown formatting.
- Improve ACP permission requests with distinct decisions, grouped repeats, and complete Tool details including edit diffs.
- Make task search feedback clearer when filtering and navigating results.

### Bug Fixes

- Ensure legacy OpenAIDE installations move to the remote workspace in WSL, SSH, and Dev Containers.
- Make Native Session recovery explicit, restore controls sooner, and provide clear reload and retry paths.
- Keep Agent links clickable while responses stream.
- Make trackpad image zoom easier to control and improve quoted-text contrast in the dark theme.
- Hide the queue action when the queue is empty and fix Plan panel scrolling.

## 0.0.2 - 2026-08-09

### Features

- Add durable message queuing so follow-up messages can wait safely for the active turn to finish.
- Add project management and project-scoped task creation.
- Add selected-text quotes and ACP session forks for carrying context into new work.
- Let users close incomplete plans and improve task activity summaries.

### Bug Fixes

- Improve App Server recovery, activation, prompt settlement, and session refresh behavior.
- Keep Native Session options coherent across reloads and attachment recovery.
- Fix clipboard handling in VS Code and improve mobile task, chat, and New Task layouts.
- Improve chat scrolling, spacing, code wrapping, image zoom, quote popups, and sidebar previews.

### Chores

- Expand production-safe lifecycle diagnostics and bound persisted diagnostic data.
- Harden the release pipeline and align supported Node, VS Code, and packaging toolchains.

## 0.0.1 - 2026-07-31

### Highlights

- Ship the first stable OpenAIDE release for VS Code, with native packages for Linux x64, Windows x64, and macOS Apple Silicon.
- Run Codex, OpenCode, and custom ACP Agents in inspectable Tasks that keep Agent messages, plans, tool activity, terminal output, permission requests, questions, and failures together.
- Reopen durable Tasks, archive work you no longer need in the main list, adopt supported Agent sessions, and recover sessions left stuck after a crash.

### Experience

- Navigate Projects and Tasks with durable pinning, Composer History, responsive Agent settings, context-usage details, Agent plans, and subagent activity.
- Preview Tool images, copy Markdown code blocks, inspect semantic Tool summaries, and receive native OS notifications when background Tasks need attention.
- Preserve pending questions and permissions through configuration changes, restore composer focus reliably, and keep compact Chat activity readable across constrained layouts.

### Reliability

- Persist accepted Chat and Task activity before rendering it, expose failures instead of silently retrying uncertain actions, and provide privacy-safe support diagnostics.
- Recover empty prepared Tasks safely, synchronize newer native-session history, and improve fallback file uploads with faster chunking, transient-timeout retries, and actionable stalled-upload errors.
- Build every release from one canonical version, stamp each packaged manifest exactly, and identify unofficial VSIX builds by their source commit.

[Full 0.0.1 changes](https://github.com/OldKrab/OpenAIDE/compare/v0.0.1-beta.4...v0.0.1)
