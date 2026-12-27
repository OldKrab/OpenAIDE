//! The requests that run without the protocol lock (see `off_lock`): the ones that wait for an
//! agent, git or the network, and the ones that take a lock somebody holds while waiting for
//! those. A Task's operation gate is such a lock: changing an agent option holds it until the
//! agent answers, so a Send to that Task must not wait for it with the protocol lock in hand.

use std::ops::ControlFlow;

use openaide_app_server_protocol::ids::ClientInstanceId;
use openaide_app_server_protocol::methods::*;
use openaide_app_server_protocol::task::*;
use serde_json::Value;

use openaide_app_server_protocol::settings::{ResetTaskHistoryParams, ResetTaskHistoryResult};
use openaide_app_server_protocol::support::SupportRecoverStuckSessionsParams;

use crate::global_state::GlobalAreas;

use super::off_lock::{Request, Step};
use super::RpcGateway;

/// Breaks with the request admitted, or hands it on to whoever may claim it next.
pub(super) type Claim = ControlFlow<Step, (Request, Value)>;

impl RpcGateway {
    /// Admits a request that runs without the protocol lock.
    pub(super) fn waiting_request(&mut self, request: Request, params: Value) -> Claim {
        let (request, params) = self.waiting_read(request, params)?;
        let (request, params) = self.waiting_task_request(request, params)?;
        let (request, params) = self.waiting_session_request(request, params)?;
        let (request, params) = self.waiting_agent_request(request, params)?;
        let (request, params) = self.waiting_worktree_request(request, params)?;
        self.waiting_relay_request(request, params)
    }

    /// The requests that read files or a whole Chat.
    fn waiting_read(&mut self, request: Request, params: Value) -> Claim {
        Claim::Break(match request.method.as_str() {
            DEVICES_UPDATE_INFO => self.host_update_info(request, params),
            STATE_SUBSCRIBE => self.handle_subscribe(request, params),
            FILE_VIEWER_LIST_DIRECTORY
            | FILE_VIEWER_SEARCH
            | FILE_VIEWER_EXISTING_FILES
            | FILE_VIEWER_CHANGES
            | FILE_VIEWER_DIFF => self.handle_project_files(request, params),
            FILE_VIEWER_RESOLVE_REFERENCES => self.handle_file_references(request, params),
            FILE_VIEWER_OPEN | FILE_VIEWER_OPEN_FROM_HANDLE | FILE_VIEWER_REFRESH => {
                self.handle_file_viewer_read(request, params)
            }
            TASK_IMAGE => self.handle_task_image(request, params),
            TASK_AUDIO => self.handle_task_audio(request, params),
            TASK_VISIT => {
                let open = self.task_open.clone();
                self.outside(request, params, move |client, params| {
                    open.visit_for_client(client, params)
                        .map(|()| TaskVisitResult {})
                })
            }
            TASK_OPEN => {
                let open = self.task_open.clone();
                self.outside(request, params, move |client, params| {
                    open.open_for_client(client, params)
                        .map(|()| TaskOpenResult {})
                })
            }
            TASK_MARK_READ => {
                let open = self.task_open.clone();
                self.outside(request, params, move |client, params| {
                    open.mark_read_for_client(client, params)
                        .map(|()| TaskMarkReadResult {})
                })
            }
            TASK_CHAT_PAGE => {
                let history = self.task_history.clone();
                self.outside(request, params, move |client, params| {
                    history.chat_page_for_client(client, params)
                })
            }
            TASK_COMPOSER_HISTORY => {
                let history = self.task_history.clone();
                self.outside(request, params, move |client, params| {
                    history.composer_history_for_client(client, params)
                })
            }
            TASK_NAVIGATION_SEARCH => {
                let search = self.navigation_search.clone();
                self.outside(request, params, move |_, params| search.search(params))
            }
            _ => return Claim::Continue((request, params)),
        })
    }

