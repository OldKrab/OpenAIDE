use std::time::Duration;

use crate::agent::acp_schema::{
    AuthCapabilities, BooleanConfigOptionCapabilities, ClientCapabilities,
    ClientSessionCapabilities, CompactionCapabilities, CreateTerminalRequest,
    CreateTerminalResponse, ElicitationCapabilities, ElicitationFormCapabilities,
    ElicitationUrlCapabilities, FileSystemCapabilities, InitializeRequest, KillTerminalRequest,
    KillTerminalResponse, ProtocolVersion, ReadTextFileRequest, ReadTextFileResponse,
    ReleaseTerminalRequest, ReleaseTerminalResponse, SessionConfigOptionsCapabilities,
    SubagentCapabilities, TerminalOutputRequest, TerminalOutputResponse,
    WaitForTerminalExitRequest, WaitForTerminalExitResponse, WriteTextFileRequest,
    WriteTextFileResponse,
};

use crate::agent::acp_background_work::ASYNC_TASKS_CAPABILITY;
use crate::agent::acp_trace::AcpTraceSession;
use crate::protocol::errors::RuntimeError;
use crate::protocol::host::HostBridge;

#[cfg(test)]
#[path = "acp_host_tests.rs"]
mod tests;

const HOST_CAPABILITY_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) fn initialize_request(host_bridge: &HostBridge) -> InitializeRequest {
    initialize_request_with_subagents(host_bridge, native_subagents_enabled())
}

fn initialize_request_with_subagents(
    host_bridge: &HostBridge,
    native_subagents: bool,
) -> InitializeRequest {
    let mut meta = serde_json::Map::new();
    meta.insert(
        "parameterizedModelPicker".to_string(),
        serde_json::Value::Bool(true),
    );
    // Background commands that outlive a prompt keep their Task turn open.
    meta.insert(
        ASYNC_TASKS_CAPABILITY.to_string(),
        serde_json::Value::Bool(true),
    );
    // OpenAIDE's own extensions travel in one namespaced object.
    let mut openaide = serde_json::Map::new();
    // Account readings arrive once per connection, independently of Task updates.
    openaide.insert("accountLimits".to_string(), serde_json::Value::Bool(true));
    // An Agent that supports it lists each model value's input modalities, which narrow the
    // Task's audio capability to the selected model (ADR-0090).
    openaide.insert(
        "modelInputModalities".to_string(),
        serde_json::Value::Bool(true),
    );
    // An Agent that supports it marks each Agent message as progress commentary or the final
    // answer, so Chat can fold the progress once the answer starts.
    openaide.insert("messagePhase".to_string(), serde_json::Value::Bool(true));
    if native_subagents {
        // SDK 1.4 strips the draft standard field before Codex ACP can inspect it.
        // TODO: Remove this namespaced bridge when the released ACP SDK preserves
        // canonical Subagent capabilities, so negotiation has only one wire form.
        openaide.insert(
            "nativeSubagentSessions".to_string(),
            serde_json::Value::Bool(true),
        );
    }
    meta.insert("openaide".to_string(), serde_json::Value::Object(openaide));
    let elicitation = ElicitationCapabilities::new().form(ElicitationFormCapabilities::new());
    let elicitation = if host_bridge.is_enabled() {
        elicitation.url(ElicitationUrlCapabilities::new())
    } else {
        elicitation
    };
    let capabilities = ClientCapabilities::new()
        // Cursor uses this ACP extension to expose model parameters (such as
        // thinking effort and fast mode) as independent session options.
        .meta(meta)
        .session(
            ClientSessionCapabilities::new()
                .config_options(
                    SessionConfigOptionsCapabilities::new()
                        .boolean(BooleanConfigOptionCapabilities::new()),
                )
                // Compaction rows are keyed by the Agent's compaction id, so
                // live and replayed history project to the same Chat row.
                .compaction(CompactionCapabilities::new()),
        )
        .elicitation(elicitation);
    let capabilities = if native_subagents {
        capabilities.subagents(SubagentCapabilities::new())
    } else {
        capabilities
    };
    if !host_bridge.is_enabled() {
        return InitializeRequest::new(ProtocolVersion::V1).client_capabilities(capabilities);
    }

    InitializeRequest::new(ProtocolVersion::V1).client_capabilities(
        capabilities
            .auth(AuthCapabilities::new().terminal(true))
            .fs(FileSystemCapabilities::new()
                .read_text_file(true)
                .write_text_file(true))
            .terminal(true),
    )
}

/// Native inspection is enabled across App Shells by default. The internal
/// rollback override affects only newly initialized ACP connections.
pub(crate) fn native_subagents_enabled() -> bool {
    native_subagents_enabled_with_override(
        crate::instance_env::var(crate::instance_env::ACP_NATIVE_SUBAGENTS).as_deref(),
    )
}

