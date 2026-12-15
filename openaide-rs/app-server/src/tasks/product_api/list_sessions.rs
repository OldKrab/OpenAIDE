use openaide_app_server_protocol::agent::{
    AgentListSessionsParams, AgentListSessionsResult, AgentListedSession,
};
use openaide_app_server_protocol::errors::ProtocolError;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::agent::{AgentListSessionsRequest, AgentSessionKey};
use crate::native_sessions::catalog::{NativeSessionObservation, NativeSessionRef};
use crate::protocol::model::TaskStatus;
use crate::storage::records::{TaskLifecycle, TaskRecord};
use crate::tasks::mutation::{TaskCommitOptions, TaskMutationResult};

use super::session_cursor::OpaqueSessionCursor;
use super::{
    protocol_error_from_runtime, AgentListSessionsWorkflow, NativeCatalogRefreshRequester,
    TaskProductApi,
};

#[derive(Clone, Default)]
pub(super) struct NativeCatalogRefreshCoordinator {
    state: Arc<Mutex<NativeCatalogRefreshState>>,
    listing_slots: Arc<(Mutex<ListingSlots>, Condvar)>,
}

pub(super) const MAX_CONCURRENT_CATALOG_LISTINGS: usize = 20;

/// One Agent answers its listings from one adapter process, whose request timeout
/// starts at dispatch. Waiting here instead of in the adapter keeps a refresh over
/// many workspaces from timing out its own later listings.
pub(super) const MAX_CONCURRENT_AGENT_LISTINGS: usize = 4;
/// A shorter wait for a listing slot does not explain visible latency.
const LISTING_QUEUE_WAIT_LOG_MS: u128 = 100;

/// Listings in flight, in total and by Agent.
#[derive(Default)]
struct ListingSlots {
    total: usize,
    by_agent: HashMap<String, usize>,
}

impl ListingSlots {
    fn has_room_for(&self, agent_id: &str) -> bool {
        self.total < MAX_CONCURRENT_CATALOG_LISTINGS
            && self.by_agent.get(agent_id).copied().unwrap_or_default()
                < MAX_CONCURRENT_AGENT_LISTINGS
    }
}

/// How long after an App Server write the Agent's listed timestamp may still trail it.
const OWN_ACTIVITY_TOLERANCE_MS: i128 = 5_000;

/// A permit spans one Agent request; unwinding also releases capacity.
struct CatalogListingPermit<'a> {
    slots: &'a (Mutex<ListingSlots>, Condvar),
    agent_id: &'a str,
}

impl Drop for CatalogListingPermit<'_> {
    fn drop(&mut self) {
        let mut slots = self.slots.0.lock().expect("catalog listing slots poisoned");
        slots.total -= 1;
        if let Some(active) = slots.by_agent.get_mut(self.agent_id) {
            *active -= 1;
            if *active == 0 {
                slots.by_agent.remove(self.agent_id);
            }
        }
        drop(slots);
        // Waiters differ in which Agent they need room for, so wake them all.
        self.slots.1.notify_all();
    }
}

#[derive(Default)]
struct NativeCatalogRefreshState {
    exhausted_project_ids: HashSet<String>,
    /// How many rows each Project's Agent listings were read to by a run that succeeded, since
    /// the last ordinary refresh. A deepening no deeper than this lists nothing: re-expanding a
    /// collapsed Project raises its target back to rows that were already listed.
    listed_depths: HashMap<String, usize>,
    // TODO: unify global and Project demand by Agent plus canonical workspace;
    // separate coordinators can still repeat a context during overlapping refreshes.
    /// Projects with a deepening run in flight. Their target lives on the demand board.
    deepening_projects: HashSet<String>,
    running: bool,
    startup_requested: bool,
    /// A sleeping Agent cannot prove that an earlier partial listing is now complete.
    pending_history: HashMap<String, HashSet<String>>,
    /// Who asked during the current run, so the run that answers them can name its cause.
    trailing_requester: Option<NativeCatalogRefreshRequester>,
    last_run_started_at: Option<Instant>,
}