    fn waiting_task_request(&mut self, request: Request, params: Value) -> Claim {
        let send = self.task_send.clone();
        let cancel = self.task_cancel.clone();
        let config = self.task_set_config_option.clone();
        Claim::Break(match request.method.as_str() {
            TASK_SEND => {
                // Keep the promotion decision internal while serializing the typed reply off-lock.
                #[derive(serde::Serialize)]
                #[serde(transparent)]
                struct SendReply {
                    result: TaskSendResult,
                    #[serde(skip)]
                    promoted_new_task: bool,
                }
                self.outside_then(
                    request,
                    params,
                    move |client, params| {
                        send.send_for_client(client, params)
                            .map(|accepted| SendReply {
                                result: TaskSendResult {
                                    task: accepted.task,
                                    turn_id: accepted.turn_id,
                                    user_message_id: accepted.user_message_id,
                                },
                                promoted_new_task: accepted.promoted_new_task,
                            })
                    },
                    |gateway, _, reply| {
                        if reply.promoted_new_task {
                            gateway.publish_global_state(GlobalAreas::NEW_TASK_DEFAULTS);
                        }
                    },
                )
            }
            TASK_QUEUE_APPEND => self.outside(request, params, move |client, params| {
                send.queue_append_for_client(client, params)
                    .map(|task| TaskQueueAppendResult { task })
            }),
            TASK_QUEUE_REMOVE => self.outside(request, params, move |client, params| {
                send.queue_remove_for_client(client, params)
                    .map(|task| TaskQueueRemoveResult { task })
            }),
            TASK_QUEUE_TAKE => self.outside(request, params, move |client, params| {
                send.queue_take_for_client(client, params)
            }),
            TASK_QUEUE_MOVE => self.outside(request, params, move |client, params| {
                send.queue_move_for_client(client, params)
                    .map(|task| TaskQueueMoveResult { task })
            }),
            TASK_QUEUE_RESUME => self.outside(request, params, move |client, params| {
                send.queue_resume_for_client(client, params)
                    .map(|task| TaskQueueResumeResult { task })
            }),
            TASK_CANCEL => self.outside(request, params, move |client, params| {
                cancel
                    .cancel_for_client(client, params)
                    .map(|task| TaskCancelResult { task })
            }),
            SUPPORT_RECOVER_STUCK_SESSIONS => self.outside(
                request,
                params,
                move |_, params: SupportRecoverStuckSessionsParams| {
                    cancel.recover_stuck_sessions(params)
                },
            ),
            TASK_SET_CONFIG_OPTION => self.outside(request, params, move |client, params| {
                config
                    .set_config_option_for_client(client, params)
                    .map(|agent_config| TaskSetConfigOptionResult { agent_config })
            }),
            TASK_RESOLVE_CONFIG_PREFERENCES => {
                self.outside(request, params, move |client, params| {
                    config
                        .resolve_config_preferences_for_client(client, params)
                        .map(|task| TaskResolveConfigPreferencesResult { task })
                })
            }
            TASK_ACQUIRE => {
                let acquire = self.task_acquire.clone();
                self.outside_then(
                    request,
                    params,
                    move |client, params| {
                        acquire
                            .acquire_for_client(client, params)
                            .map(|task| TaskAcquireResult { task })
                    },
                    |gateway, client, _| gateway.release_if_gone(client),
                )
            }
            TASK_ACQUIRE_IN_WORKTREE => {
                let acquire = self.task_acquire.clone();
                self.outside_then(
                    request,
                    params,
                    move |client, params| {
                        acquire
                            .acquire_in_worktree_for_client(client, params)
                            .map(|task| TaskAcquireInWorktreeResult { task })
                    },
                    // The client that left has nobody else to release what it just acquired.
                    |gateway, client, _| gateway.release_if_gone(client),
                )
            }
            TASK_RELEASE => {
                let release = self.task_release.clone();
                self.outside_then(
                    request,
                    params,
                    move |client, params: TaskReleaseParams| {
                        let task_id = params.task_id.clone();
                        release
                            .release_for_client(client, params)
                            .map(|()| TaskReleaseResult { task_id })
                    },
                    |gateway, client, released: &TaskReleaseResult| {
                        let task_id = released.task_id.clone();
                        let scope = openaide_app_server_protocol::state::SubscriptionScope::Task {
                            task_id,
                        };
                        gateway.dispatcher.unsubscribe(client, &scope);
                    },
                )
            }
            TASK_ADOPT_NATIVE_SESSION => {
                let adopt = self.task_adopt_native_session.clone();
                self.outside(request, params, move |_, params| {
                    adopt
                        .adopt_native_session(params)
                        .map(|task| TaskAdoptNativeSessionResult { task })
                })
            }
            TASK_RELOAD_NATIVE_SESSION => {
                let open = self.task_open.clone();
                self.outside(request, params, move |client, params| {
                    open.reload_native_session_for_client(client, params)
                        .map(|()| TaskReloadNativeSessionResult {})
                })
            }
            SETTINGS_RESET_TASK_HISTORY => {
                let history = self.task_history.clone();
                self.outside(request, params, move |_, _: ResetTaskHistoryParams| {
                    history
                        .reset_task_history()
                        .map(|()| ResetTaskHistoryResult::default())
                })
            }
            _ => return Claim::Continue((request, params)),
        })
    }

