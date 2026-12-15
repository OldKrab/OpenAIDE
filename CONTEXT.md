# OpenAIDE

OpenAIDE is an agent workbench for managing tasks, chat, permissions, settings, and runtime integrations across app shells. This context records project language only, not implementation decisions.

## Language

**OpenAIDE**:
The canonical product identity.
_Avoid_: Alternate product names

**Task**:
A visible unit of agent work in OpenAIDE's task list that has status, Project Context, Agent selection, and one Agent-owned Native Session binding. The binding is immutable after Agent history begins; if an empty New Task session is confirmed missing during preparation or its accepted first prompt, App Server may silently replace that binding before Agent history exists. A Task becomes visible through a durably accepted user message or successful Native Session adoption.
_Avoid_: Chat, conversation

**Durable Task Metadata**:
The Task facts that remain authoritative independently of Chat, including title, Archive state, Project Context, Agent and Native Session binding, and explicit user preferences.
_Avoid_: Live Agent catalogs, transient turn state, treating all Task presentation state as durable metadata

**Transient Task Runtime State**:
Process-owned Task state that is valid only while its App Server and Native Session are live, including Agent command and Configuration Option catalogs, pending requests, and active runtime controls.
_Avoid_: Restoring transient controls as durable Task truth after restart

**Task Activity Time**:
The latest known work or conversation activity for a Task, advanced monotonically by OpenAIDE activity or a newer timestamp from its bound Native Session.
_Avoid_: Task record update time, moving activity backward, treating Pin or Unpin as activity

**Unknown Activity**:
A Navigation Entry whose source provides no valid activity timestamp. Unknown Activity sorts after every entry with known activity and uses Agent Identity plus Native Session identity as a stable tie-breaker. Discovery time is not activity.
_Avoid_: treating first observation or refresh time as user activity

**New Task**:
The pre-history work surface where a user selects Task context, configures an Agent, and composes the first message. It is backed by an exclusively leased Prepared Task but is not visible in Task Navigation, Task lists, or Archive.
_Avoid_: Draft Task, slot, visible empty Task

**Prepared Task**:
A durable zero-message New Task with its own Agent-owned Native Session. It may be free for reuse or exclusively leased to one client and becomes a visible Task when its first user message is durably accepted.
_Avoid_: Bare Native Session, temporary Frontend-only task

**Prepared-Task Lease**:
Exclusive use of one Prepared Task by one client while that client's New Task composer uses its context and Native Session.
_Avoid_: Shared session, draft ownership map

**Free Prepared Task**:
An unleased, ready Prepared Task eligible for reuse by a client selecting the same Agent and Task Workspace.
_Avoid_: Orphan Task, idle visible Task

**Image**:
Visual content added to a message through paste, drag and drop, the image picker, or Take photo; those input methods do not create different content kinds. Where the App Shell uploads files, an unsent Image is uploaded when attached and sent by handle.
_Avoid_: PastedImage, treating Image as a workspace-file attachment

**Diagram**:
A visual projection of explicitly marked diagram source inside Agent Chat text. Its source remains the durable Chat content; the generated visual is not an Image or File Attachment.
_Avoid_: Image, Attachment, persisted SVG

**Voice message**:
An audio recording added to an unsent message with the Composer's mic, sent to the Agent as audio and kept in Chat as a player. It is distinct from a **File Attachment** of an audio file.
_Avoid_: voice note, audio attachment, recording (for the sent message)

**File Attachment**:
A general file explicitly linked to one unsent message through **Attach files**. It is distinct from an Image and from an `@file` mention.
_Avoid_: Upload when the App Shell references an original local path, treating `@file` text as attached content

**Agent File Reference**:
A user-activated path-like location in Agent output — a markdown file link, an expanded tool path, or a path in inline code or finished reply and thought text that App Server resolved — that Web and Desktop may open in the File Viewer. App Server resolves a path as written first: absolute, `~/` under its home folder, or relative to the Task Workspace. Otherwise it matches the files and folders of the Task Workspace whose path ends with it, so a bare file name links to the file in its subfolder ([ADR-0088](docs/adr/0088-chat-resolves-file-references-on-app-server.md)). One match is a link; several open a chooser, most recently changed first; a path that names nothing stays text. An absolute path the user clicked may be outside the current Project. A reference that names a folder inside the workspace opens in the Project files tree instead of a File Tab. The reference does not open or disclose file contents by itself.
_Avoid_: Treating Agent output as an automatic file read, markdown-link-only Chat open, workspace-only path, linking a path by its shape alone

**Chat**:
The user-facing message surface inside a Task where the user and agent exchange messages and folded tool activity.
_Avoid_: Log-style names

**Permission Request**:
A transient request for the user to approve or reject one proposed Agent Tool action. It belongs to the linked Tool and is not an independent Chat message.
_Avoid_: Approval Request, Permission Panel, standalone Permission Chat item

**Approval Required**:
The user-facing pending state of a Tool whose Permission Request awaits a decision.
_Avoid_: Using Approval Required as the domain name for a Permission Request

