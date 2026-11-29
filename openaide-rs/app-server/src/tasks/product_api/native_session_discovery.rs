use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use openaide_app_server_protocol::errors::ProtocolError;

use crate::agent::AgentListSessionsRequest;
use crate::native_sessions::catalog::NativeSessionRef;
use crate::projects::ProjectIdentity;
use crate::protocol::errors::RuntimeError;

use super::session_cursor::OpaqueSessionCursor;
use super::{protocol_error_from_runtime, TaskProductApi};

/// What one discovery run was asked to find.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CatalogDemand {
    /// Pagination of a context stops once it has this many unowned, unarchived rows.
    pub(super) target_row_count: usize,
    /// Whether the run may start stopped Agents. Otherwise it skips them: a skipped Agent
    /// was not scanned, so its rows and completeness stay as they were.
    pub(super) wakes_agents: bool,
}

impl CatalogDemand {
    pub(super) fn whole_history(wakes_agents: bool) -> Self {
        Self {
            target_row_count: usize::MAX,
            wakes_agents,
        }
    }

    /// The demand that satisfies both.
    pub(super) fn joined_with(self, other: Self) -> Self {
        Self {
            target_row_count: self.target_row_count.max(other.target_row_count),
            wakes_agents: self.wakes_agents || other.wakes_agents,
        }
    }
}

impl TaskProductApi {
    /// Discovers the demanded history of every known Project workspace and enabled Agent.
    ///
    /// ACP's cwd filter is exact, so roots, available worktrees, and historical Task
    /// workspaces are independent discovery contexts. This avoids making a sparse Project
    /// paginate through another Project's entire Agent history.
    #[cfg(test)]
    pub(super) fn refresh_native_session_project_trees(
        &self,
        project_filter: Option<&str>,
        target_row_count: Option<usize>,
    ) -> Result<(), ProtocolError> {
        self.refresh_native_session_project_trees_with_id(
            project_filter,
            CatalogDemand {
                target_row_count: target_row_count.unwrap_or(usize::MAX),
                wakes_agents: true,
            },
            &uuid::Uuid::new_v4().to_string(),
        )
    }