    fn waiting_session_request(&mut self, request: Request, params: Value) -> Claim {
        let archive = self.task_archive.clone();
        Claim::Break(match request.method.as_str() {
            TASK_ARCHIVE => self.outside(request, params, move |client, params| {
                archive
                    .archive_for_client(client, params)
                    .map(|change| TaskArchiveResult { change })
            }),
            TASK_ARCHIVE_OLDER => self.outside(request, params, move |client, params| {
                archive.archive_older_for_client(client, params)
            }),
            NATIVE_SESSION_ARCHIVE => self.outside(request, params, move |_, params| {
                archive
                    .archive_native_session(params)
                    .map(|mutation| NativeSessionArchiveResult {
                        reference: mutation.reference,
                        archived: mutation.archived,
                    })
            }),
            NATIVE_SESSION_RESTORE => self.outside(request, params, move |_, params| {
                archive
                    .restore_native_session(params)
                    .map(|mutation| NativeSessionRestoreResult {
                        reference: mutation.reference,
                        archived: mutation.archived,
                    })
            }),
            NATIVE_SESSION_SET_TITLE => self.outside(request, params, move |_, params| {
                archive.set_native_session_title(params).map(|mutation| {
                    NativeSessionSetTitleResult {
                        session: mutation.session,
                    }
                })
            }),
            NATIVE_SESSION_SET_PINNED => self.outside(request, params, move |_, params| {
                archive.set_native_session_pinned(params).map(|mutation| {
                    NativeSessionSetPinnedResult {
                        session: mutation.session,
                    }
                })
            }),
            NATIVE_SESSION_FORK => self.outside(request, params, move |client, params| {
                archive
                    .fork_native_session_for_client(client, params)
                    .map(|mutation| NativeSessionForkResult {
                        reference: mutation.reference,
                        project_id: mutation.project_id,
                        close_warning: mutation.close_warning,
                    })
            }),
            NATIVE_SESSION_DELETE => {
                let operation_id = match &request.meta.client_request_id {
                    Some(id) => id.as_str().to_string(),
                    None => request.id.clone(),
                };
                self.outside(request, params, move |client, params| {
                    archive.delete_native_session_for_client(client, params, &operation_id)
                })
            }
            _ => return Claim::Continue((request, params)),
        })
    }

    /// Releases what a request acquired for a client that expired while the request ran.
    fn release_if_gone(&self, client: &ClientInstanceId) {
        if self.client_hub.client_by_instance(client).is_some() {
            return;
        }
        if let Err(error) = self.task_release.release_expired_client(client) {
            crate::logging::error(
                "late_acquired_task_release_failed",
                serde_json::json!({ "client_instance_id": client, "error_code": error.code }),
            );
        }
    }
}