**Quote**:
An editable `>`-prefixed quotation inserted into the Composer from selected visible text in one User or Agent message. It is ordinary User text and carries no durable relationship to its source.
_Avoid_: Reply, Reply Reference, source metadata

**File Quote**:
An editable `>`-prefixed quotation inserted into the Composer from selected File Viewer lines, including the file display path, source line range or HEAD/working-copy diff locations, and captured text as ordinary User text. The user's comment, when there is one, follows it as plain text. A path from a workspace other than the Task Workspace names that workspace's folder.
_Avoid_: Persisted Comment, review thread, live line anchor

**Queued Message**:
A user-authored instruction accepted for later automatic or manual delivery. It remains distinct from Chat until delivery begins.
_Avoid_: Draft, delayed steering message, pending Chat message

**Task Message Queue**:
The ordered durable collection of Queued Messages awaiting delivery for one Task. Its head advances automatically after normal Agent-turn completion or when its scheduled time arrives while the Task is idle, unless paused.
_Avoid_: Draft list, Chat backlog, steering queue

**Scheduled Message**:
A Queued Message with a user-selected earliest delivery time. It keeps its position in the Task Message Queue and waits for both that time and an idle Task. App Server must be running; restart preserves it behind Queue Pause.
_Avoid_: Browser timer, recurring automation, guaranteed exact execution time

**Queue Pause**:
The idle recovery state in which automatic Task Message Queue advancement is suspended after interrupted or unsuccessful work. Explicit Send or Resume Queue clears it before Agent work begins.
_Avoid_: Stopped Task, failed Task, clearing the queue

**Edit in Composer**:
The Queue action that atomically removes one Queued Message and restores its text and attachments as the ordinary Composer draft.
_Avoid_: In-place queue edit, Queue Edit Guard, delivered-message edit

**Composer History**:
A bounded recall history of previously accepted User message text available through the Composer. It is distinct from Chat and contains no reusable attachments.
_Avoid_: Chat history, Prompt History, command history

**Composer History Entry**:
One durable text value in Composer History, ordered by its latest acceptance and recalled as an editable Composer draft.
_Avoid_: Chat message, reusable attachment, immutable prompt

**Archive**:
The read-only lifecycle for Tasks the user no longer needs in ordinary work. Archived Tasks retain saved history, do not interact with their Agent Native Session, and can return to Open only through Restore.
_Avoid_: Treating Archive as a peer task mode, location-only flag, Recent, inactive

**Delete**:
The explicit removal of a Task or discovered Native Session from OpenAIDE and the Agent's session history. It is distinct from reversible OpenAIDE Archive and does not guarantee permanent erasure of Agent-retained data.
_Avoid_: Archive, permanent data erasure

**Task Navigation**:
The compact App Shell navigation surface for finding, creating, selecting, archiving, and checking status of Tasks.
_Avoid_: Full Task pages or Settings inside the sidebar

**Navigation Zone**:
With two or more Projects, Task Navigation splits Project groups into a top zone, for Projects with a Task that runs or needs the user and the Project of the Task the user is reading, and a bottom zone for every other Project. A top-zone group shows that work and the idle Tasks of the Project's latest stretch of work, the Tasks back to the first pause longer than an hour; a bottom-zone group shows its newest history rows.
_Avoid_: Active section, listing a Task outside its Project group

**Pinned Task**:
An Open Task the user has marked for Task Navigation's highest-priority ordering tier. Pinned Tasks precede every unpinned Task and unadopted Native Session regardless of runtime or selection state, within their Project group when grouped and across the Task list when flat.
_Avoid_: Favorite, global Pinned section, duplicate Task row

**Project Navigation**:
The Web App and Desktop App navigation surface for switching Projects and seeing Tasks grouped by Project Context.
_Avoid_: Using IDE workspace navigation as the global app model

**Project Context**:
The Project associated with a Task.
_Avoid_: Treating workspace as the Task owner

**Task Workspace**:
The filesystem work area in which a Task's Agent operates. It may be the Project's checkout or a dedicated worktree while the Task remains associated with the same Project Context.
_Avoid_: Treating every Task worktree as a separate Project

**Project root**:
The selected Project's configured filesystem root when used directly as a Task Workspace. It is a stable product choice, not the browser, shell process, or editor's ambient current directory.
_Avoid_: Current folder

**Unavailable Project**:
A Project whose original configured folder cannot currently be used. The Project and its Tasks remain visible because the condition may be temporary; v1 can check the same path again or remove the Project, but cannot reconnect it to another path or migrate its Tasks.
_Avoid_: Failed Project, moved Project, reconnecting to a replacement folder

**Worktree Repository**:
The Git repository that owns a shared inventory of registered worktrees. Worktree support applies only when the Project folder itself is a Git top-level checkout or linked-worktree root.
_Avoid_: Walking up from a Project subdirectory to infer worktree support

**Unavailable Worktree**:
A durable worktree identity still referenced by a Project or Task whose filesystem work area cannot currently be used. Git may still register the worktree or may have already removed it. Unreferenced missing worktrees are discarded from active inventory.
_Avoid_: Failed Worktree

