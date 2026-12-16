# Task Lifecycle and Chat Specification

Status: accepted product and architecture specification

This document is the source of truth for creating a New Task, sending messages, running its Native Session, projecting Agent updates into Chat, and recovering the Frontend replica after connection loss. It defines the required behavior, ownership, and invariants.

This specification is accepted. Any proposal to change, weaken, or expand its behavior requires discussion with the user and explicit agreement before the specification or implementation changes.

The detailed architecture decisions supporting this specification are:

- [Task state publication and replica recovery](adr/0023-task-state-publication-and-replica-recovery.md);
- [State sync: global state, Navigation views, and entity subscriptions](adr/0086-state-sync-global-state-navigation-views-and-entity-subscriptions.md);
- [Task Chat persistence](adr/0024-task-chat-persistence.md);
- [Task Frontend boundaries](adr/0025-task-frontend-boundaries.md);
- [Task Attention state and shell-local notifications](adr/0027-task-attention-and-shell-local-notifications.md).

## Design Constraints

- Every mechanism protects a named product invariant or a demonstrated common failure.
- Prefer one owner, one state representation, one ordering mechanism, and one validation pass.
- Prefer visible failure with explicit recovery over transparent mutation retry.
- Simplicity includes caller knowledge, invalid state combinations, duplicated policy, hidden ordering, and cross-module coordination; it is not measured only by line count.
- One accepted user action creates one User message, an acknowledged message survives restart, and content cannot reach the wrong client, Task, or Native Session.
- A requirement that conflicts with or falls outside this specification requires discussion before the design expands.

OpenAIDE provides no compatibility guarantee for superseded development-only state, protocol shapes, or persisted data. The accepted model is the only product model; compatibility adapters, fallback deserialization, and speculative migrations are outside its scope.

## Outcome

OpenAIDE maintains a bounded pool of durable zero-message Prepared Tasks keyed by `(Agent, canonical Task Workspace folder)`. A client acquires an exclusive lease on one matching Prepared Task while using New Task. Ordinary navigation retains that lease; changing Project, Agent, or Task Workspace releases it while preserving the Frontend-owned composer. The first accepted Send promotes the same Prepared Task and Native Session into normal visible Task state.

A Task Workspace is either the selected Project root or one durable worktree identity from the same Git Worktree Repository. App Server owns repository discovery, filesystem resolution, creation, removal, availability, and operation ordering. Frontend selects opaque identities and renders the authoritative inventory without treating worktrees as separate Projects.

## Vocabulary And Ownership

- **New Task** is the canonical term. `Draft Task`, `Established Task`, and `slot` are not product or interface terms.
- **Prepared Task** is a durable zero-message New Task with its own Task id and Agent Native Session. It remains excluded from Task Navigation, active and archived Task lists, normal history and session discovery, search, and ordinary Task counts until first Send is accepted, including while setup or authentication blocks preparation.
- **Prepared-Task lease** is exclusive use of one Prepared Task by one initialized `clientInstanceId`. One client holds at most one lease, and one Prepared Task is leased to at most one client.
- **Free Prepared Task** is a ready, unleased, zero-message Prepared Task eligible for reuse by a matching pool key.
- Project Context, Agent, and Task Workspace form the selected New Task context. Changing any member releases the previous lease before acquiring the new context.
- Ordinary navigation, view unmount, and switching to Settings or an existing Task retain the lease and Native Session.
- The first durably accepted User message atomically makes the same Prepared Task visible through normal Task queries and events.
- App Server owns Task identity, Prepared-Task leases, pool policy, Native Session state, options, commands, readiness, capabilities, first-Send promotion, and durable Chat.
- Frontend owns the unsent composer: prompt text, `@file` mention text, Image bytes and previews, a recording in progress and an unsent voice message's bytes and waveform, opaque file-attachment handles with safe labels, and ephemeral streaming/upload presentation. Raw local paths never enter Frontend state.
- **Native Session update consumer** is the canonical name for the one session-lifetime listener that projects `session/update` notifications into Task state.
- **Baseline** is the complete authoritative state a client installs for the global state, one Navigation view, or one subscribed entity. An entity baseline whose content the client already holds at a known version may report that content current or carry only the later changes.

## Task Navigation And Native Session Discovery

Task Navigation is an App Server-owned, Project-grouped projection. Its primary `tasks` section contains visible Open Tasks and persisted unarchived, unadopted Native Sessions. Its secondary `archive` section contains Archived Tasks and locally archived, unowned Native Sessions as distinguishable entry kinds. Every App Shell renders the Project groups, including a single-Project VS Code workspace. A Native Session has no Task id until `session/load` succeeds. Selecting one first opens a pre-Task route identified by Agent id and Native Session id (`/session/{agentId}/{sessionId}` in the Web App). Successful load replaces that route with `/task/{taskId}`; definitive not-found leaves the opening route visible with **This session no longer exists.** while removing the stale Navigation row. One Agent Native Session can bind to only one Task, and that binding never changes; concurrent adoption attempts converge on that Task.

VS Code scopes Task Navigation and editor surfaces to the Projects represented by folders in the current VS Code window. A multi-root window exposes those Projects in New Task so the user can change Project Context and then choose that Project's root or worktree as the Task Workspace; a single-root window keeps its Project Context fixed. General New Task entry uses the client's retained valid selection and then the App Server default, while a Project-scoped New Task action supplies an initial Project hint. A route hint applies once when that New Task surface opens and never overrides a later user selection.

App Server persists successful `session/list` observations and returns them in the immediate subscription baseline after restart. It never deletes a cached row merely because a partial or failed listing omitted it. A definitive not-found response from `session/load` removes the stale Native Session while its opening surface reports that it no longer exists. General missing-session reconciliation and its authoritative-evidence rules are specified below.

Only the Native Session Catalog module calls `session/list`. It lists running enabled Agents for every visible Project root and available worktree, coalesces overlapping refresh demand, commits successful pages independently, and retains cursors only inside App Server. Discovery depth is a row count derived from the current `tasks` Navigation views: each Agent listing is paged until it has supplied enough rows to fill the largest history limit among them, or is exhausted. Discovery starts when a `tasks` view is subscribed, repeats every five minutes while demand remains, and also responds to `taskNavigation/refresh` and to a history limit that grows beyond the rows already known. The first Tasks subscription with history demand and explicit Refresh may also start an enabled Agent if the user created, opened, or sent text to one of its Tasks in the past seven days. Prepared and deleted Tasks, discovered rows, and storage maintenance do not count. A five-minute cooldown across App Server restarts limits startup launches. Explicit Refresh bypasses the cooldown. Periodic discovery and Show more never launch an Agent. Discovery skips missing managed integrations for all built-in Agents. A skipped listing preserves cached rows and cannot establish deletion or exhaustion. A page that changes no Navigation view publishes nothing. Opening an existing Task may request a non-blocking observation for its bound Native Session, but that observation never decides or delays the current attachment recovery. Sending a message does not initiate discovery.

App Server computes each Navigation view's rows; Frontend does not sort, filter, or limit them. Each Project group always shows its live rows: pinned and unread Tasks, the open Task, and Tasks that are running, in background, stopping, or waiting for the user. A Task with a current Task Attention Event is also live, so attention never depends on the history window. Live rows keep their ordinary sorted position and never count toward a presentation limit, except that an idle open Task keeps its ordinary history slot and is added beyond the limit only when the limit would hide it, so opening a visible Task never resizes its group. Every other row is history. Every Project group renders; there is no separate limit on the number of Projects. A Project shows its 20 newest history rows when it is the only Project, 7 each for two Projects, and 3 each for three or more. The limit depends only on the Project count, never on viewport height or another group's state, so collapsing or expanding one Project never resizes another. Frontend sends the limit as the view's history limit, and App Server returns the live rows, the history rows within the limit, and the group's total and hidden counts. Load More sets the history limit to the number of history rows the group shows plus the known rows it reveals, at most a page of 10, or 7 with three or more Projects, and is labelled with that number (**Show N more**); when no hidden rows are known yet it raises the limit by a page and is labelled **Show more**. Known rows appear at once, and the group reports discovery as loading while the rest are found. Archived and Task-owned Native Sessions do not satisfy that active-row demand; discovery continues until the visible target is met or the Agent history is exhausted. A collapsed Project hides its history but keeps its live rows visible: Frontend hides non-live rows at once by each row's live flag and then lowers the history limit to the default window, never to zero, so the default history rows keep arriving while the Project is collapsed and re-expanding shows them without waiting for App Server. Collapsing and re-expanding a Project resets only its presentation limit.

With two or more Projects, the `tasks` view splits its groups into two zones ([ADR-0089](adr/0089-task-navigation-splits-projects-into-zones.md)). A Project is in the top zone when one of its Tasks is unread, running, in background, stopping, or waiting for the user, or has a current Task Attention Event; a pin alone does not count. Top-zone groups come first and show their live rows, the open Task, and, up to the history limit, the idle Tasks of the Project's latest stretch of work, with the rest behind Load More. The latest stretch runs from the Project's newest Task back to the first pause longer than an hour between one Task's last activity and the next older Task's; it depends only on the Tasks' activity, never on the current time, and Native Sessions neither belong to it nor extend it. Once Load More raised the history limit for a top-zone Project, its history window applies instead. Every other Project follows in the bottom zone with its history window. Within each zone, a group with a running or background Task comes first, then newest activity. Apart from changes to its own Tasks, a group's rows change only when its Project moves between zones, and never by the clock alone; Frontend animates the move, sliding the group, folding away rows that leave, growing in rows that arrive, and cross-fading the counts. Opening a Task marks it read, so a Project would move down under the reader: when `task/open` opens a Task that puts its Project in the top zone, App Server first records it as that client's held Task, and the client's views keep the Project and that row in the top zone until the same client opens another Task. The hold comes from `task/open`, never from the view's open row, so it does not depend on whether `navigation/update` arrives first. Reopening the held Task keeps the hold, a client that leaves for good drops it, and other clients are unaffected. With one Project, and in the `archive` section, there are no zones. Discovery depth still follows each shown Project's history limit, so a Project that moves down already has its history rows.

An Open Task or unarchived Native Session may be pinned through its dedicated App Server metadata mutation. Pinned entries stay in their Project group and sort ahead of every unpinned entry; flat Navigation uses the same pinned-first ordering without adding a separate group. Within pinned and unpinned tiers, active-first and activity ordering are unchanged. Pinned Tasks are live rows and never count toward the presentation limit. Pinning is durable OpenAIDE metadata, does not count as activity, and waits for App Server confirmation before Navigation reorders. Archiving clears the pin permanently; Restore does not revive it. Prepared and Archived entries cannot be pinned.

`nativeSession/archive` and `nativeSession/restore` mutate only App Server-owned catalog visibility, keyed by Agent Identity plus Native Session identity. Archive removes an unowned Native Session from the `tasks` section and adds it to `archive`; Restore performs the inverse. Both persist before the affected `tasks` and `archive` Navigation views update together, and that update reaches the client before the mutation's reply. Archive and Restore are idempotent, never call ACP session mutation or loading methods, and reject an identity owned by any durable Task. Failed persistence leaves both the live catalog and Navigation view membership unchanged.

`nativeSession/setTitle` and `nativeSession/setPinned` mutate only OpenAIDE-owned catalog presentation metadata. Agent discovery updates cannot overwrite a User title or pin. A normal history-backed adoption carries both values into the resulting Task, preserving the User title source; it still requires successful `session/load` and never manufactures a Task without Agent history. Native Session rows use the same Details, Rename, Pin, Fork, and Archive action vocabulary as adopted Tasks, while selecting the row itself remains the Open action.

`nativeSession/fork` is an experimental, capability-gated lifecycle operation over either an Open Task's bound Native Session or an unarchived Native Session catalog entry. Frontend identifies the source through a tagged Task or Native Session reference; App Server alone resolves the source Native Session, primary workspace, and effective MCP configuration. Fork is available only when the Agent advertises ACP Fork, Load, and Close support and the source has no additional workspace roots. Archived sources must be restored first. OpenAIDE does not impose an idle boundary: the Agent owns whether the selected active or inactive session can be forked and may reject the request.

One accepted Fork action dispatches ACP `session/fork` once and is never replayed automatically after an unknown transport outcome. A successful response's returned Native Session id is authoritative even when `session/list` never reports the fork. App Server durably seeds an unowned Native Session catalog entry in the source Project and workspace, captures a local fallback label such as **Fork of Fix login** without creating semantic parent linkage, updates the Project's Navigation views, and immediately calls `session/close` to release the unused active fork. Close cleanup failure is a warning and does not turn the created fork into a failed result. When Session List is available, later discovery may replace the local fallback with Agent-owned metadata.

Fork creates no OpenAIDE Task, copies no Chat or Tool history, and does not adopt or navigate to the returned Native Session. Frontend stays on the source surface and shows transient row-local pending, created, definite-failure, or unknown-outcome state. The action appears without confirmation only in active Task and Native Session row menus. OpenAIDE supplies the source `cwd` and currently resolved MCP configuration without a picker; the Agent owns validation and the copied conversation context.

The `archive` Navigation view does not drive `session/list`, refresh, or discovery depth. Its rows come from persisted OpenAIDE state and its discovery state is always settled. Later active discovery may refresh metadata for an archived entry without restoring it; an open Archive view receives the changed row. Frontend keeps the `tasks` and `archive` views separate and shows mutation pending or failure state without optimistic row removal.

## Open And Archived Task Lifecycles

A durable Task has exactly one product lifecycle: `prepared`, `open`, or `archived`. Runtime status such as active, waiting, failed, or completed is separate. Prepared Tasks belong to neither user-facing collection. Open and Archived are disjoint authoritative collections; a Task can never appear in both.

Clients subscribe to a Navigation view of the `tasks` section while Navigation is mounted and to a view of `archive` only while Archive is open. A view's parameters are its section, the Projects it covers (VS Code passes its window's Projects), its history limit, and the open row; the client changes them in place. A row is in the view when it is live, among the first history-limit history rows in App Server order, or the open row, so an open Task outside the window still appears at its true position. App Server alone owns membership, order, liveness, and the window, and every App Shell renders the same order. Each view returns its Project groups in its first frame. `task/list` remains an explicit-lifecycle, one-shot query for non-navigation workflows.

Navigation uses one message, a frame, for its first state and for every change. For each changed Project group a frame carries the complete ordered row identities, bodies only for new or changed rows, the total, hidden, and undiscovered counts, and the discovery state (settled, loading, or failed), plus the group order whenever it changes, such as when Projects or Agents change or a Project moves between zones. The client rebuilds the group from that order and has no insert, remove, or move operation. One change updates every affected view together, so a row moving between sections, or a Native Session replaced by the Task that adopted it, never appears twice or goes missing between frames. Task snapshots own Task content only and do not insert, remove, patch, resurrect, or reclassify Navigation rows; the open Task's row comes from the view's open row.