impl NativeCatalogRefreshCoordinator {
    /// All discovery entry points share the same process-wide request budget.
    pub(super) fn list_sessions(
        &self,
        gateway: &crate::agent::gateway::AgentGateway,
        request: AgentListSessionsRequest,
    ) -> Result<
        crate::protocol::model::AgentListSessionsResult,
        crate::protocol::errors::RuntimeError,
    > {
        let started_at = Instant::now();
        let operation_id = request.operation_id.clone();
        let agent_id = request.agent_id.clone();
        let has_cursor = request.cursor.is_some();
        let (slots, available) = &*self.listing_slots;
        let mut slots = available
            .wait_while(
                slots.lock().expect("catalog listing slots poisoned"),
                |slots| !slots.has_room_for(&agent_id),
            )
            .expect("catalog listing slots poisoned");
        slots.total += 1;
        *slots.by_agent.entry(agent_id.clone()).or_default() += 1;
        drop(slots);
        let _permit = CatalogListingPermit {
            slots: &self.listing_slots,
            agent_id: &agent_id,
        };
        let queue_ms = started_at.elapsed().as_millis();
        let result = gateway.list_sessions(request);
        if matches!(
            result,
            Err(crate::protocol::errors::RuntimeError::AgentStopped(_))
        ) {
            return result;
        }
        // The Agent listing logs every page; this layer adds only the shared-budget
        // wait and the failure, so a healthy refresh stays quiet.
        let fields = serde_json::json!({
            "operation": "agent/list_sessions/page", "operation_id": operation_id,
            "agent_id": agent_id, "attempt": 1, "has_cursor": has_cursor,
            "outcome": if result.is_ok() { "completed" } else { "failed" },
            "queue_ms": queue_ms, "duration_ms": started_at.elapsed().as_millis(),
            "returned_count": result.as_ref().ok().map(|page| page.sessions.len()),
            "error_kind": result.as_ref().err().map(|error| error.reason()),
        });
        if result.is_err() {
            crate::logging::warn("native_session_page_failed", fields);
        } else if queue_ms >= LISTING_QUEUE_WAIT_LOG_MS {
            crate::logging::info("native_session_page_queued", fields);
        }
        result
    }

    /// Whether a periodic refresh would add anything. Every run counts, not only periodic
    /// ones: a run started for a returning client already satisfies a timer that came due
    /// while nobody was subscribed.
    pub(super) fn periodic_refresh_due(&self, interval: Duration) -> bool {
        let state = self
            .state
            .lock()
            .expect("Native Session catalog refresh state poisoned");
        !state.running
            && state
                .last_run_started_at
                .is_none_or(|started_at| started_at.elapsed() >= interval)
    }

    pub(super) fn record_run_started(&self) {
        self.state
            .lock()
            .expect("Native Session catalog refresh state poisoned")
            .last_run_started_at = Some(Instant::now());
    }

    #[cfg(test)]
    pub(super) fn is_running(&self) -> bool {
        self.state
            .lock()
            .expect("Native Session catalog refresh state poisoned")
            .running
    }

    #[cfg(test)]
    pub(super) fn trailing_run_requested(&self) -> bool {
        self.state
            .lock()
            .expect("Native Session catalog refresh state poisoned")
            .trailing_requester
            .is_some()
    }

    /// Startup is the first subscription with actual history demand, per App Server.
    pub(super) fn first_subscription(&self) -> bool {
        let mut state = self
            .state
            .lock()
            .expect("Native Session catalog refresh state poisoned");
        !std::mem::replace(&mut state.startup_requested, true)
    }

    /// Only replace depth information for providers that actually answered.
    pub(super) fn update_pending_history(
        &self,
        project: &str,
        enabled: &HashSet<String>,
        listed: &HashSet<String>,
        more: HashSet<String>,
    ) -> bool {
        let mut state = self
            .state
            .lock()
            .expect("Native Session catalog refresh state poisoned");
        let pending = state.pending_history.entry(project.to_owned()).or_default();
        pending.retain(|id| enabled.contains(id) && !listed.contains(id));
        pending.extend(more);
        !pending.is_empty()
    }

