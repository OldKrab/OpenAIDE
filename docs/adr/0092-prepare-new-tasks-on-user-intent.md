# Prepare New Tasks on User Intent

Status: accepted

Opening the same Computer from a desktop and a phone can start two empty Agent sessions before either client sends a message. Keep the live Native Session for New Task because it supplies dependent Configuration Options, slash commands and input capabilities. Delay preparation until the user starts a Task.

## Startup

Desktop, Mobile, Web and VS Code follow the same preparation rules within their own navigation conventions. Restore the last viewed Task independently for each client and Computer, following [ADR-0070](0070-switching-computers-is-in-place-and-keeps-work-running.md). Opening an existing Task skips New Task preparation.

Show an existing Task's stored Chat immediately. Keep already-running sessions attached. Resume an inactive Native Session when the user interacts with the Composer or requests live controls.

Automatic restoration preserves unread status. Deliberate scrolling, clicking in Chat or typing acknowledges the restored Task. Reading Chat alone does not require starting an Agent.

When there is no Task to restore, show New Task immediately. Automatic focus leaves the Composer unprepared. Typing, requesting options or adding an attachment starts preparation. An explicit New Task action starts preparation immediately, so the Agent can supply commands and options while the user writes.

Typing `/` starts preparation immediately. Keep the text in place and show loading feedback until the Agent supplies the command catalog or preparation settles without commands.

Stored Chat with a pending reload requirement remains readable. Require Reload before sending. When local history is absent, adoption or recovery of a set-aside Chat still loads it on open.

## Leaving New Task

Keep the client's exclusive lease while it holds the draft. Release the live Native Session after 60 seconds away from New Task or five minutes of inactivity with New Task visible. Active operations prevent idle release. Preserve the draft and selected options across release.

Minimizing Desktop or backgrounding Mobile starts the same 60-second grace period. Typing, changing options, managing attachments and using command suggestions reset the visible inactivity timer. Passive visibility, automatic focus, mouse movement and background synchronization do not.

An explicit return during the grace period reuses the live session. After expiry, show the draft immediately and start preparation on explicit return. Refresh commands and input capabilities and reconcile the selected options against the Agent's fresh catalog.

## Draft recovery

The draft's confirmed configuration takes precedence over later changes to Agent preferences. If the Agent cannot apply a saved choice, explain the conflict and block Send until the user resolves it. A preparation failure leaves the draft editable with Send disabled and an explicit retry action. Never retry in a loop.

After restart, restore unsent text and confirmed choices without waking the Agent. Explain which attachments need to be selected again. Never replay an accepted message.

Attachments stay with the draft across Native Session expiry. Protect uploads in progress. Completed attachments alone do not extend the session lifetime.

## Sending during preparation

If the user presses Send while preparation is pending, show **Sends when ready**. Send the unchanged draft once preparation succeeds and uploads finish. Leaving the Composer, editing the draft, cancelling, encountering a configuration conflict or failing preparation cancels the pending Send. A retry of preparation never revives a cancelled Send.

## Ending a lease

Remove the free Prepared Task pool. Dispose of an unpromoted Prepared Task when its lease ends. For a disconnected remote client, this happens when the reconnect grace period expires, without a second wait.

On the first App Server startup after upgrade, dispose of legacy unleased Prepared Tasks. Preserve all real conversations and their history.

When no live sessions remain, give the shared Agent process 60 seconds of idle time before shutdown. Keep the existing retention policy for Agents serving established conversations.

If the Agent cannot close individual sessions, App Server may reclaim the process once every remaining session has expired and all work has settled. A failed preparation must preserve other live sessions as required by the [timeout isolation rule](../task-chat-flow.md#agent-process-idle-retention).

Releasing live resources and ending a Prepared Task lease are separate decisions. [ADR-0006](0006-task-native-session-options.md) remains the basis for confirming options with the Agent. The [Task lifecycle specification](../task-chat-flow.md) records the updated contract.

## Release

Hold the next beta until the timeout isolation fix and these lifecycle changes are implemented and verified together. Verify on desktop and mobile that opening the same existing Task starts no empty sessions, that idle expiry reclaims resources, and that another Task's preparation timeout leaves ongoing work intact.
