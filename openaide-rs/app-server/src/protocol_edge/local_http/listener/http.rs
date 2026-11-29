use std::io::{Read, Write};
use std::net::TcpStream;

use crate::client_lifecycle::REMOTE_DEVICE_CONNECTION_PREFIX;
use crate::protocol_edge::local_http::LocalHttpResponse;
use crate::remote_devices::bridge::REMOTE_DEVICE_HEADER;

use super::LocalHttpProbeListenerError;

const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 10 * 1024 * 1024;

pub(super) struct HttpRequest {
    pub method: String,
    pub target: String,
    pub authorization: Option<String>,
    pub connection_id: Option<String>,
    /// Set by the Remote Device bridge, whose requests otherwise look same-computer.
    pub remote_device: bool,
    pub client_instance_id: Option<String>,
    pub task_id: Option<String>,
    pub file_name: Option<String>,
    pub upload_id: Option<String>,
    pub upload_offset: Option<usize>,
    pub upload_size: Option<usize>,
    pub upload_cancel: bool,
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

/// The id the protocol layer knows a connection by, which carries where it came from.
pub(super) fn connection_id_for_origin(id: &str, remote_device: bool) -> String {
    if remote_device {
        format!("{REMOTE_DEVICE_CONNECTION_PREFIX}{id}")
    } else {
        id.to_string()
    }
}

pub(super) fn read_http_request(
    stream: &mut TcpStream,
) -> Result<HttpRequest, LocalHttpProbeListenerError> {
    let mut bytes = Vec::new();
    let header_end = read_headers(stream, &mut bytes)?;
    let headers = std::str::from_utf8(&bytes[..header_end])
        .map_err(|_| LocalHttpProbeListenerError::MalformedRequest("headers are not UTF-8"))?
        .to_string();
    let method = request_method(&headers)?;
    let target = request_target(&headers)?;
    let authorization = header_value(&headers, "authorization").map(str::to_string);
    let remote_device = header_value(&headers, REMOTE_DEVICE_HEADER).is_some();
    let connection_id = header_value(&headers, "x-openaide-connection-id")
        .map(|id| connection_id_for_origin(id, remote_device));
    let client_instance_id =
        header_value(&headers, "x-openaide-client-instance-id").map(str::to_string);
    let task_id = header_value(&headers, "x-openaide-task-id").map(str::to_string);
    let file_name = header_value(&headers, "x-openaide-file-name").map(percent_decode);
    let upload_id = header_value(&headers, "x-openaide-upload-id").map(str::to_string);
    let upload_offset = header_value(&headers, "x-openaide-upload-offset")
        .and_then(|value| value.parse::<usize>().ok());
    let upload_size = header_value(&headers, "x-openaide-upload-size")
        .and_then(|value| value.parse::<usize>().ok());
    let upload_cancel = header_value(&headers, "x-openaide-upload-cancel") == Some("true");
    let upload_kind = header_value(&headers, "x-openaide-upload-kind").map(str::to_string);
    let session_id = header_value(&headers, "x-openaide-session-id").map(str::to_string);
    let after_header = header_value(&headers, "x-openaide-after");
    let after_header_present = after_header.is_some();
    let after_sequence = after_header.and_then(|value| value.parse::<u64>().ok());
    let accepts_event_stream = header_value(&headers, "accept").is_some_and(|value| {
        value
            .split(',')
            .any(|item| item.trim() == "text/event-stream")
    });
    let websocket_upgrade = header_value(&headers, "upgrade")
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"));
    let websocket_key = header_value(&headers, "sec-websocket-key").map(str::to_string);
    let websocket_version = header_value(&headers, "sec-websocket-version").map(str::to_string);
    let content_length = content_length(&headers, &method)?;
    let is_upload = target
        .split('?')
        .next()
        .is_some_and(|path| path.ends_with("/upload") || path.ends_with("/upload/chunk"));
    if !is_upload && content_length > MAX_BODY_BYTES {
        return Err(LocalHttpProbeListenerError::MalformedRequest(
            "body is too large",
        ));
    }
    let body_start = header_end + 4;
    if !is_upload {
        read_body(
            stream,
            &mut bytes,
            body_start,
            content_length,
            &method,
            connection_id.as_deref(),
        )?;
    }
    let available_body_end = bytes.len().min(body_start.saturating_add(content_length));
    let initial_body = bytes[body_start..available_body_end].to_vec();
    let body = if is_upload {
        String::new()
    } else {
        std::str::from_utf8(&initial_body)
            .map_err(|_| LocalHttpProbeListenerError::MalformedRequest("body is not UTF-8"))?
            .to_string()
    };
    Ok(HttpRequest {
        method,
        target,
        authorization,
        connection_id,
        remote_device,
        client_instance_id,
        task_id,
        file_name,
        upload_id,
        upload_offset,
        upload_size,
        upload_cancel,
        upload_kind,
        session_id,
        after_header_present,
        after_sequence,
        accepts_event_stream,
        websocket_upgrade,
        websocket_key,
        websocket_version,
        content_length,
        initial_body,
        body,
    })
}

pub(super) fn write_event_stream_headers(
    stream: &mut TcpStream,
) -> Result<(), LocalHttpProbeListenerError> {
    stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nAccess-Control-Allow-Origin: *\r\nConnection: keep-alive\r\n\r\n",
    )?;
    stream.flush()?;
    Ok(())
}