    fn begin_ordinary_refresh(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Native Session catalog refresh state poisoned");
        state.exhausted_project_ids.clear();
        state.listed_depths.clear();
    }

    /// The depth a succeeded run listed this Project to, or `None` when no run has since the
    /// last ordinary refresh.
    fn listed_depth(&self, project_id: &str) -> Option<usize> {
        self.state
            .lock()
            .expect("Native Session catalog refresh state poisoned")
            .listed_depths
            .get(project_id)
            .copied()
    }

    /// Records the targets a succeeded run listed its Projects to; a depth only grows.
    pub(super) fn record_listed_depths(&self, depths: impl IntoIterator<Item = (String, usize)>) {
        let mut state = self
            .state
            .lock()
            .expect("Native Session catalog refresh state poisoned");
        for (project_id, depth) in depths {
            let listed = state.listed_depths.entry(project_id).or_default();
            *listed = (*listed).max(depth);
        }
    }

    fn project_is_exhausted(&self, project_id: &str) -> bool {
        self.state
            .lock()
            .expect("Native Session catalog refresh state poisoned")
            .exhausted_project_ids
            .contains(project_id)
    }

    pub(super) fn mark_projects_exhausted<'a>(
        &self,
        project_ids: impl IntoIterator<Item = &'a String>,
    ) {
        self.state
            .lock()
            .expect("Native Session catalog refresh state poisoned")
            .exhausted_project_ids
            .extend(project_ids.into_iter().cloned());
    }
}

impl TaskProductApi {
    /// Deepens one Project's discovery, because a view now wants more history rows than were
    /// discovered. The dispatcher calls this from inside whatever commit made the view grow, so
    /// it only starts a thread and takes no lock a commit could hold.
    pub(crate) fn request_native_session_discovery_deepening(&self, project_id: &str) {
        self.request_native_session_catalog_refresh_for_project(
            openaide_app_server_protocol::ids::ProjectId::from(project_id.to_string()),
        );
    }

    /// Starts the periodic refresh unless a run is active or started within `interval`.
    pub(crate) fn request_due_native_session_catalog_refresh(&self, interval: Duration) {
        if self.native_catalog_refresh.periodic_refresh_due(interval) {
            self.request_native_session_catalog_refresh(NativeCatalogRefreshRequester::Periodic);
        }
    }

