use std::sync::Arc;

use crate::agent::acp_active_prompt::{cancel_active_prompt, send_steering_prompt_request};
use crate::agent::acp_background_work::BackgroundWork;
use crate::agent::acp_config_options_apply::SessionConfigRequests;
use crate::agent::acp_native_subagent_stop::stop_native_subagent;
use crate::agent::acp_prompt_runner::{
    dispatch_session_notification, run_prompt, PromptRunContext,
};
use crate::agent::acp_response_boundary::take_preceding_session_updates;
use crate::agent::acp_session_catalogs::{
    attach_session_event_sink_with_catalog_snapshot, session_with_catalog_snapshots,
    PendingSessionCatalogs,
};
use crate::agent::acp_session_opening::OpenedAcpSession;
use crate::agent::acp_session_paths::normalized_session_cwd;
use crate::agent::acp_session_runner::AcpSessionRunner;
use crate::agent::acp_session_termination::{close_active_session, SessionDeleteRequest};
use crate::agent::acp_steering::SteeringRequests;
use crate::agent::acp_update_projection::LivePromptProjection;
use crate::agent::{
    AgentLoadedSession, AgentPromptCapabilities, AgentSession, AgentSessionEventSink,
};
use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{AgentCommandsCatalog, ConfigOptionsCatalog, ConfigOptionsStatus};
use agent_client_protocol::v1::SessionMessage;

use super::{AcpSessionCommand, AttachedNativeSessionRunInput};