**Managed Worktree**:
A worktree stored under OpenAIDE-managed storage, with a durable OpenAIDE identity independent of its branch or display label.
_Avoid_: Inferring management from which tool last created it

**External Worktree**:
A registered worktree located outside OpenAIDE-managed storage, even when OpenAIDE explicitly recreates it at its recorded path.
_Avoid_: Treating every worktree OpenAIDE can operate on as Managed

**Project**:
A lightweight OpenAIDE record for a user work area, such as a folder, workspace, or repository.
_Avoid_: Git remote or shell-specific workspace identity as the primary identity

**Task Page**:
The main user-facing page for one Task's Chat, Composer, permissions, folded activity, and the Project files panel beside Chat.
_Avoid_: Squeezing the main work surface into Task Navigation

**Task Panel**:
The Task Page column beside Chat. Project files is its occupant; it is resizable and can be maximized over Chat.
_Avoid_: Files panel as the column name, treating File Viewer as that column's only possible occupant, a second Task Page

**Project files**:
The Web/Desktop read-only surface for one workspace (a Project root or a worktree of its repository), with separate Changes and Files views. It opens beside Chat from a Task and as a full page from a Project. It reports what changed in the workspace, never which Task changed it. VS Code uses its native file navigation and editor.
_Avoid_: Task changes, changes by this Task, a Task-scoped file surface

**File Viewer**:
A read-only reader in Project files that displays a bounded point-in-time snapshot of a selected file, including PNG, JPEG, WebP, and GIF through the shared image inspection surface and, in Web, PDF documents with selectable text. On a wide window it sits beside the list; on a phone list and reader are separate screens.
_Avoid_: Treating a browser download or file-manager reveal as the File Viewer, live editor, global editor pane, naming the Task Panel after files

**File Tab**:
A Files view entry for one opened file, retaining that file's visible location while other files are opened in neighboring tabs. The Changes view has no File Tabs.
_Avoid_: Global editor tab, independent Task surface

**Settings**:
The global user-facing area for reusable configuration across Tasks and Worktree Management. Its sections are General, Agents, MCP servers, Skills, Worktrees, Remote, and Troubleshooting, each named for what the user came to do. It does not own Project records or Task lifecycle management.
_Avoid_: Hiding reusable setup inside task-specific controls, treating all Project or Task management as Settings, naming a section after the code that implements it (Common, Data, Connection, Developer)

**Project-scoped configuration**:
Reusable configuration owned by a Project Context and presented alongside global configuration in Settings. It applies across that Project's root and worktrees rather than belonging to one Task Workspace.
_Avoid_: Workspace-scoped settings, worktree settings, Project lifecycle management

**Worktree Management**:
The Settings area for repository-scoped discovery and maintenance of Git worktrees, presented in Project groups.
_Avoid_: Project-scoped configuration, Task Workspace settings, Task lifecycle

**Reset Task History**:
An explicit, irreversible Settings action that deletes all OpenAIDE Tasks, Chat, Tool artifacts, Composer History, and Native Session bindings while preserving Projects, worktrees and project files, Agents, MCP and Skill configuration, preferences, credentials, and Agent-owned Native Sessions.
_Avoid_: Clear data, repair, reset OpenAIDE

**Support Export**:
A shared Task- or Settings-launched flow that writes a user-selected troubleshooting bundle. Standard diagnostics remain redacted by default; explicitly selected session history, ACP traces, and Agent-native transcripts are raw sensitive artifacts shown behind a clear warning.
_Avoid_: Automatic uploads, silently including sensitive artifacts, exposing storage paths

**MCP Server**:
A settings-managed tool or resource server configuration that compatible Agents can receive for Task work.
_Avoid_: Per-message hidden tool setup

**Skill**:
A settings-managed local instruction package that OpenAIDE can discover and validate.
_Avoid_: Automatically injected prompt content in the first iteration

**Agent**:
A user-selectable external ACP worker that performs Task work.
_Avoid_: Adapter, provider, raw runtime process, non-ACP protocol selector

**Main Agent**:
The user-addressable Agent role bound directly to a Task. Its Chat accepts User messages, and its work may create top-level Subagents.
_Avoid_: Root Agent, Primary Agent, treating it as a second Agent selection

**Subagent**:
An Agent-created restricted child of a Task with its own inspectable history and, optionally, nested Subagents. It is not a Task and does not appear in Task Navigation.
_Avoid_: Child Task, background Task, treating delegated activity as an independent Task

**Subagent Identity**:
The stable App Server-owned identity of one Subagent instance within a Task. It is independent of the Subagent's display name, hierarchy path, and Agent-owned Native Session identity.
_Avoid_: Subagent name, ACP child session id, hierarchy path

**Subagent History**:
The Task-owned durable projection of one Subagent's messages, reasoning, and activity using the same presentation language as Chat. It is observational and has no Composer unless the Subagent explicitly supports user input.
_Avoid_: Subagent Chat, child Task Chat, raw ACP stream

