//! Decides between a caller using an attachment and the attachment releasing itself.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Longer than an idle close may stay unanswered, plus the attachment's own teardown.
const RELEASE_WAIT: Duration = Duration::from_secs(10);

/// Shared by an attachment's handle and its event loop. A hold and a release exclude each
/// other, so a caller either keeps the session or learns that it must reopen it.
#[derive(Clone, Default)]
pub(in crate::agent) struct SessionRelease(Arc<Shared>);

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    ended: Condvar,
}

#[derive(Default)]
struct State {
    holds: usize,
    releasing: bool,
    ended: bool,
}

impl SessionRelease {
    /// Keeps the session from releasing itself. `None` once a release has begun.
    pub(super) fn hold(&self) -> Option<SessionHold> {
        let mut state = self.state();
        if state.releasing {
            return None;
        }
        state.holds += 1;
        Some(SessionHold(self.clone()))
    }

    /// Claims the release, unless a caller holds the session.
    pub(super) fn try_begin(&self) -> bool {
        let mut state = self.state();
        if state.holds == 0 {
            state.releasing = true;
        }
        state.releasing
    }

    pub(super) fn has_begun(&self) -> bool {
        self.state().releasing
    }

    pub(super) fn is_in_progress(&self) -> bool {
        let state = self.state();
        state.releasing && !state.ended
    }

    /// Reports the attachment gone when dropped. It must outlive everything that would
    /// make the Agent process reject the same session as already attached.
    pub(in crate::agent) fn ended_on_drop(&self) -> SessionEnded {
        SessionEnded(self.clone())
    }

    /// Waits for a begun release, so that reopening cannot overlap it.
    pub(super) fn wait_until_ended(&self) {
        let started = Instant::now();
        let (state, timeout) = self
            .0
            .ended
            .wait_timeout_while(self.state(), RELEASE_WAIT, |state| {
                state.releasing && !state.ended
            })
            .expect("ACP session release poisoned");
        drop(state);
        crate::logging::info(
            "acp_session_release_waited",
            serde_json::json!({
                "outcome": if timeout.timed_out() { "timed_out" } else { "ended" },
                "duration_ms": started.elapsed().as_millis(),
            }),
        );
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.state.lock().expect("ACP session release poisoned")
    }
}

pub(in crate::agent) struct SessionHold(SessionRelease);

impl Drop for SessionHold {
    fn drop(&mut self) {
        self.0.state().holds -= 1;
    }
}

pub(in crate::agent) struct SessionEnded(SessionRelease);

impl Drop for SessionEnded {
    fn drop(&mut self) {
        self.0.state().ended = true;
        self.0 .0.ended.notify_all();
    }
}