Search is a one-shot request with text and optional Projects. It returns matching rows, each with at most one best snippet whose window and highlighted ranges App Server computes, and the message the snippet came from; a title-only match has no snippet. OpenAIDE Tasks match on title and Chat text, Native Sessions on title only. While search is open its results replace the Navigation list; the Navigation view stays subscribed and unchanged, and results do not update live. Selecting a result opens its Task at the matching message.

`task/archive` changes an idle Open Task to Archived. A Task with active Agent work or a pending request must be stopped or resolved first. When the Task Message Queue is nonempty, Archive first requires destructive confirmation that names the queued-item count; confirmation atomically clears the queue and its App Server-managed attachments before archiving, while cancellation changes neither. Archiving clears process-local Agent catalogs and controls. `task/restore` changes an Archived Task to Open but does not load or resume its Native Session.

`task/archiveOlder` is a Project-scoped cleanup mutation keyed by one Open Task or unarchived Native Session cutoff row. It matches Open Tasks and unarchived, unowned Native Sessions whose last activity is strictly older than the cutoff; the cutoff itself and other Projects are excluded. Preview and apply use the same authoritative eligibility rules. Pinned entries plus active or waiting, queued, and pending-request Tasks are reported as protected instead of being changed. A Task open in a client is not protected; its open views receive the lifecycle change. Apply returns the exact archived identities and any Tasks protected by a concurrent state change, and the affected Navigation views of both sections update.

Archived Tasks are saved, read-only history. `task/open` opens them without Agent session load, resume, or history synchronization. Send, cancel, configuration mutation, and other ordinary Agent-interactive operations reject Archived Tasks until Restore. Explicit confirmed Delete is the exception. Late Agent events cannot reclassify an Archived Task or restore live controls. The sidebar presents Archive as a secondary destination from Tasks, visually identifies the read-only context, and provides Restore plus capability-gated Delete.

## Delete And Missing-Session Reconciliation

Status: accepted design; implementation tracked in [the session deletion plan](plans/session-deletion.md) and [ADR 0059](adr/0059-agent-confirmed-deletion-and-history-reconciliation.md).

Delete is a single-entry action for Open and Archived Tasks and unadopted Native Sessions in either Navigation section. All app shells expose it with destructive red styling only when the Agent advertises session deletion support. Archive and Delete each show an explanatory confirmation: OpenAIDE Archive is local and reversible; Delete removes the entry and saved history from OpenAIDE and asks the Agent to remove its session from history. Agent data may be retained, including through Codex thread archiving. The confirmation names any queued messages to be discarded. Bulk Delete is outside this feature.

Active Agent work or pending permission requests do not require a separate Stop before Delete. They require a second confirmation, after which the Agent owns whether and how active-session deletion succeeds. App Server rechecks activity before dispatch, including work started by another client after the initial confirmation, and requests the additional confirmation if needed. One App Server-owned session lifecycle gate blocks new work while deletion is unresolved. Agent rejection or an unknown transport outcome retains the entry and history, reports the failure or uncertainty, and offers explicit retry rather than claiming success or silently retrying the mutation.

After Agent success, App Server durably removes local visibility and uses existing local tombstone/purge cleanup for Task metadata, Chat, Chat Images, Tool artifacts, queued messages, and that Task's Composer History. It releases ephemeral attachment handles but does not delete referenced filesystem paths, project files, or worktrees, and preserves existing temporary-upload lifetimes. Unadopted session deletion does not require creating a Task. Authoritative removal reaches every client; a client viewing the removed entry moves to New Task.

General missing-session handling removes the same local entry and saved history, including Archived Tasks, when authoritative evidence establishes removal from Agent history. A definitive missing response from an ordinary session open qualifies; transient errors, authentication failures, and unclassified Agent errors do not. Absence from `session/list` qualifies only when an existing refresh successfully scans from the first page to the Agent's actual terminal cursor for the same Agent/workspace/filter scope. Bounded scans, failures, repeated cursors, and no-progress stops do not establish absence. Completion must be represented separately from those stop conditions, and reconciliation must preserve newer observations and exclude identities outside the scanned scope.

Reconciliation reuses existing discovery demand and adds no separate per-Task checks when browsing Archive or extra enumeration requests. Cleanup can wait until a bounded refresh naturally completes. There is no special durable remote-deletion recovery ledger; after a crash between Agent success and local removal, ordinary reconciliation handles the stale entry when authoritative evidence becomes available. Existing local tombstone/purge recovery handles interrupted physical cleanup once local removal is committed.

### Local Task storage retention

App Server physically removes an unpinned Open or Archived Task after seven consecutive days without a user open, an accepted prompt, or Agent activity. A Prepared Task, pinned Task, active/starting/stopping/waiting Task, Task with queued work, or Task with a pending App Server request is never eligible. Opening a Task advances a small App Server-owned usage marker without creating a semantic Task revision or reordering Task Navigation. Being subscribed or shown in a client does not protect a Task; only an open, a prompt, or Agent activity restarts the seven days.

The sweep runs once when the reusable App Server starts and every six hours afterward. A Task migrated from a version without usage markers receives one measured seven-day grace period because prior client opens cannot be reconstructed safely. Expiration removes only that state root's local Task metadata, Chat, Chat Images, and Tool artifacts. It does not call Agent session deletion and does not remove or modify a Managed or External Worktree. Before removing a Task, App Server durably hides its Agent-owned Native Session identity from current and future discovery, so local cleanup cannot resurrect it as an unadopted row. App Server publishes Task removal before reclaiming its directory, and interrupted physical cleanup remains hidden and retryable on startup.

An unknown Task route is a route-local failure, not an App Server connection failure. When `client/initialize` requests a missing Task, initialization still returns the global client baseline with no active Task; the explicit `task/open` request then reports `notFound`. Frontend keeps Task Navigation and App Server health intact, renders **Task not found**, and allows immediate recovery through another Task or New Task. Only transport, logical-session, initialization, or subscription failure may change global connection health.

## Client Identity

Frontend supplies `clientInstanceId` only through `client/initialize`. Transport assigns a connection-local `connectionId`; `ClientHub` maps that connection to the initialized client. Product handlers obtain client identity from this trusted connection context instead of accepting a client id in product request parameters.

- Every browser tab owns a distinct `clientInstanceId` and retains it across reload through session-scoped storage with memory fallback. A newly opened or duplicated tab receives a distinct identity even if browser storage was copied.
- VS Code and other native shells issue a stable identity for the shell client or webview lifecycle.
- Reconnect sends the same `clientInstanceId` through `client/initialize`.
- Every transport connection receives a fresh connection-local `connectionId`; transport identity never reuses `clientInstanceId`.
- A client that loses its stable identity becomes a new client and cannot use another client's Prepared-Task lease.

### App Server process lifetime

Product-client liveness controls App Server process lifetime at the App Shell boundary. Missing client heartbeats may expire that client's connection context, cancel its client-scoped requests, release its Prepared-Task lease, and remove its workspace roots. Once a same-machine client initializes, the App Server remains alive while any same-machine client is connected or inside reconnect grace. It shuts down when the last one detaches or expires, even with Remote Devices connected. Before any same-machine client joins, the last client of any kind leaving triggers shutdown (ADR 0062). Merely changing the focused window or Task does not detach the App Shell client. A native App Shell that starts the App Server holds a client of its own for as long as its process runs and renews it outside any window, because a platform may stall a hidden window's timers; the App Server therefore outlives a hidden window and stops when that shell quits or dies.

The process generation belongs to the selected state root rather than whichever native App Shell won launch election. After receiving connection information, the launcher releases the handoff child from its own process lifetime. Every App Shell probes the published endpoint independently from product-client heartbeats. When the endpoint is no longer healthy, a shell performs a new handoff and publishes a replacement endpoint to its live client surfaces. Those surfaces retain one logical App Server session, preserve the Frontend-owned Composer, invalidate and reinstall authoritative scope baselines, and never replay a Send or another mutation whose outcome is unknown.

## Default Project And Agent

There are two selection owners:

1. A live client remembers its last selected Project and Agent locally.
2. App Server persists state-root-wide last-used Project and Agent defaults only as the initial selection for a client without a retained selection.

Selection priority is:

1. an explicit Project-scoped New Task route hint;
2. the client's retained valid selection;
3. App Server's persisted last-used default when it remains available;
4. the first available Project in collection label/id order and the first available Agent in registry order.

App Server returns the global defaults in the initialized client snapshot. Frontend adopts them only when it has no retained choice and validates them against the Project and Agent collections. The first successful Send for a New Task updates the state-root defaults to that Task's Project and Agent. Connected clients retain their own selections, and no separate preference request is involved. Protocol fields distinguish persisted defaults from deterministic collection fallbacks.

## New Task Lifecycle

### Client initialization

`client/initialize` returns:

- Project and Agent collections;
- persisted New Task defaults;
- the rest of the global state (worktrees, settings preferences and runtime settings, devices, and terminals), which later `sync` notifications keep current without a subscription.

Initialization never acquires a Prepared Task or launches an Agent. The Prepared-Task pool adds no initialization field and does not use `requestedSurface` as an ownership or recovery input.

### Opening a cached New Task

Frontend renders its cached leased Prepared Task immediately. Clicking New Task, returning through browser history, or switching back from another Task performs no product request while the cache and event subscription remain continuous.

In shells with browser history, the Task created by first Send takes the place of its New Task entry, and moving from one New Task route to another, the start page included, replaces the entry rather than adding one. Back from a new Task therefore returns to where the New Task was opened from, never to the spent New Task.

### Acquiring a Prepared Task

When its live New Task composer needs a Prepared Task, Frontend renders the preparation state and calls typed `task/acquire` with the selected Project, Agent, and Task Workspace identity. App Server derives the canonical workspace and pool key; Frontend never supplies a canonical pool key. The protocol gateway supplies initialized client identity from the trusted connection context.

App Server serializes acquisition and:

1. returns the same Prepared Task when that client already leases the requested key;
2. rejects acquisition of a different key until the client's previous release is acknowledged;
3. validates Project, Agent, and Task Workspace availability;
4. atomically leases the ready free Prepared Task for that key when one exists;
5. otherwise persists and leases a new zero-message Task before slow Agent work starts;
6. returns its ordinary Task snapshot, with `preparation: preparing` when Native Session acquisition is still running.

Concurrent duplicate acquisition requests for one client and key return the same Task id. Only ready, unleased, zero-message Tasks are reusable; a missing free entry creates and prepares another Task.

A Prepared Task whose Native Session is definitively missing keeps its Task id: App Server binds a fresh Native Session to the same Task while it has no Agent history. Native Session loss for a Task with Agent history remains an explicit failure and never changes that Task's binding.

### Worktree repositories and Task Workspaces

When a Project root is itself Git's reported top-level working tree, App Server resolves its canonical Git common directory and exposes one Worktree Repository identity shared by the primary checkout and linked worktrees. OpenAIDE does not walk upward from a nested Project folder and does not unify separate clones by remote URL.

The Project collection reports root availability and the optional Worktree Repository identity. The repository subscription is the single authoritative projection for durable worktree records and active or queued create, recreate, remove, and refresh operations. Worktree records own opaque identity, canonical path, Managed or External classification, branch or detached revision, Git lock/prunable information, availability, linked and running Task counts, and last use. Tasks store a worktree identity reference and resolve mutable workspace facts through that record.

`task/acquire` accepts a tagged Task Workspace identity. `projectRoot` derives its folder from the selected Project. `worktree` carries only an opaque Worktree id, which App Server validates against the Project's Worktree Repository before resolving the canonical pool key. An unavailable Project root or worktree rejects acquisition without changing the Frontend draft.

Opening the Task Workspace chooser or management page refreshes discovery. App Server also refreshes before use, after mutations, and when a terminal worktree-backed turn detects that its root is missing. V1 does not poll or watch Git worktree registrations.

Creating or recreating a worktree is explicit preparation before Send. Repository mutations serialize through one App Server queue per Worktree Repository and publish ordered progress. Frontend retains its current Prepared-Task lease until creation succeeds, then releases it and acquires the selected worktree key. Failure leaves the previous selection and lease unchanged. Navigation does not cancel creation; a client reload does not reattach the result to its New Task selection.

Removing a worktree performs a fresh safety preflight. Running linked Tasks, staged/unstaged/unmerged/non-ignored-untracked changes, unpreserved detached commits, or initialized submodules block removal. Prepared-Task leases do not block confirmed removal; App Server releases and disposes them before Git removal. Removing a worktree never deletes its branch. Historical Tasks remain readable and become workspace-unavailable.

A workspace-unavailable Task retains its actual runtime status. Saved Chat remains readable, but new Send is rejected and Composer editing is blocked until explicit recreation restores the recorded path. A running turn is not cancelled merely because discovery reports the workspace unavailable; it may finish, fail naturally, or be cancelled by the user.

### Free-pool retention and recovery

Releasing a ready Prepared Task retains it only when its key has no other free entry. A second released entry for the same key is disposed and its Native Session is closed. Retained free entries are bounded by one internal global cap. A retained release becomes the newest free entry; when the cap is exceeded, App Server evicts the free entry that has waited longest, using Task id only to break equal-time ties.

Free entries, pool keys, counts, recency, and eviction decisions are App Server-internal. Normal diagnostics record Task id, lifecycle outcome, reason, and aggregate counts without workspace paths, client ids, prompts, or Agent configuration values.

App Server restart clears all leases before accepting requests. Durable Prepared Tasks remain; ready zero-message records rebuild the free pool, and their Native Sessions are restored lazily only when leased. Existing legacy zero-message New Tasks are adopted as free candidates with owners cleared; App Server keeps the newest eligible entry per key, applies the global cap, and closes extras. It never restores a pre-restart lease.

If restoring a zero-message Prepared Task proves that its Agent-owned Native Session no longer exists, App Server creates a fresh Native Session for the same Task, reapplies the Agent's remembered Configuration Options against the new authoritative catalog, and continues preparation without publishing a failure. This narrow recovery may replace the otherwise immutable Native Session binding only while the Task has no Agent history.

Disabling or deleting an Agent disposes its free and leased zero-message Prepared Tasks. Releasing a failed Prepared Task also disposes it because failed entries are never free-pool candidates.

### Agent preparation

App Server sends lessee-scoped Task events as Native Session preparation changes. The projection may update:

- Native Session preparation and readiness;
- the configuration-option catalog and pending option mutation state;
- the slash-command catalog;
- Image, audio, and message capabilities;
- Send readiness;
- recoverable preparation errors.

