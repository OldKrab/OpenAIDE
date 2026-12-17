# Task Open Is an Acknowledgement

Status: accepted

[ADR-0092](0092-prepare-new-tasks-on-user-intent.md) adds `task/visit` for clients using protocol 5.6. Passive restore and reading use the same acknowledgement and subscription model. Composer interaction triggers session recovery. Earlier clients keep the `task/open` behavior below.

`task/open` performs the open and returns only an acknowledgement. The Task subscription is the only source of the Task state Frontend shows. Before this change, every Task switch built, serialized, sent, and mapped a complete Task snapshot twice, once from `task/open` and once from the subscription baseline. That second copy also cancelled the saving from [ADR-0073](0073-task-subscription-resumes-from-a-known-revision.md). This amends [ADR-0023](0023-task-state-publication-and-replica-recovery.md): opening an existing Task no longer returns stored state.

## Choice

- **The open keeps its work.** `task/open` still checks access, records Task use, clears unread and attention, marks cached Native Session controls as recovering, and starts recovery in the background. Its errors are unchanged: a missing, removed, or inaccessible Task fails the request, and Frontend shows **Task not found** as before.
- **The result carries no Task state.** Success means the open committed. Everything the open changed, including cleared unread and recovering controls, reaches the client as ordinary Task revisions on the subscription.
- **Route readiness.** The Task view stays ready only when both the Task subscription and the open have been accepted. Frontend correlates the open with the requested Task id, never with a Task copy in the reply.
- **No caller reads a Task through the open.** Reusing an empty Prepared Task goes through `task/acquire`, which already returns the Prepared Task the client leases for that context. A failed Configuration Option change no longer re-reads the Task, because any durable change it made reaches the client on the subscription it already holds.
- **Protocol version.** Removing the Task from the result is a change older clients cannot ignore, so the App Server Protocol major version increases, as [ADR-0062](0062-remote-devices-are-app-server-clients.md) requires. This shares the 3.0 bump with [ADR-0075](0075-chat-images-are-references.md).

## Considered Options

- **Keep the reply, and have Frontend ignore it when the subscription copy is current.** No protocol change, but the App Server still builds and sends the copy on every switch.
- **Make the subscription perform the open.** One request instead of two, but subscribing would gain side effects: a reconnect that only re-subscribes would also clear unread and record use.
- **An optional request flag that asks for no Task copy.** It avoids a major bump on its own, but keeps two result shapes until the next major. The major bump that ADR-0075 already needs makes the flag pointless.

## Consequences

- `task/markRead` and `task/reloadNativeSession` follow the same rule: each returns an acknowledgement once its change commits, and the change reaches the client on the Task subscription. Both changes ride the same unreleased 3.0 major version.
- The open logs its outcome and duration as before. A route that never becomes ready shows which of the two acceptances is missing.
