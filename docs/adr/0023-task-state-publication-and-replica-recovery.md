# Task State Publication and Replica Recovery

Status: accepted; scope-local publication, cursor-gap recovery, and Native Session Catalog depth are superseded in part by [ADR-0086](0086-state-sync-global-state-navigation-views-and-entity-subscriptions.md)

This ADR defines the ordered publication, history-synchronization, and connection-recovery architecture that supports the accepted [Task Lifecycle and Chat Specification](../task-chat-flow.md).

## Scope-Local Publication

_Superseded in part by [ADR-0086](0086-state-sync-global-state-navigation-views-and-entity-subscriptions.md): messages reach the wire in publish order, so scopes have no revisions or gap recovery; a Task resumes from a content version; Navigation is a server-computed view and Task transactions no longer patch its rows. Complete history replacement and per-client Tool-detail subscriptions stand._

- `state/subscribe` returns one complete authoritative baseline and its scope-local revision. Baselines are used for initial subscription, stream replacement, revision-gap recovery, and explicit complete history replacement. A Task subscription that offers a known revision may instead be told its copy is current or receive only the missed changes, as amended by [ADR-0073](0073-task-subscription-resumes-from-a-known-revision.md).
- Each subscribed scope has an independent ordered stream. A Task scope does not advance through unrelated Project, Agent, Navigation, or other Task events.
- Each durable transaction that changes `TaskSnapshot` increments one Task revision and publishes exactly one `taskChanged` event. Tool-detail-only terminal appends advance only their independently ordered Tool-detail scope, as clarified by ADR-0028.
- Focused Task changes include appended or upserted Chat items, text appended to a stable message id, status, lifecycle, title or summary, complete configuration and command catalogs, Send capability, history state, and other accepted Task fields.
- A missing next Task revision invalidates that subscription replica. Frontend obtains one fresh baseline instead of reconstructing or retrying individual events.
- Transient Permission and Question delivery remains outside durable Task revisions until resolution changes a Tool permission outcome or persists a Question Chat item.
- Per-client Tool-detail subscriptions remain separate from shared Task state.
- Complete history replacement is an explicit atomic baseline replacement, not a sequence of synthetic Chat deltas.
- Navigation receives a focused summary change only when a transaction changes Navigation-visible Task state.

## Configuration And Command Catalogs

ACP `config_option_update` and `available_commands_update` each contain a complete current catalog. The Native Session update consumer replaces the corresponding Task catalog and publishes one `taskChanged` event whose focused change is respectively `configOptionsUpdated` or `availableCommandsUpdated`. Frontend replaces its cached catalog and rerenders Composer controls. Catalog changes do not create Chat rows or publish unrelated Project, Agent, Navigation, or complete Task state.

User option changes are serialized per Task. The complete catalog returned by `session/set_config_option`, or a later complete Agent update, is authoritative. An Agent and user race reconciles to the newest catalog without presenting a race-only failure as user error.

Command normalization preserves all supported command-input information rather than reducing commands to only name, description, and an unstructured hint.

## Native Session Catalog

_Superseded in part by [ADR-0086](0086-state-sync-global-state-navigation-views-and-entity-subscriptions.md): discovery depth is a count target derived from the current Navigation views, `taskNavigation/loadMore` and depth high-water marks are removed, and the trusted-descending cutoff below, which was never implemented, no longer applies. Catalog pages hand Navigation the sessions they found._

`NativeSessionCatalog` is the only owner of ACP `session/list`. It durably stores successful observations by Agent identity and Native Session identity, with Project and canonical Task Workspace context. The Task Navigation snapshot merges those observations with durable Tasks into one activity-sorted list and excludes sessions already bound to a Task.

The catalog also accepts normalized `session_info_update` metadata from live Task runtimes. Activity advances monotonically, and a later listing page may replace cached title or activity only when it carries newer activity evidence; a lagging `session/list` response cannot roll a live observation backward. Task title provenance remains independently authoritative for the owned Task.

Discovery covers every enabled Agent across each visible Project root and available worktree. Independent Agent/workspace requests run in parallel with a global bound of 20. Successful pages persist and publish independently; omitted rows and failed requests never delete cached observations. A page containing no new identity in its live cursor generation stops that generation. App Server owns all cursors and process-local Project depth high-water marks.

Bounded discovery validates each raw Agent page before normalization. Descending, timestamped pages remain trusted and may stop when their oldest activity cannot beat the requested Project cutoff. Missing or invalid activity, ascending rows, or a later page crossing the prior page frontier makes that listing generation untrusted; equal timestamps and duplicate identities do not. Every generation still stops at its requested depth, cursor exhaustion, or a page with no new identity.

It refreshes active catalogs:

- once when Task Navigation gains a subscriber and once every five minutes while subscribers remain;
- on explicit user Refresh.

`taskNavigation/loadMore` raises a Project's process-local depth target without exposing Agent cursors to Frontend. Concurrent requests coalesce with one trailing generation. Disabling or removing an Agent hides both its durable Tasks and unadopted sessions without deleting retained data.

Each result reconciles Agent title metadata and advances a bound Task's activity only when the Agent timestamp is newer and is not explained by App Server's own activity as defined below. After committing the complete listing observation, App Server may record a durable deferred reload requirement for a bound Task. Catalog discovery never replaces an active Task attachment.