    pub(super) fn refresh_native_session_project_trees_with_id(
        &self,
        project_filter: Option<&str>,
        demand: CatalogDemand,
        refresh_id: &str,
    ) -> Result<(), ProtocolError> {
        let projects = self.configured_projects.projects();
        let task_records = self
            .store
            .list_all_task_records_strict()
            .map_err(protocol_error_from_runtime)?;
        let mut project_workspaces = projects
            .iter()
            .map(|project| {
                (
                    project.project_id.as_str().to_string(),
                    project.workspace_root.clone(),
                )
            })
            .collect::<HashSet<_>>();
        for project in &projects {
            if let Ok(Some(repository)) = self
                .worktrees
                .refresh_project(Path::new(&project.workspace_root))
            {
                project_workspaces.extend(
                    repository
                        .repository
                        .worktrees
                        .into_iter()
                        .filter(|worktree| {
                            !worktree.forgotten
                                && worktree.availability
                                    == openaide_app_server_protocol::worktree::WorktreeAvailability::Available
                        })
                        .map(|worktree| {
                            (project.project_id.as_str().to_string(), worktree.path)
                        }),
                );
            }
        }
        // Historical Tasks remain valid discovery roots even when no shell is
        // currently advertising their Project. Explicitly removed Projects are
        // excluded so a refresh cannot resurrect them.
        for task in task_records.iter().filter(|task| !task.tombstoned) {
            let project_root = task.project_root.as_deref().unwrap_or(&task.workspace_root);
            let project = ProjectIdentity::from_workspace_root(project_root);
            if self.configured_projects.is_removed(&project.project_id) {
                continue;
            }
            project_workspaces.insert((
                project.project_id.as_str().to_string(),
                project.workspace_root,
            ));
            project_workspaces.insert((
                project.project_id.as_str().to_string(),
                task.workspace_root.clone(),
            ));
        }
        let mut selected_project_ids = projects
            .iter()
            .filter(|project| {
                project_filter.is_none_or(|filter| project.project_id.as_str() == filter)
            })
            .map(|project| project.project_id.as_str().to_string())
            .collect::<HashSet<_>>();
        selected_project_ids.extend(
            project_workspaces
                .iter()
                .filter(|(project_id, _)| project_filter.is_none_or(|filter| project_id == filter))
                .map(|(project_id, _)| project_id.clone()),
        );
        if project_filter.is_some_and(|project_id| !selected_project_ids.contains(project_id)) {
            return Err(super::internal_error(
                "Project disappeared during session discovery",
            ));
        }
        let agents = self.agent_registry.summaries();
        let selected_workspaces = project_workspaces
            .iter()
            .filter(|(project_id, _)| project_filter.is_none_or(|filter| project_id == filter))
            .cloned()
            .collect::<Vec<_>>();
        let mut outcomes = Vec::with_capacity(agents.len() * selected_workspaces.len());
        let mut first_error = None;
        // Workspace-major, so consecutive contexts alternate Agents: workers that take
        // the next context rarely wait on an Agent already at its listing cap.
        let contexts = selected_workspaces
            .iter()
            .flat_map(|(project_id, workspace_root)| {
                agents
                    .iter()
                    .map(move |agent| (&agent.id, project_id, workspace_root))
            })
            .collect::<Vec<_>>();
        // Agents this run found stopped, so their remaining contexts are not asked again.
        let stopped_agents = std::sync::Mutex::new(HashSet::new());
        let next_context = std::sync::atomic::AtomicUsize::new(0);
        let agent_results = std::thread::scope(|scope| {
            // Start the bounded worker set before joining any worker. Joining a lazy
            // spawn iterator serializes discovery and keeps Navigation busy for minutes.
            let workers = (0..contexts
                .len()
                .min(super::list_sessions::MAX_CONCURRENT_CATALOG_LISTINGS))
                .map(|_| {
                    scope.spawn(|| {
                        let mut agent_outcomes = Vec::with_capacity(selected_workspaces.len());
                        let mut agent_error = None;
                        while let Some((agent_id, project_id, workspace_root)) = contexts
                            .get(next_context.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                        {
                            if stopped_agents
                                .lock()
                                .expect("stopped Agents poisoned")
                                .contains(agent_id)
                            {
                                agent_outcomes
                                    .push(NativeSessionContextRefresh::skipped(project_id));
                                continue;
                            }
                            match self.refresh_native_session_context(
                                agent_id,
                                project_id,
                                workspace_root,
                                demand,
                                &task_records,
                                refresh_id,
                            ) {
                                Ok(outcome) => {
                                    if outcome.skipped {
                                        stopped_agents
                                            .lock()
                                            .expect("stopped Agents poisoned")
                                            .insert(*agent_id);
                                    }
                                    agent_outcomes.push(outcome);
                                }
                                Err(error) => {
                                    agent_error.get_or_insert(error);
                                }
                            }
                        }
                        (agent_outcomes, agent_error)
                    })
                })
                .collect::<Vec<_>>();
            workers
                .into_iter()
                .map(|worker| worker.join())
                .collect::<Vec<_>>()
        });
        for result in agent_results {
            match result {
                Ok((agent_outcomes, agent_error)) => {
                    outcomes.extend(agent_outcomes);
                    if let Some(error) = agent_error {
                        first_error.get_or_insert(error);
                    }
                }
                Err(_) => {
                    first_error.get_or_insert_with(|| {
                        super::internal_error("Native Session refresh worker panicked")
                    });
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }

        let mut discovered_counts = HashMap::<String, usize>::new();
        let mut projects_with_more = HashSet::<String>::new();
        let mut projects_with_skipped_agents = HashSet::<String>::new();
        for outcome in outcomes {
            if outcome.skipped {
                projects_with_skipped_agents.insert(outcome.project_id.clone());
            }
            discovered_counts
                .entry(outcome.project_id.clone())
                .and_modify(|count| *count = count.saturating_add(outcome.discovered_count))
                .or_insert(outcome.discovered_count);
            if outcome.has_more {
                projects_with_more.insert(outcome.project_id);
            }
        }
        self.native_catalog_refresh.mark_projects_exhausted(
            selected_project_ids
                .iter()
                .filter(|project_id| !projects_with_more.contains(*project_id))
                // A skipped Agent proves nothing, so the next request asks it again.
                .filter(|project_id| !projects_with_skipped_agents.contains(*project_id)),
        );
        for project_id in selected_project_ids {
            let has_more = projects_with_more.contains(&project_id);
            if self
                .native_catalog
                .set_project_has_more(&project_id, has_more)
            {
                self.task_notifier
                    .navigation_project_entries_changed(project_id.clone());
            }
            crate::logging::info(
                "native_session_project_tree_refreshed",
                serde_json::json!({
                    "project_id": project_id,
                    "discovered_count": discovered_counts.get(&project_id).copied().unwrap_or(0),
                    "skipped_agents": projects_with_skipped_agents.contains(&project_id),
                }),
            );
        }
        Ok(())
    }

    pub(super) fn refresh_native_session_context(
        &self,
        agent_id: &str,
        project_id: &str,
        workspace_root: &str,
        demand: CatalogDemand,
        task_records: &[crate::storage::records::TaskRecord],
        refresh_id: &str,
    ) -> Result<NativeSessionContextRefresh, ProtocolError> {
        let started_at = Instant::now();
        let context_id = uuid::Uuid::new_v4().to_string();
        crate::logging::info(
            "native_session_context_refresh_started",
            serde_json::json!({
                "operation": "agent/list_sessions/context",
                "operation_id": context_id, "refresh_id": refresh_id, "attempt": 1,
                "agent_id": agent_id,
                "project_id": project_id,
                "target_row_count": demand.target_row_count,
                "wakes_agents": demand.wakes_agents,
            }),
        );
        let owned_sessions = task_records
            .iter()
            .filter_map(|task| {
                task.agent_session_id
                    .as_ref()
                    .map(|session_id| (task.agent_id.as_str(), session_id.as_str()))
            })
            .collect::<HashSet<_>>();
        let mut cursor = OpaqueSessionCursor::new(None);
        let reconciliation =
            self.capture_session_reconciliation(agent_id, project_id, workspace_root, task_records);
        let mut seen_session_ids = HashSet::new();
        let mut visible_session_ids = HashSet::new();
        let mut page_count = 0_usize;
        let mut has_more = false;
        let mut complete = false;
        let mut skipped = false;
        let mut stop_reason = "error";
        let outcome = (|| {
            loop {
                // Healthy pages are summarized by the context terminal event; the Agent
                // listing logs each page's boundary crossing under this operation id.
                let page_id = uuid::Uuid::new_v4().to_string();
                let page_started = Instant::now();
                let listed = self.native_catalog_refresh.list_sessions(
                    &self.agent_gateway,
                    AgentListSessionsRequest {
                        wakes_agent: demand.wakes_agents,
                        operation_id: page_id.clone(),
                        agent_id: agent_id.to_string(),
                        cwd: Some(workspace_root.to_string()),
                        cursor: cursor.current(),
                    },
                );
                if matches!(listed, Err(RuntimeError::AgentStopped(_))) {
                    skipped = true;
                    stop_reason = "agent_stopped";
                    break;
                }
                let page_outcome: Result<_, ProtocolError> = (|| {
                    let result = listed.map_err(protocol_error_from_runtime)?;
                    page_count = page_count.saturating_add(1);
                    let mut new_identity_count = 0_usize;
                    for session in &result.sessions {
                        if !seen_session_ids.insert(session.session_id.clone()) {
                            continue;
                        }
                        new_identity_count = new_identity_count.saturating_add(1);
                        let reference = NativeSessionRef::new(agent_id, &session.session_id);
                        if !owned_sessions.contains(&(agent_id, session.session_id.as_str()))
                            && !self.native_catalog.is_archived(&reference)
                        {
                            visible_session_ids.insert(session.session_id.clone());
                        }
                    }
                    self.record_native_catalog_page(
                        project_id,
                        agent_id,
                        workspace_root,
                        &result.sessions,
                        reconciliation.generation,
                    )?;
                    self.reconcile_native_session_activity(
                        agent_id,
                        workspace_root,
                        &result.sessions,
                        task_records,
                    )?;
                    Ok((result, new_identity_count))
                })();
                if let Err(error) = &page_outcome {
                    crate::logging::warn(
                        "native_session_context_page_failed",
                        serde_json::json!({
                            "operation": "agent/list_sessions/page", "operation_id": page_id,
                            "context_id": context_id, "refresh_id": refresh_id, "attempt": 1,
                            "outcome": "failed", "page_number": page_count + 1,
                            "duration_ms": page_started.elapsed().as_millis(),
                            "error_kind": &error.code,
                            "eligible_count": visible_session_ids.len(),
                        }),
                    );
                }
                let (result, new_identity_count) = page_outcome?;
                // A local cycle/no-progress stop is not the Agent's terminal cursor.
                // Empty terminal pages are valid completion evidence, including empty histories.
                if result.next_cursor.is_none() {
                    complete = true;
                    stop_reason = "exhausted";
                    break;
                }
                let next_cursor = cursor.advance(result.next_cursor);
                if new_identity_count == 0 {
                    stop_reason = "no_progress";
                    break;
                }
                if visible_session_ids.len() >= demand.target_row_count {
                    has_more = next_cursor.is_some();
                    stop_reason = "visible_target";
                    break;
                }
                if next_cursor.is_none() {
                    stop_reason = "cursor_cycle";
                    break;
                }
            }
            if complete {
                self.reconcile_completed_session_scan(
                    reconciliation,
                    &seen_session_ids,
                    project_id,
                )?;
                self.native_catalog_refresh.complete_listings.record(
                    agent_id,
                    workspace_root,
                    self.agent_gateway.process_run(agent_id),
                );
            }
            Ok(NativeSessionContextRefresh {
                project_id: project_id.to_string(),
                discovered_count: seen_session_ids.len(),
                has_more,
                complete,
                skipped,
            })
        })();
        let fields = serde_json::json!({
            "operation": "agent/list_sessions/context",
            "operation_id": context_id, "refresh_id": refresh_id, "attempt": 1,
            "outcome": match &outcome {
                Ok(_) if skipped => "skipped",
                Ok(_) => "completed",
                Err(_) => "failed",
            },
            "error_kind": outcome.as_ref().err().map(|error: &ProtocolError| &error.code),
            "stop_reason": stop_reason,
            "agent_id": agent_id,
            "project_id": project_id,
            "duration_ms": started_at.elapsed().as_millis(),
            "page_count": page_count,
            "observed_session_count": seen_session_ids.len(),
            "visible_session_count": visible_session_ids.len(),
            "has_more": has_more,
            "complete": complete,
        });
        if outcome.is_ok() {
            crate::logging::info("native_session_context_refresh_completed", fields);
        } else {
            crate::logging::warn("native_session_context_refresh_failed", fields);
        }
        outcome
    }
}

pub(super) struct NativeSessionContextRefresh {
    project_id: String,
    discovered_count: usize,
    has_more: bool,
    /// The Agent reported every session of this workspace.
    pub(super) complete: bool,
    /// The Agent was stopped and the run could not start it.
    skipped: bool,
}

impl NativeSessionContextRefresh {
    fn skipped(project_id: &str) -> Self {
        Self {
            project_id: project_id.to_string(),
            discovered_count: 0,
            has_more: false,
            complete: false,
            skipped: true,
        }
    }
}
