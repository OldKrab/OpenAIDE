use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use openaide_app_server_protocol::errors::ProtocolError;

use super::NativeCatalogRefreshRequester;
use crate::agent::{AgentListSessionsRequest, AgentProcessRun};
use crate::protocol::errors::RuntimeError;
#[path = "discovery_wake.rs"]
mod wake;

#[derive(Clone, Copy)]
struct ListingDemand {
    target: usize,
    wake: bool,
}
use crate::native_sessions::catalog::NativeSessionRef;
use crate::projects::ProjectIdentity;

use super::session_cursor::OpaqueSessionCursor;
use super::{protocol_error_from_runtime, TaskProductApi};

impl TaskProductApi {
    /// Discovers a bounded window for every known Project workspace and enabled Agent.
    ///
    /// ACP's cwd filter is exact, so roots, available worktrees, and historical Task
    /// workspaces are independent discovery contexts. This avoids making a sparse Project
    /// paginate through another Project's entire Agent history.
    #[cfg(test)]
    pub(super) fn refresh_native_session_project_trees(
        &self,
        project_filter: Option<&str>,
    ) -> Result<(), ProtocolError> {
        self.refresh_native_session_project_trees_with_id(
            project_filter,
            None,
            &uuid::Uuid::new_v4().to_string(),
        )
    }

    /// Stands in for Tasks views showing every Project known to discovery.
    #[cfg(test)]
    pub(super) fn demand_every_project_for_test(&self, target: usize) {
        let task_records = self.store.list_all_task_records_strict().unwrap();
        let demand = self
            .discovery_workspaces(&self.configured_projects.projects(), &task_records)
            .into_iter()
            .map(|(project_id, _)| (project_id, target))
            .collect();
        self.native_catalog.discovery().replace_demand(demand);
    }

