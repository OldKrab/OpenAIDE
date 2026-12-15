use openaide_app_server_protocol::errors::{ProtocolError, ProtocolErrorCode};
use openaide_app_server_protocol::ids::{ProjectId, WorktreeRepositoryId};
use openaide_app_server_protocol::methods::{
    WORKTREE_CREATE, WORKTREE_LINKED_TASKS, WORKTREE_RECREATE, WORKTREE_REFRESH,
    WORKTREE_REMOVAL_PREFLIGHT, WORKTREE_REMOVE, WORKTREE_RENAME, WORKTREE_RESOLVE_FOLDER,
};
use openaide_app_server_protocol::worktree::{
    WorktreeBaseSelection, WorktreeCreateParams, WorktreeCreateResult, WorktreeLinkedTasksParams,
    WorktreeLinkedTasksResult, WorktreeRecreateParams, WorktreeRecreateResult,
    WorktreeRefreshParams, WorktreeRefreshResult, WorktreeRemovalPreflightParams,
    WorktreeRemovalPreflightResult, WorktreeRemoveParams, WorktreeRemoveResult,
    WorktreeRenameParams, WorktreeRenameResult, WorktreeRepositorySnapshot,
    WorktreeResolveFolderParams, WorktreeResolveFolderResult,
};
use serde_json::Value;

use crate::global_state::GlobalAreas;
use crate::protocol::errors::RuntimeError;
use crate::snapshots::SnapshotBuilder;
use crate::worktrees::{CreateWorktree, RecreateWorktree, WorktreeBase, WorktreeManager};

use super::off_lock::Request;
use super::waiting_requests::Claim;
use super::RpcGateway;

impl RpcGateway {
    /// Every worktree request may run Git, so it runs without the protocol lock.
    pub(super) fn waiting_worktree_request(&mut self, request: Request, params: Value) -> Claim {
        let worktrees = self.worktrees.clone();
        let snapshots = self.snapshots.clone();
        Claim::Break(match request.method.as_str() {
            WORKTREE_REFRESH => self.outside_then(
                request,
                params,
                move |_, params: WorktreeRefreshParams| {
                    let WorktreeRefreshParams {
                        project_id,
                        repository_id,
                    } = params;
                    let root = project_root(&snapshots, &worktrees, &project_id, &repository_id)?;
                    match worktrees.refresh_project(&root).map_err(protocol_error)? {
                        Some(refreshed) if refreshed.repository.repository_id == repository_id => {
                            Ok(WorktreeRefreshResult {
                                repository: refreshed.repository,
                            })
                        }
                        _ => Err(invalid(
                            "Worktree Repository does not belong to the selected Project",
                        )),
                    }
                },
                // Refresh is also the recovery boundary for a configured Project whose linked
                // root was removed or recreated, so its availability projection must move too.
                // One notification carries both, and none when neither changed.
                |gateway, _, refreshed: &WorktreeRefreshResult| {
                    let repository = gateway.current_repository(&refreshed.repository);
                    gateway.publish_global_state_with(GlobalAreas::PROJECTS, Some(repository));
                },
            ),
            WORKTREE_CREATE => self.outside_then(
                request,
                params,
                move |_, params: WorktreeCreateParams| {
                    let repository_id = params.repository_id;
                    let source_project_root =
                        project_root(&snapshots, &worktrees, &params.project_id, &repository_id)?;
                    let started = worktrees
                        .start_create(CreateWorktree {
                            repository_id,
                            source_project_root,
                            name: params.name,
                            base: base(params.base),
                            branch: params.branch,
                        })
                        .map_err(protocol_error)?;
                    Ok(WorktreeCreateResult {
                        operation_id: started.operation_id,
                        repository: started.repository,
                    })
                },
                |gateway, _, started: &WorktreeCreateResult| {
                    gateway.publish_current_repository(&started.repository)
                },
            ),
            WORKTREE_RECREATE => self.outside_then(
                request,
                params,
                move |_, params: WorktreeRecreateParams| {
                    let repository_id = params.repository_id;
                    let source_project_root =
                        project_root(&snapshots, &worktrees, &params.project_id, &repository_id)?;
                    let started = worktrees
                        .start_recreate(RecreateWorktree {
                            repository_id,
                            source_project_root,
                            worktree_id: params.worktree_id,
                            base: base(params.base),
                            branch: params.branch,
                        })
                        .map_err(protocol_error)?;
                    Ok(WorktreeRecreateResult {
                        operation_id: started.operation_id,
                        repository: started.repository,
                    })
                },
                |gateway, _, started: &WorktreeRecreateResult| {
                    gateway.publish_current_repository(&started.repository)
                },
            ),
            WORKTREE_REMOVE => self.outside_then(
                request,
                params,
                move |_, params: WorktreeRemoveParams| {
                    let started = worktrees
                        .start_remove(params.repository_id, params.worktree_id)
                        .map_err(protocol_error)?;
                    Ok(WorktreeRemoveResult {
                        operation_id: started.operation_id,
                        repository: started.repository,
                    })
                },
                |gateway, _, started: &WorktreeRemoveResult| {
                    gateway.publish_current_repository(&started.repository)
                },
            ),
            WORKTREE_RENAME => self.outside_then(
                request,
                params,
                move |_, params: WorktreeRenameParams| {
                    worktrees
                        .rename(&params.repository_id, &params.worktree_id, &params.name)
                        .map(|repository| WorktreeRenameResult { repository })
                        .map_err(protocol_error)
                },
                |gateway, _, renamed: &WorktreeRenameResult| {
                    gateway.publish_current_repository(&renamed.repository)
                },
            ),
            WORKTREE_REMOVAL_PREFLIGHT => self.outside(
                request,
                params,
                move |_, params: WorktreeRemovalPreflightParams| {
                    worktrees
                        .removal_preflight(&params.repository_id, &params.worktree_id)
                        .map(|preflight| WorktreeRemovalPreflightResult { preflight })
                        .map_err(protocol_error)
                },
            ),
            WORKTREE_LINKED_TASKS => self.outside(
                request,
                params,
                move |_, params: WorktreeLinkedTasksParams| {
                    worktrees
                        .linked_task_ids(&params.repository_id, &params.worktree_id)
                        .map(|task_ids| WorktreeLinkedTasksResult { task_ids })
                        .map_err(protocol_error)
                },
            ),
            WORKTREE_RESOLVE_FOLDER => self.outside(
                request,
                params,
                move |_, params: WorktreeResolveFolderParams| {
                    let path = worktrees
                        .resolve_folder(&params.repository_id, &params.worktree_id)
                        .map_err(protocol_error)?;
                    Ok(WorktreeResolveFolderResult {
                        path: path.to_string_lossy().to_string(),
                    })
                },
            ),
            _ => return Claim::Continue((request, params)),
        })
    }

