use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::app_server_client::runner::{
    AttachOrLaunchRequirements, AttachOrLaunchRunResult, AttachOrLaunchRunner,
};
use crate::app_server_client::StorageWriterState;
use crate::client_lifecycle::AppServerTime;
use crate::protocol_edge::local_http::listener::LocalHttpProbeListener;
use crate::protocol_edge::stdio::ProtocolEdgeStdioDispatcher;
use crate::storage_runtime::{EndpointRecordStore, StateRoot};

use super::{
    expire_local_http_clients, publish_local_http_probe_endpoint,
    publish_local_http_probe_listener, request_shutdown_after_last_client,
    task_storage_maintenance_due,
};

#[test]
fn task_storage_maintenance_is_due_every_six_hours() {
    let due = |seconds| task_storage_maintenance_due(Duration::from_secs(seconds)); // timing: data
    assert!(!due(21_599));
    assert!(due(21_600));
}

#[test]
fn published_local_http_endpoint_is_reused_by_attach_or_launch() {
    let state_dir = tempfile::TempDir::new().expect("state dir");
    let runtime_dir = tempfile::TempDir::new().expect("runtime dir");
    let state_root = StateRoot::resolve(state_dir.path()).expect("state root");
    let dispatcher = ProtocolEdgeStdioDispatcher::new_for_test(state_root.clone());
    let probe_facts = dispatcher.shared_gateway().probe_facts();

    let _published = publish_local_http_probe_endpoint(
        dispatcher.shared_gateway(),
        &state_root,
        runtime_dir.path(),
    )
    .expect("publish endpoint");

    let runner = AttachOrLaunchRunner::new(
        EndpointRecordStore::new(runtime_dir.path()),
        runtime_dir.path().join("launch.lock"),
    );
    let result = runner
        .run_with_local_transports(
            state_root.fingerprint(),
            &AttachOrLaunchRequirements {
                required_protocol_version: probe_facts.protocol_version,
                required_app_version: probe_facts.app_version,
            },
            StorageWriterState::Available,
        )
        .expect("attach-or-launch");

    assert!(matches!(
        result,
        AttachOrLaunchRunResult::AttachExisting { .. }
    ));
}

#[test]
fn published_local_http_endpoint_serves_product_requests_with_connection_id() {
    let state_dir = tempfile::TempDir::new().expect("state dir");
    let runtime_dir = tempfile::TempDir::new().expect("runtime dir");
    let state_root = StateRoot::resolve(state_dir.path()).expect("state root");
    let dispatcher = ProtocolEdgeStdioDispatcher::new_for_test(state_root.clone());
    let endpoint_records = EndpointRecordStore::new(runtime_dir.path());

    let _published = publish_local_http_probe_endpoint(
        dispatcher.shared_gateway(),
        &state_root,
        runtime_dir.path(),
    )
    .expect("publish endpoint");
    let record = endpoint_records
        .read(state_root.fingerprint())
        .unwrap()
        .expect("endpoint record");

    let response = post_json(
        &record.endpoints[0].address,
        &record.auth_token,
        Some("client-1"),
        &json!({
            "jsonrpc": "2.0",
            "id": "probe-product",
            "method": "client/probe",
            "params": {}
        })
        .to_string(),
    );

    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    let body = response.split("\r\n\r\n").nth(1).expect("body");
    let messages: Value = serde_json::from_str(body).unwrap();
    assert_eq!(messages[0]["id"], "probe-product");
    assert_eq!(
        messages[0]["result"]["result"]["stateRootFingerprint"],
        state_root.fingerprint().as_str()
    );
}

