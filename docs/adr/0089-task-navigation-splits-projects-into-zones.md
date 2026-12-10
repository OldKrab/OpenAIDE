# Task Navigation Splits Projects into Zones

Status: accepted; amends the view membership and group order of [ADR-0086](0086-state-sync-global-state-navigation-views-and-entity-subscriptions.md)

With three or more Projects, every Project group showed its live rows and its 3 newest history rows. When the user worked in several Projects at once, the Tasks they were waiting on were spread between idle rows of every Project, and a Project with nothing running still took four lines, so the work in progress no longer fit on one screen. Groups with a running Task came first, but a Project with an unread Task could sort below a Project with only idle Tasks that were active more recently.

## Choice

- **Two zones.** A `tasks` view of two or more Projects splits its groups. A Project is in the top zone when one of its Tasks is unread, running, in background, stopping, or waiting for the user, or has a current Task Attention Event. A pin alone does not count: it is a bookmark, not work. Every other Project is in the bottom zone. With one Project, and in the `archive` section, there are no zones.
- **Rows by zone.** A top-zone group shows only its live rows and the open Task; its history limit is zero unless Load More raised it for that Project. A bottom-zone group keeps its history window. A group's rows therefore change only when its Project moves between zones.
- **Order.** Top-zone groups come first. Within each zone, groups keep their existing order: a group with a running or background Task first, then newest activity, then label.
- **Hold.** Opening a Task marks it read, which would move its Project down under the reader. So when `task/open` opens a Task that puts its Project in the top zone, App Server records it as the opening client's held Task before it marks the Task read, and that client's views keep the Project in the top zone, with the held row shown like the open row, until the client opens another Task. Reopening the held Task, as a reconnect does, keeps the hold; a client that leaves for good drops it. Other clients are not affected.
- **Hold comes from `task/open`.** The view's open row arrives in `navigation/update`, which can reach App Server before or after `task/open`. A hold set from the open row would be lost whenever the Task was marked read first, so the open row alone never holds.
- **Discovery.** Discovery depth still follows the history limit of each shown Project in either zone, so a Project that moves down has its history rows ready.
- **Motion.** Frontend renders the frames as before and animates them: a group slides to its new place, rows that leave fold away, rows that arrive grow in, and the counts cross-fade.

No protocol change: frames carry the group order, each group's row order, and the hidden count as before.

## Considered Options

- **Hide history rows whenever several Projects are shown.** Keeps the screen for work, but a quiet session with several Projects then shows almost nothing to return to.
- **Show history rows only from the last 24 hours.** Groups would change by the clock with nobody acting, and a recent but finished Task is not work in progress either.
- **A separate Active section above the Projects.** Keeps work together, but lists a Task away from its Project, which weakens the link between the two that the sidebar is built on.
- **Manual collapse.** Already available, but keeping focus by hand means the user manages the sidebar instead of the sidebar following the work.
- **One recency window across all Projects.** Bottom Projects get one row or none, and a Project grows from one to three rows as others go quiet, so groups change size for reasons outside them.

## Consequences

- In a top-zone Project, a Task that is read and idle, and is not the open or held Task, is behind **Show N more** while another of its Tasks still runs or needs the user.
- A Project moves down when its last Task stops needing the user, unless the user is reading that Task; then it moves down when they open another Task.
- App Server logs `navigation_hold_changed` with the client instance id, the Task id, and the outcome: `held` and `released` at info level, `kept` and `unchanged` at debug level.
