//! Task Navigation as a server-computed view subscription (ADR-0086, design 2.2).
//!
//! [`Navigation`] holds every row in memory. Whoever changes a Task, a Native Session, a Project
//! or the enabled Agents says what it is now, as a [`NavigationChange`]; that row alone moves,
//! and each view is compared only in the Projects it moved in. The
//! [`Dispatcher`](crate::dispatcher::Dispatcher) owns the one instance, so the frames join the
//! outbox in the same step as the change that caused them.

mod board;
mod owner;
mod rows;
mod view;

pub(crate) use board::{NavigationChange, SessionRow, TaskRow};
pub(crate) use owner::{HoldOutcome, Navigation};
pub(crate) use rows::live_by_state;

/// What discovery knows about one Project, as Navigation reports it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ProjectDiscovery {
    /// Discovery stopped before exhausting an Agent's history, so more rows may exist.
    pub(crate) undiscovered: bool,
    /// A discovery run for this Project is in flight.
    pub(crate) loading: bool,
    /// The last discovery run for this Project failed.
    pub(crate) failed: bool,
}

#[cfg(test)]
mod tests;