    /// Every (Project, workspace) pair discovery may list: configured roots, their available
    /// worktrees, and the workspaces of historical Tasks whose Project was not removed.
    pub(super) fn discovery_workspaces(
        &self,
        projects: &[crate::projects::ProjectTaskContext],
        task_records: &[crate::storage::records::TaskRecord],
    ) -> HashSet<(String, String)> {
        let mut project_workspaces = projects
            .iter()
            .map(|project| {
                (
                    project.project_id.as_str().to_string(),
                    project.workspace_root.clone(),
                )
            })
            .collect::<HashSet<_>>();
        for project in projects {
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
        // A workspace that is a Project root lists only for that Project. Projects
        // sharing a repository otherwise each claim its sessions through the other's
        // worktree, and the catalog's single owner would follow listing order.
        let project_roots = project_workspaces
            .iter()
            .filter(|(project_id, workspace_root)| {
                crate::projects::project_id_for_workspace(workspace_root).as_str() == project_id
            })
            .map(|(project_id, workspace_root)| (workspace_root.clone(), project_id.clone()))
            .collect::<HashMap<_, _>>();
        project_workspaces.retain(|(project_id, workspace_root)| {
            project_roots
                .get(workspace_root)
                .is_none_or(|owner| owner == project_id)
        });
        project_workspaces
    }

    pub(super) fn refresh_native_session_project_trees_with_id(
        &self,
        project_filter: Option<&str>,
        requester: Option<NativeCatalogRefreshRequester>,
        refresh_id: &str,
    ) -> Result<(), ProtocolError> {
        let projects = self.configured_projects.projects();
        let task_records = self
            .store
            .list_all_task_records_strict()
            .map_err(protocol_error_from_runtime)?;
        let project_workspaces = self.discovery_workspaces(&projects, &task_records);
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
        // Discovery depth is the target the Tasks views publish; a Project no view shows is
        // not listed at all.
        let selected_workspaces = project_workspaces
            .iter()
            .filter(|(project_id, _)| project_filter.is_none_or(|filter| project_id == filter))
            .filter(|(project_id, _)| self.native_catalog.discovery().target(project_id).is_some())
            .cloned()
            .collect::<Vec<_>>();
        // One target per Project for the whole run, so the depth recorded as listed is the one
        // every listing of that Project was asked for.
        let targets = selected_workspaces
            .iter()
            .map(|(project_id, _)| {
                let target = self.native_catalog.discovery().target(project_id);
                (project_id.clone(), target.unwrap_or_default())
            })
            .collect::<HashMap<_, _>>();
        let enabled = agents.iter().map(|a| a.id.clone()).collect::<HashSet<_>>();
        let wake = if targets.is_empty() {
            HashSet::new()
        } else {
            self.discovery_wake_set(requester, &task_records, refresh_id)
        };
        // Avoid dispatching a page for every workspace of a sleeping Agent. The process
        // pool checks again at dispatch to protect against concurrent idle expiry.
        let agents = agents
            .into_iter()
            .filter_map(|agent| {
                let stopped = self.agent_gateway.process_run(&agent.id) == AgentProcessRun::Stopped;
                let may_wake = stopped && wake.contains(&agent.id);
                (!stopped || may_wake).then_some((agent.id, may_wake))
            })
            .collect::<Vec<_>>();
        let mut outcomes = Vec::with_capacity(agents.len() * selected_workspaces.len());
        let mut first_error = None;
        let mut failed_projects = HashSet::<String>::new();
        // Workspace-major, so consecutive contexts alternate Agents: workers that take
        // the next context rarely wait on an Agent already at its listing cap.
        let contexts = selected_workspaces
            .iter()
            .flat_map(|(project_id, workspace_root)| {
                agents
                    .iter()
                    .map(move |agent| (agent, project_id, workspace_root))
            })
            .collect::<Vec<_>>();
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
                        let mut failed_projects = Vec::new();
                        while let Some(((agent_id, wake), project_id, workspace_root)) = contexts
                            .get(next_context.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                        {
                            match self.refresh_native_session_context(
                                agent_id,
                                project_id,
                                workspace_root,
                                ListingDemand {
                                    target: targets.get(*project_id).copied().unwrap_or_default(),
                                    wake: *wake,
                                },
                                &task_records,
                                refresh_id,
                            ) {
                                Ok(outcome) => agent_outcomes.push(outcome),
                                Err(error) => {
                                    failed_projects.push(project_id);
                                    agent_error.get_or_insert(error);
                                }
                            }
                        }
                        (agent_outcomes, agent_error, failed_projects)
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
                Ok((agent_outcomes, agent_error, failed)) => {
                    outcomes.extend(agent_outcomes);
                    failed_projects.extend(failed.into_iter().map(|id| id.to_string()));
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
        // Failure is per Project, so one broken workspace does not mark every group failed.
        for project_id in &selected_project_ids {
            let failed = failed_projects.contains(project_id);
            self.native_catalog
                .discovery()
                .set_failed(project_id, failed);
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        let mut listed = HashMap::<String, HashSet<String>>::new();
        let mut more = HashMap::<String, HashSet<String>>::new();
        let mut skipped = HashSet::new();
        let mut discovered_counts = HashMap::<String, usize>::new();
        for outcome in outcomes {
            let project = outcome.project_id;
            if outcome.skipped {
                skipped.insert((project.clone(), outcome.agent_id.clone()));
            } else {
                listed
                    .entry(project.clone())
                    .or_default()
                    .insert(outcome.agent_id.clone());
            }
            if outcome.has_more {
                more.entry(project.clone())
                    .or_default()
                    .insert(outcome.agent_id);
            }
            *discovered_counts.entry(project).or_default() += outcome.discovered_count;
        }
        // No stopped Agent supplies evidence of exhaustion. Keep any pending pages
        // until the corresponding Agent answers a later listing.
        for (project_id, target) in targets {
            let mut answered = listed.remove(&project_id).unwrap_or_default();
            answered.retain(|id| !skipped.contains(&(project_id.clone(), id.clone())));
            let has_more = self.native_catalog_refresh.update_pending_history(
                &project_id,
                &enabled,
                &answered,
                more.remove(&project_id).unwrap_or_default(),
            );
            if answered.len() == enabled.len() {
                self.native_catalog_refresh
                    .record_listed_depths([(project_id.clone(), target)]);
                if !has_more {
                    self.native_catalog_refresh
                        .mark_projects_exhausted([&project_id]);
                }
            }
            self.native_catalog
                .discovery()
                .set_undiscovered(&project_id, has_more);
            crate::logging::info(
                "native_session_project_tree_refreshed",
                serde_json::json!({
                    "project_id": project_id,
                    "refresh_id": refresh_id, "listed_agents": answered.len(), "skipped_agents": enabled.len() - answered.len(),
                    "discovered_count": discovered_counts.get(&project_id).copied().unwrap_or(0),
                }),
            );
        }
        Ok(())
    }

    fn refresh_native_session_context(
        &self,
        agent_id: &str,
        project_id: &str,
        workspace_root: &str,
        demand: ListingDemand,
        task_records: &[crate::storage::records::TaskRecord],
        refresh_id: &str,
    ) -> Result<NativeSessionContextRefresh, ProtocolError> {
        let started_at = Instant::now();
        let target_row_count = demand.target;
        let context_id = uuid::Uuid::new_v4().to_string();
        crate::logging::info(
            "native_session_context_refresh_started",
            serde_json::json!({
                "operation": "agent/list_sessions/context",
                "operation_id": context_id, "refresh_id": refresh_id, "attempt": 1,
                "agent_id": agent_id,
                "project_id": project_id,
                "target_row_count": target_row_count,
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
                        wakes_agent: demand.wake && page_count == 0,
                        operation_id: page_id.clone(),
                        agent_id: agent_id.to_string(),
                        cwd: Some(workspace_root.to_string()),
                        cursor: cursor.current(),
                    },
                );
                if matches!(listed, Err(RuntimeError::AgentStopped(_))) {
                    skipped = true;
                    has_more = page_count > 0;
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
                if visible_session_ids.len() >= target_row_count {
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
            }
            Ok(NativeSessionContextRefresh {
                agent_id: agent_id.to_string(),
                skipped,
                project_id: project_id.to_string(),
                discovered_count: seen_session_ids.len(),
                has_more,
            })
        })();
        let fields = serde_json::json!({
            "operation": "agent/list_sessions/context",
            "operation_id": context_id, "refresh_id": refresh_id, "attempt": 1,
            "outcome": if skipped { "skipped" } else if outcome.is_ok() { "completed" } else { "failed" },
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

struct NativeSessionContextRefresh {
    agent_id: String,
    skipped: bool,
    project_id: String,
    discovered_count: usize,
    has_more: bool,
}