pub(super) fn write_event_stream_data(
    stream: &mut TcpStream,
    data: &str,
) -> Result<(), LocalHttpProbeListenerError> {
    write!(stream, "data: {data}\n\n")?;
    stream.flush()?;
    Ok(())
}

pub(super) fn write_event_stream_heartbeat(
    stream: &mut TcpStream,
) -> Result<(), LocalHttpProbeListenerError> {
    stream.write_all(b": heartbeat\n\n")?;
    stream.flush()?;
    Ok(())
}

pub(super) fn write_http_response(
    stream: &mut TcpStream,
    response: &LocalHttpResponse,
) -> Result<(), LocalHttpProbeListenerError> {
    let content_type = if response.body.is_empty() {
        String::new()
    } else {
        "Content-Type: application/json\r\n".to_string()
    };
    let wire = format!(
        "HTTP/1.1 {} {}\r\n{}Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Authorization, Content-Type, X-OpenAIDE-Connection-Id, X-OpenAIDE-Client-Instance-Id, X-OpenAIDE-Session-Id, X-OpenAIDE-After, X-OpenAIDE-Task-Id, X-OpenAIDE-File-Name, X-OpenAIDE-Upload-Id, X-OpenAIDE-Upload-Offset, X-OpenAIDE-Upload-Size, X-OpenAIDE-Upload-Cancel, X-OpenAIDE-Upload-Kind\r\nAccess-Control-Max-Age: 600\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        response.status,
        reason_phrase(response.status),
        content_type,
        response.body.len(),
        response.body
    );
    stream.write_all(wire.as_bytes())?;
    Ok(())
}

pub(super) fn write_file_download(
    stream: &mut TcpStream,
    path: &std::path::Path,
    label: &str,
) -> Result<(), LocalHttpProbeListenerError> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let safe_label = label
        .chars()
        .map(|character| match character {
            '\r' | '\n' | '"' | '\\' => '_',
            other if other.is_control() => '_',
            other => other,
        })
        .collect::<String>();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"{safe_label}\"\r\nAccess-Control-Allow-Origin: *\r\nCache-Control: no-store\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n"
    )?;
    std::io::copy(&mut file, stream)?;
    Ok(())
}

fn read_headers(
    stream: &mut TcpStream,
    bytes: &mut Vec<u8>,
) -> Result<usize, LocalHttpProbeListenerError> {
    loop {
        let mut chunk = [0_u8; 512];
        let read = stream.read(&mut chunk).map_err(|error| {
            LocalHttpProbeListenerError::Io(error).with_request_context(
                "read_headers",
                None,
                None,
                None,
            )
        })?;
        if read == 0 {
            return Err(LocalHttpProbeListenerError::MalformedRequest(
                "connection closed before headers completed",
            ));
        }
        bytes.extend_from_slice(&chunk[..read]);
        if let Some(index) = header_end_index(bytes) {
            return Ok(index);
        }
        if bytes.len() > MAX_HEADER_BYTES {
            return Err(LocalHttpProbeListenerError::MalformedRequest(
                "headers are too large",
            ));
        }
    }
}

fn read_body(
    stream: &mut TcpStream,
    bytes: &mut Vec<u8>,
    body_start: usize,
    content_length: usize,
    method: &str,
    connection_id: Option<&str>,
) -> Result<(), LocalHttpProbeListenerError> {
    while bytes.len() - body_start < content_length {
        let mut chunk = [0_u8; 512];
        let read = stream.read(&mut chunk).map_err(|error| {
            LocalHttpProbeListenerError::Io(error).with_request_context(
                "read_body",
                Some(method),
                connection_id,
                None,
            )
        })?;
        if read == 0 {
            return Err(LocalHttpProbeListenerError::MalformedRequest(
                "connection closed before body completed",
            ));
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    Ok(())
}

fn request_method(headers: &str) -> Result<String, LocalHttpProbeListenerError> {
    let request_line =
        headers
            .lines()
            .next()
            .ok_or(LocalHttpProbeListenerError::MalformedRequest(
                "missing request line",
            ))?;
    let method = request_line.split_whitespace().next().ok_or(
        LocalHttpProbeListenerError::MalformedRequest("missing method"),
    )?;
    Ok(method.to_string())
}

fn request_target(headers: &str) -> Result<String, LocalHttpProbeListenerError> {
    headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .map(str::to_string)
        .ok_or(LocalHttpProbeListenerError::MalformedRequest(
            "missing request target",
        ))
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

fn content_length(headers: &str, method: &str) -> Result<usize, LocalHttpProbeListenerError> {
    let Some(value) = header_value(headers, "content-length") else {
        // Browser CORS preflights have no body and are not required to carry a
        // Content-Length header. Protocol POST requests remain strictly framed.
        return if method == "OPTIONS" || method == "GET" {
            Ok(0)
        } else {
            Err(LocalHttpProbeListenerError::MalformedRequest(
                "missing Content-Length",
            ))
        };
    };
    value
        .parse::<usize>()
        .map_err(|_| LocalHttpProbeListenerError::MalformedRequest("invalid Content-Length"))
}

fn header_value<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().skip(1).find_map(|line| {
        let (header_name, value) = line.split_once(':')?;
        header_name
            .eq_ignore_ascii_case(name)
            .then_some(value.trim())
    })
}

fn header_end_index(bytes: &[u8]) -> Option<usize> {
    bytes.windows(4).position(|window| window == b"\r\n\r\n")
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        _ => "Status",
    }
}