**Agent Plan**:
The Agent's current non-empty ordered strategy for a Task. An Agent Plan has no independent identity; each new snapshot supersedes the current snapshot until every entry is complete, while an empty snapshot clears it.
_Avoid_: OpenAIDE workflow, Tool activity, one plan per prompt

**Completed Plan**:
The final non-empty, all-complete snapshot of an Agent Plan retained in Chat. A later snapshot with incomplete work begins a new Agent Plan.
_Avoid_: Archived Plan, treating repeated completion snapshots as separate plans

**Closed Plan**:
The final snapshot of an incomplete Agent Plan retained in Chat after the user explicitly closes it. Its entries keep their last reported statuses and the row is labeled **Plan closed by user**.
_Avoid_: Completed Plan, silently dismissed Plan

**Agent Identity**:
The stable App Server-owned identity for one Agent definition and launch configuration.
_Avoid_: Display name or executable path as identity

**Built-in Agent**:
An Agent option OpenAIDE presents out of the box.
_Avoid_: Editable templates or forcing every common Agent through manual custom setup

**Custom Agent**:
An Agent configured by the user when it is not one of OpenAIDE's built-in Agent options.
_Avoid_: Treating custom configuration as the primary path for common Agents

**Connected Agent**:
An Agent that has successfully launched and initialized, supports the required OpenAIDE ACP capabilities, and has not reported a setup or authentication blocker. A later Agent operation may reveal expired or newly required authentication.
_Avoid_: Letting users start work with an unavailable Agent

**Agent Status**:
The user-facing availability state of an Agent: disconnected, installing, launching, connected, setup required, auth required, authenticating, unsupported, or failed. Installing is an ephemeral App Server-owned activity for a managed Agent integration, not a Task state or user setup requirement.
_Avoid_: Representing Agent setup problems as failed Tasks

**Account Limits**:
The usage windows of the subscription account an Agent is signed in to, such as a 5-hour and a weekly window, each with a used share, a reset time, and the Agent's own ok, warning, or reached verdict. They belong to the Agent and are shared by all of its Tasks.
_Avoid_: Context usage, quota, rate limit as a Task property, deriving a warning from a percentage

**Setup Required Agent**:
An enabled Agent that cannot begin launch or ACP initialization until the user completes an external prerequisite.
_Avoid_: Treating automatic Agent bootstrap as setup, failed Task

**Failed Agent**:
An Agent whose launch or ACP initialization was attempted and ended unsuccessfully without a known unmet external prerequisite.
_Avoid_: Setup Required Agent, failed Task

**Authentication Method**:
An Agent-advertised way for a user to establish the credentials required for Agent work.
_Avoid_: Provider-specific hard-coded login action, treating an available method as proof that authentication is required

**Authentication Required Agent**:
An initialized Agent that refused an authentication-gated operation until the user completes one of its advertised Authentication Methods.
_Avoid_: Inferring authentication state from available Authentication Methods, starting authentication without user choice

**Authenticating Agent**:
An Agent for which the App Server is running one explicit user-selected Authentication Method.
_Avoid_: Treating available Authentication Methods as active authentication, allowing concurrent auth flows for one Agent

**App Shell**:
The application form OpenAIDE runs in, such as the Web App, Desktop App, Mobile App, or VS Code Extension.
_Avoid_: Host as a product term

**Remote Device**:
A phone, computer, or Web App server other than the machine running the App Server, whose App Shell connects to that App Server as a regular client. It is trusted because it was paired, has full access, and stays trusted until any client removes it. A Web App server is one Remote Device however many browsers use it.
_Avoid_: Account, login, linked phone

**Terminal**:
The user's own interactive shell on the App Server's computer, opened from a Project or Task and starting in its folder. It belongs to no Task, outlives the clients viewing it, and ends when closed, when its shell exits, or when App Server stops.
_Avoid_: Console, Agent terminal, treating a Terminal as Task context

**Pairing Code**:
A single-use plain-text code, also drawn as a QR code, that lets one more device use a Computer. The Computer shows it, or a device already using that Computer does, and the device that will use the Computer enters or scans it. A device never shows a code for itself to be added.
_Avoid_: Password, token, invite link, join request

**Own Relay**:
A relay that someone runs for a few people, which a Computer uses instead of the public relays. It admits each person by their own Relay Key. The Computer's Pairing Codes carry the relay and a Relay Key, and changing the relay means pairing every device again.
_Avoid_: Custom relay, private relay, relay server

**Relay Key**:
One person's admission to an Own Relay: a line with the relay's address and a password. A Relay Key that can manage may also add and revoke Relay Keys; a Computer given one keeps it for managing and relays with an ordinary key of its own.
_Avoid_: Relay line, relay password, token, owner key

**SSH Computer**:
A Linux computer reached over SSH where an App Shell installs, starts, and keeps the App Server, and holds its token like a same-machine App Shell. It is not a Remote Device: no Pairing Code is involved.
_Avoid_: Remote host, server, SSH remote

**Computer**:
A machine whose App Server an App Shell can use: the device it runs on (for the Web App, the machine serving it), a computer reached as a Remote Device, or an SSH Computer. Exactly one Computer is in use at a time in each App Shell, and in each tab of a Web App; switching to another leaves the work on the first running.
_Avoid_: Server, host, place, merging several Computers into one navigation