#[test]
fn published_local_http_endpoint_accepts_next_request_while_one_connection_is_slow() {
    let state_dir = tempfile::TempDir::new().expect("state dir");
    let runtime_dir = tempfile::TempDir::new().expect("runtime dir");
    let state_root = StateRoot::resolve(state_dir.path()).expect("state root");
    let dispatcher = ProtocolEdgeStdioDispatcher::new_for_test(state_root.clone());
    let endpoint_records = EndpointRecordStore::new(runtime_dir.path());

    // The slow connection never times out, so the next request is answered only
    // if it is served without waiting for the slow one.
    let _published = publish_local_http_probe_listener(
        LocalHttpProbeListener::bind_loopback()
            .unwrap()
            .with_timeout(crate::test_sync::NEVER),
        dispatcher.shared_gateway(),
        &state_root,
        runtime_dir.path(),
    )
    .expect("publish endpoint");
    let record = endpoint_records
        .read(state_root.fingerprint())
        .unwrap()
        .expect("endpoint record");

    let stalled = open_partial_post(&record.endpoints[0].address, &record.auth_token);
    let response = post_json(
        &record.endpoints[0].address,
        &record.auth_token,
        None,
        &json!({
            "jsonrpc": "2.0",
            "id": "client_probe",
            "method": "client/probe",
            "params": {}
        })
        .to_string(),
    );
    drop(stalled);

    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
}

#[test]
fn private_replacement_credential_gracefully_stops_published_endpoint() {
    let state_dir = tempfile::TempDir::new().expect("state dir");
    let runtime_dir = tempfile::TempDir::new().expect("runtime dir");
    let state_root = StateRoot::resolve(state_dir.path()).expect("state root");
    let dispatcher = ProtocolEdgeStdioDispatcher::new_for_test(state_root.clone());
    let endpoint_records = EndpointRecordStore::new(runtime_dir.path());
    let published = publish_local_http_probe_endpoint(
        dispatcher.shared_gateway(),
        &state_root,
        runtime_dir.path(),
    )
    .expect("publish endpoint");
    let record = endpoint_records
        .read(state_root.fingerprint())
        .unwrap()
        .expect("endpoint record");
    let request = json!({
        "jsonrpc": "2.0",
        "id": "app_server_replace",
        "method": "appServer/replace",
        "params": {}
    })
    .to_string();

    let webview_attempt = post_json(
        &record.endpoints[0].address,
        &record.auth_token,
        None,
        &request,
    );
    assert!(webview_attempt.starts_with("HTTP/1.1 403 Forbidden\r\n"));
    let replacement = post_json(
        &record.endpoints[0].address,
        record
            .replacement_token
            .as_deref()
            .expect("replacement token"),
        None,
        &request,
    );
    assert!(replacement.starts_with("HTTP/1.1 200 OK\r\n"));
    let logs = crate::logging::capture_test_logs();
    assert!(matches!(
        published.shutdown_when_requested().unwrap(),
        crate::app_lifecycle::ShutdownCompletion::CleanRelease
    ));
    assert_eq!(
        stop_reason(&logs, &record.server_id).as_deref(),
        Some("replacement_requested")
    );
}

#[test]
fn explicit_last_vscode_detach_gracefully_stops_published_endpoint() {
    let state_dir = tempfile::TempDir::new().expect("state dir");
    let runtime_dir = tempfile::TempDir::new().expect("runtime dir");
    let state_root = StateRoot::resolve(state_dir.path()).expect("state root");
    let dispatcher = ProtocolEdgeStdioDispatcher::new_for_test(state_root.clone());
    let endpoint_records = EndpointRecordStore::new(runtime_dir.path());
    let published = publish_local_http_probe_endpoint(
        dispatcher.shared_gateway(),
        &state_root,
        runtime_dir.path(),
    )
    .expect("publish endpoint");
    let record = endpoint_records
        .read(state_root.fingerprint())
        .unwrap()
        .expect("endpoint record");

    let initialized = post_json(
        &record.endpoints[0].address,
        &record.auth_token,
        Some("vscode-connection-1"),
        &json!({
            "jsonrpc": "2.0",
            "id": "initialize-host",
            "method": "client/initialize",
            "params": {
                "clientInstanceId": "vscode-host-1",
                "shell": { "kind": "vscodeExtension", "name": "OpenAIDE" },
                "requestedSurface": { "kind": "home" },
                "workspaceRoots": []
            }
        })
        .to_string(),
    );
    assert!(initialized.starts_with("HTTP/1.1 200 OK\r\n"));
    let detached = post_json(
        &record.endpoints[0].address,
        &record.auth_token,
        Some("vscode-connection-1"),
        &json!({
            "jsonrpc": "2.0",
            "id": "detach-host",
            "method": "client/detach",
            "params": {}
        })
        .to_string(),
    );
    assert!(detached.starts_with("HTTP/1.1 200 OK\r\n"));
    let logs = crate::logging::capture_test_logs();
    assert!(matches!(
        published.shutdown_when_requested().unwrap(),
        crate::app_lifecycle::ShutdownCompletion::CleanRelease
    ));
    assert_eq!(
        stop_reason(&logs, &record.server_id).as_deref(),
        Some("last_client_detached")
    );
}