    /// Coalesces catalog work while preserving one trailing refresh requested during a run.
    pub(crate) fn request_native_session_catalog_refresh(
        &self,
        requester: NativeCatalogRefreshRequester,
    ) {
        self.native_catalog_refresh.begin_ordinary_refresh();
        {
            let mut state = self
                .native_catalog_refresh
                .state
                .lock()
                .expect("Native Session catalog refresh state poisoned");
            if state.running {
                // A background notification must not swallow an explicit refresh.
                use NativeCatalogRefreshRequester::{ClientRefresh, NavigationSubscribed};
                state.trailing_requester = Some(match (state.trailing_requester, requester) {
                    (Some(ClientRefresh), _) | (_, ClientRefresh) => ClientRefresh,
                    (Some(NavigationSubscribed), _) => NavigationSubscribed,
                    _ => requester,
                });
                return;
            }
            state.running = true;
        }

        let loading_projects = self.native_catalog.discovery().demanded_projects();
        self.set_projects_loading(&loading_projects, true);

        let api = self.clone();
        let mut requester = requester;
        std::thread::spawn(move || loop {
            let started_at = Instant::now();
            let operation_id = uuid::Uuid::new_v4().to_string();
            api.native_catalog_refresh.record_run_started();
            crate::logging::info(
                "native_session_catalog_refresh_started",
                serde_json::json!({ "operation": "agent/list_sessions", "operation_id": operation_id, "requester": requester.as_str(), "attempt": 1 }),
            );
            let refresh = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                api.refresh_native_session_project_trees_with_id(
                    None,
                    Some(requester),
                    &operation_id,
                )
            }))
            .unwrap_or_else(|_| {
                Err(super::internal_error(
                    "Native Session refresh worker failed",
                ))
            });
            let mut state = api
                .native_catalog_refresh
                .state
                .lock()
                .expect("Native Session catalog refresh state poisoned");
            match refresh {
                Ok(()) => {
                    crate::logging::info(
                        "native_session_catalog_refresh_completed",
                        serde_json::json!({
                            "operation": "agent/list_sessions",
                            "operation_id": operation_id,
                            "attempt": 1,
                            "outcome": "completed",
                            "trailing_run_requested": state.trailing_requester.is_some(),
                            "duration_ms": started_at.elapsed().as_millis(),
                        }),
                    );
                }
                Err(error) => {
                    crate::logging::warn(
                        "native_session_catalog_refresh_failed",
                        serde_json::json!({
                            "operation": "agent/list_sessions",
                            "operation_id": operation_id,
                            "attempt": 1,
                            "outcome": "failed",
                            "trailing_run_requested": state.trailing_requester.is_some(),
                            "duration_ms": started_at.elapsed().as_millis(),
                            "error_kind": error.code,
                        }),
                    );
                }
            }
            if let Some(next) = state.trailing_requester.take() {
                requester = next;
                continue;
            }
            state.running = false;
            drop(state);
            api.set_projects_loading(&loading_projects, false);
            break;
        });
    }

    fn request_native_session_catalog_refresh_for_project(
        &self,
        project_id: openaide_app_server_protocol::ids::ProjectId,
    ) {
        // An exhaustive scan is authoritative until the next ordinary refresh. Archive and
        // Restore only reclassify cached entries, so repeating Agent pagination cannot reveal
        // another row and is particularly expensive for large histories.
        if self
            .native_catalog_refresh
            .project_is_exhausted(project_id.as_str())
        {
            crate::logging::info(
                "native_session_project_catalog_refresh_skipped",
                serde_json::json!({
                    "operation": "agent/list_sessions/project",
                    "project_id": project_id.as_str(),
                    "reason": "history_exhausted",
                }),
            );
            self.native_catalog
                .discovery()
                .set_undiscovered(project_id.as_str(), false);
            return;
        }
        let target_row_count = self
            .native_catalog
            .discovery()
            .target(project_id.as_str())
            .unwrap_or_default();
        if let Some(listed_row_count) = self
            .native_catalog_refresh
            .listed_depth(project_id.as_str())
            .filter(|listed| target_row_count <= *listed)
        {
            crate::logging::info(
                "native_session_project_catalog_refresh_skipped",
                serde_json::json!({
                    "operation": "agent/list_sessions/project",
                    "project_id": project_id.as_str(),
                    "reason": "depth_already_listed",
                    "target_row_count": target_row_count,
                    "listed_row_count": listed_row_count,
                }),
            );
            return;
        }
        {
            let mut state = self
                .native_catalog_refresh
                .state
                .lock()
                .expect("Native Session catalog refresh state poisoned");
            if !state
                .deepening_projects
                .insert(project_id.as_str().to_string())
            {
                // The running worker re-reads the target when it finishes a pass.
                return;
            }
        }
        self.set_projects_loading(&[project_id.as_str().to_string()], true);
        let api = self.clone();
        std::thread::spawn(move || loop {
            let target_row_count = api
                .native_catalog
                .discovery()
                .target(project_id.as_str())
                .unwrap_or_default();
            let started_at = Instant::now();
            let operation_id = uuid::Uuid::new_v4().to_string();
            crate::logging::info(
                "native_session_project_catalog_refresh_started",
                serde_json::json!({
                    "operation": "agent/list_sessions/project",
                    "operation_id": operation_id, "attempt": 1,
                    "project_id": project_id.as_str(),
                    "target_row_count": target_row_count,
                }),
            );
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                api.refresh_native_session_project_trees_with_id(
                    Some(project_id.as_str()),
                    None,
                    &operation_id,
                )
            }))
            .unwrap_or_else(|_| {
                Err(super::internal_error(
                    "Native Session refresh worker failed",
                ))
            });
            let outcome = if let Err(error) = result {
                crate::logging::warn(
                    "native_session_project_catalog_refresh_failed",
                    serde_json::json!({
                        "project_id": project_id.as_str(),
                        "operation_id": operation_id, "attempt": 1,
                        "error_kind": error.code,
                    }),
                );
                "failed"
            } else {
                "completed"
            };
            crate::logging::info(
                "native_session_project_catalog_refresh_completed",
                serde_json::json!({
                    "operation": "agent/list_sessions/project",
                    "operation_id": operation_id, "attempt": 1,
                    "project_id": project_id.as_str(),
                    "target_row_count": target_row_count,
                    "outcome": outcome,
                    "duration_ms": started_at.elapsed().as_millis(),
                }),
            );
            let mut state = api
                .native_catalog_refresh
                .state
                .lock()
                .expect("Native Session catalog refresh state poisoned");
            if api
                .native_catalog
                .discovery()
                .target(project_id.as_str())
                .unwrap_or_default()
                > target_row_count
            {
                continue;
            }
            state.deepening_projects.remove(project_id.as_str());
            drop(state);
            api.set_projects_loading(&[project_id.as_str().to_string()], false);
            break;
        });
    }

    pub(super) fn set_projects_loading(&self, project_ids: &[String], loading: bool) {
        for project_id in project_ids {
            self.native_catalog
                .discovery()
                .set_loading(project_id, loading);
        }
    }

    #[cfg(test)]
    pub(super) fn refresh_native_session_catalogs(&self) -> Result<(), ProtocolError> {
        self.demand_every_project_for_test(20);
        self.refresh_native_session_project_trees(None)
    }

    /// Advances idle owned Task activity from listing and records possible external changes
    /// without replacing an active attachment. In-progress Tasks keep the OpenAIDE-owned
    /// activity clock: listing often reports "now" as a live heartbeat, and applying it
    /// reshuffles Navigation among concurrent in-progress Tasks. Catalog timestamps cannot
    /// distinguish history from option/title changes, so replay remains an explicit Task action.
    pub(super) fn reconcile_native_session_activity(
        &self,
        agent_id: &str,
        workspace_root: &str,
        sessions: &[crate::protocol::model::AgentListedSession],
        task_records: &[TaskRecord],
    ) -> Result<(), ProtocolError> {
        let metadata = sessions
            .iter()
            .map(|session| (&session.session_id, session))
            .collect::<std::collections::HashMap<_, _>>();
        for record in task_records.iter().filter(|task| {
            !task.tombstoned
                && task.agent_id == agent_id
                && task.workspace_root == workspace_root
                && task
                    .agent_session_id
                    .as_ref()
                    .is_some_and(|session_id| metadata.contains_key(session_id))
        }) {
            let expected_session_id = record
                .agent_session_id
                .clone()
                .expect("matched Task has a Native Session");
            let session = metadata[&expected_session_id];
            let native_activity = [
                session.last_activity.as_deref(),
                session.updated_at.as_deref(),
            ]
            .into_iter()
            .flatten()
            .filter_map(|value| crate::time::activity_millis(value).map(|time| (time, value)))
            .max_by_key(|(time, _)| *time)
            .map(|(_, value)| value.to_string());
            let native_time = native_activity
                .as_deref()
                .and_then(crate::time::activity_millis);
            let local_history_time = self
                .store
                .local_history_updated_at(&record.task_id)
                .ok()
                .as_deref()
                .and_then(crate::time::activity_millis);
            let reload_requirement_changed = std::cell::Cell::new(false);
            let own_operation_time = std::cell::Cell::new(None);
            self.mutations
                .commit_existing_task(&record.task_id, TaskCommitOptions::metadata(), |ctx| {
                    let task = ctx.task_mut();
                    if task.tombstoned
                        || task.agent_id != agent_id
                        || task.workspace_root != workspace_root
                        || task.agent_session_id.as_deref() != Some(expected_session_id.as_str())
                    {
                        return Ok(TaskMutationResult::Unchanged);
                    }
                    // The App Server's own writes are the baseline: history it stored and
                    // session requests it issued. Agent activity shortly after either is
                    // that Agent's bookkeeping for them, not a change made elsewhere.
                    let own_time = task
                        .native_session_own_activity_at
                        .as_deref()
                        .and_then(crate::time::activity_millis);
                    own_operation_time.set(own_time);
                    let baseline = local_history_time.max(own_time);
                    let exceeds_baseline = native_time.zip(baseline).map(|(native, baseline)| {
                        native > baseline.saturating_add(OWN_ACTIVITY_TOLERANCE_MS)
                    });
                    let mut changed = false;
                    if let Some(native_activity) = &native_activity {
                        if !task_has_live_work(task)
                            && exceeds_baseline != Some(false)
                            && crate::time::activity_millis(native_activity)
                                .zip(crate::time::activity_millis(&task.last_activity))
                                .is_some_and(|(native, current)| native > current)
                        {
                            task.last_activity = native_activity.clone();
                            changed = true;
                        }
                    }
                    if matches!(task.lifecycle, TaskLifecycle::Open)
                        && matches!(task.status, TaskStatus::Inactive)
                        && task.active_turn_id.is_none()
                        && exceeds_baseline == Some(true)
                        && native_activity.as_ref().is_some_and(|activity| {
                            task.mark_native_session_reload_required(activity.clone())
                        })
                    {
                        reload_requirement_changed.set(true);
                        changed = true;
                    }
                    Ok(if changed {
                        TaskMutationResult::Changed
                    } else {
                        TaskMutationResult::Unchanged
                    })
                })
                .map_err(protocol_error_from_runtime)?;
            if reload_requirement_changed.get() {
                // The gaps show whether a wrong report came from an App Server operation
                // that was never recorded or from Agent activity outside the tolerance.
                crate::logging::info(
                    "native_session_external_activity_detected",
                    serde_json::json!({
                        "task_id": record.task_id,
                        "agent_id": agent_id,
                        "session_id": expected_session_id,
                        "since_own_operation_ms": native_time
                            .zip(own_operation_time.get())
                            .map(|(native, own)| (native - own).to_string()),
                        "since_local_history_ms": native_time
                            .zip(local_history_time)
                            .map(|(native, local)| (native - local).to_string()),
                    }),
                );
                self.publish_history_sync(
                    &record.task_id,
                    self.history_sync.reload_available_snapshot(&record.task_id),
                );
            }
        }
        Ok(())
    }

    fn list_sessions_for_project(
        &self,
        params: AgentListSessionsParams,
    ) -> Result<AgentListSessionsResult, ProtocolError> {
        let project = self
            .project_resolver
            .resolve_task_context(&params.project_id)?;
        self.agent_registry
            .require(params.agent_id.as_str())
            .map_err(protocol_error_from_runtime)?;
        let agent_id = params.agent_id.clone();
        let mut cursor = OpaqueSessionCursor::new(params.cursor);
        let generation = self.native_catalog.observation_generation();
        loop {
            let result = self
                .native_catalog_refresh
                .list_sessions(
                    &self.agent_gateway,
                    AgentListSessionsRequest {
                        wakes_agent: true,
                        operation_id: uuid::Uuid::new_v4().to_string(),
                        agent_id: params.agent_id.as_str().to_string(),
                        cwd: Some(project.workspace_root.clone()),
                        cursor: cursor.current(),
                    },
                )
                .map_err(protocol_error_from_runtime)?;
            let next_cursor = cursor.advance(result.next_cursor);
            let task_records = self
                .store
                .list_all_task_records_strict()
                .map_err(protocol_error_from_runtime)?;
            self.reconcile_native_session_activity(
                params.agent_id.as_str(),
                &project.workspace_root,
                &result.sessions,
                &task_records,
            )?;
            self.record_native_catalog_page(
                project.project_id.as_str(),
                params.agent_id.as_str(),
                &project.workspace_root,
                &result.sessions,
                generation,
            )?;
            let sessions = self
                .unowned_native_sessions(params.agent_id.as_str(), result.sessions, &task_records)?
                .into_iter()
                .map(|session| AgentListedSession {
                    session_id: session.session_id,
                    title: session.title,
                    last_activity: session.last_activity,
                    updated_at: session.updated_at,
                })
                .collect::<Vec<_>>();
            if !sessions.is_empty() || next_cursor.is_none() {
                return Ok(AgentListSessionsResult {
                    agent_id,
                    project_id: project.project_id,
                    project_label: project.label,
                    sessions,
                    next_cursor,
                });
            }
        }
    }

    pub(super) fn record_native_catalog_page(
        &self,
        project_id: &str,
        agent_id: &str,
        workspace_root: &str,
        sessions: &[crate::protocol::model::AgentListedSession],
        generation: u64,
    ) -> Result<(), ProtocolError> {
        self.native_catalog
            .record_page_from_scan(
                project_id,
                workspace_root,
                sessions
                    .iter()
                    .map(|session| NativeSessionObservation {
                        reference: NativeSessionRef::new(agent_id, &session.session_id),
                        title: session.title.clone(),
                        last_activity: session
                            .last_activity
                            .clone()
                            .or_else(|| session.updated_at.clone()),
                    })
                    .collect(),
                Some(generation),
            )
            .map_err(protocol_error_from_runtime)
    }

    fn unowned_native_sessions(
        &self,
        agent_id: &str,
        sessions: Vec<crate::protocol::model::AgentListedSession>,
        records: &[TaskRecord],
    ) -> Result<Vec<crate::protocol::model::AgentListedSession>, ProtocolError> {
        let mut owned: std::collections::HashSet<AgentSessionKey> = records
            .iter()
            .filter(|record| record.agent_id == agent_id)
            .filter_map(|record| {
                record.agent_session_id.as_ref().map(|session_id| {
                    AgentSessionKey::new(record.agent_id.clone(), session_id.clone())
                })
            })
            .collect();
        owned.extend(
            self.preparing_session_ids
                .lock()
                .map_err(|_| {
                    protocol_error_from_runtime(crate::protocol::errors::RuntimeError::Internal(
                        "preparing session ownership lock poisoned".to_string(),
                    ))
                })?
                .iter()
                .cloned(),
        );
        Ok(sessions
            .into_iter()
            .filter(|session| {
                !owned.contains(&AgentSessionKey::new(agent_id, session.session_id.clone()))
            })
            .collect())
    }
}

impl AgentListSessionsWorkflow for TaskProductApi {
    fn list_agent_sessions(
        &self,
        params: AgentListSessionsParams,
    ) -> Result<AgentListSessionsResult, ProtocolError> {
        self.list_sessions_for_project(params)
    }

    fn request_native_session_catalog_refresh(&self, requester: NativeCatalogRefreshRequester) {
        TaskProductApi::request_native_session_catalog_refresh(self, requester)
    }

    fn request_due_native_session_catalog_refresh(&self, interval: Duration) {
        TaskProductApi::request_due_native_session_catalog_refresh(self, interval)
    }

    fn request_native_session_discovery_deepening(&self, project_id: &str) {
        TaskProductApi::request_native_session_discovery_deepening(self, project_id)
    }
}

fn task_has_live_work(task: &TaskRecord) -> bool {
    task.active_turn_id.is_some()
        || matches!(
            task.status,
            TaskStatus::Starting | TaskStatus::Active | TaskStatus::Waiting | TaskStatus::Stopping
        )
}