**Place**:
The Task, Project, or New Task Project an App Shell last had open on a Computer, to which it returns when that Computer is in use again. It is kept on the device.
_Avoid_: Using place for the Computer itself

**Desktop Update**:
A newer official OpenAIDE Desktop App release offered inside the installed Desktop App. The user may review its Release Notes, initiate download and staging, and restart OpenAIDE to apply it.
_Avoid_: Silently replacing a running release, treating a downloaded update as already applied

**Ready to Update**:
The Desktop Update state in which an eligible update has been downloaded and verified but has not changed the installed Desktop App. Applying it still requires explicit Restart and Update consent.
_Avoid_: Updated, installed, restart required after installation

**Update Attempt Receipt**:
The minimal Desktop record that a Restart and Update attempt began, identifying its previous and target versions so the next launch can report whether that attempt succeeded.
_Avoid_: Persisted update artifact, download URL, treating installer launch as update success

**Update Shutdown Readiness**:
The App Server-owned confirmation that Desktop is its only initialized App Shell client and that every Desktop-owned runtime can enter a coherent update shutdown without abandoning another client's work.
_Avoid_: Desktop guessing from visible Tasks, force-disconnecting another App Shell, process exit as readiness

**Release Notes**:
The user-facing summary of changes in one OpenAIDE release, shown before the user chooses whether to install its Desktop Update.
_Avoid_: Changelog as the user-facing product term

**Beta Releases**:
A device's choice to be offered prerelease versions of OpenAIDE as updates, not only stable ones. Each app keeps its own choice. Turning it off never moves the app back to an older version; the app waits for a newer stable release.
_Avoid_: Update channel as a server setting, downgrading to stable

**Storage-Compatible Desktop Update**:
A Desktop Update that preserves the installed release's durable state without an irreversible migration and retains a proven recovery path through the source release.
_Avoid_: Migration-required update, assuming binary reinstall restores migrated data

**Desktop Update Release Key**:
A platform-specific signing identity authorized to approve ordinary Desktop Update artifacts through the protected release process.
_Avoid_: Platform code-signing certificate, sharing one release key across every platform

**Unattended App Shell**:
An App Shell that is open but does not currently have user focus. When one App Shell has multiple views, it is unattended only when none has focus; Task-level navigation within a focused App Shell does not make it unattended.
_Avoid_: Hidden Task, inactive Task Page

**App Server**:
A local server process that owns product state, task lifecycle, runtime integrations, capability decisions, persistence access, and the protocol used by OpenAIDE App Shells.
_Avoid_: Putting product workflow decisions in Frontend state

**App Server Protocol**:
The bidirectional interface between App Server, Frontend, and App Shells for user intent, product state, events, and user-facing requests.
_Avoid_: App Shell-specific product protocols

**Frontend**:
The part of OpenAIDE that renders product state and captures user intent.
_Avoid_: Owning task lifecycle, settings truth, runtime routing, or stale response rules

**Native Session**:
An Agent-owned session identity that OpenAIDE binds to a Task for live work and Chat loading.
_Avoid_: User-facing replacement for Task, treating OpenAIDE's local Chat projection as the Agent's source of truth

**Native Session Discovery**:
The optional listing of Agent-owned sessions that a user may adopt as OpenAIDE Tasks. Its availability does not determine whether saved OpenAIDE Tasks loaded successfully.
_Avoid_: Agent session history as a synonym for Task history, replacing Task Navigation errors with Agent errors

**Native Session Catalog**:
OpenAIDE's persisted view of Native Sessions last observed through Native Session Discovery. It reflects listing results only; live metadata for an owned Native Session belongs to its active Task runtime. Discovery is driven by demand for one Project and uses working-directory-filtered listing for the Project root and every available worktree in its Worktree Repository, including worktrees not yet referenced by a Task; OpenAIDE does not perform unfiltered, all-Project discovery. Discovery for a Project covers all enabled Agents that support session listing, with independent Agent and Task Workspace requests running in parallel and coalesced by Agent Identity plus canonical Task Workspace root. Each Agent's results are committed independently, and a page that changes no Navigation view publishes nothing; the Project list is derived by merging the latest committed Agent catalogs rather than waiting at a Project-wide barrier. Discovery is bounded: Navigation is activity-sorted among known entries, but is not guaranteed to contain the globally newest entries unless every Agent is enumerated completely. Discovery depth is a row count, not an activity cutoff, because Agents do not reliably list newest-first: each Agent listing is paged until it has supplied enough rows to fill the largest history limit among the current Navigation views, or until exhaustion. As a temporary safety rule, a page that contributes no session identity not already seen in the same live cursor generation stops that Agent and Task Workspace generation even when it returns a next cursor. Whether an identity already exists in the persisted Catalog is irrelevant to this rule. A failed refresh preserves that Agent's last committed entries because failure provides no evidence that they disappeared. Persisted entries survive App Server restarts, but listing cursors do not; demand always comes from the Navigation views open now.
OpenAIDE may locally archive an unowned catalog entry by Agent Identity plus Native Session identity. Archived entries remain Agent-owned, stay excluded from active discovery across later listing pages, and return only through OpenAIDE Restore. They never call an Agent deletion or loading method. Active discovery depth counts only visible Open Tasks and unarchived, unowned Native Sessions, so pages containing only archived or owned identities do not satisfy a view's history limit.
Disabling or removing an Agent hides both its durable Tasks and its unadopted catalog entries from Navigation without deleting them. Re-enabling the same Agent Identity makes retained rows eligible again and starts discovery refresh. A direct URL may still open retained durable history read-only.
_Avoid_: Task store, merging live session updates into listing observations, unfiltered all-Project discovery, discovering only the currently selected Agent, serializing independent Agent or Task Workspace requests, delaying successful Agent results behind another Agent, treating newest-first ordering as an ACP guarantee, claiming bounded discovery is a globally exact newest-first result, clearing entries when refresh fails, deleting entries merely because an Agent is disabled, an activity-time discovery cutoff

