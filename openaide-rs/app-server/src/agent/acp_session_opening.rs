use std::sync::mpsc;
use std::time::Instant;

use crate::agent::acp_schema::InitializeResponse;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::Agent;

use crate::agent::acp_agent_process::{AcpSessionOpenRequest, AcpStartedSession};
use crate::agent::acp_config_projection::normalize_config_options;
use crate::agent::acp_host::initialize_request;
use crate::agent::acp_session_lifecycle::LoadReplayCaptures;
use crate::agent::acp_session_paths::normalized_session_cwd;
use crate::agent::acp_session_runner::{
    acp_start_error, initialize_agent_connection, AcpActiveSession, AcpSessionRunner,
};
use crate::agent::acp_trace::AcpTraceSession;
use crate::agent::acp_update_projection::ReplayProjectionResult;
use crate::agent::attached_native_session::SessionHistory;
use crate::agent::prompt_content::{
    validate_prompt_attachments, PromptContentCapabilities, PromptContentPolicy,
};
use crate::agent::AgentSession;
use crate::agent::TurnCancellation;
use crate::protocol::host::HostBridge;
use crate::protocol::model::NormalizedMessage;

pub(super) struct OpenAcpSessionContext<'a> {
    pub(super) connection: &'a ConnectionTo<Agent>,
    pub(super) initialize: Option<InitializeResponse>,
    pub(super) request: AcpSessionOpenRequest,
    pub(super) request_agent_id: &'a str,
    pub(super) host_bridge: &'a HostBridge,
    pub(super) auth_method_id: Option<&'a str>,
    pub(super) trace: Option<&'a AcpTraceSession>,
    pub(super) load_replay: &'a LoadReplayCaptures,
    pub(super) start_error_tx:
        &'a mpsc::Sender<Result<AcpStartedSession, crate::protocol::errors::RuntimeError>>,
}

pub(super) struct OpenedAcpSession {
    pub(super) active_session: AcpActiveSession,
    pub(super) supports_session_close: bool,
    pub(super) supports_session_delete: bool,
    pub(super) history: SessionHistory,
    pub(super) content_policy: PromptContentPolicy,
    pub(super) started_session: AgentSession,
    pub(super) replayed_messages: Vec<NormalizedMessage>,
    pub(super) replayed_subagents: Vec<crate::agent::events::AgentReplayedSubagentEvent>,
}

pub(super) async fn open_acp_session<'a>(
    context: OpenAcpSessionContext<'a>,
) -> Result<OpenedAcpSession, agent_client_protocol::Error> {
    let started_at = Instant::now();
    let operation = context.request.operation_name();
    let task_id = context.request.task_id().to_string();
    let agent_id = context.request_agent_id.to_string();
    crate::logging::info(
        "acp_session_open_started",
        serde_json::json!({
            "operation": operation,
            "task_id": task_id,
            "agent_id": agent_id,
        }),
    );
    let result = open_acp_session_inner(context).await;
    match &result {
        Ok(opened) => crate::logging::info(
            "acp_session_open_completed",
            serde_json::json!({
                "operation": operation,
                "task_id": task_id,
                "agent_id": agent_id,
                "duration_ms": started_at.elapsed().as_millis(),
                "session_id": opened.started_session.session_id,
                "config_option_count": opened
                    .started_session
                    .config_catalog
                    .as_ref()
                    .map(|catalog| catalog.options.len())
                    .unwrap_or(0),
                "replayed_message_count": opened.replayed_messages.len(),
                "replayed_subagent_event_count": opened.replayed_subagents.len(),
                // Explains a Composer that offers no Image or voice input for this Task.
                "image_input": opened.started_session.prompt_capabilities.image,
                "audio_input": opened.started_session.prompt_capabilities.audio,
            }),
        ),
        Err(_) => crate::logging::warn(
            "acp_session_open_failed",
            serde_json::json!({
                "operation": operation,
                "task_id": task_id,
                "agent_id": agent_id,
                "duration_ms": started_at.elapsed().as_millis(),
                "error_kind": "acp_error",
            }),
        ),
    }
    result
}