fn native_subagents_enabled_with_override(value: Option<&str>) -> bool {
    // Local launchers forward an unset override as an empty value. Treat it as
    // the default; an explicit false or invalid override stays disabled.
    value.is_none_or(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "" | "1" | "true"
        )
    })
}

pub(crate) async fn read_text_file_from_host(
    host_bridge: HostBridge,
    request: ReadTextFileRequest,
    trace: Option<AcpTraceSession>,
) -> Result<ReadTextFileResponse, RuntimeError> {
    host_request(
        host_bridge,
        "fs/read_text_file",
        request,
        Some(HOST_CAPABILITY_TIMEOUT),
        || false,
        trace,
    )
    .await
}

pub(crate) async fn write_text_file_from_host(
    host_bridge: HostBridge,
    request: WriteTextFileRequest,
    trace: Option<AcpTraceSession>,
) -> Result<WriteTextFileResponse, RuntimeError> {
    host_request(
        host_bridge,
        "fs/write_text_file",
        request,
        Some(HOST_CAPABILITY_TIMEOUT),
        || false,
        trace,
    )
    .await
}

pub(crate) async fn create_terminal_from_host(
    host_bridge: HostBridge,
    request: CreateTerminalRequest,
    trace: Option<AcpTraceSession>,
) -> Result<CreateTerminalResponse, RuntimeError> {
    host_request(
        host_bridge,
        "terminal/create",
        request,
        Some(HOST_CAPABILITY_TIMEOUT),
        || false,
        trace,
    )
    .await
}

pub(crate) async fn terminal_output_from_host(
    host_bridge: HostBridge,
    request: TerminalOutputRequest,
    trace: Option<AcpTraceSession>,
) -> Result<TerminalOutputResponse, RuntimeError> {
    host_request(
        host_bridge,
        "terminal/output",
        request,
        Some(HOST_CAPABILITY_TIMEOUT),
        || false,
        trace,
    )
    .await
}

pub(crate) async fn wait_for_terminal_exit_from_host(
    host_bridge: HostBridge,
    request: WaitForTerminalExitRequest,
    is_cancelled: impl Fn() -> bool + Send + 'static,
    trace: Option<AcpTraceSession>,
) -> Result<WaitForTerminalExitResponse, RuntimeError> {
    host_request(
        host_bridge,
        "terminal/wait_for_exit",
        request,
        None,
        is_cancelled,
        trace,
    )
    .await
}

pub(crate) async fn kill_terminal_from_host(
    host_bridge: HostBridge,
    request: KillTerminalRequest,
    trace: Option<AcpTraceSession>,
) -> Result<KillTerminalResponse, RuntimeError> {
    host_request(
        host_bridge,
        "terminal/kill",
        request,
        Some(HOST_CAPABILITY_TIMEOUT),
        || false,
        trace,
    )
    .await
}

pub(crate) async fn release_terminal_from_host(
    host_bridge: HostBridge,
    request: ReleaseTerminalRequest,
    trace: Option<AcpTraceSession>,
) -> Result<ReleaseTerminalResponse, RuntimeError> {
    host_request(
        host_bridge,
        "terminal/release",
        request,
        Some(HOST_CAPABILITY_TIMEOUT),
        || false,
        trace,
    )
    .await
}

pub(crate) async fn host_request<Request, Response>(
    host_bridge: HostBridge,
    method: &'static str,
    request: Request,
    timeout: Option<Duration>,
    is_cancelled: impl Fn() -> bool + Send + 'static,
    trace: Option<AcpTraceSession>,
) -> Result<Response, RuntimeError>
where
    Request: serde::Serialize + Send + 'static,
    Response: serde::de::DeserializeOwned + Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let params = serde_json::to_value(request)
            .map_err(|error| RuntimeError::Internal(error.to_string()))?;
        if let Some(trace) = &trace {
            trace.record_value(
                "agent_to_client",
                &format!("{method}.request"),
                params.clone(),
            );
        }
        let response = host_bridge.request_until(method, Some(params), timeout, is_cancelled)?;
        if let Some(trace) = &trace {
            trace.record_value(
                "client_to_agent",
                &format!("{method}.response"),
                response.clone(),
            );
        }
        if response.is_null() {
            return serde_json::from_value(serde_json::json!({}))
                .map_err(|error| RuntimeError::Internal(error.to_string()));
        }
        serde_json::from_value(response).map_err(|error| RuntimeError::Internal(error.to_string()))
    })
    .await
    .map_err(|error| RuntimeError::Internal(error.to_string()))?
}