The audio capability is the Agent's ACP audio prompt capability, narrowed to the selected model when the Agent lists each model's input modalities, so it changes with the model selection ([ADR-0090](adr/0090-voice-messages.md)).

Frontend applies Task changes in the order App Server published them. The page remains rendered throughout preparation, and Composer controls show honest disabled or preparing states until their required capability is ready.

The first explicit use of built-in Codex, Claude Code or OpenCode installs the newest compatible version-locked integration for that Agent in durable per-user storage, with a tested embedded baseline when the update service is unavailable ([ADR-0091](adr/0091-built-in-agents-update-independently.md)). App Server owns one shared ephemeral Installing Agent Status across Task preparation, Task Navigation, and Agent Settings; those surfaces render **Installing the {Agent} integration…**, for example **Installing the Codex integration…**, and may add **This can take a minute.** The install is coalesced across callers and processes, atomically published only after validation, and reused on later launches. Passive Native Session Discovery skips an unprovisioned managed integration instead of causing a download. After a successful explicit install, App Server starts the selected Agent and reconciles any waiting preparation or discovery automatically, but never replays an accepted prompt or other work-producing operation.

Background updates leave the current integration usable and do not put Tasks into Installing Agent Status. An update never wakes or stops an Agent process. The next ordinary launch uses the new installation. Session setup refreshes the model picker from the authoritative Configuration Options and preserves supported selections. If the new integration fails to launch or initialize, App Server rolls back to the previous working version without replaying work. Non-blocking update failures appear only in Agent Settings.

When the selected Agent has a known setup blocker, New Task replaces the unavailable Composer with a product explanation and the next useful cause-specific action. When built-in Codex cannot launch its required Node.js tools, the surface says **Codex needs Node.js** and **OpenAIDE can't access the Node.js tools required to start Codex.** It offers **Install Node.js**, **Check again**, and **Setup help** without exposing command names, `PATH`, or raw process errors. **Install Node.js** opens the official Node.js download page; **Setup help** opens the OpenAIDE-maintained [Codex setup guide](codex-setup.md). Authentication blockers explain why work cannot start and open the selected Agent's Authentication Methods in Settings rather than duplicating credential controls in New Task.

When Node.js tools are available but Codex integration download, process launch, or ACP initialization fails, New Task says **Couldn't start Codex** and offers **Try again** and **Open Agent settings**. It does not guess that network access is the cause or expose raw technical details; diagnostics retain the classified failure for support.

An existing saved Task remains openable and its stored Chat remains readable when its Agent has a setup or authentication blocker. The Task page preserves Chat and replaces only the unavailable Composer area with the same cause-specific setup, sign-in, or retry recovery; it never routes away from or hides the Task merely because new Agent work cannot start.

If Native Session preparation returns ACP `auth_required`, App Server keeps the New Task private and unready, publishes Auth Required Agent Status with the Agent-advertised Authentication Methods, and waits for an explicit user choice in Agent Settings. New Task says **Sign in to use Codex**, explains that Codex needs authentication before it can start the Task, and offers **Choose sign-in method** to open the affected Agent Settings entry without duplicating authentication controls. When authentication was launched from New Task, success automatically returns to that preserved New Task, reconnects, and retries the blocked session lifecycle operation; the Composer appears only after the Agent becomes ready. It never automatically replays an accepted prompt, steering message, or other work-producing operation; those failures remain visible and require explicit recovery.