async fn open_acp_session_inner<'a>(
    context: OpenAcpSessionContext<'a>,
) -> Result<OpenedAcpSession, agent_client_protocol::Error> {
    let operation = context.request.operation_name();
    let task_id = context.request.task_id().to_string();
    let agent_id = context.request_agent_id.to_string();
    let cancellation = context.request.cancellation();
    let initialize = match context.initialize {
        Some(initialize) => initialize,
        None => {
            let initialize_request = initialize_request(context.host_bridge);
            if let Some(trace) = context.trace {
                trace.record("client_to_agent", "initialize.request", &initialize_request);
            }
            tokio::select! {
                result = initialize_agent_connection(
                    context.connection,
                    initialize_request,
                    context.trace,
                    context.start_error_tx,
                ) => result?,
                error = wait_for_startup_cancellation(cancellation.clone()) => {
                    let _ = context.start_error_tx.send(Err(error.clone()));
                    return Err(acp_start_error(error));
                }
            }
        }
    };
    let runner = AcpSessionRunner::new(
        context.request_agent_id,
        context.connection,
        initialize,
        context.auth_method_id,
        context.trace,
    );
    let supports_session_close = runner.supports_session_close();
    let content_policy = prompt_content_policy(runner.initialize());
    let mcp_servers = match context.request.secret_resolver() {
        Some(resolver) => {
            resolver.resolve_mcp_servers(&runner.initialize().agent_capabilities.mcp_capabilities)
        }
        None => Ok(Vec::new()),
    };
    let mcp_servers = match mcp_servers {
        Ok(servers) => servers,
        Err(error) => {
            let _ = context.start_error_tx.send(Err(error.clone()));
            return Err(acp_start_error(error));
        }
    };

    if let AcpSessionOpenRequest::Start(request) = &context.request {
        if let Err(error) = validate_prompt_attachments(&request.context, content_policy) {
            let _ = context.start_error_tx.send(Err(
                crate::protocol::errors::RuntimeError::InvalidParams(error.to_string()),
            ));
            return Err(crate::agent::acp_errors::internal_error(error.to_string()));
        }
    }

    let history = match &context.request {
        AcpSessionOpenRequest::Start(_) => SessionHistory::Empty,
        _ => SessionHistory::Kept,
    };
    let (active_session, applied_options, replayed_commands, replay) = match context.request {
        AcpSessionOpenRequest::Start(request) => {
            let session_cwd = normalized_session_cwd(&request.cwd);
            let start_result = tokio::select! {
                result = runner.start(session_cwd, mcp_servers) => result,
                error = wait_for_startup_cancellation(request.cancellation.clone()) => {
                    let _ = context.start_error_tx.send(Err(error.clone()));
                    return Err(acp_start_error(error));
                }
            };
            let (active_session, initial_options) = match start_result {
                Ok(session) => session,
                Err(error) => {
                    // A closed transport means the process ended, not that the Agent
                    // rejected the request. Leave the reply unsent so the opener sees
                    // the ended process and retries on a fresh one, whichever of the
                    // request failure and the process teardown is observed first.
                    // TODO: load and resume flatten this error to a message before it
                    // reaches here, so their retry still depends on that ordering.
                    // Carry the ACP error through their runners and apply this check.
                    if !agent_client_protocol::is_incoming_transport_closed(&error) {
                        let _ = context
                            .start_error_tx
                            .send(Err(crate::agent::acp_errors::acp_request_error(&error)));
                    }
                    return Err(error);
                }
            };
            let initial_catalog =
                normalize_config_options(context.request_agent_id, initial_options);
            (
                active_session,
                Some(initial_catalog),
                None,
                ReplayProjectionResult::default(),
            )
        }
        AcpSessionOpenRequest::Load(request) => {
            let session_cwd = normalized_session_cwd(&request.cwd);
            let load_result = tokio::select! {
                result = runner.load(
                    request.session_id,
                    session_cwd,
                    mcp_servers,
                    context.load_replay,
                ) => result,
                error = wait_for_startup_cancellation(request.cancellation.clone()) => Err(error),
            };
            match load_result {
                Ok((active_session, catalog, commands, replay)) => {
                    (active_session, Some(catalog), commands, replay)
                }
                Err(error) => {
                    let _ = context.start_error_tx.send(Err(error.clone()));
                    return Err(acp_start_error(error));
                }
            }
        }
        AcpSessionOpenRequest::Resume(request) => {
            let session_cwd = normalized_session_cwd(&request.cwd);
            let resume_result = tokio::select! {
                result = runner.resume(request.session_id, session_cwd, mcp_servers) => result,
                error = wait_for_startup_cancellation(request.cancellation.clone()) => Err(error),
            };
            match resume_result {
                Ok((active_session, catalog)) => (
                    active_session,
                    catalog,
                    None,
                    ReplayProjectionResult::default(),
                ),
                Err(error) => {
                    let _ = context.start_error_tx.send(Err(error.clone()));
                    return Err(acp_start_error(error));
                }
            }
        }
    };
    crate::logging::info(
        "acp_session_options_ready",
        serde_json::json!({
            "operation": operation,
            "task_id": task_id,
            "agent_id": agent_id,
            "availability": if applied_options.is_some() { "available" } else { "absent" },
            "config_option_count": applied_options
                .as_ref()
                .map(|catalog| catalog.options.len())
                .unwrap_or(0),
        }),
    );

    let session_id = active_session.session_id().to_string();
    let mut started_session = AgentSession::new(context.request_agent_id, session_id)
        .with_commands_catalog(replayed_commands)
        .with_replayed_plan(replay.plan)
        .with_prompt_capabilities(crate::agent::AgentPromptCapabilities {
            image: content_policy.capabilities.image,
            audio: content_policy.capabilities.audio,
        });
    if let Some(applied_options) = applied_options {
        started_session = started_session.with_config_options(&applied_options);
    }
    Ok(OpenedAcpSession {
        active_session,
        supports_session_close,
        supports_session_delete: runner.supports_session_delete(),
        history,
        content_policy,
        started_session,
        replayed_messages: replay.messages,
        replayed_subagents: replay.subagents,
    })
}

async fn wait_for_startup_cancellation(
    cancellation: TurnCancellation,
) -> crate::protocol::errors::RuntimeError {
    cancellation.cancelled().await;
    crate::protocol::errors::RuntimeError::NotReady("ACP session start cancelled".to_string())
}

fn prompt_content_policy(initialize: &InitializeResponse) -> PromptContentPolicy {
    let capabilities = &initialize.agent_capabilities.prompt_capabilities;
    PromptContentPolicy::new(PromptContentCapabilities {
        image: capabilities.image,
        audio: capabilities.audio,
        embedded_context: capabilities.embedded_context,
    })
}