    fn publish_current_repository(&mut self, repository: &WorktreeRepositorySnapshot) {
        let repository = self.current_repository(repository);
        self.publish_worktree_repository(repository);
    }

    /// Another request or the Git operation itself may have published a newer state since the
    /// request read this one, so it is read again before it is published.
    fn current_repository(
        &self,
        repository: &WorktreeRepositorySnapshot,
    ) -> WorktreeRepositorySnapshot {
        self.snapshots
            .worktree_repository(&repository.repository_id)
            .unwrap_or_else(|_| repository.clone())
    }

    pub(crate) fn publish_background_worktree_repository_update(
        &mut self,
        repository: WorktreeRepositorySnapshot,
    ) {
        self.publish_worktree_repository(repository);
    }
}

/// Resolves Current HEAD relative to the selected Project, which may itself be a linked
/// worktree. Repository identity prevents a Project id from authorizing another repository.
fn project_root(
    snapshots: &SnapshotBuilder,
    worktrees: &WorktreeManager,
    project_id: &ProjectId,
    repository_id: &WorktreeRepositoryId,
) -> Result<std::path::PathBuf, ProtocolError> {
    let projects = snapshots.project_collection_snapshot()?;
    let project = projects
        .projects
        .into_iter()
        .find(|project| project.project_id == *project_id)
        .ok_or_else(|| invalid("Selected Project is unavailable"))?;
    if project.worktree_repository_id.as_ref() != Some(repository_id) {
        return Err(invalid(
            "Worktree Repository does not belong to the selected Project",
        ));
    }
    let project_root = std::path::PathBuf::from(project.workspace_root);
    if project_root.is_dir() {
        return Ok(project_root);
    }
    worktrees
        .source_project_root(repository_id)
        .map_err(protocol_error)
}

fn base(selection: WorktreeBaseSelection) -> WorktreeBase {
    match selection {
        WorktreeBaseSelection::CurrentHead => WorktreeBase::CurrentHead,
        WorktreeBaseSelection::LocalBranch { name } => WorktreeBase::LocalBranch(name),
    }
}

fn invalid(message: &str) -> ProtocolError {
    ProtocolError {
        code: ProtocolErrorCode::InvalidRequest,
        message: message.to_string(),
        recoverable: false,
        target: None,
    }
}

fn protocol_error(error: RuntimeError) -> ProtocolError {
    let code = match &error {
        RuntimeError::InvalidParams(_) => ProtocolErrorCode::InvalidRequest,
        RuntimeError::TaskNotFound(_) | RuntimeError::NativeSessionMissing(_) => {
            ProtocolErrorCode::NotFound
        }
        RuntimeError::Conflict(_) | RuntimeError::OutcomeUnknown(_) => ProtocolErrorCode::Conflict,
        RuntimeError::CapabilityMissing(_) | RuntimeError::Unsupported(_) => {
            ProtocolErrorCode::CapabilityUnavailable
        }
        RuntimeError::AuthRequired(_) => ProtocolErrorCode::Unauthorized,
        RuntimeError::NotReady(_)
        | RuntimeError::AgentStopped(_)
        | RuntimeError::SetupRequired(_)
        | RuntimeError::NodeJsRequired(_) => ProtocolErrorCode::Conflict,
        RuntimeError::MethodNotFound(_)
        | RuntimeError::Storage(_)
        | RuntimeError::Internal(_)
        | RuntimeError::AgentReported(_) => ProtocolErrorCode::Internal,
    };
    ProtocolError {
        code,
        message: error.to_string(),
        recoverable: !matches!(code, ProtocolErrorCode::InvalidRequest),
        target: None,
    }
}