## Native Session Synchronization

Opening an existing Task is acknowledged without its state, which the Task subscription supplies ([ADR-0074](0074-task-open-is-an-acknowledgement.md)), and recovers a known binding without first listing it. With no deferred reload requirement, recovery resumes that binding directly and attaches the update consumer; a resume result may replace current catalogs but leaves stored Chat unchanged. If resume is unsupported, recovery uses load as the only restore operation for that attachment. Catalog demand remains asynchronous observation and cannot block controls.

App Server compares a listed Agent timestamp with its own activity baseline for the bound session: the later of `localHistoryUpdatedAt` and the last own session operation. An own session operation is a lifecycle request App Server itself issued on that session: opening it through `session/new`, `session/load`, or `session/resume`, a completed `session/set_config_option`, and `session/close`, including the autonomous idle close. Agents rewrite session bookkeeping for these requests and advance the listed timestamp without changing history, so App Server persists the operation time with the Task; a close is recorded both before the request and after it completes, so a catalog page cannot observe the Agent's write first.

When a complete catalog observation carries an Agent timestamp that is present, comparable, and more than five seconds newer than that baseline, App Server records a deferred reload requirement. The fixed tolerance absorbs normal delay between an App Server write and the Agent persisting its session timestamp. Missing, invalid, equal, older, or no-more-than-five-seconds-newer timestamps create no requirement and do not advance Task activity. Attachment state does not enter the comparison: a session that another client changes while App Server holds it is still detected. Each recorded requirement logs the gap to both baseline components. The requirement survives App Server restart and advances monotonically with newer comparable observations.

The requirement is a possible-external-change indicator, not a proof of changed Chat. Catalog discovery never runs `session/load`, closes an attachment, or locks an editable Task. It publishes `historySync: reloadAvailable` so Frontend can present an inline Reload action while leaving Composer and Configuration Options usable.

An explicit `task/reloadNativeSession` mutation is the only way to load an already-resumed attachment. It acquires the Task lifecycle gate, publishes `historySync: syncing`, detaches and closes the attachment when supported, then loads once. A successful load atomically replaces Chat and Agent-owned metadata, clears only the captured-or-older requirement, publishes `updated`, and attaches the replacement consumer. A failure keeps stored Chat and the requirement, returns to `reloadAvailable`, and leaves explicit retry available. Delayed work from an older attachment cannot mutate a newer attachment.

If a Task is opened while it has a deferred requirement, App Server loads before exposing editable controls. It never resumes before that load, so every attachment recovery selects exactly one restore operation. Failed or unsupported load preserves the requirement and never falls through to resume. Send never checks or initiates synchronization. Live updates for App Server-owned Native Sessions continue through their Native Session update consumers.

## Connection Authority

_Superseded in part by [ADR-0086](0086-state-sync-global-state-navigation-views-and-entity-subscriptions.md): `AppServerSession` keeps no cursors and does no cursor-gap recovery; a lost session re-initializes and re-subscribes. The single recovery barrier stands._

The resumable RPC session defined by [ADR 0026](0026-resumable-http-rpc-session.md) is connection authority. Frontend uses one logical `AppServerSession`; that module owns initialization, active scope replicas, cursor-gap recovery, subscription retry, and one request-readiness state across replaceable physical transports. Product consumers only map authoritative snapshots and events into render state. A completed empty poll and a retried upload are healthy transport behavior and do not invalidate Frontend state or show an App Server reconnect warning.

Temporary network failure is recovered inside the transport using sequence acknowledgement, replay, and duplicate suppression. Product mutations are never redispatched merely because an HTTP acknowledgement was lost. A lost session or changed App Server generation invalidates the replica and enters `resynchronizing`; non-idempotent requests with unknown outcomes are not replayed into the replacement process.

Product-client expiry cleans up client-scoped product state and, after reconnect grace, last-client expiry lets the on-demand App Server shut down. Authenticated transport activity such as reliable receive polls renews liveness, so UI inactivity without transport loss is not an expiry signal. App Shells supervise endpoint health independently and supply a replacement endpoint to the existing logical `AppServerSession` after bounded probe failure.

After transport-generation replacement, `AppServerSession` installs the replacement initialization result and exactly one authoritative baseline for every active scope behind a single recovery barrier. Product requests wait behind that barrier and the session becomes `ready` only after all current replicas are installed. A terminal replacement failure settles the barrier as `unavailable` rather than leaving requests pending. Late messages or baselines from an obsolete generation cannot clear recovery state.

While the same Frontend process remains alive, local Composer state survives disconnect and resynchronization. The new baseline determines whether a New Task became visible with the accepted message or remains private and unsent. If product-client liveness expired, the former Prepared-Task lease is no longer trusted: Frontend forgets that lease, ignores its late scope baseline, and explicitly reacquires for the preserved Composer context after recovery becomes ready. App Server-provided attachment handles are invalidated because they belonged to the expired client session. Full Frontend reload never replays pending mutations; accepted work comes from App Server state, while unaccepted memory-only drafts may be lost as an explicit product trade-off.
