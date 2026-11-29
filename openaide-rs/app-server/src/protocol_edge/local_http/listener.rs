use std::io::ErrorKind;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

use serde_json::{json, Value};
use thiserror::Error;

use super::{LocalHttpAppHandler, LocalHttpProbeHandler, LocalHttpResponse};

const DEFAULT_TIMEOUT: Duration = Duration::from_millis(750);
/// Bounds liveness renewal and time-driven deliveries when nothing signals.
const POLL_FALLBACK_WAKE: Duration = Duration::from_millis(250);

mod http;
mod session_socket;
mod terminal_socket;
mod uploads;
mod viewer_downloads;
mod websocket;

use http::{
    read_http_request, write_event_stream_data, write_event_stream_headers,
    write_event_stream_heartbeat, write_file_download, write_http_response,
};
use session_socket::handle_session_socket;
pub(crate) use session_socket::SessionSocketTimeouts;
use terminal_socket::handle_terminal_socket;
use uploads::handle_file_upload;

pub struct LocalHttpProbeListener {
    listener: TcpListener,
    timeout: Duration,
}

impl LocalHttpProbeListener {
    pub fn bind_loopback() -> Result<Self, LocalHttpProbeListenerError> {
        Self::bind("127.0.0.1:0".parse().expect("static loopback address"))
    }

    pub fn bind(address: SocketAddr) -> Result<Self, LocalHttpProbeListenerError> {
        if !address.ip().is_loopback() {
            return Err(LocalHttpProbeListenerError::NonLoopbackBind);
        }
        let listener = TcpListener::bind(address)?;
        Ok(Self {
            listener,
            timeout: DEFAULT_TIMEOUT,
        })
    }

    #[cfg(test)]
    pub(crate) fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn local_addr(&self) -> Result<SocketAddr, LocalHttpProbeListenerError> {
        Ok(self.listener.local_addr()?)
    }

    pub fn handle_next(
        &self,
        handler: &mut LocalHttpProbeHandler,
    ) -> Result<(), LocalHttpProbeListenerError> {
        let (mut stream, peer) = self.listener.accept()?;
        if !peer.ip().is_loopback() {
            return Err(LocalHttpProbeListenerError::NonLoopbackPeer);
        }
        configure_timeouts(&stream, self.timeout)?;
        handle_stream(&mut stream, |request| {
            handler.handle(request.authorization.as_deref(), &request.body)
        })
    }

    pub fn handle_next_app(
        &self,
        handler: &mut LocalHttpAppHandler,
    ) -> Result<(), LocalHttpProbeListenerError> {
        let (mut stream, peer) = self.listener.accept()?;
        if !peer.ip().is_loopback() {
            return Err(LocalHttpProbeListenerError::NonLoopbackPeer);
        }
        configure_timeouts(&stream, self.timeout)?;
        handle_stream(&mut stream, |request| {
            handler.handle(
                request.authorization.as_deref(),
                request.connection_id.as_deref(),
                &request.body,
            )
        })
    }

    pub fn accept(&self) -> Result<TcpStream, LocalHttpProbeListenerError> {
        let (stream, peer) = self.listener.accept()?;
        if !peer.ip().is_loopback() {
            return Err(LocalHttpProbeListenerError::NonLoopbackPeer);
        }
        configure_timeouts(&stream, self.timeout)?;
        Ok(stream)
    }
}

pub(crate) struct LocalHttpRequest {
    pub method: String,
    pub target: String,
    pub authorization: Option<String>,
    pub connection_id: Option<String>,
    /// The Remote Device bridge forwarded this request.
    pub remote_device: bool,
    pub client_instance_id: Option<String>,
    pub task_id: Option<String>,
    pub file_name: Option<String>,
    pub upload_id: Option<String>,
    pub upload_offset: Option<usize>,
    pub upload_size: Option<usize>,
    pub upload_cancel: bool,
    /// `image` registers the upload as a Composer Image; absent means a general File Attachment.
    pub upload_kind: Option<String>,
    pub session_id: Option<String>,
    pub after_header_present: bool,
    pub after_sequence: Option<u64>,
    pub accepts_event_stream: bool,
    pub websocket_upgrade: bool,
    pub websocket_key: Option<String>,
    pub websocket_version: Option<String>,
    pub content_length: usize,
    pub initial_body: Vec<u8>,
    pub body: String,
}

