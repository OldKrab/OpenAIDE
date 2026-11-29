//! Whether an Agent's history may have changed while its process was stopped.
//!
//! A complete listing covers a workspace only while the process that answered it runs.
//! Once that process ends, nobody notices work done elsewhere until the next listing.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use crate::agent::AgentProcessRun;
use crate::storage::records::{TaskNativeSessionReloadRequirement, TaskRecord};

use super::native_session_discovery::CatalogDemand;
use super::TaskProductApi;

/// The process run that answered the last complete listing of each Agent workspace.
#[derive(Default)]
pub(super) struct CompleteListings(Mutex<HashMap<(String, String), AgentProcessRun>>);

impl CompleteListings {
    pub(super) fn record(&self, agent_id: &str, workspace_root: &str, run: AgentProcessRun) {
        self.0
            .lock()
            .expect("complete listings poisoned")
            .insert((agent_id.to_string(), workspace_root.to_string()), run);
    }

    /// Whether `run` already answered a complete listing of this workspace.
    fn covers(&self, agent_id: &str, workspace_root: &str, run: &AgentProcessRun) -> bool {
        self.0
            .lock()
            .expect("complete listings poisoned")
            .get(&(agent_id.to_string(), workspace_root.to_string()))
            == Some(run)
    }
}

/// What a listing before open says about the stored Chat.
pub(super) enum UnwatchedHistory {
    Unchanged,
    Changed(TaskNativeSessionReloadRequirement),
    /// The listing failed or is unsupported, so only a replay shows the current history.
    Unknown,
    /// A complete listing proved that the session no longer exists.
    Removed,
}

impl TaskProductApi {
    /// Whether opening this Task must look for changes before it resumes the session.
    pub(super) fn task_history_was_unwatched(&self, task: &TaskRecord) -> bool {
        match self.agent_gateway.process_run(&task.agent_id) {
            AgentProcessRun::Unmanaged => false,
            AgentProcessRun::Stopped => true,
            run => !self.native_catalog_refresh.complete_listings.covers(
                &task.agent_id,
                &task.workspace_root,
                &run,
            ),
        }
    }

    /// Lists the Task's workspace once, completely. A change it finds is recorded as the
    /// Task's reload requirement, exactly as any other listing records it.
    pub(super) fn observe_unwatched_history(&self, task: &TaskRecord) -> UnwatchedHistory {
        let started_at = Instant::now();
        let operation_id = uuid::Uuid::new_v4().to_string();
        crate::logging::info(
            "native_session_open_listing_started",
            serde_json::json!({
                "operation": "task/open/listing", "operation_id": operation_id, "attempt": 1,
                "task_id": task.task_id, "agent_id": task.agent_id,
            }),
        );
        let project_id = crate::projects::project_id_for_workspace(
            task.project_root.as_deref().unwrap_or(&task.workspace_root),
        );
        let listing = self
            .store
            .list_all_task_records_strict()
            .map_err(super::protocol_error_from_runtime)
            .and_then(|task_records| {
                self.refresh_native_session_context(
                    &task.agent_id,
                    project_id.as_str(),
                    &task.workspace_root,
                    CatalogDemand::whole_history(true),
                    &task_records,
                    &operation_id,
                )
            });
        let error_kind = listing.as_ref().err().map(|error| error.code);
        let history = match listing {
            _ if self.task_history_removed(&task.task_id) => UnwatchedHistory::Removed,
            Ok(listing) if listing.complete => {
                self.store
                    .read_task(&task.task_id)
                    .map_or(UnwatchedHistory::Unknown, |task| {
                        task.native_session_reload_requirement
                            .map_or(UnwatchedHistory::Unchanged, UnwatchedHistory::Changed)
                    })
            }
            Ok(_) | Err(_) => UnwatchedHistory::Unknown,
        };
        crate::logging::info(
            "native_session_open_listing_completed",
            serde_json::json!({
                "operation": "task/open/listing", "operation_id": operation_id, "attempt": 1,
                "task_id": task.task_id, "agent_id": task.agent_id,
                "outcome": match &history {
                    UnwatchedHistory::Unchanged => "unchanged",
                    UnwatchedHistory::Changed(_) => "changed",
                    UnwatchedHistory::Unknown => "unknown",
                    UnwatchedHistory::Removed => "removed",
                },
                "error_kind": error_kind,
                "duration_ms": started_at.elapsed().as_millis(),
            }),
        );
        history
    }
}