**Native Session Archive**:
The App Server-owned, local, reversible visibility state for one discovered, unowned Native Session. Identity is Agent Identity plus Native Session identity. It does not adopt, load, resume, delete, or otherwise mutate the Agent-owned session.
_Avoid_: Archived Task, ACP session deletion, Frontend hidden-session storage

**Native Session Opening**:
The pre-Task attempt to load a discovered Native Session for adoption. It is identified by its Agent Identity and Native Session identity; success creates a Task, while failure does not.
_Avoid_: Task opening, allocating a Task before adoption succeeds

**Configuration Option**:
An Agent-provided setting for a Native Session whose available choices and current value can change as the Agent state changes.
_Avoid_: Static hard-coded model or mode controls

**Running Task**:
A Task whose primary Agent prompt is active or held open by Background Work, owned by one App Server process and its Agent Native Session, and which may still need permissions, files, terminals, or user input.
_Avoid_: Blocking all existing Tasks as if they were running

**Background Work**:
Commands, and Monitors that watch a command's output, that an Agent or one of its Subagents leaves running after the Agent answers a prompt, and Subagents that are still running then. While only Background Work keeps a Task turn open, the Task shows as Background instead of in progress.
_Avoid_: Background Task, treating Background Work as a finished Task

**Task Attention Event**:
A Task state change the user should notice: a turn finished normally, work is waiting for a response, the Agent stopped because it could not continue, or work failed unexpectedly. A user-initiated Stop is not a Task Attention Event.
_Avoid_: Treating every unread update or status change as an alert

## Relationships