pub fn handle_app_stream(
    stream: &mut TcpStream,
    handler: &LocalHttpAppHandler,
) -> Result<(), LocalHttpProbeListenerError> {
    handle_stream_with_socket_route(
        stream,
        |request| {
            handler.handle(
                request.authorization.as_deref(),
                request.connection_id.as_deref(),
                &request.body,
            )
        },
        |stream, request| handle_event_stream(stream, handler, request),
        |_stream, request| Ok(handle_session_poll(handler, request)),
        |stream, request| handle_file_upload(stream, handler, request),
        |stream, request| handle_file_download(stream, handler, request),
        |stream, request| {
            let terminal = request
                .target
                .split('?')
                .next()
                .is_some_and(|path| path.ends_with(crate::terminals::TERMINAL_SOCKET_PATH));
            if terminal {
                handle_terminal_socket(stream, handler, request)
            } else {
                handle_session_socket(stream, handler, request)
            }
        },
    )
}

pub(crate) fn handle_stream(
    stream: &mut TcpStream,
    handler: impl FnOnce(LocalHttpRequest) -> LocalHttpResponse,
) -> Result<(), LocalHttpProbeListenerError> {
    handle_stream_with_push(stream, handler, |_stream, _request| unreachable!())
}

fn handle_stream_with_push(
    stream: &mut TcpStream,
    handler: impl FnOnce(LocalHttpRequest) -> LocalHttpResponse,
    push: impl FnOnce(&mut TcpStream, LocalHttpRequest) -> Result<(), LocalHttpProbeListenerError>,
) -> Result<(), LocalHttpProbeListenerError> {
    handle_stream_with_routes(
        stream,
        handler,
        push,
        |_stream, _request| {
            Ok(LocalHttpResponse {
                status: 405,
                body: String::new(),
            })
        },
        |_stream, _request| Ok(()),
        |_stream, _request| Ok(()),
    )
}

fn handle_stream_with_routes(
    stream: &mut TcpStream,
    handler: impl FnOnce(LocalHttpRequest) -> LocalHttpResponse,
    push: impl FnOnce(&mut TcpStream, LocalHttpRequest) -> Result<(), LocalHttpProbeListenerError>,
    receive: impl FnOnce(
        &mut TcpStream,
        LocalHttpRequest,
    ) -> Result<LocalHttpResponse, LocalHttpProbeListenerError>,
    upload: impl FnOnce(&mut TcpStream, LocalHttpRequest) -> Result<(), LocalHttpProbeListenerError>,
    download: impl FnOnce(&mut TcpStream, LocalHttpRequest) -> Result<(), LocalHttpProbeListenerError>,
) -> Result<(), LocalHttpProbeListenerError> {
    handle_stream_with_socket_route(
        stream,
        handler,
        push,
        receive,
        upload,
        download,
        |stream, _request| {
            write_http_response(
                stream,
                &LocalHttpResponse {
                    status: 400,
                    body: String::new(),
                },
            )
        },
    )
}