/// The stop cause this endpoint logged; tests share one log stream, so match its id.
fn stop_reason(logs: &crate::logging::TestLogCapture, server_id: &str) -> Option<String> {
    logs.snapshot().into_iter().find_map(|entry| {
        let fields = entry.get("fields")?;
        (entry.get("event")?.as_str()? == "app_server_stop_requested"
            && fields.get("server_id")?.as_str()? == server_id)
            .then(|| fields.get("reason_code")?.as_str().map(str::to_string))
            .flatten()
    })
}

#[test]
fn inactive_last_client_expiry_enters_draining_until_a_client_reconnects() {
    let state_dir = tempfile::TempDir::new().expect("state dir");
    let runtime_dir = tempfile::TempDir::new().expect("runtime dir");
    let state_root = StateRoot::resolve(state_dir.path()).expect("state root");
    let dispatcher = ProtocolEdgeStdioDispatcher::new_for_test(state_root.clone());
    let gateway = dispatcher.shared_gateway();
    let endpoint_records = EndpointRecordStore::new(runtime_dir.path());
    let _published =
        publish_local_http_probe_endpoint(gateway.clone(), &state_root, runtime_dir.path())
            .expect("publish endpoint");
    let record = endpoint_records
        .read(state_root.fingerprint())
        .unwrap()
        .expect("endpoint record");

    let initialized = post_json(
        &record.endpoints[0].address,
        &record.auth_token,
        Some("vscode-connection-1"),
        &initialize_request("initialize-first", "vscode-host-1"),
    );
    assert!(initialized.starts_with("HTTP/1.1 200 OK\r\n"));

    let now = AppServerTime::now();
    assert!(expire_local_http_clients(&gateway, AppServerTime(now.0 + 30_001)).is_empty());
    let expired = expire_local_http_clients(&gateway, AppServerTime(now.0 + 40_002));
    assert_eq!(expired.len(), 1);

    let (shutdown_sender, shutdown_receiver) = mpsc::channel();
    assert!(request_shutdown_after_last_client(
        &gateway,
        &expired,
        &shutdown_sender,
        Duration::ZERO,
    ));
    assert_eq!(
        shutdown_receiver.try_recv(),
        Ok(crate::app_lifecycle::ShutdownCause::LastClientExpired)
    );

    let draining_probe = post_json(
        &record.endpoints[0].address,
        &record.auth_token,
        None,
        &json!({
            "jsonrpc": "2.0",
            "id": "probe-draining",
            "method": "client/probe",
            "params": {}
        })
        .to_string(),
    );
    let body = draining_probe.split("\r\n\r\n").nth(1).expect("body");
    let messages: Value = serde_json::from_str(body).unwrap();
    assert_eq!(messages["result"]["result"]["lifecycle"], "draining");

    let reinitialized = post_json(
        &record.endpoints[0].address,
        &record.auth_token,
        Some("vscode-connection-2"),
        &initialize_request("initialize-after-expiry", "vscode-host-1"),
    );
    assert!(reinitialized.starts_with("HTTP/1.1 200 OK\r\n"));
    let body = reinitialized.split("\r\n\r\n").nth(1).expect("body");
    let messages: Value = serde_json::from_str(body).unwrap();
    assert!(messages[0]["result"]["result"]["snapshot"].is_object());

    let (shutdown_sender, shutdown_receiver) = mpsc::channel();
    assert!(!request_shutdown_after_last_client(
        &gateway,
        &expired,
        &shutdown_sender,
        Duration::ZERO,
    ));
    assert!(shutdown_receiver.try_recv().is_err());

    let running_probe = post_json(
        &record.endpoints[0].address,
        &record.auth_token,
        None,
        &json!({
            "jsonrpc": "2.0",
            "id": "probe-running",
            "method": "client/probe",
            "params": {}
        })
        .to_string(),
    );
    let body = running_probe.split("\r\n\r\n").nth(1).expect("body");
    let messages: Value = serde_json::from_str(body).unwrap();
    assert_eq!(messages["result"]["result"]["lifecycle"], "running");
}