- **OpenAIDE** presents agent work as **Tasks**, **Chat**, permissions, and settings through an **App Shell**.
- **App Server** owns product state and workflow decisions.
- **App Server Protocol** carries product state and user intent between **App Server**, **Frontend**, and **App Shells**.
- **App Server Protocol** is transport-neutral.
- **Frontend** renders product state and sends user intent back to **App Server**.
- **Frontend** is shared across App Shells, while App Shell-specific presentation is kept narrow.
- Web App, Desktop App, Mobile App, and VS Code Extension are **App Shells** that connect to an **App Server** for the selected OpenAIDE state root.
- **App Shells** embed or mount **Frontend** through a narrow shell API.
- A **Remote Device** is added with a **Pairing Code** and connects as an ordinary **App Server** client; removing it ends its access until it is paired again.
- Web App, Desktop App, and Mobile App share as much **Frontend** composition as their shell constraints allow.
- VS Code Extension composes the same **Frontend** surfaces into VS Code-specific locations.
- An idle **Open Task** can enter the read-only **Archive** lifecycle and later be restored to Open.
- One client holds at most one **Prepared-Task Lease**, and one **Prepared Task** is leased to at most one client.
- A **Free Prepared Task** may be reused by another client selecting the same Agent and Task Workspace.
- Changing Project Context, Agent, or Task Workspace releases the current **Prepared-Task Lease** while leaving the Frontend-owned composer unchanged.
- Removing a worktree releases every **Prepared-Task Lease** for that Task Workspace while leaving affected Frontend-owned composers unchanged.
- Closing or leaving the **New Task** surface for ordinary navigation retains its **Prepared-Task Lease**.
- The leased **Prepared Task** becomes a visible **Task** when its first user message is durably accepted.
- A **Task** belongs to the OpenAIDE task list and has **Project Context**.
- **Project Context** is always a **Project**.
- Project identity follows its canonical folder path; renaming a Project changes only its OpenAIDE display name.
- An **Unavailable Project** preserves its original path and Task history but cannot start new work until the same path becomes available again.
- Removing a Project removes its OpenAIDE Tasks and local OpenAIDE data while preserving its folder, files, worktrees, and Agent-owned Native Sessions.
- A **Task** has one **Task Workspace**.
- Project folders that are top-level checkouts of the same **Worktree Repository** share its worktree inventory and management surface.
- An **Unavailable Worktree** remains visible while Git continues to register it, but it cannot be selected as a **Task Workspace**.
- **Managed Worktrees** and **External Worktrees** may both be selected as Task Workspaces when available.
- Tasks using the same worktree share one durable worktree identity rather than copying its mutable workspace facts into each Task.
- A dedicated worktree used as a **Task Workspace** remains associated with the originating **Project Context**.
- A Project folder below a repository root does not receive worktree creation, selection, or management support; it retains **Project root** as its only Task Workspace.
- A **Task** is created only after the user selects the required start context.
- Web App and Desktop App can show task history across Project Contexts.
- VS Code Extension shows Task Navigation for all Project Contexts in its workspace.
- Web App and Desktop App use **Project Navigation** as their primary navigation.
- VS Code Extension groups **Task Navigation** by Project Context, even for a single-Project workspace.
- A **Task** opens one **Chat** backed by its **Native Session**.
- **Task Navigation** opens **Task Pages**.
- **Settings** contains General preferences, Agents, MCP Servers, Skills, **Worktree Management**, Remote use, and Troubleshooting.
- **Settings** presents global and **Project-scoped configuration** for all Projects on the relevant resource page.
- **Worktree Management** groups worktrees by Project for navigation. Projects that share a **Worktree Repository** may present the same inventory in more than one group, but mutations and operation state still belong to that one authoritative repository.
- **Support Export** is available from Settings and Task context in every App Shell; shell commands may open the same shared flow.
- **MCP Servers** are configured in **Settings** and made available to compatible **Agents** for Task work.
- **Skills** are managed in **Settings** and are not automatically injected into Agent prompts in the first iteration.
- A **Task** is handled by one **Agent**.
- An **Agent** can handle multiple **Tasks**.
- Agent definitions, authentication, status, and availability are global configuration, not **Project-scoped configuration**.
- An **Agent Identity** owns the Agent side of Task history keys.
- **Built-in Agents** and **Custom Agents** are both **Agents**.
- A user can start Agent work only with a **Connected Agent**.
- **Agent Status** explains whether an Agent can currently start work.
- An **App Shell** gives users access to OpenAIDE in Web, Desktop, or VS Code form.
- An **App Shell** reuses an existing compatible **App Server** for the selected state root when one is reachable; otherwise it can start one.
- **App Server** lifetime follows attached **App Shell** clients for its state root, not individual **Frontend** views.
- A **Task** can be bound to one **Native Session**.
- Live interaction with a **Native Session** is owned by one **App Server** process at a time.
- A **Native Session** can expose **Configuration Options**.
- A **Running Task** is owned by one **App Server** process and its **Native Session** while its primary prompt is active.
- A **Task Attention Event** may alert an **Unattended App Shell** while remaining an in-product indicator in a focused App Shell.
- The App Shell client that started a **Running Task** is only the origin for client-scoped capabilities.
- Subscribed App Shell clients can observe a **Running Task**. A subscription only delivers state; it does not mean the Task is open. Any authenticated App Shell client may answer a Task's Permission or Question, a VS Code client only for its Projects' Tasks, and a request for a secret goes to a client that holds it.
- Closing the last **App Shell** client lets **App Server** shut down gracefully; closing a **Task Page** or losing a **Frontend** view is not cancellation.

## Example dialogue

> **Dev:** "When a user opens OpenAIDE, are they starting an agent immediately?"
> **Domain expert:** "No. A **Task** starts only after the user chooses the required Project Context and Agent. OpenAIDE starts the Agent-owned **Native Session** for that Task, but Agent work starts only when the user sends the first message."

> **Dev:** "What happens if the user leaves New Task before sending?"
> **Domain expert:** "Ordinary navigation retains the client's **Prepared-Task Lease**. Returning reopens the composer with the same leased **Prepared Task**, unless a context change or confirmed client expiry released it."

> **Dev:** "Should old chats appear under Recent?"
> **Domain expert:** "Use **Task**, not chat. Old tasks stay in the default list until the user moves them to the **Archive**."

> **Dev:** "Should the main task page be called a log?"
> **Domain expert:** "No. The user-facing surface is **Chat**; implementation can preserve message history without making it feel like logs."

> **Dev:** "Is Codex an adapter or provider in the UI?"
> **Domain expert:** "No. Users choose an **Agent**. Codex is an Agent option; protocol wiring stays out of user-facing labels."

> **Dev:** "Which Built-in Agents ship out of the box?"
> **Domain expert:** "Codex and OpenCode are **Built-in Agents**. Other common ACP Agents can follow later."

> **Dev:** "Can users edit the Codex launch command directly?"
> **Domain expert:** "No. Codex is a fixed **Built-in Agent**. A different command is a **Custom Agent**."

> **Dev:** "How does a user add another ACP program that OpenAIDE does not ship?"
> **Domain expert:** "They add a **Custom Agent** in **Settings**. It becomes another **Agent** option, while **Built-in Agents** remain fixed."

> **Dev:** "What happens if an Agent is not authenticated?"
> **Domain expert:** "It is not a **Connected Agent**. The user fixes setup or auth in Agent settings before starting work."

> **Dev:** "Should a missing Agent binary create a failed Task?"
> **Domain expert:** "No. It appears in **Agent Status** as setup required or failed."