pub(super) async fn run(
    runtime: AttachedNativeSessionRunInput,
) -> agent_client_protocol::Result<()> {
    let AttachedNativeSessionRunInput {
        opened,
        request_agent_id,
        initialize,
        auth_method_id,
        load_replay,
        mut command_rx,
        mut config_rx,
        mut cancel_rx,
        mut close_rx,
        current_prompts,
        trace,
        session_event_sinks,
        session_background_works,
        session_idle: mut session_idle_policy,
        process_lifetime,
        snapshot,
        release,
    } = runtime;
    let OpenedAcpSession {
        mut active_session,
        supports_session_close,
        supports_session_delete,
        mut history,
        content_policy,
        started_session,
        ..
    } = opened;
    // The attachment owns the current session snapshot and publishes it through
    // `snapshot`, so a caller reusing this attachment instead of issuing a duplicate
    // ACP session/resume request reads it without waiting for this loop.
    let mut session_snapshot = started_session.clone();
    let mut session_event_sink: Option<Arc<dyn AgentSessionEventSink>> = None;
    let mut session_projection: Option<LivePromptProjection> = None;
    let mut pending_session_catalogs = PendingSessionCatalogs::default();
    let mut config_catalog = active_session_config_catalog(&started_session);
    let mut commands_catalog = started_session.commands_catalog.clone();
    let mut config_requests = SessionConfigRequests::new();
    let mut deletion = SessionDeleteRequest::default();
    let mut steering_requests = SteeringRequests::new(&initialize);
    let background_work = BackgroundWork::default();
    let session_id = active_session.session_id().to_string();
    let _background_work_registration = BackgroundWorkRegistration::new(
        session_id.clone(),
        session_background_works,
        &background_work,
    );
    let sink_registration = SessionSinkRegistration {
        session_id,
        sinks: session_event_sinks,
    };
    let mut session_idle = *session_idle_policy.borrow_and_update();
    let mut last_work = tokio::time::Instant::now();
    let idle_deadline = tokio::time::sleep_until(last_work + session_idle.idle);
    tokio::pin!(idle_deadline);

    loop {
        tokio::select! {
            biased;
            close = close_rx.recv() => {
                let Some(reply_tx) = close else {
                    break;
                };
                config_requests.abandon();
                let connection = active_session.connection();
                // Reported before the request so a catalog page can never observe the
                // Agent's close-time write ahead of the App Server's own record of it.
                report_own_session_operation(
                    session_event_sink.as_ref(), &request_agent_id, "session_close_started",
                );
                close_active_session(
                    connection,
                    active_session.session_id().clone(),
                    supports_session_close,
                    trace.as_ref(),
                )
                .await;
                report_own_session_operation(
                    session_event_sink.as_ref(), &request_agent_id, "session_close_completed",
                );
                let _ = reply_tx.send(Ok(()));
                break;
            }
            Some(()) = cancel_rx.recv() => {
                last_work = tokio::time::Instant::now();
                if let Err(error) = cancel_active_prompt(&active_session, trace.as_ref()).await {
                    crate::logging::error(
                        "acp_idle_prompt_cancel_failed",
                        serde_json::json!({ "error": error.to_string() }),
                    );
                }
            }
            command = command_rx.recv(), if !deletion.is_pending() => {
                let Some(command) = command else {
                    break;
                };
                let is_work = !matches!(command, AcpSessionCommand::SetEventSink { .. });
                match command {
                    AcpSessionCommand::SetEventSink { sink } => {
                        // The first sink follows the session/new, load, or resume that
                        // created this attachment; later ones only replace the consumer.
                        let follows_session_open = session_event_sink.is_none();
                        sink_registration.set(sink.clone());
                        attach_session_event_sink_with_catalog_snapshot(
                            &mut session_event_sink,
                            &mut pending_session_catalogs,
                            session_snapshot.config_catalog.as_ref().filter(|catalog| {
                                catalog.status != ConfigOptionsStatus::Empty
                            }),
                            session_snapshot.commands_catalog.as_ref(),
                            sink.clone(),
                        )
                        .map_err(|error| crate::agent::acp_errors::internal_error(error.to_string()))?;
                        session_projection = Some(LivePromptProjection::for_session(
                            request_agent_id.clone(),
                            sink,
                        ));
                        if follows_session_open {
                            report_own_session_operation(
                                session_event_sink.as_ref(), &request_agent_id, "session_opened",
                            );
                        }
                    }
                    AcpSessionCommand::Load { request, reply_tx } => {
                        if !config_requests.can_replace_attachment() {
                            let _ = reply_tx.send(Err(RuntimeError::NotReady(
                                "ACP session is updating configuration".to_string(),
                            )));
                            continue;
                        }
                        let mcp_servers = match request.secret_resolver.as_deref() {
                            Some(resolver) => resolver.resolve_mcp_servers(
                                &initialize.agent_capabilities.mcp_capabilities,
                            ),
                            None => Ok(Vec::new()),
                        };
                        let mcp_servers = match mcp_servers {
                            Ok(servers) => servers,
                            Err(error) => {
                                let _ = reply_tx.send(Err(error));
                                continue;
                            }
                        };
                        let connection = active_session.connection();
                        let runner = AcpSessionRunner::new(
                            &request_agent_id,
                            connection,
                            initialize.clone(),
                            auth_method_id.as_deref(),
                            trace.as_ref(),
                        );
                        let result = runner
                            .load(
                                request.session_id,
                                normalized_session_cwd(&request.cwd),
                                mcp_servers,
                                &load_replay,
                            )
                            .await
                            .map(|(reloaded, catalog, commands, replay)| {
                                let session_id = reloaded.session_id().to_string();
                                active_session = reloaded;
                                config_catalog = catalog.clone();
                                let session = AgentSession::new(
                                    request_agent_id.clone(),
                                    session_id,
                                )
                                .with_commands_catalog(commands)
                                .with_replayed_plan(replay.plan)
                                .with_prompt_capabilities(AgentPromptCapabilities {
                                    image: content_policy.capabilities.image,
                                    audio: content_policy.capabilities.audio,
                                })
                                .with_config_options(&catalog);
                                AgentLoadedSession {
                                    session,
                                    replayed_messages: replay.messages,
                                    replayed_subagents: replay.subagents,
                                }
                            });
                        if let Ok(loaded) = &result {
                            session_snapshot = loaded.session.clone();
                            commands_catalog = loaded.session.commands_catalog.clone();
                            snapshot.publish(&session_snapshot);
                        }
                        if result.is_ok() {
                            history.confirm();
                        }
                        report_own_session_operation(
                            session_event_sink.as_ref(), &request_agent_id, "session_loaded",
                        );
                        let _ = reply_tx.send(result);
                    }
                    AcpSessionCommand::Prompt {
                        prompt,
                        sink,
                        done_tx,
                        request_guard,
                    } => {
                        crate::logging::info(
                            "acp_prompt_command_received",
                            serde_json::json!({
                                "task_id": prompt.task_id.as_str(),
                                "session_id": prompt.session_id.as_str(),
                            }),
                        );
                        let result = run_prompt(
                            &mut active_session,
                            &mut cancel_rx,
                            &mut close_rx,
                            PromptRunContext {
                                agent_id: &request_agent_id,
                                supports_session_close,
                                supports_session_delete,
                                current_prompts: &current_prompts,
                                trace: trace.clone(),
                                content_policy,
                                snapshot: &snapshot,
                            },
                            prompt,
                            sink,
                            request_guard,
                            &mut steering_requests,
                            &mut command_rx,
                            &mut config_rx,
                            &mut config_requests,
                            &mut config_catalog,
                            &mut commands_catalog,
                            &mut session_event_sink,
                            &mut session_projection,
                            &mut pending_session_catalogs,
                            &background_work,
                        )
                        .await;
                        // Also covers early error returns from the runner: no
                        // queued delivery may leak into the next Task turn.
                        steering_requests.abandon();
                        session_snapshot = session_with_catalog_snapshots(
                            &session_snapshot,
                            &config_catalog,
                            &commands_catalog,
                        );
                        match &result {
                            Ok(_) => history.confirm(),
                            Err(_) => history.prompt_failed(),
                        }
                        let _ = done_tx.send(result);
                    }
                    AcpSessionCommand::Steer {
                        prompt,
                        request_guard,
                    } => {
                        if let Err(error) = send_steering_prompt_request(
                            &active_session,
                            prompt,
                            content_policy,
                            trace.as_ref(),
                            None,
                            None,
                            request_guard,
                        ) {
                            crate::logging::error(
                                "acp_steering_prompt_start_failed",
                                serde_json::json!({ "error": error.to_string() }),
                            );
                        }
                    }
                    AcpSessionCommand::StopSubagent {
                        native_session_id,
                        reply_tx,
                    } => {
                        let _ = reply_tx.send(stop_native_subagent(
                            active_session.connection(),
                            active_session.session_id(),
                            trace.as_ref(),
                            native_session_id,
                        ));
                    }
                    AcpSessionCommand::StopBackgroundCommand { reply_tx, .. } => {
                        // No prompt is active, so no command is tracked as live.
                        let _ = reply_tx.send(Err(RuntimeError::Conflict(
                            "Background command is not running".to_string(),
                        )));
                    }
                    AcpSessionCommand::Delete { reply_tx, operation_id } => {
                        deletion.dispatch(
                            active_session.connection(),
                            active_session.session_id().clone(),
                            supports_session_delete,
                            trace.as_ref(),
                            reply_tx,
                            operation_id,
                        );
                    }
                }
                if is_work {
                    last_work = tokio::time::Instant::now();
                }
            }
            (reply_tx, result) = deletion.next_response() => {
                last_work = tokio::time::Instant::now();
                let deleted = result.is_ok();
                let _ = reply_tx.send(result);
                if deleted {
                    config_requests.abandon();
                    break;
                }
            }
            config = config_rx.recv(), if config_requests.can_dispatch() && !deletion.is_pending() => {
                let Some(config) = config else { break; };
                config_requests.dispatch(&active_session, config);
                last_work = tokio::time::Instant::now();
            }
            response = config_requests.next_response() => {
                let Some(response) = response else { continue; };
                last_work = tokio::time::Instant::now();
                for update in take_preceding_session_updates(&mut active_session)
                    .await
                    .map_err(|error| crate::agent::acp_errors::internal_error(error.to_string()))?
                {
                    apply_opened_session_message(
                        &request_agent_id,
                        update,
                        &mut config_catalog,
                        &mut commands_catalog,
                        session_event_sink.as_ref(),
                        session_projection.clone(),
                        &mut pending_session_catalogs,
                        &background_work,
                    ).await
                    .map_err(|error| crate::agent::acp_errors::internal_error(error.to_string()))?;
                }
                if let Some(catalog) = response.finish_with_session_sink(session_event_sink.as_deref()) {
                    config_catalog = catalog;
                }
                report_own_session_operation(
                    session_event_sink.as_ref(), &request_agent_id, "session_config_option_set",
                );
                session_snapshot = session_with_catalog_snapshots(
                    &session_snapshot, &config_catalog, &commands_catalog,
                );
            }
            update = active_session.read_update() => {
                let update = update?;
                last_work = tokio::time::Instant::now();
                apply_opened_session_message(
                    &request_agent_id,
                    update,
                    &mut config_catalog,
                    &mut commands_catalog,
                    session_event_sink.as_ref(),
                    session_projection.clone(),
                    &mut pending_session_catalogs,
                    &background_work,
                )
                .await
                .map_err(|error| crate::agent::acp_errors::internal_error(error.to_string()))?;
                session_snapshot = session_with_catalog_snapshots(
                    &session_snapshot,
                    &config_catalog,
                    &commands_catalog,
                );
            }
            // The policy's owner outlives its attachments. Once it is gone the
            // branch stays disabled and the last policy keeps applying.
            Ok(()) = session_idle_policy.changed() => {
                session_idle = *session_idle_policy.borrow_and_update();
            }
            () = &mut idle_deadline, if supports_session_close && history.may_be_released() => {
                // Autonomous cleanup has no external caller guard. Retain the
                // process until this request completes or its own deadline expires.
                if background_work.keeps_session() || !release.try_begin() {
                    last_work = tokio::time::Instant::now();
                    idle_deadline.as_mut().reset(last_work + session_idle.idle);
                    continue;
                }
                let Some(_operation) = process_lifetime.acquire() else { break };
                config_requests.abandon();
                let idle_session_id = active_session.session_id().clone();
                crate::logging::info(
                    "acp_session_idle_timeout",
                    serde_json::json!({
                        "agent_id": request_agent_id,
                        "session_id": idle_session_id.to_string(),
                        "idle_timeout_ms": session_idle.idle.as_millis(),
                        "last_work_age_ms": last_work.elapsed().as_millis(),
                        "history": history.as_str(),
                    }),
                );
                let connection = active_session.connection();
                report_own_session_operation(
                    session_event_sink.as_ref(), &request_agent_id, "session_close_started",
                );
                if tokio::time::timeout(
                    session_idle.close,
                    close_active_session(
                        connection,
                        idle_session_id.clone(),
                        supports_session_close,
                        trace.as_ref(),
                    ),
                )
                .await
                .is_err()
                {
                    crate::logging::warn(
                        "acp_session_idle_close_timed_out",
                        serde_json::json!({
                            "agent_id": request_agent_id,
                            "session_id": idle_session_id.to_string(),
                            "close_timeout_ms": session_idle.close.as_millis(),
                        }),
                    );
                }
                report_own_session_operation(
                    session_event_sink.as_ref(), &request_agent_id, "session_close_completed",
                );
                break;
            }
        }
        // Reopening a Chat and changing the policy are not work, so they leave the
        // deadline where the last work put it.
        idle_deadline.as_mut().reset(last_work + session_idle.idle);
        snapshot.publish_catalogs(&config_catalog, &commands_catalog);
    }

    Ok(())
}