/// A published App Server whose clients are driven over its real HTTP endpoint.
struct PublishedServer {
    record: crate::storage_runtime::RuntimeEndpointRecord,
    gateway: crate::protocol_edge::SharedRpcGateway,
    published: super::PublishedAppServerEndpoint,
    _state_dir: tempfile::TempDir,
    _runtime_dir: tempfile::TempDir,
}

impl PublishedServer {
    fn start() -> Self {
        let state_dir = tempfile::TempDir::new().expect("state dir");
        let runtime_dir = tempfile::TempDir::new().expect("runtime dir");
        let state_root = StateRoot::resolve(state_dir.path()).expect("state root");
        let gateway =
            ProtocolEdgeStdioDispatcher::new_for_test(state_root.clone()).shared_gateway();
        let published =
            publish_local_http_probe_endpoint(gateway.clone(), &state_root, runtime_dir.path())
                .expect("publish endpoint");
        let record = EndpointRecordStore::new(runtime_dir.path())
            .read(state_root.fingerprint())
            .unwrap()
            .expect("endpoint record");
        Self {
            record,
            gateway,
            published,
            _state_dir: state_dir,
            _runtime_dir: runtime_dir,
        }
    }

    /// Initializes `client` and returns the reply, whether it was accepted or not.
    fn initialize(&self, client: &str, from: Origin) -> Value {
        self.post(client, from, &initialize_request("initialize", client))
    }

    fn detach(&self, client: &str, from: Origin) {
        let body = json!({
            "jsonrpc": "2.0", "id": "detach", "method": "client/detach", "params": {}
        });
        let reply = self.post(client, from, &body.to_string());
        assert!(reply.to_string().contains("detach"), "{reply}");
    }

    fn post(&self, client: &str, from: Origin, body: &str) -> Value {
        // A Remote Device's request head passes the bridge before it reaches the listener.
        let response = post_head(
            &self.record.endpoints[0].address,
            |head| match from {
                Origin::SameComputer => head.into_bytes(),
                Origin::RemoteDevice => {
                    crate::remote_devices::bridge::trust_head(
                        head.as_bytes(),
                        &self.record.auth_token,
                    )
                    .expect("bridged head")
                    .bytes
                }
            },
            &self.record.auth_token,
            client,
            body,
        );
        let body = response.split("\r\n\r\n").nth(1).expect("body");
        serde_json::from_str(body).unwrap()
    }

    fn stopping(&self) -> bool {
        self.gateway.should_shutdown_after_last_client()
    }
}

#[derive(Clone, Copy)]
enum Origin {
    SameComputer,
    RemoteDevice,
}

#[test]
fn a_remote_device_does_not_keep_a_started_app_server_running() {
    let server = PublishedServer::start();
    server.initialize("desktop", Origin::SameComputer);
    server.initialize("phone", Origin::RemoteDevice);

    server.detach("desktop", Origin::SameComputer);

    assert!(server.stopping());
    assert!(matches!(
        server.published.shutdown_when_requested().unwrap(),
        crate::app_lifecycle::ShutdownCompletion::CleanRelease
    ));
}

#[test]
fn another_same_computer_client_takes_over_the_app_server() {
    let server = PublishedServer::start();
    server.initialize("desktop", Origin::SameComputer);
    server.initialize("editor", Origin::SameComputer);
    server.initialize("phone", Origin::RemoteDevice);

    server.detach("desktop", Origin::SameComputer);
    assert!(!server.stopping());

    server.detach("phone", Origin::RemoteDevice);
    assert!(!server.stopping());

    server.detach("editor", Origin::SameComputer);
    assert!(server.stopping());
}

#[test]
fn a_remote_device_cannot_revive_an_app_server_whose_owner_left() {
    let server = PublishedServer::start();
    server.initialize("desktop", Origin::SameComputer);
    server.detach("desktop", Origin::SameComputer);

    let refused = server.initialize("phone", Origin::RemoteDevice);

    assert!(refused.to_string().contains("serverStopping"), "{refused}");
    assert!(server.stopping());
}