/// `socket` takes over the connection for a WebSocket upgrade; every other
/// route answers one request and closes.
fn handle_stream_with_socket_route(
    stream: &mut TcpStream,
    handler: impl FnOnce(LocalHttpRequest) -> LocalHttpResponse,
    push: impl FnOnce(&mut TcpStream, LocalHttpRequest) -> Result<(), LocalHttpProbeListenerError>,
    receive: impl FnOnce(
        &mut TcpStream,
        LocalHttpRequest,
    ) -> Result<LocalHttpResponse, LocalHttpProbeListenerError>,
    upload: impl FnOnce(&mut TcpStream, LocalHttpRequest) -> Result<(), LocalHttpProbeListenerError>,
    download: impl FnOnce(&mut TcpStream, LocalHttpRequest) -> Result<(), LocalHttpProbeListenerError>,
    socket: impl FnOnce(&mut TcpStream, LocalHttpRequest) -> Result<(), LocalHttpProbeListenerError>,
) -> Result<(), LocalHttpProbeListenerError> {
    let request = match read_http_request(stream) {
        Ok(request) => LocalHttpRequest {
            method: request.method,
            target: request.target,
            authorization: request.authorization,
            connection_id: request.connection_id,
            remote_device: request.remote_device,
            client_instance_id: request.client_instance_id,
            task_id: request.task_id,
            file_name: request.file_name,
            upload_id: request.upload_id,
            upload_offset: request.upload_offset,
            upload_size: request.upload_size,
            upload_cancel: request.upload_cancel,
            upload_kind: request.upload_kind,
            session_id: request.session_id,
            after_header_present: request.after_header_present,
            after_sequence: request.after_sequence,
            accepts_event_stream: request.accepts_event_stream,
            websocket_upgrade: request.websocket_upgrade,
            websocket_key: request.websocket_key,
            websocket_version: request.websocket_version,
            content_length: request.content_length,
            initial_body: request.initial_body,
            body: request.body,
        },
        Err(error) => {
            // A suspended App Shell can pause after opening the socket but before
            // finishing its request. Closing on transient I/O lets the reliable
            // channel retry the identical frame; HTTP 400 would terminate it.
            if !error.is_transient_io() {
                let _ = write_http_response(
                    stream,
                    &LocalHttpResponse {
                        status: 400,
                        body: String::new(),
                    },
                );
            }
            return Err(error);
        }
    };
    if request.method == "GET" && request.websocket_upgrade {
        return socket(stream, request);
    }
    if request.method == "GET"
        && request
            .target
            .split('?')
            .next()
            .is_some_and(|path| path.ends_with("/download"))
    {
        return download(stream, request);
    }
    if request.method != "POST" {
        if request.method == "OPTIONS" {
            write_http_response(
                stream,
                &LocalHttpResponse {
                    status: 204,
                    body: String::new(),
                },
            )
            .map_err(|error| {
                error.with_request_context("write_response", Some(&request.method), None, Some(204))
            })?;
            return Ok(());
        }
        if request.method == "GET" {
            let method = request.method.clone();
            let connection_id = request.connection_id.clone();
            let response = receive(stream, request)?;
            let status = response.status;
            return write_http_response(stream, &response).map_err(|error| {
                error.with_request_context(
                    "write_response",
                    Some(&method),
                    connection_id.as_deref(),
                    Some(status),
                )
            });
        }
        write_http_response(
            stream,
            &LocalHttpResponse {
                status: 405,
                body: String::new(),
            },
        )
        .map_err(|error| {
            error.with_request_context("write_response", Some(&request.method), None, Some(405))
        })?;
        return Ok(());
    }
    let method = request.method.clone();
    let connection_id = request.connection_id.clone();
    if request
        .target
        .split('?')
        .next()
        .is_some_and(|path| path.ends_with("/upload") || path.ends_with("/upload/chunk"))
    {
        return upload(stream, request);
    }
    if request.accepts_event_stream {
        return push(stream, request);
    }
    let response = handler(request);
    let status = response.status;
    write_http_response(stream, &response).map_err(|error| {
        error.with_request_context(
            "write_response",
            Some(&method),
            connection_id.as_deref(),
            Some(status),
        )
    })
}