Task Navigation keeps saved Tasks and its ordinary empty state authoritative when optional Native Session Discovery fails. It renders a separate, non-blocking notice that names the affected Agent. Authentication blockers say **Codex needs sign-in** (using that Agent's label) and offer **Sign in** and **Disable Codex**. **Sign in** opens that Agent's Settings detail without changing the retained New Task context; **Disable Codex** turns the Agent off so discovery stops asking for it. Other discovery failures keep exactly one cause-specific action: **Set up Codex** or **Try again**. Task Navigation never duplicates credential controls and never presents Native Session Discovery failure as an inability to load saved OpenAIDE Tasks.

App Server Send capability contains authoritative readiness and blockers. Frontend combines it with local draft content, pending uploads, and Image and voice compatibility through one shared Composer availability model. ACP has no text-required prompt capability: a completely empty message is invalid, while Image-only and file-only input are valid.

Send never goes out while an upload or inline Image read is still in flight. Pressing Send or the Send shortcut during that wait, for example together with an Image paste, holds the Send instead of dropping it: the Composer shows **Sends after upload** and sends the unchanged draft once every upload finishes. An in-flight Image counts as draft content, so an Image-only paste can be held. Editing the draft, removing an attachment, cancelling an upload, Escape, or clicking the held indicator cancels it; a new upload failure or a Composer that can no longer send ends it without sending. The held Send is Frontend-only presentation and does not survive leaving the Composer.

### Navigation and release

Navigation changes only presentation. The client retains the leased Prepared Task snapshot, Frontend-owned composer, and Native Session. Returning renders cached state immediately and does not call `task/acquire` or `task/open` merely to prove that the Task still exists. A lost session installs replacement baselines according to [ADR-0086](adr/0086-state-sync-global-state-navigation-views-and-entity-subscriptions.md); a link that only dropped is replayed without them. When reconnect reveals that product-client liveness expired, Frontend preserves the Composer, invalidates client-scoped attachment handles, forgets the former Prepared-Task lease, and reacquires only after the logical session has installed all active baselines.

Changing Project, Agent, or Task Workspace calls typed `task/release` and waits for acknowledgement before acquiring another key. Release clears only the authoritative lease; it never clears the Frontend composer. The draft's attachment handles are held, not released, and typed `attachment/transfer` moves them with their ids to the next acquired Prepared Task of the same client before that Task is published; only rows whose handles could not move show an error. Releasing without a current lease is an idempotent no-op. App Server alone decides whether the released Prepared Task is retained or disposed. The old public `task/discard` operation is removed rather than given release semantics.

## Send

### Request shape and replay rule

`task/send` contains Task identity plus User message content:

```text
taskId
message.text
message.images[] { label, mimeType, data }
```

Each Image is encoded inline from the Frontend-owned draft only when Send is invoked. General files, and Images and voice messages uploaded where the App Shell uploads files, are represented by ordered opaque attachment handles. The request does not resend Project, Agent, local paths, configuration values or catalogs, or the slash-command catalog. Those already belong to the Task, Native Session, or App Server attachment runtime.

Frontend issues each `task/send` mutation once and never automatically replays it after timeout, disconnect, reconnect, reload, or an unknown transport outcome. An ordinary `clientRequestId` may correlate the request and response and record accepted-message provenance, but it is not a retry instruction and is not persisted across reload for replay. Frontend retries only the read-only event stream as defined by [ADR-0023](adr/0023-task-state-publication-and-replica-recovery.md).

### First Send

Frontend marks the acquired Prepared Task as submitting while retaining the Composer draft until the authoritative result is known. Invoking New Task while Send is pending reopens that same cached submitting instance. If cache loss requires App Server resolution, acquiring the same key returns that instance while it remains leased and private. After authoritative acceptance makes the Task visible, a later New Task action acquires another Prepared Task. Rejection keeps the same lease and recoverable draft. Transport loss enters connection-lost presentation and resynchronizes without replay. Returning from browser suspension restarts the replayable receive poll from the last applied server sequence, so accepted Task events catch up without requiring a page reload or replaying Send.

The durable first-Send transaction:

1. acquires the per-Task command lock shared by every Send-relevant Task mutation;
2. reads Task state and validates the exact client lease, readiness, message shape, attachment ownership/count, inline Images, aggregate Image limits, and Agent capability once under that lock;
3. durably appends the User message and sets Task state to `starting`;
4. changes New Task lifecycle from leased Prepared Task to visible, consuming the lease;
5. updates state-root last-used Project and Agent defaults;
6. publishes the visible Task through its Project's Task Navigation replacement event;
7. releases the command lock;
8. returns the authoritative Task snapshot containing the accepted User message.

Promotion and message acceptance are atomic for query readers. A stale Send after release or any other failed validation changes no durable Task state and leaves the Frontend draft untouched. App Server performs no ACP I/O while holding the Task command lock.

App Server materializes the acceptance response from durable state before ACP prompt work. The accepted Task is `starting`, because the Agent has not received the prompt. After commit, App Server gives the Task's opaque Native Session handle and accepted message content to `NativeSessionService.startPrompt` in background execution. The service converts each accepted Image to ACP Image content and each general file to ACP `resource_link` content, and owns whether the underlying ACP session is live or must be loaded, resumed, or recreated. When prompt execution actually begins, the Task becomes `working`. A definitive service or Agent failure after durable acceptance becomes a Task state transition; it does not retroactively reject the accepted User message or restore the Frontend draft.

Frontend remains on the New Task surface in submitting state until it reconciles acceptance. Because the UI permits only one in-flight Send per Task, success clears that Task's Composer directly and asks the App Shell to route to the now-visible Task id. It does not compare message text, message id, idempotency key, or a settlement key to clear the acknowledged Composer. Rejection leaves the Composer unchanged and does not route to the Task page.

For an existing Task, the acceptance response's canonical Task snapshot and Composer settlement are applied in one Frontend state transition. The accepted User message therefore appears in Chat in the same rendered transition in which Composer clears; a later subscription snapshot may reconcile the same Task revision but must not create a second User message.

First Send performs no history synchronization because the New Task has no Agent conversation history. Acceptance or scheduling alone never publishes `historySync: syncing`.

If Native Session acquisition for that accepted first prompt proves that the empty session no longer exists, `NativeSessionService` creates a fresh session, reapplies remembered Configuration Options, atomically replaces the missing binding while the Task still contains only the accepted User message and running marker, and starts the prompt once. Chat receives no interruption for the recovered missing-session condition. Missing sessions on Tasks that already have Agent history are not replaced because doing so would silently discard conversation context.

### Steering messages

A Send accepted while the Task is `working` is a steering message. App Server durably appends its text, Images, and file attachments to Chat and returns authoritative Task state, then asks `NativeSessionService.steer` to forward that accepted content to the same Native Session. The workflow does not wait synchronously for delivery or Agent completion.

When ACP `initialize._meta.steering.supported` is `true`, the Native Session runtime serializes delivery through `_session/steering`. An `injected` acknowledgment confirms acceptance for delivery, not that the model has consumed the message or finished work; the original prompt response continues to own Task completion. App Server keeps an admitted steering delivery within that ownership boundary even when the original prompt response arrives before its acknowledgment. The request opts into `_meta.steering.idleBehavior: "promptRequired"`: if the Agent explicitly reports that no running turn accepted the content, App Server sends it once through a tracked `session/prompt` and transfers completion ownership to that continuation. It does not replay an ambiguous or failed delivery. A failure is visible in Chat while the original prompt retains its lifecycle. The managed Codex adapter includes the same host-owned idle fallback supported by the pinned Claude adapter.

Agents without that advertisement retain the existing additional-`session/prompt` behavior below. A method-not-found response also selects that fallback and disables the extension for the live attachment. Other errors, timeouts, malformed replies, and detached `startedNewTurn` outcomes never trigger automatic replay.

In the prompt fallback, the primary prompt and every steering prompt accepted during its active Task turn form one current prompt set. The first current prompt response with `end_turn`, whether it belongs to the primary prompt or a steering prompt, ends that Task turn and publishes idle state. Prompt settlement and Send admission share one per-Task ordering boundary: a Send ordered after settlement starts a new Task turn even when its client has not yet observed idle, while fallback steering already accepted before settlement remains part of the ended prompt set. OpenAIDE then retires the remaining response waiters from lifecycle ownership; their eventual responses are stale and cannot finish, revive, block, or otherwise mutate the ended turn. Session updates remain owned by the session-lifetime update consumer and continue to be projected in arrival order.

### Software keyboard

On touch surfaces, tapping Chat, the blank space around the Composer's controls, a disabled Composer control, or the Composer's Stop action keeps the Composer focused and the software keyboard open, and the tap still activates whatever it landed on. Scrolling Chat also leaves the keyboard open. A tap on a Question field moves focus to that field. Send and Add to queue freeze the Composer while the message is accepted, which closes the keyboard and gives the reply the screen. Composer menus and leaving the Task close it too, as do the platform's Back gesture and the keyboard's own hide key. In the Android app, closing the keyboard also releases the Composer's focus, so a later tap on Chat leaves the keyboard closed.

### Selected-text Quotes

A **Quote** is ordinary editable User text, not a relationship to its source. Selecting visible text wholly inside one rendered User or Agent text body can show a small, viewport-clamped **Quote** action after pointer, touch, or keyboard selection settles. A pointer or keyboard selection places the action at the selection endpoint. A touch selection docks it at the lower edge of Chat instead, because the platform selection toolbar and handles occupy the space around the selection and draw above page content. The selection must contain at least three non-whitespace Unicode grapheme clusters after removing only outer whitespace. A selection that crosses message boundaries or separate text bodies, includes row chrome, or originates in Tool, Thought, Permission, Question, Plan, or Live Activity presentation has no Quote action. Agent text may be quoted while streaming; Quote captures only the currently visible selected text.

Quote preserves selected internal spacing and line breaks. Every resulting line is prefixed with `> ` (or `>` for a selected blank line). It appends those quoted lines to the end of the current plain-text Composer draft, ignoring any prior Composer caret or selection and preserving existing draft text. When the preceding draft text is not already on a new line, Quote inserts one newline before it; Quote itself ends with one trailing newline, so the caret lands immediately on the following line. Activating Quote dismisses the action and focuses Composer there.

Quote is available whenever the active Task has an editable Composer, including while Send is temporarily unavailable. Archive and setup or authentication states that replace Composer hide it. The action dismisses when the selection collapses, Escape is pressed, the user interacts elsewhere, the route or source content changes, or Quote is activated. It does not alter ordinary selection or Copy behavior. Quote creates no source metadata, protocol field, persistence behavior, navigation affordance, or Agent prompt wrapper; existing Send, Queue, Composer History, persistence, and prompt paths handle the resulting draft text unchanged.

### Voice messages

A **voice message** is an audio recording added to an unsent message with the Composer's mic ([ADR-0090](adr/0090-voice-messages.md)). The mic sits beside Send when the Task's audio capability is on, the App Shell uploads files, and the browser can record; it slides in and out as the selected model changes. Tapping it asks for microphone access the first time and starts recording. While recording, a strip lies over the text field with a recording dot, the elapsed time, a live level, and a cancel action, the field keeps its place underneath so nothing in the Composer moves, and the mic becomes a red Stop. Stop or Enter finishes the recording; cancel or Escape discards it. A recording ends by itself at ten minutes. Denied or missing microphone access shows a Composer status instead of starting.

A finished recording becomes a voice tile above the text field: play and pause, a waveform that seeks by tap, drag, or arrow keys, the duration, and remove. The tile uploads at once and holds Send like any upload, showing its progress and Retry in place. A draft may hold several voice messages beside text, Images, and files, and each counts toward the message's attachment limit. When the selected model cannot hear while the draft holds a voice message, the tile says **{Model} can't hear voice. Switch the model or remove it.** and Send stays unavailable until the user switches the model or removes the tile.

In Chat, a User message shows each voice message as a player with the same controls. Its bytes load with `task/audio` when the message is shown; until then the player keeps its size and shows a neutral waveform and no duration, and a failed load says the voice message is unavailable and offers Retry. A Queued Message keeps its voice messages and delivers them as audio; **Edit in Composer** returns each one as a draft row labelled **Voice message** that sends unchanged.

### Task Message Queue

The Composer exposes **Queue** while a Task is `starting`, `working`, `waiting`, or `stopping`. Queue accepts the current message as a durable Queued Message without adding a User message to Chat or invoking ACP. An idle Queue Pause does not expose Queue, so new items cannot be appended until explicit work begins again. If the active turn finishes before App Server serializes an already-invoked Queue mutation, App Server still accepts the item and immediately starts it as the next turn.

One Task Message Queue contains at most 20 items and at most 512 MiB of App Server-managed queued attachment data. It stores message content only, not Agent Configuration Options, isolation, model, or other Task configuration. Delivery uses the Task's current validated configuration and pauses before User-message acceptance when that configuration is unavailable.

App Server owns stable Queued Message identities, exact tail-append order, a queue revision, delivery eligibility, Queue Pause and its typed reason, and attachment lifetime. The bounded protocol-safe projection is part of `TaskSnapshot` and the contiguous Task revision stream; raw paths and retained attachment bytes remain App Server-only. Edit in Composer, move, remove, Resume Queue, and manual queued-message Send mutations name the revision they observed. A stale mutation is rejected with authoritative Task state instead of silently overwriting another client. Tail append remains safe under the per-Task serializer. Frontend issues every queue mutation once, uses its client mutation identity only to correlate authoritative acceptance, and never automatically replays an unknown outcome.

Automatic delivery is serialized with every queue mutation through the same per-Task acceptance boundary. An ACP `end_turn` that normally settles the current prompt set makes the head eligible, subject to its scheduled time when present. A turn held open by [background work](#background-work-after-a-prompt-response) has not settled, so the queue waits for it. An idle unpaused queue may also advance when its scheduled time arrives or after explicit Resume Queue. App Server atomically removes that head, appends its normal durable User message, records Composer History when text is present, and accepts one new Task turn before attempting ACP delivery. No client or recovery path can observe the same item as both queued and accepted Chat. `max_tokens`, `max_turn_requests`, `refusal`, `cancelled`, transport or protocol failure, forced termination, and unsuccessful prompt preparation leave remaining items intact and enter Queue Pause after the Task becomes idle. Every App Server restart also pauses a nonempty queue; recovery never advances it automatically.

A failure before the atomic User-message acceptance keeps the undeliverable head in the queue, preserves its position and attachments, records a typed visible reason, and pauses. A failure after acceptance belongs to the normal Task turn: the consumed item remains in Chat, is never requeued or replayed, and only the remaining queue pauses. **Resume queue** clears Queue Pause when the Task is idle and rearms automatic delivery, preserving any future scheduled time.

Queued Messages also have an explicit manual Send action. It atomically consumes any selected item while preserving the relative order of the remainder, then follows ordinary Send semantics: it steers when the Task is `working` and starts a new turn when the Task is idle. Automatic delivery alone is head-first and always starts a separate turn. Ordinary Composer Send, manual queued-message Send, or Resume Queue from Queue Pause clears the pause before Agent work begins; Queue Pause therefore exists only while the Task is idle.

The queue renders in a bounded-height, collapsible panel above the Composer whenever it is nonempty. The panel shows complete delivery order, safe attachment metadata, pause or validation state, and per-row **Edit in Composer**, **Send now**, and **Remove from queue** controls. The action group is always visible on touch surfaces and appears immediately on row hover or keyboard focus when hover is available. When the current Agent Plan and Queue appear together, both disclosures place content above a bottom title row and use the same separation rhythm between each other and the Composer. Opening either disclosure transfers a following Chat viewport to Reading ownership before the panel changes height, so local inspection does not move Chat; reaching the latest Chat position through reader input restores Follow ownership. A queued-message row supports pointer dragging across its full non-action surface, while touch dragging uses the visible grip so vertical row swipes retain native Queue scrolling. An insertion marker previews the exact before-or-after drop position. Drag drops animate affected rows into their new positions.

**Edit in Composer** is available only while the ordinary Composer contains no text or attachments. App Server atomically removes the selected Queued Message at the observed queue revision and returns its text and attachments as new Composer-ready content. While confirmation is pending, the selected row remains visible with a pending indicator; after acceptance it collapses and Composer receives focus. A stale or failed mutation leaves both Queue and Composer unchanged. There is no separate edit mode, retained original, Save, Cancel, or delivery guard: after extraction, ordinary **Send** sends now and **Queue** appends the edited draft at the tail. The remaining queue continues normally. The extracted content has the same client-local lifetime as any ordinary draft, including possible loss on client reload or crash.

### Scheduled messages

An existing Open Task's Composer also exposes **Send later** whenever it contains a message. The picker accepts a future local date and time, names the current timezone, and converts that selection to UTC epoch milliseconds once. App Server validates and persists `notBefore` with the Queued Message through `task/queueAppend`. Scheduling is available while idle as well as during Agent work. New Task still requires an ordinary first Send before follow-ups can be scheduled.

The scheduled time is an earliest delivery time, not a guarantee of exact execution. Scheduled messages retain the same queue order, limits, attachment ownership, revision checks, and recovery rules as other Queued Messages. A future head holds every later item; reordering changes that order. App Server checks delivery eligibility periodically while running and only sends an unpaused head when its time has arrived and the Task is idle. Due messages never steer active work. Normal turn completion also checks the head's time before consuming it. No browser timer owns delivery.

The queue displays the scheduled date and time in the viewing client's local timezone. **Send now** explicitly overrides the time. **Remove from queue** cancels pending delivery. **Edit in Composer** removes the item and returns ordinary draft content; the user chooses Send, Queue, or a new schedule afterward. Scheduled text enters Composer History only at delivery acceptance.

Scheduling does not keep App Server alive or wake a sleeping or closed application. The picker asks the user to keep OpenAIDE open and explains that restarting pauses the queue. Navigation and browser reconnection preserve the saved schedule. On App Server restart, messages remain saved behind Queue Pause; `task/queueResume` checks the observed queue revision, clears the pause, and rearms delivery without overriding future times. Overdue items become eligible after explicit resume. Unknown delivery outcomes are never retried automatically.

## Native Session Updates And Chat

### Update-consumer lifetime

One Native Session update consumer exists from acquisition until session close or replacement. It processes every `session/update` in arrival order regardless of which prompt is active or has returned. Prompt completion never finalizes, detaches, or narrows this consumer.

Agent message chunks with the same Agent-owned `messageId` update the same in-progress Chat message; interleaved message ids remain separate. Tool updates use `toolCallId` and never depend on an OpenAIDE Turn id.

### Agent Plans

ACP v1 `plan` updates are complete ordered replacement snapshots. App Server validates and normalizes every entry, preserves Agent order, and atomically replaces the Task's one current Agent Plan. It never merges entries or infers Agent or entry identity. An empty snapshot clears the current Plan without adding Chat history.

A non-empty incomplete Agent Plan remains durable across prompt completion, Stop, refusal, failure, reconnect, history synchronization, and App Server restart. Frontend pins it in one collapsible panel above the Composer. A new Plan is collapsed by default. Frontend-owned collapse state is retained per Task across updates, Task navigation, and page reloads in the current browser tab. Clearing, completing, or user-closing a Plan clears its retained disclosure state, so a later Plan starts collapsed again. When collapsed, the panel retains the current `in_progress` entry, or the first pending entry when none is explicitly in progress. High and low priority use quiet text; medium has no priority decoration.

Hiding a Plan drawer (header chip or **Hide Plan**) only conceals the panel; the Plan stays current. **Close Plan** lives in the Plan overflow menu even while the Task is active. App Server atomically removes the current Plan and appends one collapsed **Plan closed by user** row to Chat, preserving every entry's last reported status. The action is disabled while its mutation is pending. A later non-empty Agent Plan snapshot starts a new current Plan, including when the Agent sends it after the user closes it during the same active turn. A stale close request that no longer has a current Plan fails without adding history. The close and its Chat row survive ordinary App Server restart and cached Task reopen. ACP has no client-originated Plan-close operation, so a later authoritative `session/load` still replaces Chat with exactly the Agent replay as specified under Native Session Synchronization; a replayed non-empty Plan may therefore become current again.

The current entry marker animates only while the Task is actively running. Waiting, idle, stopped, failed, and reduced-motion presentation keep the same marker static. Plan status describes the strategy; Task runtime status owns whether motion may imply active work.

The first non-empty snapshot whose entries are all completed removes the pinned Plan and appends one collapsed Completed Plan row to Chat. Further all-completed snapshots update that same row. A later incomplete snapshot starts the next Agent Plan and no longer targets the prior Completed Plan row. Completed Plan rows and incomplete current Plan state are durable and replay-safe. Closed Plan rows are durable local Chat state subject to the authoritative history-replacement boundary above.

### Live Agent and Thought text

App Server requests message phases with `clientCapabilities._meta.openaide.messagePhase`. The Codex adapter sends `_meta.codex.phase` on live and replayed Agent messages. For a message with a stable id, the first chunk establishes its phase. App Server recognizes `commentary` and `final_answer` and exposes only the corresponding typed Chat values. Missing or unknown phases retain ordinary Agent presentation.

Commentary is a progress note, a step of the Agent's work rather than an answer. It looks like a work step both live and inside a group: a quiet speech-bubble icon in the step icon column, text aligned with the Tool words, step type sizes and the muted step colour. It keeps Quote and links but has no Copy and reserves no room for one. It stays visible while the Agent works. The first chunk of an explicitly marked final answer folds the commentary before it (see Activity grouping), so the answer never streams below a column of notes. A successful `end_turn` for the owning prompt still promotes that answer to `completedAnswer`, and a cached history and a Native Session replacement with a matching final answer id preserve the promotion, but folding does not wait for it. Stop, failure, refusal or limits during the final answer leave the group folded. A turn without a marked final answer leaves its commentary visible, and so does imported history without phase marks. Work the Agent does after a final answer appears below that answer and stays visible until a later marked answer folds it.

Smooth streaming is Frontend-only ephemeral presentation layered over immediately updated authoritative Chat. The authoritative Task reducer owns one Chat replica, not a second presented-Chat array. Only the selected Agent or Thought row owns an ephemeral visible-text cursor. Initial open, Task switch, a baseline, a hidden browser tab, and reduced-motion preference render all known text immediately without an animation backlog.

Only live Chat append or chunk events received while the Task is open may advance a presenter. Agent text animates only for the latest Agent text message; Thought text independently animates only for the latest Thought message. “Latest” within a channel does not mean the final row in the mixed timeline. When a newer message appears in one channel, Frontend flushes the previous message in that channel and moves its presenter and caret to the newer message. Background Task events update authoritative cached state without animation.

Animation never gates, hides, delays, or reorders later Chat rows. Frame-driven presenters catch up within 96 ms of the newest update regardless of chunk size. Only the selected latest message in each channel shows its caret. The live-event signal and authoritative Task change enter the reducer as one action so one server event causes one root state transition.

An explicit fenced `mermaid` block in an ordinary completed Agent message may render as a static Diagram when it nears the viewport. The durable Chat value remains the Mermaid source, and live Agent text, Thoughts, Tool details, Skills, Settings, and User messages retain source presentation. While rendering, the complete source remains visible with an explicit progress status. Frontend renders through a packaged network-disabled sandbox and displays only the resulting inert image; the parent App Shell never inserts generated SVG markup. Invalid, oversized, timed-out, or unavailable renders preserve the complete source, with an explicit retry only for transient failures. A successful Diagram initially fits its available canvas, supports bounded zoom and pan both inline and expanded, retains source-copy and source-view actions, and regenerates when the App Shell theme changes. This shared behavior is identical across Web and VS Code App Shells.

While an active turn has a live status footer, Frontend shows its elapsed wall time from the App Server-authored running-turn timestamp. The timer appears after five seconds, updates locally once per second, and never changes authoritative Task state or rerenders unchanged Chat rows. It remains a single trailing item separated from the truncating status label by a quiet vertical hairline. Completed and inactive turns show no live timer.

App Server stamps the times it observes itself and persists them with the Task: when a User message was accepted, when a turn started and closed, when a Tool, Command, Subagent step, or Compaction started and ended, and when a Permission or Question was raised. Every stamp is optional. Frontend never derives a time from Agent content or from its own clock, so history loaded from an Agent session, rows written before stamping existed, and native Subagent child sessions show no time rather than a guessed one.

Frontend presents these as quiet marks that never read as Agent text. A duration carries a timer glyph or sits in a labelled slot; a bare clock time always means "when".

- The answer that closes a turn shows the turn's duration beside its Copy action, on hover and always on touch; its tooltip adds the finish time. The answer's last line reserves room so the mark never covers text. A stopped turn appends its duration to the interruption line, always visible.
- A User message shows its send time as a clock beside its Copy action on hover.
- A finished Compaction row shows its duration after its label.
- A pending Permission or Question shows a live `waiting m:ss`. A resolved request shows no wait time.
- A timed step in an expanded group shows its duration at the row's trailing edge on hover, and on touch while the step is open; a running step's time is always visible and ticks.

Live marks read `m:ss`; settled durations read `42s`, `4m 12s`, or `1h 04m`. Each live mark ticks locally and rerenders only itself.

Protocol-to-view mapping preserves object identity for unchanged Chat items and derived uninterrupted Tool and Thought groups. Task Navigation changes only when a navigation-visible summary field changes. Frontend retains the cached Chat replica while mounting only a bounded, stable-keyed visible range. Mounted rows stay in normal document flow so streaming text and animated disclosure growth push neighboring rows without collision; the virtualizer measures those rows and owns offscreen spacing and end geometry while Frontend retains Follow-versus-Reading intent. **Load earlier** captures the first visible retained message and restores that same message at the same viewport offset after the prepend; the persistent paging control is never the reading anchor.

Thought presentation separates adjacent complete bold Markdown chunks that ACP delivered without whitespace. During Codex `session/load`, the adapter discards an anonymous Agent or Thought text chunk when the identical chunk was already replayed with a native message id. Frontend also hides those anonymous replay copies when presenting history persisted before this normalization.

Web/Desktop also expose **Project files** from the Task header, independently of Agent output. The header entry shows the number of changed files in the selected workspace and opens a panel beside Chat; Chat and the Composer stay mounted, visible, and usable, and the panel can be resized, maximized, and closed. It opens on Changes in the Task Workspace. When the Agent is working in another worktree of the same repository the panel offers to switch and never switches by itself; the selection is remembered for the Task. Changes and Files are separate views sharing the existing read-only file lifecycle. Selecting a line or range opens a comment box under it; adding the comment appends an editable File Quote and the comment text to the Composer without sending, and leaves an editable note under the lines until the message is sent. Changes and the header count refresh when the panel opens, when a turn ends, and on request. On a phone the panel takes the screen and a back action returns to Chat with the draft intact. Archived Tasks remain readable with no comment action. Changes are those of the workspace and are never attributed to the Task. This is specified in [ADR-0066](adr/0066-project-files-belong-to-a-workspace-and-open-beside-chat.md) and [the Project files rework plan](plans/project-files-rework.md), with the unchanged boundary in ADRs 0035, 0037, and 0038.

Agent Markdown links whose targets are absolute filesystem paths, optionally followed by a one-based `:line` suffix, are explicit file-open actions rather than browser navigation. The VS Code App Shell opens a clicked path in the current window and selects the requested line, including when the file is outside the current workspace. This user-triggered editor action does not expand the workspace boundary applied to ACP filesystem or terminal operations. Web URLs retain ordinary external-link behavior.

Task snapshots may contain a bounded Chat tail whose raw Tool and Thought rows collapse into little visible content. On initial presentation, Frontend automatically requests earlier pages while the rendered Chat does not fill the viewport and a bounded automatic-load budget remains. It stops when the viewport is filled, history is exhausted, or that budget is reached; remaining history stays available through **Load earlier**. A failed automatic request is never silently retried against the same cursor.

### Tool activity and details

The Native Session update consumer owns tool state by Native Session id plus Agent `toolCallId`, merges every accepted `tool_call_update`, and persists it even when no client views the Tool.

- The Task subscription publishes lightweight visible Tool summary changes: identity, title, kind, execution status, short input summary, collapsed-visible output preview, and lightweight permission outcomes.
- Large or hidden content remains in App Server-owned detail storage and is absent from ordinary Task snapshots and events.
- Expanding a Tool creates a per-client detail subscription that returns the latest stored detail and pushes later changes.
- Collapsing a Tool removes only that client's detail subscription. Lightweight summary and status changes remain visible through the Task subscription.
- App Server persists detail changes without subscribers so later expansion receives complete content.

Tool detail delivery is event-driven and does not poll. Publication is not coalesced unless measured volume requires it; any future coalescer guarantees a trailing flush of the newest state.

An expanded Tool with structured file locations may lazily request one optional image preview by Task id plus Tool artifact id. Frontend never supplies or reads a filesystem path for this request. App Server selects the first readable PNG, JPEG, WebP, or GIF from structured Tool locations, the normalized input path, or an exact typed `path` input field such as `arguments.path`; it never extracts paths from output or free-form text. Absolute structured paths are not restricted to the Task Workspace. Relative paths resolve against the structured working directory or Task Workspace. App Server canonicalizes the result, verifies the image signature, and enforces the 5 MB image limit before returning an ephemeral data URL; preview bytes are not persisted in Chat or Tool artifacts. Preview loading never blocks detail text and reserves the thumbnail footprint with an explicit loading status. Any missing, deleted, unreadable, unsupported, or oversized file preserves the existing text-only presentation. A successfully loading or loaded image is content, so Frontend does not also label the Tool as having returned no output. Frontend renders a compact, width-bounded thumbnail after the path and opens it with the shared Image inspection lightbox. The lightbox uses the full browser viewport as a borderless image canvas and reserves a quiet top gutter for the filename, zoom controls, and top-right close action, so controls never obscure image pixels and a full-page screenshot remains visibly distinct from the live App Shell. Clicking the empty canvas dismisses the lightbox, while clicking or dragging the image does not. The initial state is labeled `Fit` and fits the image into the available canvas with a small margin. Every zoom level uses the same recoverable pan boundary: either image edge may reach the canvas center but cannot move beyond it; reset recenters the image. The image also supports pointer-centered wheel zoom, double-click zoom, touch pinch and pan, and keyboard zoom controls.

Every defined ACP Tool kind except `other` has a distinct appropriate icon, action label, grouped-summary classification, and detail presentation based only on Agent-supplied fields. ACP `think` is a reasoning or planning Tool call, distinct from `agent_thought_chunk`; it uses Thought-like visuals inside an activity group while retaining Tool identity, status, input, output, and updates. `other` uses the generic presentation.

Codex subagent metadata is interpreted only at the Codex integration boundary. Without negotiated native Subagent Sessions, each recognized ACP Tool call remains a distinct transcript row keyed by `toolCallId`; start and interaction calls for the same subagent are not merged into an invented lifecycle. The compact row uses the Agent-provided Tool title. Its disclosure shows the subagent path, thread id, and activity exactly once, preferring `_meta.codex.subagent` and falling back to equivalent raw-input fields. Later updates to the same Tool replace that row's status without creating generic Tool noise. Recognized Codex `wait` collaboration calls use the product title `Wait for subagents` because observed ACP payloads may contain no receiver identity or agent state; they must not imply that a particular subagent completed. The generic Tool projection remains the fallback for malformed or unknown metadata.

### Native Subagent histories

When both sides negotiate canonical ACP Subagent Sessions, App Server represents every announced child session as a Task-owned Subagent. It assigns a stable product Subagent id to each child session and keeps the Agent's child session id private at the integration seam. Replaying the same child reconciles that identity. One child session is one Subagent across runs: when the parent messages it again it returns to Running and its new prompt and work append to the same Subagent History ([ADR-0068](adr/0068-released-subagents-keep-one-identity-across-runs.md)). Subagents may nest, and the catalog preserves sibling spawn order without claiming a global order between independent session streams.

A child adds no row of its own: the Agent's own delegation Tool calls already show it in Main Agent Chat, and the navigator lists the Subagent. These rows never duplicate child messages, thoughts, plans, Tools, permission outcomes, or questions. When the Agent hides a child's delegation Tool calls and sends the parent's side of the delegation as session messages instead, App Server builds the same Tool row from them: the launch prompt opens it, the child's reply or hand-back completes it, and the child's end closes it if neither came; each later message to the child is its own completed row. A saved lifecycle row from the removed draft form stays in Chat and closes when its child ends ([ADR-0077](adr/0077-the-draft-subagent-form-is-removed.md)). Legacy Tool rows and later native rows may coexist after an upgrade, but one replayed lifecycle is never projected through both representations. Passive Task open preserves the saved representation. Only an explicit successful `session/load` may replace it with an authoritative native reconstruction, and the replacement commits only after the complete replay validates. Once that Chat commits, each child the replay reported and the Task does not hold becomes a Subagent with its replayed history, so an adopted Native Session shows its Subagents. A child the Task already holds keeps its saved history. A restored child whose replay ends without an outcome is `disconnected` until the Agent reports one, and a child's failed restore leaves only that history incomplete.

Task snapshots expose only a lightweight Subagent overview. A dedicated paged and subscribed catalog owns the complete nested hierarchy, while a separate paged and subscribed history scope owns the selected Main Agent or Subagent history. Each Subagent history has its own durable `chat.log` under the Task directory, and a client resumes a Subagent history from the Chat version it holds exactly as it resumes Task Chat: current, the changes after that version, or the whole tail page. Missing or corrupt child history marks only that history unavailable; it never quarantines the Task or Main Agent Chat. A Subagent may be `waiting for activity`, `running`, `completed`, `failed`, `cancelled`, or `disconnected`; `disconnected` means the terminal outcome is unknown and is not presented as failure. `running` and `requires_action` are Running; `idle` with `end_turn` or no stop reason is Completed, with `cancelled` is Cancelled, and with any other stop reason is Failed; `unknown` is Disconnected.

When the first native Subagent appears, Frontend adds a persistent Agent navigator above history. `Main Agent` is always a one-action return to Task Chat. The selector lists the complete spawn-ordered nested tree and permits direct switching between any children; keyboard navigation follows the same model. Selecting a Subagent replaces Task Chat at every viewport width and never opens a second split layout. New children and terminal changes update the navigator and accessible status announcement but never auto-switch or auto-return. Selection, branch collapse, and per-client unseen activity are ephemeral and reset to Main Agent when the Task unmounts or the page reloads.

Selected Subagent History uses the same message, Thought, Plan, Tool, and outcome presentation as Chat, but it is observational and has no Composer unless that specific child advertises a future standardized input capability. A child Plan is scoped to that history and never replaces the Main Agent Plan. The selected header shows concise lifecycle state and an optional compact Details disclosure for safe normalized Agent-specific metadata; raw ACP `_meta` never reaches Frontend. **Quote in Main Agent Chat** returns to Main Agent, inserts an ordinary editable quote into Composer, and creates no durable source relationship.

Permission and Question requests remain Task-wide workflow state. One actionable surface stays visible above whichever history is selected and attributes the request to its Subagent and Tool; history records activity and outcome without duplicating the response control. Child failure does not fail the Task, whose turn status remains Main Agent-owned, though a pending child request may make the Task `waiting`. Targeted Stop is absent unless that child positively advertises cancel. The selected Subagent's header offers Stop while it is Running; App Server sends `session/cancel` for that child session and the Main Agent keeps working. Frontend keeps Stop pending until the Agent reports the new status; App Server never assumes the outcome. The Agent decides whether stopping one child also stops the children it waits on. Invalid native traffic is rejected with redacted diagnostics while Main Agent history stays available. OpenAIDE never downgrades an already negotiated live session; an internal capability-advertisement override affects later Agent connections only.

For high-confidence, read-only shell forms, App Server may persist ordered semantic presentation actions (`skill`, `read`, `list`, or `search`) on an `execute` Tool. Search actions preserve separate query, scope, and content-versus-path target facts instead of flattening them into display text. One homogeneous action retains its specific compact title and icon. A command list proven to contain only Read and Search actions renders both ordered clauses with the file-search icon; a proven Skill instruction read retains its Skill identity after that safety decision. This Read-family plus Search sequence is the only supported mixed combination. Pipelines are supported only when every stage and the full data-flow relationship are proven: a supported Search may feed a stdin-only `head` line limiter, `rg --files` may feed a supported `rg` filter to mean a file-name search, and exact `nl -ba FILE | sed -n PRINT_SCRIPT` compositions may select one or more semicolon-separated numeric print ranges as a numbered Read. Any other pipeline falls back to Execute. Compact titles show the shortest unique search-scope suffixes, present the exact scope `.` as `workspace`, and summarize extra read subjects as `A, B, and N more`. A visible arrow separates ordered actions. Long Search patterns use a bounded local ellipsis with a minimum `12ch` text window; if the complete title still does not fit, one title-level ellipsis truncates the row. Its hover tooltip retains the full safe relative scopes, complete query, and every subject in natural prose. Presentation changes only compact title, icon, and grouped summary. The Tool remains `execute`, and expanding it always preserves the complete execute command, output, status, permission history, and terminal details. Unknown syntax, any potentially effectful form, and every unsupported mixed combination receive no presentation because an incorrect semantic claim is worse than the Execute fallback.

ACP has no field for a command's purpose, but an Agent may carry one in its own Tool input, as Claude's shell tools do with `description`. App Server sanitizes it like any other input summary and persists it on the `execute` Tool. An Execute row without a semantic presentation uses that description as its compact title and live-footer label in place of the command; the command remains the hover tooltip, the failure and interruption label, and the expanded details. A proven semantic presentation outranks the description, and an Agent that sends none keeps the command title.

Frontend folds each uninterrupted run of Tools and Thoughts as it arrives. Once a marked final answer starts, preceding text-only commentary in the same exchange joins the surrounding activity in a single collapsed disclosure. A lone progress update before such an answer also folds. The final answer stays visible. User messages, interruptions and unmarked Agent replies separate exchanges. Standalone rows such as Questions and Plans still separate groups. Expanding the group shows the progress updates in their original positions alongside the work steps.

The fold is animated as Frontend-only presentation over the already folded rows. For one 200 ms slide the Chat keeps the swallowed rows below the group: each shrinks to nothing with its row gap and fades out, while the group grows in at the place of the first swallowed row, so the answer below travels up with them instead of jumping. With reduced motion nothing is held and the group fades in over 120 ms. A Task or Subagent switch never animates a fold.

One Thought remains a standalone `Thinking` disclosure. Every other run becomes one activity disclosure, including a single Tool. Adjacent groupable rows extend the group while preserving its open state. The group preserves every underlying message id and chronological order.

The folded group title aggregates action counts in one stable user-impact order rather than first-seen order: deleted files, updated files, commands, skills, subagent interactions, searches, reads, progress updates, thoughts, then generic Tool calls.

Expanded mixed Tool/Thought groups may hide Thought rows by default and expose one leading control with the hidden count. Showing reasoning restores Thoughts at their original positions among Tools. Thought-only groups always show every Thought when expanded, regardless of the mixed-group visibility default. This presentation does not affect `think` Tool calls.

### Permission requests

A pending ACP `session/request_permission` is transient workflow state, not Chat history. App Server keeps the active request and Agent response channel in memory, changes Task status to `waiting`, and publishes the request as Task state, so every client holding the Task receives it, including after reconnect. Any authenticated client may answer it, and a VS Code client only for its Projects' Tasks. Clients pin it after the latest Chat content while continuing to apply later session updates.

Each Task also owns a durable Permission Policy. Its safe default is **Ask every time**. When a user enables **Auto-approve**, App Server applies it only to later `session/request_permission` requests for that Task and only when the Agent offers an `allow_once` option. App Server selects that option directly, records the ordinary Tool permission outcome, and never selects `allow_always` or changes Agent-owned permission configuration. A policy change never resolves an already-pending request; that request remains a deliberate manual decision.

`task/setConfigOption` returns only the complete confirmed Agent Configuration Option state. It does not return or replace a full Task snapshot, so concurrent transient Task state such as a pending permission or question remains owned by its independent App Server event stream.

The first valid client response closes the request for every client. App Server returns the outcome to the Agent and durably appends it to the exact Tool identified by Native Session plus `toolCallId`; it creates no resolved Permission Chat row. Tool execution status remains Agent-owned and independent of permission outcome. A Tool the Agent announced but has not started (ACP `pending`) stays unsettled work and is marked pending: Chat shows it as being prepared, with no running time and no placeholder title as its input, until the Agent starts it. A Tool may receive multiple permission requests, and every decision remains visible in its details.

Prompt cancellation uses this same resolution path with the ACP `cancelled` outcome and a cancelled decision on the linked Tool.

### Agent questions

ACP form elicitation uses the same transient-request lifecycle. A pending Question is memory-owned workflow state: Task status becomes `waiting`, the request travels as Task state with the same answering rule as a permission request, and clients pin it after current Chat while continuing to apply session updates. Pending Questions are absent from durable Chat.

Submit, user Cancel, and prompt cancellation close the request for every client. App Server authoritatively validates submitted values, returns the ACP accept or cancel response, and then persists one resolved standalone Question Chat item. Frontend validation provides immediate field feedback only. The Agent response channel is signaled directly rather than polled.

### User-message chunks

During live work, App Server intentionally ignores ACP `user_message_chunk` because it already persisted the User message before `session/prompt`; an Agent echo must not duplicate it. During `session/load`, user-message chunks reconstruct Native Session history, grouped by native `messageId` when present, including supported non-text content.

### Context compaction

App Server advertises ACP `session.compaction` to every Agent and projects `compaction_update` and `compaction_summary_chunk` into one durable Compaction Chat row keyed by the Agent's `compactionId`. The first update fixes the row's timeline position; later updates and summary chunks change it in place (omitted patch fields are unchanged, `null` clears, and a value replaces), and a terminal-first update during `session/load` is valid. Live work and replay share one projection, so reload matches the live view. A status App Server does not recognize is preserved as unknown rather than inferred.

Frontend renders the row as a boundary rule: a hairline across the Chat column with a centered label and a compaction glyph that no Tool uses. "Context compacted" marks completion, a failure shows the Agent's error beneath the label, and cancelled or unrecognized lifecycles are labeled without implying completion. Only a row with a summary is interactive. Its summary stays collapsed; expanding it turns the rule into a frame around the text with the label on its top edge, and both the label and a **Hide summary** action at the end of the frame collapse it. The summary is model-facing and is never a User message.

While the Task is working, an in-progress Compaction row is the live indicator: it animates in place, carries the elapsed turn time, and the live footer is absent so compaction is never presented as the latest Tool. The row keeps its timeline position when it finishes and then shows how long the compaction took when App Server observed both ends. After a compaction ends, the live footer reads `Working` until later Agent work arrives, instead of returning to the Tool that preceded the compaction. An in-progress row whose Task is not working renders as a static "Compacting context…" rule. Compaction rows are session-scoped like other Chat items and are skipped for native Subagent child sessions.

### Context usage

App Server projects standard ACP `usage_update` values and optional prompt-response token usage as process-local state for the Task's bound Native Session. Context used, capacity, and optional cumulative cost come from `usage_update`; processed, input, output, reasoning, cache-read, and cache-write totals come from prompt responses when the Agent supplies them. Agent-private `_meta` values are never interpreted as context usage. Task snapshots and contiguous Task deltas publish the latest values, and process recovery or Native Session replacement clears them rather than presenting stale telemetry.

Frontend renders the percentage as a subtle animated meter along the Composer's rounded right edge. Hover or keyboard focus reveals the percentage as a readout level with the fill, outside the Composer when the Chat column has room beside it and inside otherwise, clear of the send control; click opens a separate responsive details panel above the Composer with the standard fields that are available. The panel never merges into or changes the Composer controls or dimensions.

### Account limits

Codex and Claude Code share a typed ACP extension for subscription usage. App Server opts in to connection notifications with `clientCapabilities._meta.openaide.accountLimits`. The notification `_openaide/accountLimits` and the sessionless request `_openaide/accountLimits/read` carry the same reading under `accountLimits`, with the plan name when known and a list of windows. Each window gives its type, percentage used and optional ISO 8601 reset time. A null reading means no data is available. Account readings never replace a Task's context usage or count as session activity.

Codex reports the standard `codex` account bucket on request and when it changes. Either window can be the 5-hour or weekly window, identified by its duration of 300 or 10,080 minutes. Other durations, model-specific buckets, credits and spend controls are outside these meters. Claude Code pushes a reading after a turn and can also report its own verdict for a window in the `usage_update` metadata key `_claude/rateLimit`. Each recognized field is validated individually. Unknown windows, overage verdicts and malformed values are ignored without affecting context usage.

For compatibility, App Server accepts the older Claude notification `_claude/accountLimits` and requests `_claude/accountLimits/read` only if Claude does not recognize the shared method. It also accepts legacy readings under the `usage_update` metadata key `_claude/accountLimits` and ignores the repeated context figures on those updates because they omit the turn's cost.

App Server owns Account Limits as in-memory state of the Agent, not of a Task or Native Session: every Task of that Agent observes the same value through the Agent collection, and a change publishes one Agent collection update rather than a Task delta. A window is `ok`, `warning`, or `reached`. Warning comes only from the Agent's verdict and stands until a later reading shows the window's usage dropped; a window reported at 100 percent is reached. Logout, Agent removal, and App Server restart clear the value, and nothing is shown until the Agent reports again or a refresh reads it. Limits reported on a Subagent's session are ignored because the Main Agent's session reports the same account.

Frontend draws Account Limits as two short meters on the right end of the Composer's top border, the same way the context meter rests on its right border: the 5-hour window first, then the weekly window, each starting full and draining as the limit is spent, and carrying a tick that marks how much of the window's time is left. Amounts read as what is left, not what is used. The meters stay neutral while a window keeps pace with its clock, so the context meter remains the only accent that describes this Task; a window that drains faster than its time runs out takes the warning colour, as does a window the Agent reports in warning, and a spent window takes the danger colour. The pace colour is presentation only and never changes a window's status. At rest the border carries the meters alone. Hover or keyboard focus raises a readout above each meter with its short name (`5h`, `week`) and the percentage left; and click opens a details panel above the Composer, clear of the meters, that gives each window, per-model weekly windows included, one line: its name, when it resets, and how much is left, over a bar carrying the same time tick. Opening the panel animates each bar draining from full to what is left unless reduced motion is requested. The context details and the limits panel never show together: opening one closes the other. At a narrow width there is no hover, so a meter keeps its name and percentage above the border only while its window needs attention: draining faster than its time, in warning, or spent. A window that is ok rests as its meter alone, and the panel still names every amount. The touch target extends above and below the border. Nothing is drawn while the Agent has reported no limits, and the meters never change the Composer controls or dimensions.

A turn is not the only source of a reading, because the account is also used outside OpenAIDE and a restart leaves App Server with none. Frontend calls `agent/refreshAccountLimits` for the Agent of the Task in view when the Task opens, when the page returns to view, and every five minutes while it stays visible. The request never waits for the Agent. App Server owns whether a read is due: it starts at most one background read per Agent, and none while a reading or an attempt is younger than two minutes, while the Agent needs setup or sign-in, or after the Agent answered that it does not know the request. The read may launch the Agent process; a reading that changes the value reaches every client through the Agent collection, and a failed or empty read leaves the shown value in place.

### Prompt completion

App Server preserves every ACP `session/prompt` response and `stopReason`. With the steering extension, the owning prompt response changes Task status from `working` to idle after admitted deliveries resolve; an explicit `promptRequired` continuation replaces that owner. With the prompt fallback, the first `end_turn` response from any prompt in the current prompt set changes Task status to idle. Neither path finalizes Chat messages, Tool state, or the Native Session update consumer. Other stop reasons retain their prompt-specific handling below; a fallback steering response with another stop reason does not settle the Task turn.

Before publishing that idle transition, App Server projects every session update already received ahead of the prompt response through the same ordered Task revision stream. Session updates received after the response remain valid and continue through the session-lifetime update consumer.

- `end_turn` adds no Chat item.
- `max_tokens`, `max_turn_requests`, and `refusal` add an appropriate Live Activity explanation.
- `cancelled` completes user-initiated cancellation without a duplicate result.
- transport or protocol failure adds a failure Live Activity.

### Background work after a prompt response

An Agent may answer `session/prompt` while a command it started in the background is still running, and later start a model cycle of its own to react to that command's result. App Server advertises `clientCapabilities._meta["async-tasks"]` to every Agent. An Agent that honors it reports each background command through `async_task_spawned` and `async_task_state_update` session updates on the Main Agent's session. A background command is a shell command, a workflow, or a Monitor that watches a command's output and wakes the Agent, whether the Main Agent or one of its Subagents left it running. A native Subagent that is running is background work too, because its result wakes the Main Agent the same way. The Agent reports whether it is working through the `_session/state_changed` notification, whose `state` is `idle` or a working state. After the prompt response, a working state is a cycle the Agent started itself; output alone is not, because an Agent may write lines of its own, such as the acknowledgement of a stopped command. These are adapter extensions, not ACP v1; an Agent that reports none of them keeps the prompt completion rules above unchanged.

When the owning prompt response is `end_turn` and background work remains, App Server keeps the Task turn open instead of publishing idle: the Task keeps the same active turn and shows as `background`. Background work remains while any reported background command is running or paused, while any native Subagent of the Task is running, while an Agent-started cycle is running, and for up to 10 seconds after a command completes or fails or a Subagent ends during the hold, which is the time the Agent has to start that cycle. A command that ends while a cycle is running gets those 10 seconds from the end of that cycle. A stopped command promises no follow-up. The turn settles as a normal `end_turn` when no background work remains.

`background` is a displayed status of the held turn, not a separate lifecycle state. It means the Agent is not working, something it started is still running, and nothing needs the user. A held turn is `background` from the prompt response until background work ends, except while an Agent-started cycle is running, when it is `working` again.

App Server publishes the running and paused background commands of the active turn with the Task snapshot, in start order, whenever the Agent's report changes: while the prompt is still in flight as well as during the hold. Each command carries its description, a type label when it is not a shell command, the time App Server first saw it, whether it is paused, and the Tool call that started it when the Agent names one. The list is empty during the 10-second follow-up time. A command leaves the list when it ends. The list survives a page reload; like the active turn, it does not survive an App Server restart.

When a command ends, App Server records its outcome (completed, failed, or stopped) on the Tool row that started it. The outcome is durable App Server state of that row and survives later Agent updates of the same Tool call. A command the Agent reports without a Tool call has no marked row.

Entering `background` sets `unread`, at the prompt response and again whenever an Agent-started cycle ends with background work remaining, because an answer is ready to read. It creates no Task Attention Event: the finished event belongs to the settlement of the turn, when no background work remains.

Frontend presents `background` as its own status. Task Navigation orders the Task with in-progress Tasks and marks it with a slow ring of grey dots instead of the in-progress spinner, plus the ordinary unread badge. The Task Page header says **Background**. The Composer keeps Stop, labeled **Stop N background commands** while commands are running.

Chat shows the command list as one quiet row whenever a command is alive, above the working indicator while the Agent is still answering. A single command is shown directly; several collapse to **N background commands running** and expand in place. An entry shows the description, the type label, the elapsed time, **Paused**, and **Stop**. A held turn with no live command shows **Subagent running** or **N subagents running** while Subagents are running, and **Background command finished** otherwise; the Agent navigator lists the Subagents themselves. The Tool row that started a command says **Running in background** while it is listed, then **Finished in background**, **Failed in background**, or **Stopped**.

Apart from its presentation, the held turn is the ordinary active turn. Send steers it, and a `promptRequired` continuation takes over completion ownership. Queued Messages wait for it and advance only on its settlement. Idle Native Session release stays suspended. `task/cancel` sends `session/cancel`, asks the Agent to stop every running background command through `_session/async_task/stop`, and ends the turn as a user Stop without waiting for another prompt response. App Server restart terminates it like any other active turn.

`task/stopBackgroundCommand` stops one listed command through `_session/async_task/stop` without touching the turn, also while the Agent is still answering. It needs no confirmation. App Server accepts the request once the command is listed and stoppable and reports the result through the list: the command leaves it when the Agent confirms, or stays with a failed-stop mark that Chat shows as **Couldn't stop** with a retry. Stopping the last command is not a user Stop: the held turn settles as a normal `end_turn`, raises the finished Task Attention Event, and advances Queued Messages.

Limits of the reported signals are accepted rather than hidden:

- A background command that never exits, such as a development server, keeps the Task `background` until Stop: it never raises the finished event, and its Queued Messages do not advance automatically.
- The Agent reports the end of its own cycle but not its start. A cycle that starts while the Task is idle, including one that follows a command which finished before the prompt response, is projected into Chat without changing Task status.
- If the Agent never reports the end of a cycle it started, the Task stays `working` until Stop or the next Send.
- The Agent may start no cycle after a command ends. The Task then stays `background` for the 10-second follow-up time before it becomes idle.
- A background command started by a Subagent is listed without the Tool call that started it, because that Tool row belongs to the Subagent's history. Its Tool row shows no background outcome.
- A Subagent counts as running from the Agent's live reports only. One that started before its Native Session was attached, or that never reports an end, is like an unreported command: it does not hold the turn, or it holds it until Stop.
- A command that ends while no prompt is running gets its Tool row outcome with the next prompt. Commands stopped by `task/cancel` may get none.
- Command progress and output are not shown.

### User cancellation and termination

`task/cancel` changes a working Task to `stopping`, publishes that status, and disables Send. App Server resolves every active transient Permission and Question through its normal cancellation path, sends ACP `session/cancel` through the Native Session service, and continues accepting late session updates. The primary prompt's `cancelled` response changes the Task to idle and persists exactly one `Task stopped` Live Activity. Running Tool activity becomes interrupted or cancelled, never successfully completed merely because Stop was requested.

ACP cancellation is a notification, so App Server gives the Agent ten seconds to settle the original prompt response. If it does not settle within that grace period, App Server removes and closes the untrustworthy live Native Session handle, preserves the Task's durable Native Session identity, interrupts unfinished activity, and ends the Task as an idle cancellation failure. Late prompt completion or session updates from the closed runtime generation cannot revive or mutate the ended turn. A later explicit Send reconnects to the same Native Session through `session/resume`, falling back to `session/load` when resume is unsupported; it never binds the Task to a replacement Native Session. A synchronous cancellation-send failure uses the same failed-cancellation termination path rather than leaving the Task in `stopping`.

User Stop, Native Session failure during `starting`, `working`, or `waiting`, and App Server restart during active work share one termination pipeline. It closes transient requests, persists cause-specific resolved request messages, marks unfinished Tool activity interrupted, ends active work, publishes idle state, and appends exactly one cause-specific Live Activity. Protocol behavior still differs by cause: user Stop sends `session/cancel` and normally waits for `cancelled`; Agent disconnection terminates immediately; restart records that OpenAIDE restarted.

Unexpected runtime and Agent errors use stable product language in Chat. Provider payloads, internal identifiers, and diagnostic error strings remain in App Server diagnostics and are never persisted into user-visible interruption messages.

Accepted prompts are never replayed automatically after termination. Their User messages remain durable. A later explicit Send may load or resume the same Native Session, but it never resends the failed prompt. Once a Task has a Native Session identity, that binding is immutable for the Task's lifetime. Recovery failure is visible and never falls back to `session/new` or another Native Session identity. Unexpected Native Session loss while idle only marks the opaque handle unavailable; the next explicit Send may recover it without alarming Chat activity.

### Idle Native Session release

App Server releases an inactive Native Session after 30 minutes without session activity when the Agent advertises ACP `sessionCapabilities.close`. Never-prompted, loaded and resumed sessions are eligible for idle release. If a newly created session has seen only failed prompts, the worker keeps it open because the Agent may have no durable copy. Explicit Prepared Task disposal and App Server shutdown still close it. Reopening a live Chat leaves its deadline unchanged. Activity is measured by the Native Session worker, not Task Page visibility or subscription count. Session setup, outbound session operations, and inbound `session/update` notifications restart the deadline. A prompt, Configuration Option mutation, permission, question, or other in-flight session operation suspends expiration until that operation settles.

Expiration sends `session/close`, ends the local worker, and releases its live resources without changing Task status, Chat, cached Configuration Options, or the durable Native Session id. The next Send or Configuration Option mutation restores the binding through `session/resume`, falling back to `session/load` when resume is unsupported, reapplies the Configuration Option values the Task last chose (ADR-0006), and reattaches the Task's permanent update sink. Recovery never replays an accepted prompt.

Agents that do not advertise `sessionCapabilities.close` are not idle-expired because ACP forbids Clients from sending `session/close`; those sessions retain process-lifetime cleanup. Ordinary navigation never closes a Native Session directly.

### Agent process idle retention

When starting, loading or resuming a Native Session times out, App Server cancels that request. A request timeout must preserve other live sessions on the shared Agent process, including idle conversations and background work. When the process is safe to stop, App Server may retire it so a retry can launch a fresh one.

App Server shares one process per Agent launch identity. The idle timeout starts at one minute from launch. Session work, including creation, loading, resuming and Agent session updates, starts or renews a thirty-minute idle period. Listing sessions, checking status and reading Account Limits leave both deadlines unchanged. In-flight requests, unanswered Agent questions and active background work protect the process from expiry. Request deadlines and cancellation remain independent of process retention.

Idle process termination releases its attachments and process resources as expected cleanup, without publishing an Agent failure, altering Task history, or losing a Composer draft. It applies even when an Agent does not support session close or retains an empty session only in memory. Existing confirmed-missing empty-session recovery handles preparation and initial Send; established sessions retain their history and identity recovery rules. Termination does not trigger a reconnect. The next session operation can launch a fresh process and restore the required session on demand.

## Task Attention And Shell Notifications

App Server owns one latest outstanding Task Attention Event for each Task. The event has a stable identity, reason, and occurrence time and is included in authoritative Task snapshots and ordered Task changes. It is distinct from generic Task status and `unread`: clients never infer notification-worthy work from a `waiting`, idle, failed, or unread transition alone.

App Server creates or selects the current event using these product reasons:

- `finished` when a primary prompt ends normally;
- `needsPermission` while at least one permission request needs a response;
- `needsAnswer` while at least one Agent Question needs a response;
- `stopped` when the Agent cannot continue because of a token or request limit, refusal, or another non-user stop reason;
- `failed` when active work ends through an unexpected runtime, protocol, connection, cancellation, restart, or recovery failure.

A user-initiated Stop creates no Task Attention Event. When several transient requests are pending, the current event represents the newest outstanding request; resolving it selects the next still-outstanding request without changing that request's stable event identity. Resolving the final request clears the waiting event immediately, even when another client responded. A later finish, stop, or failure creates a new event. Explicit Task-attention acknowledgement clears the current event and `unread`; passive rendering or background visibility does not acknowledge it.

For all reasons, only the client most recently used on this Computer may alert while that client is active. This covers every Task on the Computer, regardless of which client started it. Focusing OpenAIDE, pressing a key, clicking, tapping or scrolling in a focused window counts as activity. Heartbeats and background watches do not count. After two minutes without an activity report or when that client detaches, all clients are eligible for new events again. Each event keeps its original destination across switches, reconnects and the return of an earlier pending request. Every client still receives the Task state. Local focus, baseline, permission and receipt rules below still apply, so an event already in view may stay silent everywhere.

The Web App may present a Task Attention Event as an OS notification only while at least one Web App page remains open. Closed-app delivery, background App Server lifetime, Web Push, and installed-PWA delivery are outside this specification. All visible Tasks in the connected state root are in scope regardless of Project or which client started the turn.

Notification enablement is local to one browser profile and origin. General Settings exposes one Desktop notifications control for all reasons and requests browser permission only from that explicit user action. The control distinguishes off, enabled, browser- or OS-blocked, and unsupported states; it never presents a synchronized App Server preference as proof of local permission. Notification sound follows browser and OS defaults.

Tabs for the same browser profile coordinate attention and delivery. The Web App is unattended only when none of its tabs has focus. Notification eligibility is decided at the event occurrence time: an event that occurs while any tab is focused remains an in-product indicator and does not become eligible merely because the user leaves later. A reconnect may deliver a missed event only when notifications were already enabled at occurrence, the profile was unattended, the event remains current, and the profile has no delivery receipt for its stable identity. Initial startup never turns an existing unread backlog into OS notifications.

The browser profile presents at most one current OS notification per Task, replacing an older notification for that Task. It shows the Task title and the short product reason only; Chat, Agent response, Tool, permission, and question content remain private. Clicking anywhere on the notification focuses or opens OpenAIDE and routes directly to the Task. The notification closes when clicked, when that Task is actively acknowledged, when its waiting request is no longer current, or when a newer event replaces it. Merely focusing another OpenAIDE Task does not clear it.

The Desktop App presents a Task Attention Event as an operating-system notification while its window process runs, following [ADR 0027](adr/0027-task-attention-and-shell-local-notifications.md). It applies the Web App's opt-in control, local delivery receipts, startup baseline, one-notification-per-Task replacement, and private title and reason, with one difference: an event is suppressed only when its own Task was shown in the focused window when the event arrived, so another focused Task does not suppress it. Notifications are on by default because Desktop permission needs no user gesture; turning them off is remembered locally, and events from before they first turned on stay silent. Clicking the notification restores and focuses the existing main window and routes it to the Task. Where the operating system cannot withdraw a shown notification, it stays until dismissed; a click on such a stale notification still routes to its Task.

The Android App presents Task Attention Events as Android notifications from its background service, because its WebView has no notification API and pauses while hidden. The Web App control is therefore not offered there; Android's notification permission and the app's background mode are the local enablement. The service applies the same rules to the task lists it already reads from the local App Server: its first list is a silent baseline, each event notifies once, only events that occurred after the app left the screen notify, and each Task has at most one notification, withdrawn when its event is no longer current. Tapping the notification opens OpenAIDE on the Task. Delivery lasts only while the background service runs.

For a paired or SSH Computer the Android service watches `taskAttention/wait` ([ADR 0027](adr/0027-task-attention-and-shell-local-notifications.md)).

The VS Code Extension may present a Task Attention Event through VS Code's workbench Notification Center while its extension host is active. An event is eligible when its Task was not the active Task editor at the event occurrence time, including while another Task, source file, or workbench surface was active. Losing VS Code window focus does not make the active Task eligible. Its first Task-navigation snapshot establishes a baseline and never turns existing attention into a notification backlog. Extension-global delivery receipts suppress replay across restart, and VS Code's own per-extension notification filter and Do Not Disturb controls provide local enablement. The notification contains only the short product reason and a single-line, compact form of the Task title; selecting its **Open Task** action routes to the Task without changing its complete title. VS Code extension notifications stay inside the VS Code workbench.

App Server owns Task Attention meaning, identity, persistence, ordering, and clearing through product mutations. The Web App shell owns local opt-in, browser permission, focus observation, cross-tab coordination, delivery receipts, OS notification presentation, replacement, closing, and Task routing. The Desktop shell owns the same through the native notification plugin and its main window. The Android App's background service owns its baseline, receipts, presentation, withdrawal, and Task routing. The VS Code shell owns focused-Task observation, extension-global delivery receipts, workbench notification presentation, and Task routing. Shared Frontend may carry the authoritative event to a shell through a narrow presentation seam, but it does not infer attention policy or call notification APIs directly. The existing client-scoped `shell/showNotification` request remains available for explicit App Server-to-shell messages and is not the Task Attention lifecycle.

### ACP update scope

- OpenAIDE uses Session Config Options as its single product model. Dedicated Session Modes are ignored with diagnostics rather than synchronized into a second Mode model.
- ACP `usage_update` is ignored with diagnostics until context-window and Agent-reported cost presentation are specified.

## Native Session Synchronization

Opening an existing Task marks cached Native Session controls as recovering and returns only an acknowledgement; stored Task and Chat state reach Frontend through the Task subscription ([ADR-0074](adr/0074-task-open-is-an-acknowledgement.md)). A Task without a deferred reload requirement recovers its known binding directly through `session/resume`; `session/list` never gates this resume. When resume is unsupported, recovery may use `session/load` as the one restore operation for that attachment. Send never initiates catalog or Native Session synchronization.

App Server persists a deferred reload requirement only when a complete Native Session Catalog observation carries valid, comparable activity that is newer, by the accepted tolerance, than both the Task's local replayed Chat activity and App Server's last own operation on that session: opening it, changing a Configuration Option, or closing it, including the idle close. Agent activity within the tolerance of either is that Agent's bookkeeping for App Server's own work; it creates no requirement and does not reorder Task Navigation. The timestamp is a possible-external-change hint, not proof of new Chat. Listing omission, failure, invalid activity, or equal-or-older activity changes nothing. A later observation may advance the requirement monotonically, but it never closes, resumes, or loads an already live attachment.

While the Task remains open, Frontend presents a persistent inline notice directly above Composer: **This Task may have changed elsewhere.** It explains **Reload to refresh Chat and Agent options.** and offers **Reload**. Composer and Configuration Options remain usable until the user selects that action. The click is explicit approval for a whole-session replacement; no confirmation dialog is required. The user action shares one per-Task lifecycle gate with prompts, steering, Configuration Option mutations, commands, cancellation, Archive, and other session operations. If another operation owns that gate first, Reload does not touch the attachment.

Reload marks controls recovering, detaches the current attachment, sends ACP `session/close` when supported, and creates one replacement attachment through `session/load`. The Agent-returned Chat replay, Configuration Options, commands, title, capabilities, and other session metadata are authoritative and become visible in one Task update. While load runs, Frontend keeps stored Chat visible, hides unconfirmed option controls, locks session controls, and shows **Reloading session**. A successful load clears only the deferred requirement captured when it began and briefly shows `History updated`. A failed load preserves stored Chat and the requirement, marks controls stale when needed, and leaves an explicit retry available.

A Chat written by a newer App Server, which this one cannot read, is set aside and replaced by an empty Chat with a deferred reload requirement ([ADR-0078](adr/0078-older-app-servers-rebuild-a-newer-chat-from-its-native-session.md)).

On a later Task open with a deferred reload requirement, App Server uses `session/load` before exposing editable controls. That recovery attempt does not resume first, so it still performs exactly one restore operation. A failed or unsupported load preserves the requirement and never silently falls through to a misleading resume.

After a successful replay replacement, App Server checks measured Chat and Tool-artifact reclaim just as it does after a completed turn. Periodic storage maintenance provides the same check for idle Tasks this App Server process has loaded, so repeated passive Native Session refreshes cannot leave lifetime-sized replacement journals. It skips a Task the process has not loaded, which gained no reclaimable bytes, so startup migrates no stored Chat ([ADR-0078](adr/0078-older-app-servers-rebuild-a-newer-chat-from-its-native-session.md)).

## Task Titles

A Task stores automatic title state plus an optional User override. New Tasks have no stored title; Frontend renders `New task` as fallback. First Send stores a normalized 60-character prefix of the first User message as a provisional Prompt title. Agent metadata may replace or clear that automatic title, and Native Session adoption stores its supplied title as Agent-owned.

An Open Task may be renamed through `task/setTitle`. A User title is whitespace-normalized, non-empty, and at most 200 characters. It becomes the visible title without discarding the automatic title. Agent title updates continue to advance the hidden automatic value while the override is visible. Resetting through the same method selects automatic ownership and immediately reveals the latest automatic title, or the normal untitled fallback if the Agent cleared it. Rename and reset update Task metadata but do not count as Task activity or reorder the Task list. Archived Tasks are immutable and reject either mutation.

Task title mutation is an OpenAIDE product capability, not an ACP Session operation. OpenAIDE does not send a rename request to the Agent; Agent-originated title updates continue to arrive through the existing ACP Session metadata flow.

## Query And Authorization

- Task lists, Task Navigation, Archive, search, ordinary support-facing Task counts, and cross-client subscriptions exclude New Tasks.
- Only the leasing client may receive or subscribe to its acquired Prepared Task. Free Prepared Tasks and the internal pool inventory are never exposed through client snapshots.
- Non-lessee open, Send, configure, reveal, release, and subscribe intents return one stable authorization or not-found error without revealing existence.
- Explicitly internal cleanup and support diagnostics may inspect New Tasks.
- After promotion, normal visible-Task authorization and subscription rules apply.

## Composer History

Composer History recalls previously accepted User message text without mutating Chat. In an existing Task, its scope is that Task. In New Task, its scope is the selected Project and includes entries originating from Open and Archived Tasks. A scope returns its 50 most recently accepted unique text values, newest first, with a stable identity and deterministic acceptance order.

App Server owns a durable bounded Composer History projection because Native Session history replacement cannot preserve trustworthy OpenAIDE-send provenance or original cross-Task message timestamps. The projection records text only after ordinary or queued-message Send durably accepts a User message, together with the originating Task, Project, stable entry identity, and acceptance order. Initial prompts, follow-ups, steering messages, and automatically or manually delivered Queued Messages qualify at delivery acceptance. Failed or uncertain Sends, unsent drafts, not-yet-delivered or removed Queued Messages, and attachment-only messages do not. Text sent with attachments contributes only its text. Native Session user messages loaded from another client do not enter Composer History.

Duplicate detection compares the exact text after normal Send normalization. Accepting the same text again moves that value to the newest position rather than creating another recall entry; case and meaningful whitespace differences remain distinct. Archive does not remove entries. Explicit Task deletion and authoritative missing-session cleanup remove that Task's Composer History contribution; identical text independently contributed by another Task remains eligible. The projection retains enough bounded entries to return 50 unique values for either supported scope.

Frontend prefetches Composer History whenever the Composer's Task or New Task Project scope changes and refreshes it after a successful local Send. A failed prefetch leaves ordinary editor behavior and Send availability unchanged, records diagnostics, and retries on a later scope change or reconnect. Empty and unavailable history add no persistent Composer UI.

Unmodified Up enters history from an ordinary draft only when no slash-command or file-mention picker owns the key, IME composition is inactive, the selection is collapsed, and the caret is on the first visual line. Once an unchanged recalled entry is visible, Up and Down move through history whenever its caret is at the exact text end, even when the entry is multiline. Moving the caret away from the end restores ordinary caret movement; returning it to the end resumes history navigation. Modified keys and non-collapsed selections retain ordinary editor behavior. Wrapped text and explicit newlines both count when determining the initial entry boundary.

Entering history saves the exact unsent text and caret. Recalled text is an editable copy and places the caret at its end. Current unsent Images and File Attachments remain unchanged; Composer History never restores attachments from the recalled message. Down past the newest entry restores the saved text and caret. Editing recalled text exits history mode and makes the edited value the saved draft; the next eligible Up starts again from the newest entry. Sending recalled or edited text uses the ordinary Send path and creates one new User message.

Changing Task or New Task Project resets the active browsing cursor and installs the correct prefetched scope without transferring browsing state between Composers. Frontend owns only the ephemeral browsing cursor, saved draft text and caret, visual-line detection, and key handling. It does not derive or persist another history from rendered Chat.

## Reset Task History

Troubleshooting Settings exposes **Reset task history** as a destructive recovery action,
not as repair and not as a generic data reset. Its confirmation states that the
operation is irreversible and deletes all OpenAIDE Tasks, Chat, Tool artifacts,
Composer History, and local Native Session bindings. It also states that
Projects, project files, Managed and External Worktrees, Agents, MCP Servers,
Skills, preferences, credentials, and Agent-owned Native Sessions are preserved.
The action never calls an Agent session-deletion method; preserved Native
Sessions may later reappear through Native Session Discovery.

App Server owns the reset for the selected state root. After confirmation it
cancels running and waiting Task activity, settles runtime and durability
barriers, permanently removes the scoped local history, and only then publishes
empty authoritative Task and Composer History state to every connected client.
Frontend leaves deleted Task surfaces after that publication. Failure is visible
and never presents a partial reset as success.

The reset path does not hydrate or deserialize individual Tasks, so an unreadable
Task payload cannot prevent the recovery action that removes it.

## Images, File Attachments, And Workspace File Mentions

An unsent Image is part of the Composer draft. Paste, drag/drop, the image picker, and Take photo are only input methods for the same Image content kind. How it reaches the App Server depends on the App Shell ([ADR-0080](adr/0080-composer-images-upload-before-send.md)).

- Web, Desktop, and Android upload each Image when it is attached, through the same upload route, progress, cancellation, Retry, and concurrency as general files, marked as an Image. App Server reads the media type from the bytes, accepts PNG, JPEG, GIF, and WebP, and returns a client-and-Task-scoped pre-Send handle. Frontend shows the thumbnail through an object URL for the picked file, not a base64 copy. Send waits for every upload and carries the Image handles beside file handles. No size limit applies to an uploaded Image.
- VS Code keeps Images in the Frontend draft and encodes them inline in `task/send`, because its webview cannot reach the upload route. Inline Images keep the 5 MiB per-Image and 8 MiB per-message limits. Send first uses the normal reliable-session request. If an intermediary rejects that request with HTTP 413 or an HTML HTTP 403, the transport retries the exact same sequenced request as base64-encoded chunks whose decoded payloads are no larger than 512 KiB. App Server reassembles that reliable-session frame in bounded, expiring memory and then performs the normal atomic Send.
- An uploaded Image follows the general-file handle rules below: it counts toward the 20-attachment limit, removal releases its handle, and an App Server restart, Prepared Task change, or expired handle leaves a visible row that must be attached again.
- App Server validates supported media types, encoding, inline limits, message shape, and Agent Image capability in the Send acceptance transaction.
- If the selected Agent lacks Image capability, Frontend retains the Images and blocks Send with an actionable explanation. App Server repeats the capability validation authoritatively.
- Failed validation or unknown transport outcome leaves the local draft intact. Durable acceptance stores each Image once as a Task file referenced by the User message; later ACP delivery failure is Task failure and does not restore or consume a second copy of the draft.

The add-context menu also offers **Attach files**. At most 20 general files may be linked to one draft; OpenAIDE imposes no file-size limit.

- The Web App first streams each selected general file through one authenticated same-origin request directly into a private Task directory under the App Server's `openaide/uploads` OS temp area. The file uses a safe version of the original basename so Agent-facing file references remain recognizable; an atomic numeric suffix before the extension resolves a same-name collision. If that request receives HTTP 413, receives an HTML HTTP 403 from a request-size gateway, or fails at the transport boundary, the Web App automatically restarts that file from byte zero through an authenticated upload session using sequential binary chunks no larger than 512 KiB. App Server scopes the session to the initialized client, requires exact offsets and stable Task/file metadata, and creates a sendable attachment handle only after the declared byte count is complete. It runs at most two general-file uploads concurrently, renders per-file progress and cancellation, and blocks Send until every selected upload settles. A failed upload remains visible with a concise inline error, can be dismissed, and can be retried without reselecting while the browser still retains the selected file; after chunk fallback has begun, Retry starts directly in chunk mode. Known partial/failed files and chunk sessions are deleted or expired best-effort. Completed files remain under OS temp lifetime management. A sent-file click streams the still-available file back through an authenticated Task-and-message-scoped download route.
- Desktop uploads the same way, because its App Server may run in WSL or on a paired computer that cannot open paths on this one. It sends each request directly to the App Server endpoint in use with that endpoint's bearer token; a paired computer's gateway forwards the requests unchanged.
- VS Code uses a shell-owned picker. The trusted host gives the App Server exact selected paths; App Server grants access only to those files and references the originals without copying, including files outside the Task Workspace. A sent-file click asks the App Server to resolve that durable message attachment, then the trusted shell reveals it in VS Code Explorer or the operating-system file manager. Raw paths remain App Server and trusted-shell state; they are absent from Frontend state, protocol snapshots, diagnostics, and exports.
- Sent and Agent-returned Images in Chat are references. Frontend loads each one when shown, reserves its footprint while loading, caches it in memory, and offers Retry when it is unavailable ([ADR-0075](adr/0075-chat-images-are-references.md)).
- Composer Images and general files render in one ordered wrapping attachment list. Images retain preview behavior; file actions follow the current App Shell as described above.
- The user may reorder unsent attachments while the draft is editable. A tile supports pointer dragging across its surface, touch dragging uses the visible grip so tile swipes retain native list scrolling, and the focused grip moves its tile one position with the arrow keys. The list previews the new order during the drag, and a cancelled drag restores the previous order. Row order is Frontend-owned draft presentation: Send delivers Images and general files in row order within each kind. In-progress uploads stay behind the settled rows until they complete.
- Removing a draft attachment releases its opaque handle. Completed Web temp files remain OS-owned; cancellation or a failed upload removes a known partial file best-effort. Uploads are not resumable.
- Files may be dropped anywhere on the Task or New Task surface, not only on the Composer; the Composer highlights while a file drag is over that surface. Dropped Images remain Image content and upload as Images where the App Shell uploads files. Other dropped files follow the same general-file upload/native-reference path.
- On Send, App Server keeps handles reserved while validating and committing. Rejection releases the reservation so the user may retry; durable acceptance consumes the handles exactly once.
- On Queue acceptance, App Server promotes current attachment resources into durable queue ownership in the same atomic mutation. Edit in Composer performs the reverse transfer while atomically removing the item. Images and embedded snapshots are captured; live file references retain their resolver semantics and are revalidated before delivery or extraction.
- Removing or replacing a Queued Message releases only the managed attachment data no longer owned by another durable message. A missing, stale, or newly unauthorized live file reference pauses before User-message acceptance with the original item intact.

Workspace files are not attachments. Typing `@` at the start of the prompt or after whitespace opens completion for the current Task Workspace. The App Server searches a bounded, watched index of tracked and non-ignored untracked files using effective Git ignore rules. Selecting a result inserts ordinary text as `@relative/path`, or `@"relative/path with spaces"` when quoting is required. The text remains with the Frontend draft across Agent, Project, and prepared-Task changes.

The composer and persisted User messages style this syntax without adding click behavior or claiming the path still exists. `task/send` and ACP `session/prompt` receive unchanged mention text: a mention creates no attachment handle, structured mention, ACP `resource_link`, or embedded `resource`. Workspace-file selection through `@` remains distinct from **Attach files**.

## Options And Slash Commands

Agent-provided catalogs are authoritative Task projections. Frontend holds only the live session catalog for rendering and sends dedicated option-change intents; `task/send` contains neither catalogs nor selected option values. Catalog publication follows [ADR-0023](adr/0023-task-state-publication-and-replica-recovery.md).

Option catalogs are process-local and excluded from durable Task storage; legacy stored option catalogs are discarded on hydration. Remembered Agent preferences contain only the last confirmed option values. They are inputs
for newly created Native Sessions, never a cached catalog or a display fallback. Restoring an
existing session preserves its own Agent-confirmed settings. A replacement for a confirmed-missing
empty session is a newly created session and receives preferences.

New Task keeps drafting available while connecting and shows `Connecting to <Agent>…` in the
option row until the current session supplies its catalog. On recovery, old controls disappear
until fresh session data arrives. App Server publishes the fresh catalog before applying saved
preferences. It skips matching values without an Agent mutation and serializes only differing,
supported values against each latest complete catalog. While applying, the current confirmed
value remains visible alongside the explicitly pending target (`Medium → High`), every option
selector and Send stays locked, and the row says `Applying your preferences…`. If all values
already match, the applying stage is skipped.

Unsupported saved options or values are skipped silently; session preparation continues using the current settings.
A genuine application failure preserves the live confirmed catalog, blocks Send, and offers
`Retry` or `Use current settings`. These are explicit App Server intents scoped to the client's
leased Prepared Task; Retry applies only remaining differences, while Use current settings accepts
the confirmed values without rewriting global preferences. Both actions publish authoritative
state. No preference application state is restored as a live catalog after restart.

Option changes follow one ordering model:

1. Frontend marks the changed control pending without publishing the requested value as authoritative.
2. App Server serializes user option requests for one Native Session.
3. Agent responses and independent Agent notifications enter one monotonically ordered Task revision stream.
4. Frontend applies the newest complete catalog and ignores stale response state.
5. A user request superseded by newer Agent state resolves to the newest catalog without a race-only user error.
6. Visible errors are reserved for genuine transport, setup, authorization, unsupported-operation, or Agent failures.

While an option mutation is pending, Frontend renders the confirmed value and the explicitly pending requested value in that control with a busy indicator and locks every configuration selector. The existing Task's Agent remains locked, while drafting and Image actions remain usable. If the mutation is still pending after five seconds, Frontend adds the quiet status text `Agent is still updating options…` without replacing the Composer or reporting an error.

Frontend preserves the Agent catalog order in the Composer. It renders the largest leading set of Configuration Options that fits the measured control row and moves only the trailing suffix into a `More · N` menu. When no option fits, the menu's trigger names the values in use instead of counting them: the selected model, then the reasoning level when the Agent exposes one, as in `GPT-5.6 · High`. A catalog without a model option keeps the count, `Options · N`. The trigger reads confirmed values only. Task Workspace is selected in the start-context row with Project and Agent; the old user-selected Isolation control is removed. At phone width (760 px or narrower), every Agent option sits behind one chip that opens a sheet; wider App Shells keep moving options into the menu step by step. Clicking a grouped row opens its value selector in place, while hover only supplies visual affordance. Direct and grouped selectors send the same option-change intent, and a control disappears whenever the next authoritative Agent catalog no longer exposes it.

App Server allows up to 60 seconds for the Agent to answer the option request. A failed or timed-out mutation clears pending state, restoring the last Agent-confirmed catalog, and Frontend presents the mutation error. That error clears after ten seconds or earlier when a later complete Agent catalog changes. A late catalog that confirms the requested value renders normally through the same authoritative catalog path.

Slash-command catalogs use the same snapshot and event ordering. Slash commands and `@file` completion provide Composer assistance and add no structured state to `task/send` or Chat.

## Conformance Invariants

An implementation conforms to this specification only when all of these are true:

1. One stable client leases at most one Prepared Task, one Prepared Task is leased to at most one client, and only a ready matching free entry is reused.
2. First-Send message acceptance, lease consumption, and Prepared-Task promotion are one durable atomic mutation.
3. Each Send mutation is issued once and is never automatically replayed.
4. One Native Session update consumer survives prompt completion and accepts later updates until session close or replacement.
5. One durable transaction that changes `TaskSnapshot` produces one Task change carrying its field and Chat changes together; Tool-detail-only terminal appends advance only the Tool-detail content without invalidating the Task copy. Every message reaches a client in the order App Server published it, and a subscription that offers a known Chat or Tool-detail version receives that content as current, as the later changes, or in full.
6. One logical App Server session owns connection recovery, retries only replayable reads, and installs the replacement initialization result, including the global state, plus exactly one baseline for each open Navigation view and entity subscription before product requests and Send are enabled.
7. Durable Chat, transient requests, Tool details, and Frontend-only presentation each have one explicit owner and do not masquerade as one another.
8. Every notification-worthy Task transition creates one explicit Task Attention Event; no client infers it from status or `unread`.
9. A browser profile emits at most one OS notification for one eligible Task Attention Event and never emits an old unread backlog on startup.
10. A VS Code extension host emits at most one workbench notification for one eligible Task Attention Event and never emits an old attention backlog on startup.
11. App Server owns Task Attention state while each App Shell owns its local attention and notification capabilities.
12. Unsent Composer text, Images, and safe attachment labels/handles have one Frontend owner and remain unchanged by Project, Agent, Task Workspace, navigation, reconnect, or Prepared-Task lease changes while the page remains alive; raw attachment paths remain trusted-shell/App Server-only and never enter Frontend state or snapshots.
13. Product-client inactivity expires client-scoped state after reconnect grace, and expiry of the last client eligible to keep the App Server alive begins graceful shutdown. An eligible reconnect during draining aborts shutdown, while a changed process endpoint recovers through the same logical-session baseline barrier without mutation replay.
14. Task Message Queue mutations and automatic delivery share one durable per-Task ordering; one Queued Message can never be both pending and accepted Chat, and an accepted or uncertain ACP prompt is never requeued or replayed.
15. Normal `end_turn`, a due scheduled head on an idle Task, or explicit Resume Queue can advance an unpaused queue; automatic delivery never precedes the head's scheduled time. Every other terminal outcome and every App Server restart preserves pending items behind an idle Queue Pause until explicit Send or Resume Queue clears it.