#[test]
fn an_app_server_without_an_owner_stops_after_its_last_remote_device() {
    let server = PublishedServer::start();
    server.initialize("phone", Origin::RemoteDevice);
    server.initialize("tablet", Origin::RemoteDevice);

    server.detach("phone", Origin::RemoteDevice);
    assert!(!server.stopping());

    server.detach("tablet", Origin::RemoteDevice);
    assert!(server.stopping());
}

#[test]
fn a_crashed_owner_is_treated_as_gone_once_its_grace_ends() {
    let server = PublishedServer::start();
    server.initialize("desktop", Origin::SameComputer);
    let now = AppServerTime::now();
    server
        .gateway
        .expire_inactive_clients(AppServerTime(now.0 + 30_001));
    // The phone connects inside the window in which Desktop may still come back.
    server.initialize("phone", Origin::RemoteDevice);
    assert!(!server.stopping());

    server
        .gateway
        .expire_inactive_clients(AppServerTime(now.0 + 40_002));

    assert!(server.stopping());
}

#[test]
fn a_restarted_desktop_takes_the_app_server_back_before_its_grace_ends() {
    let server = PublishedServer::start();
    server.initialize("desktop-before", Origin::SameComputer);
    let now = AppServerTime::now();
    server
        .gateway
        .expire_inactive_clients(AppServerTime(now.0 + 30_001));
    server.initialize("desktop-after", Origin::SameComputer);

    server.gateway.expire_client_after_reconnect_grace(
        &openaide_app_server_protocol::ids::ClientInstanceId::from("desktop-before"),
        AppServerTime(now.0 + 40_002),
    );

    assert!(!server.stopping());
}

fn initialize_request(id: &str, client_instance_id: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "client/initialize",
        "params": {
            "clientInstanceId": client_instance_id,
            "shell": { "kind": "vscodeExtension", "name": "OpenAIDE" },
            "requestedSurface": { "kind": "home" },
            "workspaceRoots": []
        }
    })
    .to_string()
}

fn post_json(address: &str, token: &str, connection_id: Option<&str>, body: &str) -> String {
    let target = address.strip_prefix("http://").expect("http address");
    let (authority, path) = target
        .split_once('/')
        .map(|(authority, path)| (authority, format!("/{path}")))
        .unwrap_or((target, "/".to_string()));
    let connection_header = connection_id
        .map(|id| format!("X-OpenAIDE-Connection-Id: {id}\r\n"))
        .unwrap_or_default();
    let wire = format!(
        "POST {path} HTTP/1.1\r\nHost: {authority}\r\nAuthorization: Bearer {token}\r\n{connection_header}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(authority).unwrap();
    stream
        .set_read_timeout(Some(crate::test_sync::WATCHDOG))
        .unwrap();
    stream.write_all(wire.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

/// Posts `body` after `bridge` had its chance to rewrite the request head.
fn post_head(
    address: &str,
    bridge: impl FnOnce(String) -> Vec<u8>,
    token: &str,
    connection_id: &str,
    body: &str,
) -> String {
    let target = address.strip_prefix("http://").expect("http address");
    let (authority, path) = target.split_once('/').expect("endpoint path");
    let head = format!(
        "POST /{path} HTTP/1.1\r\nHost: {authority}\r\nAuthorization: Bearer {token}\r\nX-OpenAIDE-Connection-Id: {connection_id}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let mut stream = TcpStream::connect(authority).unwrap();
    stream
        .set_read_timeout(Some(crate::test_sync::WATCHDOG))
        .unwrap();
    stream.write_all(&bridge(head)).unwrap();
    stream.write_all(body.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

fn open_partial_post(address: &str, token: &str) -> TcpStream {
    let target = address.strip_prefix("http://").expect("http address");
    let (authority, path) = target
        .split_once('/')
        .map(|(authority, path)| (authority, format!("/{path}")))
        .unwrap_or((target, "/".to_string()));
    let wire = format!(
        "POST {path} HTTP/1.1\r\nHost: {authority}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: 999\r\nConnection: close\r\n\r\n{{"
    );
    let mut stream = TcpStream::connect(authority).unwrap();
    stream.write_all(wire.as_bytes()).unwrap();
    stream
}