/// Tells the session owner that the App Server just issued a lifecycle request.
/// The owner's record is advisory, so a failed report must not end the attachment.
fn report_own_session_operation(
    sink: Option<&Arc<dyn AgentSessionEventSink>>,
    agent_id: &str,
    operation: &'static str,
) {
    let Some(sink) = sink else { return };
    if let Err(error) = sink.own_session_operation(operation) {
        crate::logging::warn(
            "acp_own_session_operation_report_failed",
            serde_json::json!({
                "agent_id": agent_id,
                "operation": operation,
                "error_code": error.code(),
            }),
        );
    }
}

struct SessionSinkRegistration {
    session_id: String,
    sinks: crate::agent::acp_host_capabilities::AcpSessionEventSinkMap,
}

impl SessionSinkRegistration {
    fn set(&self, sink: Arc<dyn AgentSessionEventSink>) {
        self.sinks
            .lock()
            .expect("ACP session event sink lock poisoned")
            .insert(self.session_id.clone(), sink);
    }
}

impl Drop for SessionSinkRegistration {
    fn drop(&mut self) {
        self.sinks
            .lock()
            .expect("ACP session event sink lock poisoned")
            .remove(&self.session_id);
    }
}

/// Lets the Subagent router reach this session's Background Work for as long
/// as the session worker runs.
struct BackgroundWorkRegistration {
    session_id: String,
    works: crate::agent::acp_host_capabilities::AcpSessionBackgroundWorkMap,
}