> **Dev:** "Is VS Code the product shell?"
> **Domain expert:** "No. VS Code is one **App Shell**. OpenAIDE can also run as a Web App or Desktop App."

> **Dev:** "Should users choose a session from the task list?"
> **Domain expert:** "No. Users work with **Tasks**. **Native Session** is the Agent-owned identity behind a Task."

> **Dev:** "Can the UI keep a model selector after another option changes?"
> **Domain expert:** "Only if the Agent still exposes that **Configuration Option**. The Agent owns the current option set."

> **Dev:** "Should settings expose default model options?"
> **Domain expert:** "No. **Configuration Options** belong to the current **Native Session**."

> **Dev:** "Can another App Shell continue an old Task?"
> **Domain expert:** "Yes, if its **Native Session** is not live-owned by another **App Server** process. Local Chat is only OpenAIDE's projection; the **Agent** owns the real session state."

> **Dev:** "Should MCP setup live in the composer?"
> **Domain expert:** "No. MCP Servers are managed in **Settings**. A Task may use resolved settings, but setup is not hidden in task controls."

> **Dev:** "Should Settings show a troubleshooting export section?"
> **Domain expert:** "No. First iteration has hidden **Support Export** only."

> **Dev:** "Should the VS Code sidebar show the full Task page?"
> **Domain expert:** "No. The sidebar is **Task Navigation** only. The **Task Page** opens in an editor tab."

> **Dev:** "Does each Agent have its own MCP picker?"
> **Domain expert:** "Not in the first iteration. Enabled **MCP Servers** are available to compatible **Agents**."

> **Dev:** "If a Skill is enabled, does every Task receive it?"
> **Domain expert:** "No. The first iteration discovers and inspects **Skill** files read-only; it neither enables them nor automatically injects them into Task runtime."

> **Dev:** "If Desktop is already running and the VS Code Extension opens OpenAIDE, should it start another server?"
> **Domain expert:** "No, it should reuse the compatible **App Server** for the selected state root when reachable. Starting a new one is a fallback."

> **Dev:** "Does OpenAIDE leave an invisible background server after the last shell closes?"
> **Domain expert:** "No. When no **App Shell** clients remain, **App Server** shuts down gracefully. Active work is interrupted or detached locally unless the user explicitly cancels it."

## Flagged ambiguities

- "chat" was used to mean **Task**; resolved: the canonical term is **Task**.
- The main message surface is **Chat**.
- "recent" was used as a task-list section; resolved: use a default task list plus **Archive**, not Active/Recent/All sections.
- "adapter" and "provider" were used around ACP integration; resolved: the user-facing term is **Agent**.
- Common agent integrations were discussed as manual commands; resolved: Codex is the first **Built-in Agent**, while other built-ins and **Custom Agents** can follow later.
- "any ACP agent" means a user-added **Custom Agent** in **Settings**, not a separate Agent category.
- Agent setup failures were discussed as failed Tasks; resolved: unavailable Agents are handled in Agent settings/status before work starts.
- "VS Code extension" was used as if it were the whole product shell; resolved: use **App Shell** for Web App, Desktop App, Mobile App, and VS Code Extension.
- "session" was used ambiguously between ACP and product UI; resolved: **Native Session** is Agent-owned identity, while **Task** remains user-facing work.
- "New Task" was used to conflate the user-facing composer, a durable zero-message Task, and client ownership; resolved: **New Task** is the pre-history work surface, **Prepared Task** is the durable zero-message Task, and **Prepared-Task Lease** is temporary exclusive client use.
- Paste, drag and drop, and image-picker input were discussed as different attachment kinds; resolved: they all add the same **Image** content kind. **File Attachment** remains a distinct general-file content kind.
- "options" was used as if it meant static controls; resolved: **Configuration Options** are Agent-provided and may appear, disappear, or change after Agent updates.
- "default options" was used for saved agent preferences; resolved: do not cache Configuration Option values in v1.
- Cross-App Shell and cross-App Server blocking applies to live **Native Session** interaction, not to observing persisted Task history or answering Task-scoped requests from a subscribed App Shell client.
- "last client" was ambiguous between a Task subscriber and an App Shell client; resolved: losing Task subscribers does not stop a **Running Task**, but losing all **App Shell** clients lets **App Server** shut down.
- "side panel" was used ambiguously; resolved: **Task Navigation** is the sidebar, while **Task Page** is the main work surface.
- Settings was discussed through MCP task selection and Worktree management; resolved: **Settings** owns reusable configuration across Tasks plus aggregated **Worktree Management**, but not Project records or Task lifecycle management.
- Diagnostics was unclear user-facing language; resolved: **Support Export** is the visible shared troubleshooting flow, while ordinary logs remain local implementation detail.
- MCP selection was discussed as per-Agent or per-Task; resolved: enabled **MCP Servers** apply to compatible **Agents** in the first iteration.
- Skills were discussed as editable or toggleable Settings records; resolved: the first iteration discovers and inspects **Skill** files read-only, with no enable state or automatic Task injection.