fn handle_file_download(
    stream: &mut TcpStream,
    handler: &LocalHttpAppHandler,
    request: LocalHttpRequest,
) -> Result<(), LocalHttpProbeListenerError> {
    let target = request.target.as_str();
    if let Some(handle) = query_value(target, "fileViewerHandle") {
        return viewer_downloads::download(stream, handler, &request, &handle);
    }
    if let Some(file_handle_id) = query_value(target, "fileHandleId") {
        let resolved = match handler.resolve_file_handle(
            request.authorization.as_deref(),
            query_value(target, "clientInstanceId").as_deref(),
            Some(&file_handle_id),
        ) {
            Ok(resolved) => resolved,
            Err(response) => return write_http_response(stream, &response),
        };
        return write_file_download(stream, &resolved.path, &resolved.label);
    }
    let attachment_index =
        query_value(target, "attachmentIndex").and_then(|value| value.parse().ok());
    let resolved = match handler.resolve_sent_file(
        request.authorization.as_deref(),
        query_value(target, "clientInstanceId").as_deref(),
        query_value(target, "taskId").as_deref(),
        query_value(target, "messageId").as_deref(),
        attachment_index,
    ) {
        Ok(resolved) => resolved,
        Err(response) => return write_http_response(stream, &response),
    };
    write_file_download(stream, &resolved.path, &resolved.label)
}

fn query_value(target: &str, name: &str) -> Option<String> {
    target.split_once('?')?.1.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (percent_decode(key) == name).then(|| percent_decode(value))
    })
}