impl BackgroundWorkRegistration {
    fn new(
        session_id: String,
        works: crate::agent::acp_host_capabilities::AcpSessionBackgroundWorkMap,
        work: &BackgroundWork,
    ) -> Self {
        works
            .lock()
            .expect("ACP background work map lock poisoned")
            .insert(session_id.clone(), work.clone());
        Self { session_id, works }
    }
}

impl Drop for BackgroundWorkRegistration {
    fn drop(&mut self) {
        self.works
            .lock()
            .expect("ACP background work map lock poisoned")
            .remove(&self.session_id);
    }
}

fn active_session_config_catalog(session: &AgentSession) -> ConfigOptionsCatalog {
    session
        .config_catalog
        .clone()
        .unwrap_or_else(|| ConfigOptionsCatalog {
            agent_id: String::new(),
            status: ConfigOptionsStatus::Empty,
            options: Vec::new(),
        })
}

#[allow(clippy::too_many_arguments)]
async fn apply_opened_session_message(
    agent_id: &str,
    update: SessionMessage,
    config_catalog: &mut ConfigOptionsCatalog,
    commands_catalog: &mut Option<AgentCommandsCatalog>,
    session_event_sink: Option<&Arc<dyn AgentSessionEventSink>>,
    session_projection: Option<LivePromptProjection>,
    pending_session_catalogs: &mut PendingSessionCatalogs,
    background_work: &BackgroundWork,
) -> Result<(), RuntimeError> {
    let SessionMessage::Message(dispatch) = update else {
        return Ok(());
    };
    let catalogs = dispatch_session_notification(
        agent_id,
        dispatch.into_raw(),
        session_projection,
        session_event_sink.cloned(),
        pending_session_catalogs,
        background_work,
        false,
    )
    .await?;
    apply_session_catalogs(catalogs, config_catalog, commands_catalog);
    Ok(())
}

fn apply_session_catalogs(
    catalogs: crate::agent::acp_session_catalogs::DispatchSessionCatalogs,
    config_catalog: &mut ConfigOptionsCatalog,
    commands_catalog: &mut Option<AgentCommandsCatalog>,
) {
    if let Some(catalog) = catalogs.config {
        *config_catalog = catalog;
    }
    if let Some(catalog) = catalogs.commands {
        *commands_catalog = Some(catalog);
    }
}