fn percent_decode(value: &str) -> String {
    let mut decoded = Vec::with_capacity(value.len());
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                decoded.push(high * 16 + low);
                index += 3;
                continue;
            }
        } else if bytes[index] == b'+' {
            decoded.push(b' ');
            index += 1;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex_value(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

fn handle_session_poll(
    handler: &LocalHttpAppHandler,
    request: LocalHttpRequest,
) -> LocalHttpResponse {
    if let Some(response) = reliable_session_poll_request_error(&request) {
        return response;
    }
    let session_id = request
        .session_id
        .as_deref()
        .expect("validated reliable-session poll has a session id");
    let after = request
        .after_sequence
        .expect("validated reliable-session poll has an acknowledgement");
    let deadline = std::time::Instant::now() + Duration::from_secs(25);
    let signal = handler.delivery_signal();
    loop {
        // Snapshot before polling so a delivery queued meanwhile still wakes.
        let seen = signal.generation();
        let response = handler.poll_session(
            request.authorization.as_deref(),
            request.connection_id.as_deref(),
            session_id,
            after,
        );
        let now = std::time::Instant::now();
        if response.status != 204 || now >= deadline {
            return response;
        }
        signal.wait_changed(seen, POLL_FALLBACK_WAKE.min(deadline - now));
    }
}

/// Reports only the safe shape of a rejected poll; header values remain private.
fn reliable_session_poll_request_error(request: &LocalHttpRequest) -> Option<LocalHttpResponse> {
    let reason_code = if request.session_id.is_none() {
        "missing_session_id"
    } else if !request.after_header_present {
        "missing_after"
    } else if request.after_sequence.is_none() {
        "invalid_after"
    } else {
        return None;
    };
    crate::logging::warn(
        "reliable_session_poll_rejected",
        json!({
            "reason_code": reason_code,
            "session_id_present": request.session_id.is_some(),
            "after_header_present": request.after_header_present,
        }),
    );
    Some(LocalHttpResponse {
        status: 400,
        body: json!({ "code": reason_code }).to_string(),
    })
}

fn handle_event_stream(
    stream: &mut TcpStream,
    handler: &LocalHttpAppHandler,
    request: LocalHttpRequest,
) -> Result<(), LocalHttpProbeListenerError> {
    let lease = match handler.begin_event_stream(
        request.authorization.as_deref(),
        request.connection_id.as_deref(),
    ) {
        Ok(connection_id) => connection_id,
        Err(response) => return write_http_response(stream, &response),
    };
    let result = (|| {
        write_event_stream_headers(stream)?;
        let mut last_heartbeat = std::time::Instant::now();
        while handler.event_stream_is_current(&lease) {
            let messages = handler.drain_push_messages(&lease);
            if !messages.is_empty() {
                write_event_stream_data(stream, &messages)?;
                if !handler.observe_event_stream_activity(&lease) {
                    break;
                }
                last_heartbeat = std::time::Instant::now();
            } else if last_heartbeat.elapsed() >= Duration::from_secs(1) {
                write_event_stream_heartbeat(stream)?;
                if !handler.observe_event_stream_activity(&lease) {
                    break;
                }
                last_heartbeat = std::time::Instant::now();
            }
            std::thread::sleep(Duration::from_millis(16));
        }
        Ok(())
    })();
    handler.finish_event_stream(&lease);
    result
}

fn configure_timeouts(
    stream: &TcpStream,
    timeout: Duration,
) -> Result<(), LocalHttpProbeListenerError> {
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    Ok(())
}

#[derive(Debug, Error)]
pub enum LocalHttpProbeListenerError {
    #[error("LocalHttp probe listener I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("LocalHttp probe listener I/O failed during {phase}: {source}")]
    IoWithContext {
        phase: &'static str,
        method: Option<String>,
        connection_id: Option<String>,
        status: Option<u16>,
        #[source]
        source: std::io::Error,
    },
    #[error("LocalHttp probe listener must bind loopback")]
    NonLoopbackBind,
    #[error("LocalHttp probe peer must be loopback")]
    NonLoopbackPeer,
    #[error("malformed LocalHttp probe request: {0}")]
    MalformedRequest(&'static str),
}

impl LocalHttpProbeListenerError {
    pub fn with_request_context(
        self,
        phase: &'static str,
        method: Option<&str>,
        connection_id: Option<&str>,
        status: Option<u16>,
    ) -> Self {
        match self {
            Self::Io(source) => Self::IoWithContext {
                phase,
                method: method.map(str::to_string),
                connection_id: connection_id.map(str::to_string),
                status,
                source,
            },
            error => error,
        }
    }

    pub fn is_transient_io(&self) -> bool {
        matches!(
            self,
            Self::Io(error) if is_transient_socket_kind(error.kind())
        ) || matches!(
            self,
            Self::IoWithContext { source, .. } if is_transient_socket_kind(source.kind())
        )
    }

    pub fn diagnostic_fields(&self) -> Value {
        let mut fields = json!({
            "error": self.to_string(),
            "transient": self.is_transient_io(),
        });
        if let Self::MalformedRequest(reason) = self {
            fields["error_kind"] = json!("malformed_request");
            fields["reason_code"] = json!(diagnostic_reason_code(reason));
        }
        if let Some(kind) = self.io_error_kind() {
            fields["ioKind"] = json!(format!("{kind:?}"));
        }
        if let Self::IoWithContext {
            phase,
            method,
            connection_id,
            status,
            ..
        } = self
        {
            fields["phase"] = json!(phase);
            if let Some(method) = method {
                fields["method"] = json!(method);
            }
            if let Some(connection_id) = connection_id {
                fields["connectionId"] = json!(connection_id);
            }
            if let Some(status) = status {
                fields["status"] = json!(status);
            }
        }
        fields
    }

    fn io_error_kind(&self) -> Option<ErrorKind> {
        match self {
            Self::Io(error) => Some(error.kind()),
            Self::IoWithContext { source, .. } => Some(source.kind()),
            _ => None,
        }
    }
}

fn diagnostic_reason_code(reason: &str) -> String {
    let mut code = String::with_capacity(reason.len());
    let mut needs_separator = false;
    for character in reason.chars() {
        if character.is_ascii_alphanumeric() {
            if needs_separator && !code.is_empty() {
                code.push('_');
            }
            code.push(character.to_ascii_lowercase());
            needs_separator = false;
        } else {
            needs_separator = true;
        }
    }
    code
}

fn is_transient_socket_kind(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::Interrupted
            | ErrorKind::TimedOut
            | ErrorKind::WouldBlock
            // Browsers routinely close event streams during navigation, refresh, and suspension.
            | ErrorKind::BrokenPipe
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
    )
}

#[cfg(test)]
mod tests;
