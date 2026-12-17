use super::*;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::{mpsc, Arc, Barrier};
use std::time::Duration;

use crate::agent::acp_active_session_manager::AcpActiveSessionManager;
use crate::agent::acp_auth_method_cache::AcpAuthMethodCache;
use crate::agent::registry::{AgentCatalogRecord, AgentRegistry};
use crate::agent::registry_handle::AgentRegistryHandle;
use crate::agent::AgentPromptOutcome;
use crate::agent::{AgentSecretResolver, AgentSessionSetConfigOptionRequest, TurnCancellation};
use crate::protocol::errors::RuntimeError;
use crate::protocol::host::HostBridge;
use crate::protocol::model::AgentAuthenticateStatus;

fn config_id(value: &str) -> crate::protocol::model::ConfigOptionCurrentValue {
    crate::protocol::model::ConfigOptionCurrentValue::id(value)
}

fn catalog_id<'a>(catalog: &'a ConfigOptionsCatalog, id: &str) -> Option<&'a str> {
    catalog
        .options
        .iter()
        .find(|option| option.id == id)
        .and_then(|option| option.current_value.as_id())
}

fn fixture_runtime(
    temp: &tempfile::TempDir,
    session_id: &str,
) -> Option<(AcpAgentRuntime, PathBuf)> {
    fixture_runtime_with_secret_env(temp, session_id, Vec::new())
}

fn fixture_runtime_with_secret_env(
    temp: &tempfile::TempDir,
    session_id: &str,
    secret_env: Vec<String>,
) -> Option<(AcpAgentRuntime, PathBuf)> {
    if !python3_available() {
        eprintln!("skipping ACP active-session runtime fixture: python3 not found");
        return None;
    }

    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let runtime = AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "python3".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        env: vec![
            (
                "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                log_path.to_string_lossy().to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                session_id.to_string(),
            ),
        ],
        secret_env,
    });
    Some((runtime, log_path))
}

/// Releases a fixture step that waits on `await_release` with the same suffix.
fn release_fixture(log_path: &Path, suffix: &str) {
    let mut gate = log_path.as_os_str().to_owned();
    gate.push(suffix);
    fs::write(gate, "release").expect("release fixture gate");
}

fn fixture_runtime_with_prompt_mode(
    temp: &tempfile::TempDir,
    session_id: &str,
    prompt_mode: &str,
) -> Option<(AcpAgentRuntime, PathBuf)> {
    if !python3_available() {
        eprintln!("skipping ACP active-session runtime fixture: python3 not found");
        return None;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    Some((
        AcpAgentRuntime::new(AcpAgentConfig {
            agent_id: "codex".to_string(),
            command: "python3".to_string(),
            args: vec![script_path.to_string_lossy().to_string()],
            env: vec![
                (
                    "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                    log_path.to_string_lossy().to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                    session_id.to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_PROMPT_MODE".to_string(),
                    prompt_mode.to_string(),
                ),
            ],
            secret_env: Vec::new(),
        }),
        log_path,
    ))
}

fn fixture_runtime_with_resume_commands(
    temp: &tempfile::TempDir,
    session_id: &str,
) -> Option<(AcpAgentRuntime, PathBuf)> {
    if !python3_available() {
        eprintln!("skipping ACP active-session runtime fixture: python3 not found");
        return None;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    Some((
        AcpAgentRuntime::new(AcpAgentConfig {
            agent_id: "codex".to_string(),
            command: "python3".to_string(),
            args: vec![script_path.to_string_lossy().to_string()],
            env: vec![
                (
                    "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                    log_path.to_string_lossy().to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                    session_id.to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_RESUME_COMMANDS".to_string(),
                    "1".to_string(),
                ),
            ],
            secret_env: Vec::new(),
        }),
        log_path,
    ))
}

fn fixture_manager(
    temp: &tempfile::TempDir,
    session_id: &str,
) -> Option<(AcpActiveSessionManager, PathBuf)> {
    if !python3_available() {
        eprintln!("skipping ACP active-session manager fixture: python3 not found");
        return None;
    }

    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let manager = AcpActiveSessionManager::new(
        AgentRegistry::codex(AcpAgentConfig {
            agent_id: "codex".to_string(),
            command: "python3".to_string(),
            args: vec![script_path.to_string_lossy().to_string()],
            env: vec![
                (
                    "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                    log_path.to_string_lossy().to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                    session_id.to_string(),
                ),
            ],
            secret_env: Vec::new(),
        }),
        HostBridge::disabled(),
        AcpAuthMethodCache::default(),
    );
    Some((manager, log_path))
}

fn colliding_session_runtime(
    temp: &tempfile::TempDir,
    session_id: &str,
) -> Option<(AcpAgentRuntime, PathBuf, PathBuf)> {
    if !python3_available() {
        eprintln!("skipping ACP colliding-session fixture: python3 not found");
        return None;
    }

    let script_path = temp.path().join("fixture_agent.py");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let records = ["agent-a", "agent-b"].map(|agent_id| {
        let log_path = temp.path().join(format!("{agent_id}.log"));
        AgentCatalogRecord::custom(
            agent_id.to_string(),
            agent_id.to_string(),
            "C".to_string(),
            true,
            "python3".to_string(),
            String::new(),
            vec![script_path.to_string_lossy().to_string()],
            HashMap::from([
                (
                    "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                    log_path.to_string_lossy().to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                    session_id.to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_CONFIG_OPTIONS".to_string(),
                    "1".to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_PROMPT_MODE".to_string(),
                    "wait_for_cancel".to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_TITLE".to_string(),
                    format!("{agent_id} title"),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_LOG_DETAILS".to_string(),
                    "1".to_string(),
                ),
            ]),
            Vec::new(),
        )
    });
    let registry = AgentRegistry::from_agent_catalog(records.into_iter().collect())
        .expect("two-Agent fixture registry");
    Some((
        AcpAgentRuntime::new_with_registry(
            AgentRegistryHandle::new(registry),
            HostBridge::disabled(),
        ),
        temp.path().join("agent-a.log"),
        temp.path().join("agent-b.log"),
    ))
}

fn python3_available() -> bool {
    Command::new("python3").arg("--version").output().is_ok()
}

fn cwd_string() -> String {
    env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("/"))
        .to_string_lossy()
        .to_string()
}

fn start_request(task_id: &str, cwd: String) -> AgentSessionStart {
    AgentSessionStart {
        agent_id: "codex".to_string(),
        task_id: task_id.to_string(),
        cwd,
        model_id: None,
        context: Vec::new(),
        cancellation: TurnCancellation::new(),
        secret_resolver: None,
    }
}

#[test]
fn new_session_uses_agent_defaults_without_stored_config_reconciliation() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, _log_path)) = fixture_runtime(&temp, "reconciled-session") else {
        return;
    };
    let session = runtime
        .start_session(start_request("task-default-config", cwd_string()))
        .expect("start with Agent defaults");

    assert_eq!(session.session_id, "reconciled-session");
    assert!(session
        .config_catalog
        .is_some_and(|catalog| catalog.options.is_empty()));
}

#[test]
fn new_session_keeps_the_complete_agent_catalog() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    if !python3_available() {
        return;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let runtime = AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "python3".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        env: vec![
            (
                "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                log_path.to_string_lossy().to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                "catalog-session".to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_CONFIG_OPTIONS".to_string(),
                "1".to_string(),
            ),
        ],
        secret_env: Vec::new(),
    });
    let session = runtime
        .start_session(start_request("task-agent-catalog", cwd_string()))
        .expect("start with complete Agent catalog");
    let catalog = session.config_catalog.expect("config catalog");
    assert_eq!(catalog.options[0].id, "mode");
    assert_eq!(catalog.options[0].current_value.as_id(), Some("agent"));
    assert_eq!(catalog.options[1].id, "model");
    assert_eq!(
        catalog.options[1].current_value.as_id(),
        Some("gpt-5.6-sol")
    );
}

fn inactive_runtime() -> AcpAgentRuntime {
    AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "openaide-test-agent".to_string(),
        args: Vec::new(),
        env: Vec::new(),
        secret_env: Vec::new(),
    })
}

fn read_fixture_methods(log_path: &Path) -> Vec<String> {
    fs::read_to_string(log_path)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn wait_for_method(log_path: &Path, method: &str) {
    wait_for_method_count(log_path, method, 1);
}

fn wait_for_method_count(log_path: &Path, method: &str, expected_count: usize) {
    crate::test_sync::wait_until(
        &format!("{expected_count} fixture calls to {method}"),
        || {
            read_fixture_methods(log_path)
                .iter()
                .filter(|seen| seen.as_str() == method)
                .count()
                >= expected_count
        },
    );
}

#[track_caller]
fn wait_until(predicate: impl FnMut() -> bool) {
    crate::test_sync::wait_until("fixture condition", predicate);
}

#[derive(Debug)]
struct ObservedTerminalHostRequest {
    method: String,
    session_id: String,
    terminal_id: Option<String>,
}

fn run_terminal_host(
    host_bridge: HostBridge,
    requests: mpsc::Receiver<crate::protocol::host::HostRequest>,
    expected_releases: usize,
) -> (
    mpsc::Receiver<ObservedTerminalHostRequest>,
    std::thread::JoinHandle<()>,
) {
    let (observed_tx, observed_rx) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let mut created = 0;
        let mut released = 0;
        loop {
            let request = requests
                .recv_timeout(crate::test_sync::WATCHDOG)
                .expect("terminal host request");
            let params = request.params.as_ref().expect("terminal host params");
            let observed = ObservedTerminalHostRequest {
                method: request.method.clone(),
                session_id: params["sessionId"].as_str().unwrap_or_default().to_string(),
                terminal_id: params["terminalId"].as_str().map(str::to_string),
            };
            observed_tx.send(observed).expect("observe host request");
            let result = match request.method.as_str() {
                "terminal/create" => {
                    created += 1;
                    serde_json::json!({ "terminalId": format!("fixture-terminal-{created}") })
                }
                "terminal/wait_for_exit" => serde_json::json!({ "exitCode": 0 }),
                _ => serde_json::Value::Null,
            };
            assert!(host_bridge.try_handle_response(&serde_json::json!({
                "jsonrpc": "2.0",
                "id": request.id,
                "result": result,
            })));
            if request.method == "terminal/release" {
                released += 1;
                if released == expected_releases {
                    break;
                }
            }
        }
    });
    (observed_rx, handle)
}

fn expect_terminal_host_request(
    observed: &mpsc::Receiver<ObservedTerminalHostRequest>,
    method: &str,
) -> ObservedTerminalHostRequest {
    let request = observed
        .recv_timeout(crate::test_sync::WATCHDOG)
        .unwrap_or_else(|_| panic!("expected {method} host request"));
    assert_eq!(request.method, method);
    request
}

fn fixture_agent_script() -> &'static str {
    r#"import json
import os
import sys
import time
import threading

log_path = os.environ["OPENAIDE_ACP_FIXTURE_LOG"]
session_id = os.environ.get("OPENAIDE_ACP_FIXTURE_SESSION", "fixture-session")
prompt_mode = os.environ.get("OPENAIDE_ACP_FIXTURE_PROMPT_MODE", "")
exit_on_second_new = os.environ.get("OPENAIDE_ACP_FIXTURE_EXIT_ON_SECOND_NEW", "") == "1"
supports_resume = os.environ.get("OPENAIDE_ACP_FIXTURE_RESUME", "1") == "1"
supports_close = os.environ.get("OPENAIDE_ACP_FIXTURE_CLOSE", "1") == "1"
with_config_options = os.environ.get("OPENAIDE_ACP_FIXTURE_CONFIG_OPTIONS", "") == "1"
config_response_delay = float(os.environ.get("OPENAIDE_ACP_FIXTURE_CONFIG_RESPONSE_DELAY", "0"))
fixture_title = os.environ.get("OPENAIDE_ACP_FIXTURE_TITLE", "")
log_details = os.environ.get("OPENAIDE_ACP_FIXTURE_LOG_DETAILS", "") == "1"
auth_method = os.environ.get("OPENAIDE_ACP_FIXTURE_AUTH_METHOD", "agent")
auth_status_kind = os.environ.get("OPENAIDE_ACP_FIXTURE_AUTH_STATUS", "")
with_resume_commands = os.environ.get("OPENAIDE_ACP_FIXTURE_RESUME_COMMANDS", "") == "1"
pending_prompt_ids = []
pending_config_messages = []
prompt_request_count = 0
next_session_number = 0
closed_session_count = 0

def log(method):
    with open(log_path, "a", encoding="utf-8") as file:
        file.write(method + "\n")

if "OPENAIDE_SECRET_TEST" in os.environ:
    log("secret:" + os.environ["OPENAIDE_SECRET_TEST"])

def await_release(suffix):
    # Tests order the fixture with a release file instead of a delay. A missing
    # release is a test defect, so the fixture exits instead of continuing.
    deadline = time.monotonic() + 120
    while not os.path.exists(log_path + suffix):
        if time.monotonic() >= deadline:
            sys.exit(3)
        time.sleep(0.01)  # timing: poll

def respond_id(message_id, result):
    sys.stdout.write(json.dumps({
        "jsonrpc": "2.0",
        "id": message_id,
        "result": result,
    }) + "\n")
    sys.stdout.flush()

def respond(message, result):
    respond_id(message.get("id"), result)

def notify(method, params):
    sys.stdout.write(json.dumps({
        "jsonrpc": "2.0",
        "method": method,
        "params": params,
    }) + "\n")
    sys.stdout.flush()

def notify_text_chunk(text):
    notify("session/update", {
        "sessionId": session_id,
        "update": {
            "sessionUpdate": "agent_message_chunk",
            "content": {
                "type": "text",
                "text": text,
            },
        },
    })

def notify_title(title):
    notify("session/update", {
        "sessionId": session_id,
        "update": {
            "sessionUpdate": "session_info_update",
            "title": title,
        },
    })

def request_terminal(request_id):
    sys.stdout.write(json.dumps({
        "jsonrpc": "2.0",
        "id": request_id,
        "method": "terminal/create",
        "params": {
            "sessionId": session_id,
            "command": "long-running-fixture",
        },
    }) + "\n")
    sys.stdout.flush()

def initialize_result():
    session_capabilities = {
        "delete": {},
        "list": {},
    }
    if supports_close:
        session_capabilities["close"] = {}
        session_capabilities["fork"] = {}
    if supports_resume:
        session_capabilities["resume"] = {}
    advertised_auth = {"id": "test-auth", "name": "Test auth"}
    if auth_method == "terminal":
        advertised_auth = {
            "id": "test-auth",
            "name": "Terminal auth",
            "type": "terminal",
            "args": ["login"],
            "env": {"LOGIN_MODE": "1"},
        }
    return {
        "protocolVersion": 1,
        "agentCapabilities": {
            "auth": {"logout": {}},
            "loadSession": True,
            "sessionCapabilities": session_capabilities,
        },
        "authMethods": [advertised_auth],
    }

for line in sys.stdin:
    message = json.loads(line)
    method = message.get("method")
    if method is not None:
        log(method)
    if method is None:
        log("terminal/create.response")
    elif method == "initialize":
        respond(message, initialize_result())
        if auth_status_kind:
            notify("_auth/status_update", {"authStatus": {"kind": auth_status_kind}})
    elif method == "session/new":
        for server in message.get("params", {}).get("mcpServers", []):
            env = {item["name"]: item["value"] for item in server.get("env", [])}
            log("mcp:" + server.get("name", "") + ":" + env.get("TOKEN", ""))
        next_session_number += 1
        if (prompt_mode == "hang_second_new" or session_id == "timeout-isolation") and next_session_number >= 2:
            continue
        elif exit_on_second_new and next_session_number >= 2:
            sys.exit(1)
        elif prompt_mode == "host_terminal_during_new_hang":
            request_terminal("startup-terminal-create")
        elif session_id == "__counter__":
            respond(message, {"sessionId": f"counter-session-{next_session_number}"})
        elif session_id == "__second_new_error__" and next_session_number >= 2:
            sys.stdout.write(json.dumps({
                "jsonrpc": "2.0",
                "id": message.get("id"),
                "error": {"code": -32000, "message": "second session rejected"},
            }) + "\n")
            sys.stdout.flush()
        else:
            result = {"sessionId": session_id}
            if with_config_options:
                result["configOptions"] = [{
                    "id": "mode",
                    "name": "Mode",
                    "type": "select",
                    "currentValue": "agent",
                    "options": [
                        {"value": "agent", "name": "Agent"},
                        {"value": "agent-full-access", "name": "Agent (full access)"},
                    ],
                }, {
                    "id": "model",
                    "name": "Model",
                    "type": "select",
                    "currentValue": "gpt-5.6-sol",
                    "options": [
                        {"value": "gpt-5.6-sol", "name": "GPT-5.6-Sol"},
                        {"value": "gpt-5.5", "name": "GPT-5.5"},
                    ],
                }]
            respond(message, result)
            if prompt_mode == "title_after_new":
                notify_title("Agent generated title")
            elif prompt_mode == "usage_after_new":
                notify("session/update", {
                    "sessionId": session_id,
                    "update": {"sessionUpdate": "usage_update", "used": 12000, "size": 300000},
                })
            elif fixture_title:
                notify_title(fixture_title)
    elif method == "session/load":
        if prompt_mode == "config_times_out_before_load":
            while pending_config_messages:
                config_message = pending_config_messages.pop(0)
                respond(config_message, {"configOptions": []})
        if prompt_mode == "load_replay":
            notify_text_chunk("replayed through active attachment")
        respond(message, {"configOptions": []})
    elif method == "session/resume":
        if prompt_mode == "exit_on_resume":
            sys.exit(1)
        respond(message, {
            "configOptions": [{
                "id": "model",
                "name": "Model",
                "type": "select",
                "currentValue": "gpt-5.6-sol",
                "options": [
                    {"value": "gpt-5.6-sol", "name": "GPT-5.6-Sol"},
                    {"value": "gpt-5.5", "name": "GPT-5.5"},
                ],
            }],
        })
        if with_resume_commands:
            notify("session/update", {
                "sessionId": session_id,
                "update": {
                    "sessionUpdate": "available_commands_update",
                    "availableCommands": [{
                        "name": "web",
                        "description": "Search the web",
                    }],
                },
            })
        if session_id == "idle-session":
            notify_title("Title after idle resume")
    elif method == "session/list":
        if prompt_mode == "concurrent_list":
            def release_listing(request):
                await_release(".release-list")
                respond(request, {"sessions": []})
            threading.Thread(target=release_listing, args=(message,), daemon=True).start()
            continue
        if prompt_mode in ("blocked_list", "pending_prompt_and_slow_list"):
            await_release(".release-list")
        respond(message, {"sessions": []})
        if prompt_mode == "pending_prompt_and_slow_list" and pending_prompt_ids:
            respond_id(pending_prompt_ids.pop(0), {"stopReason": "end_turn"})
    elif method == "authenticate":
        if session_id == "auth-lock-session":
            continue
        respond(message, {})
    elif method == "logout":
        respond(message, {})
    elif method == "_openaide/accountLimits/read" and session_id == "limits-session":
        # The push and the answer differ so a test can tell which one it observed.
        notify("_openaide/accountLimits", {"accountLimits": {
            "subscriptionType": "pro",
            "windows": [
                {"type": "five_hour", "utilization": 40, "resetsAt": None},
                {"type": "seven_day", "utilization": 75, "resetsAt": "2027-01-15T08:00:00.000Z"},
            ],
        }})
        respond(message, {"accountLimits": {
            "subscriptionType": "pro",
            "windows": [{"type": "five_hour", "utilization": 41, "resetsAt": None}],
        }})
    elif method == "session/prompt":
        if log_details:
            log("prompt:" + json.dumps(message.get("params", {}), sort_keys=True))
        prompt_request_count += 1
        if session_id == "timeout-isolation":
            def finish_prompt(request):
                await_release(".release-prompt")
                respond(request, {"stopReason": "end_turn"})
            threading.Thread(target=finish_prompt, args=(message,), daemon=True).start()
        elif prompt_mode.startswith("exit_on_prompt:"):
            sys.exit(int(prompt_mode.split(":", 1)[1]))
        elif prompt_mode.startswith("signal_on_prompt:"):
            os.kill(os.getpid(), int(prompt_mode.split(":", 1)[1]))
        elif prompt_mode == "host_terminal_wait_for_cancel":
            pending_prompt_ids.append(message.get("id"))
            request_terminal("prompt-terminal-create-1")
            request_terminal("prompt-terminal-create-2")
        elif prompt_mode in ("wait_for_cancel", "pending_prompt_and_slow_list", "prompt_ends_before_config_response", "config_waits_for_cancel", "prompt_ends_before_close_response") or (
            prompt_mode == "hold_first_cancel_response" and prompt_request_count == 1
        ):
            pending_prompt_ids.append(message.get("id"))
        elif prompt_mode == "primary_ends_while_steer_pending" and prompt_request_count == 1:
            pending_prompt_ids.append(message.get("id"))
        elif prompt_mode == "primary_ends_while_steer_pending" and prompt_request_count == 2:
            pending_prompt_ids.append(message.get("id"))
            respond_id(pending_prompt_ids.pop(0), {"stopReason": "end_turn"})
        elif prompt_mode == "steer_ends_while_primary_pending" and prompt_request_count == 1:
            pending_prompt_ids.append(message.get("id"))
        elif prompt_mode == "steer_ends_while_primary_pending" and prompt_request_count == 2:
            respond(message, {"stopReason": "end_turn"})
        elif prompt_mode == "late_text_after_response":
            respond(message, {"stopReason": "end_turn"})
            notify_text_chunk("late response text")
        elif prompt_mode == "late_text_after_prompt_return":
            respond(message, {"stopReason": "end_turn"})
            await_release(".release-late-text")
            notify_text_chunk("session-owned late text")
        elif prompt_mode == "unowned_cycle_after_response":
            # The Agent ends the turn, then starts a cycle of its own and goes quiet,
            # as it does while one of its tools waits on a Question.
            # The cycle runs beside the read loop, so a close request is still logged.
            respond(message, {"stopReason": "end_turn"})
            def run_cycle():
                await_release(".release-cycle-start")
                notify("_session/state_changed", {"sessionId": session_id, "state": "requires_action"})
                notify_text_chunk("waiting on the user")
                await_release(".release-cycle-end")
                notify("_session/state_changed", {"sessionId": session_id, "state": "idle"})
            threading.Thread(target=run_cycle, daemon=True).start()
        elif prompt_mode == "title_during_prompt":
            notify_title("Title from active turn")
            respond(message, {"stopReason": "end_turn"})
        elif prompt_mode.startswith("stop_reason:"):
            respond(message, {"stopReason": prompt_mode.split(":", 1)[1]})
        else:
            respond(message, {"stopReason": "end_turn"})
    elif method == "session/set_config_option":
        params = message.get("params", {})
        if prompt_mode in ("config_waits_for_cancel", "config_times_out_before_load"):
            pending_config_messages.append(message)
            continue
        if log_details:
            log("config:" + json.dumps(params, sort_keys=True))
        if prompt_mode in (
            "primary_ends_while_steer_pending",
            "steer_ends_while_primary_pending",
            "prompt_ends_before_config_response",
        ) and pending_prompt_ids:
            respond_id(pending_prompt_ids.pop(0), {
                "stopReason": "end_turn",
                "usage": {"totalTokens": 999, "inputTokens": 111, "outputTokens": 888},
            })
        if config_response_delay > 0:
            # timing: contract — the response arrives later than a past, shorter deadline.
            time.sleep(config_response_delay)
        config_id = params.get("configId", "model")
        value = params.get("value", "gpt-5")
        if prompt_mode == "config_update_before_config_response":
            notify("session/update", {
                "sessionId": session_id,
                "update": {
                    "sessionUpdate": "config_option_update",
                    "configOptions": [{
                        "id": "model",
                        "name": "Model",
                        "type": "select",
                        "currentValue": "gpt-intermediate",
                        "options": [
                            {"value": "gpt-intermediate", "name": "Intermediate"},
                            {"value": "gpt-final", "name": "Final"},
                        ],
                    }],
                },
            })
        if with_config_options:
            respond(message, {
                "configOptions": [{
                    "id": "mode", "name": "Mode", "type": "select",
                    "currentValue": "agent",
                    "options": [
                        {"value": "agent", "name": "Agent"},
                        {"value": "agent-full-access", "name": "Agent (full access)"},
                    ],
                }, {
                    "id": "model", "name": "Model", "type": "select",
                    "currentValue": value,
                    "options": [
                        {"value": "gpt-5.6-sol", "name": "GPT-5.6-Sol"},
                        {"value": "gpt-5.5", "name": "GPT-5.5"},
                    ],
                }],
            })
            continue
        respond(message, {
            "configOptions": [{
                "id": config_id,
                "name": "Model",
                "type": "select",
                "currentValue": value,
                "options": [
                    {"value": "gpt-5", "name": "GPT 5"},
                    {"value": "gpt-5.5", "name": "GPT 5.5"}
                ],
            }],
        })
    elif method == "session/cancel":
        if prompt_mode == "hold_first_cancel_response":
            await_release(".release-cancel")
        while pending_prompt_ids:
            respond_id(pending_prompt_ids.pop(0), {"stopReason": "cancelled"})
        while pending_config_messages:
            config_message = pending_config_messages.pop(0)
            respond(config_message, {"configOptions": [{
                "id": "model", "name": "Model", "type": "select",
                "currentValue": config_message["params"]["value"],
                "options": [{"value": "gpt-5.5", "name": "GPT 5.5"}],
            }]})
    elif method == "session/fork":
        respond(message, {"sessionId": "forked-session"})
    elif method == "session/close":
        if prompt_mode == "prompt_ends_before_close_response":
            notify_text_chunk("final text before close")
            while pending_prompt_ids:
                respond_id(pending_prompt_ids.pop(0), {"stopReason": "cancelled"})
        respond(message, {})
        if session_id == "idle-session":
            closed_session_count += 1
            if closed_session_count >= 2:
                break
        elif session_id == "__counter__":
            closed_session_count += 1
            if closed_session_count >= 2 and closed_session_count >= next_session_number:
                break
        elif session_id == "duplicate-session":
            closed_session_count += 1
            if closed_session_count >= 2:
                break
        else:
            break
    elif method == "session/delete":
        if session_id == "reject-delete":
            sys.stdout.write(json.dumps({
                "jsonrpc": "2.0", "id": message["id"],
                "error": {"code": -32600, "message": "Deletion rejected"},
            }) + "\n")
            sys.stdout.flush()
            continue
        respond(message, {})
        if prompt_mode == "concurrent_list":
            continue
        break
    else:
        sys.stdout.write(json.dumps({
            "jsonrpc": "2.0",
            "id": message.get("id"),
            "error": {"code": -32601, "message": "unknown method"},
        }) + "\n")
        sys.stdout.flush()
"#
}

struct StaticSecretResolver {
    values: HashMap<String, String>,
}

struct StaticMcpResolver;

impl AgentSecretResolver for StaticMcpResolver {
    fn resolve_secret_env(
        &self,
        _agent_id: &str,
        _names: &[String],
    ) -> Result<HashMap<String, String>, RuntimeError> {
        Ok(HashMap::new())
    }

    fn resolve_mcp_servers(
        &self,
        _capabilities: &crate::agent::acp_schema::McpCapabilities,
    ) -> Result<Vec<crate::agent::acp_schema::McpServer>, RuntimeError> {
        Ok(vec![crate::agent::acp_schema::McpServer::Stdio(
            crate::agent::acp_schema::McpServerStdio::new("Filesystem", "/usr/bin/mcp").env(vec![
                crate::agent::acp_schema::EnvVariable::new("TOKEN", "resolved-token"),
            ]),
        )])
    }
}

impl AgentSecretResolver for StaticSecretResolver {
    fn resolve_secret_env(
        &self,
        _agent_id: &str,
        names: &[String],
    ) -> Result<HashMap<String, String>, RuntimeError> {
        names
            .iter()
            .map(|name| {
                self.values
                    .get(name)
                    .map(|value| (name.clone(), value.clone()))
                    .ok_or_else(|| RuntimeError::NotReady(format!("missing secret env {name}")))
            })
            .collect()
    }
}

#[test]
fn start_prompt_and_close_dispatch_through_active_sessions() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "runtime-session") else {
        return;
    };

    let session = runtime
        .start_session(start_request("task-runtime-start", cwd_string()))
        .expect("start session");
    assert_eq!(session.session_id, "runtime-session");

    runtime
        .prompt(
            AgentPrompt {
                agent_id: "codex".to_string(),
                task_id: "task-runtime-start".to_string(),
                session_id: session.session_id.clone(),
                text: "hello".to_string(),
                attachments: Vec::new(),
                cancellation: TurnCancellation::new(),
            },
            Arc::new(CapturingEventSink::default()),
        )
        .expect("prompt");
    runtime
        .close_session(&session.key())
        .expect("close session");

    assert_eq!(
        read_fixture_methods(&log_path),
        [
            "initialize",
            "session/new",
            "session/prompt",
            "session/close"
        ]
    );
}

#[test]
fn listing_sessions_does_not_create_a_native_session() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "unused-list-session") else {
        return;
    };

    runtime
        .list_sessions(AgentListSessionsRequest {
            wakes_agent: true,
            operation_id: uuid::Uuid::new_v4().to_string(),
            agent_id: "codex".to_string(),
            cwd: Some(cwd_string()),
            cursor: None,
        })
        .expect("list sessions");

    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/list"]
    );
}

#[test]
fn resumed_native_session_is_closed_after_the_idle_timeout() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "idle-session") else {
        return;
    };
    // The attachment stays open until the test has attached its sink.
    let runtime = runtime.with_session_idle_timeout(crate::test_sync::NEVER);

    let resumed = runtime
        .resume_session(AgentSessionResume {
            agent_id: "codex".to_string(),
            task_id: "task-idle-session".to_string(),
            session_id: "idle-session".to_string(),
            cwd: cwd_string(),
            model_id: None,
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
        .expect("resume expired session");
    let session_sink = Arc::new(CapturingSessionSink::default());
    runtime
        .attach_session_event_sink(&resumed.key(), session_sink.clone())
        .expect("attach resumed session sink");
    wait_until(|| !session_sink.metadata_updates().is_empty());
    assert_eq!(
        session_sink.metadata_updates(),
        vec![AgentSessionMetadataUpdate {
            title: AgentMetadataField::Value("Title after idle resume".to_string()),
            updated_at: AgentMetadataField::Unchanged,
        }]
    );
    runtime.set_session_idle_timeout(crate::test_sync::EXPIRES);
    wait_for_method(&log_path, "session/close");
    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/resume", "session/close"]
    );
}

#[test]
fn active_prompt_suspends_native_session_idle_expiration() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    if !python3_available() {
        return;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let runtime = Arc::new(
        AcpAgentRuntime::new(AcpAgentConfig {
            agent_id: "codex".to_string(),
            command: "python3".to_string(),
            args: vec![script_path.to_string_lossy().to_string()],
            env: vec![
                (
                    "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                    log_path.to_string_lossy().to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                    "idle-running-prompt".to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_PROMPT_MODE".to_string(),
                    "wait_for_cancel".to_string(),
                ),
            ],
            secret_env: Vec::new(),
        })
        .with_session_idle_timeout(crate::test_sync::EXPIRES),
    );
    let session = runtime
        .start_session(start_request("task-idle-running", cwd_string()))
        .expect("start session");
    let prompt_session_id = session.session_id.clone();
    let prompt_handle = std::thread::spawn({
        let runtime = runtime.clone();
        move || {
            runtime.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-idle-running".to_string(),
                    session_id: prompt_session_id,
                    text: "keep working".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            )
        }
    });
    wait_for_method(&log_path, "session/prompt");

    // The fixture holds the prompt until it is cancelled.
    crate::test_sync::outlast(crate::test_sync::EXPIRES);
    assert!(!read_fixture_methods(&log_path)
        .iter()
        .any(|method| method == "session/close"));

    runtime
        .cancel_session(&session.key())
        .expect("cancel prompt");
    assert_eq!(
        prompt_handle.join().expect("prompt thread").unwrap(),
        AgentPromptOutcome::Cancelled
    );
    wait_for_method(&log_path, "session/close");
}

#[test]
fn agent_cycle_after_the_turn_suspends_native_session_idle_expiration() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((_runtime, log_path)) = fixture_runtime(&temp, "idle-unowned-cycle") else {
        return;
    };
    let script_path = temp.path().join("fixture_agent.py");
    let runtime = AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "python3".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        env: vec![
            (
                "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                log_path.to_string_lossy().to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                "idle-unowned-cycle".to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_PROMPT_MODE".to_string(),
                "unowned_cycle_after_response".to_string(),
            ),
        ],
        secret_env: Vec::new(),
    })
    .with_session_idle_timeout(crate::test_sync::NEVER);
    let session = runtime
        .start_session(start_request("task-idle-unowned-cycle", cwd_string()))
        .expect("start session");
    let session_sink = Arc::new(CapturingSessionSink::default());
    runtime
        .attach_session_event_sink(&session.key(), session_sink.clone())
        .expect("attach session sink");
    runtime
        .prompt(
            AgentPrompt {
                agent_id: "codex".to_string(),
                task_id: "task-idle-unowned-cycle".to_string(),
                session_id: session.session_id.clone(),
                text: "hello".to_string(),
                attachments: Vec::new(),
                cancellation: TurnCancellation::new(),
            },
            Arc::new(CapturingEventSink::default()),
        )
        .expect("prompt");

    // The text follows the state report, so seeing it means the report was read.
    release_fixture(&log_path, ".release-cycle-start");
    crate::test_sync::wait_until("unowned cycle text timed out", || {
        !session_sink.events().is_empty()
    });
    runtime.set_session_idle_timeout(crate::test_sync::EXPIRES);
    crate::test_sync::outlast(crate::test_sync::EXPIRES);
    assert!(!read_fixture_methods(&log_path)
        .iter()
        .any(|method| method == "session/close"));

    // Once the Agent reports idle, the session expires as usual.
    release_fixture(&log_path, ".release-cycle-end");
    wait_for_method(&log_path, "session/close");
}

#[test]
fn idle_timeout_does_not_close_when_the_agent_lacks_close_capability() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    if !python3_available() {
        return;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let runtime = AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "python3".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        env: vec![
            (
                "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                log_path.to_string_lossy().to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                "idle-without-close".to_string(),
            ),
            ("OPENAIDE_ACP_FIXTURE_CLOSE".to_string(), "0".to_string()),
        ],
        secret_env: Vec::new(),
    })
    .with_session_idle_timeout(crate::test_sync::EXPIRES);
    let session = runtime
        .start_session(start_request("task-idle-without-close", cwd_string()))
        .expect("start session");

    // Without the close capability no expiry can produce a close request.
    crate::test_sync::outlast(crate::test_sync::EXPIRES);
    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/new"]
    );
    runtime
        .close_session(&session.key())
        .expect("release local session attachment");
    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/new"]
    );
}

#[test]
fn listing_then_starting_reuses_one_agent_process() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "list-before-start-session") else {
        return;
    };

    runtime
        .list_sessions(AgentListSessionsRequest {
            wakes_agent: true,
            operation_id: uuid::Uuid::new_v4().to_string(),
            agent_id: "codex".to_string(),
            cwd: Some(cwd_string()),
            cursor: None,
        })
        .expect("list sessions");
    let session = runtime
        .start_session(start_request("task-after-list", cwd_string()))
        .expect("start session");
    runtime
        .close_session(&session.key())
        .expect("close session");

    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/list", "session/new", "session/close"]
    );
}

#[test]
fn task_trace_preserves_initialize_capabilities_after_process_warmup() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, _log_path)) = fixture_runtime(&temp, "trace-after-warmup-session") else {
        return;
    };
    let trace_state = crate::agent::acp_trace::AcpTraceState::disabled(temp.path());
    trace_state.set_enabled(true).expect("enable ACP trace");
    let runtime = runtime.with_trace_state(trace_state);

    runtime
        .list_sessions(AgentListSessionsRequest {
            wakes_agent: true,
            operation_id: uuid::Uuid::new_v4().to_string(),
            agent_id: "codex".to_string(),
            cwd: Some(cwd_string()),
            cursor: None,
        })
        .expect("warm shared Agent process");
    let session = runtime
        .start_session(start_request("task-trace-after-warmup", cwd_string()))
        .expect("start traced session");
    runtime
        .close_session(&session.key())
        .expect("close session");

    let trace_dir = temp.path().join("diagnostics").join("acp-traces");
    let trace_path = fs::read_dir(trace_dir)
        .expect("trace directory")
        .next()
        .expect("task trace")
        .expect("trace entry")
        .path();
    let trace = fs::read_to_string(trace_path).expect("trace content");
    assert!(trace.contains("\"event\":\"initialize.snapshot\""));
    assert!(trace.contains("\"sessionId\":\"trace-after-warmup-session\""));
    assert!(trace.contains("\"elicitation\":{\"form\":{}}"));
    assert!(trace.contains("\"source\":\"shared_process\""));
}

#[test]
fn listing_sessions_reuses_the_active_agent_process() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "shared-list-session") else {
        return;
    };
    let session = runtime
        .start_session(start_request("task-shared-list", cwd_string()))
        .expect("start session");

    runtime
        .list_sessions(AgentListSessionsRequest {
            wakes_agent: true,
            operation_id: uuid::Uuid::new_v4().to_string(),
            agent_id: "codex".to_string(),
            cwd: Some(cwd_string()),
            cursor: None,
        })
        .expect("list sessions");
    runtime
        .close_session(&session.key())
        .expect("close session");

    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/new", "session/list", "session/close"]
    );
}

#[test]
fn attached_session_resume_does_not_wait_for_discovery() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) =
        fixture_runtime_with_prompt_mode(&temp, "live-during-discovery", "blocked_list")
    else {
        return;
    };
    let runtime = Arc::new(runtime);
    let session = runtime
        .start_session(start_request("task-live-during-discovery", cwd_string()))
        .expect("start session");
    let discovery = std::thread::spawn({
        let runtime = runtime.clone();
        move || {
            runtime.list_sessions(AgentListSessionsRequest {
                wakes_agent: true,
                operation_id: uuid::Uuid::new_v4().to_string(),
                agent_id: "codex".to_string(),
                cwd: Some(cwd_string()),
                cursor: None,
            })
        }
    });
    wait_for_method(&log_path, "session/list");
    let (resumed_tx, resumed_rx) = mpsc::channel();
    let resume = std::thread::spawn({
        let runtime = runtime.clone();
        let session_id = session.session_id.clone();
        move || {
            let _ = resumed_tx.send(runtime.resume_session(AgentSessionResume {
                agent_id: "codex".to_string(),
                task_id: "task-live-during-discovery".to_string(),
                session_id,
                cwd: cwd_string(),
                model_id: None,
                cancellation: TurnCancellation::new(),
                secret_resolver: None,
            }));
        }
    });
    let early_result = resumed_rx.recv_timeout(crate::test_sync::WATCHDOG);
    let reused_during_discovery = early_result.is_ok();
    // Release the real ACP request before asserting so a regression cannot leave
    // blocked threads or child processes behind.
    release_fixture(&log_path, ".release-list");
    discovery
        .join()
        .expect("discovery thread")
        .expect("discovery");
    let resumed = early_result
        .unwrap_or_else(|_| {
            resumed_rx
                .recv_timeout(crate::test_sync::WATCHDOG)
                .expect("resume after discovery")
        })
        .expect("resume session");
    resume.join().expect("resume thread");
    runtime
        .close_session(&session.key())
        .expect("close session");
    assert_eq!(resumed.session_id, session.session_id);
    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/new", "session/list", "session/close"]
    );
    assert!(
        reused_during_discovery,
        "an attached session must be reusable before discovery completes"
    );
}

#[test]
fn session_listing_timeout_does_not_disconnect_active_prompt() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime_with_prompt_mode(
        &temp,
        "active-during-list-timeout",
        "pending_prompt_and_slow_list",
    ) else {
        return;
    };
    let runtime = Arc::new(runtime.with_list_timeout(crate::test_sync::EXPIRES));
    let session = runtime
        .start_session(start_request("task-active-during-list", cwd_string()))
        .expect("start session");
    let prompt_handle = std::thread::spawn({
        let runtime = runtime.clone();
        let session_id = session.session_id.clone();
        move || {
            runtime.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-active-during-list".to_string(),
                    session_id,
                    text: "keep working".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            )
        }
    });
    wait_for_method(&log_path, "session/prompt");

    let error = runtime
        .list_sessions(AgentListSessionsRequest {
            wakes_agent: true,
            operation_id: uuid::Uuid::new_v4().to_string(),
            agent_id: "codex".to_string(),
            cwd: Some(cwd_string()),
            cursor: None,
        })
        .expect_err("slow listing should reach its deadline");
    assert_eq!(
        error.to_string(),
        "runtime not ready: ACP session listing timed out"
    );
    // The Agent held the listing past its deadline; it now answers and ends the prompt.
    release_fixture(&log_path, ".release-list");
    assert_eq!(
        prompt_handle.join().expect("prompt thread").unwrap(),
        AgentPromptOutcome::EndTurn
    );
    runtime
        .close_session(&session.key())
        .expect("close active session");
    assert_eq!(
        read_fixture_methods(&log_path)
            .iter()
            .filter(|method| method.as_str() == "initialize")
            .count(),
        1,
        "listing failure must not replace the live Agent process"
    );
}

#[test]
fn listing_sessions_recovers_after_a_failed_resume_ends_the_shared_process() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) =
        fixture_runtime_with_prompt_mode(&temp, "missing-session", "exit_on_resume")
    else {
        return;
    };

    let resume_result = runtime.resume_session(AgentSessionResume {
        agent_id: "codex".to_string(),
        task_id: "task-stale-session".to_string(),
        session_id: "missing-session".to_string(),
        cwd: cwd_string(),
        model_id: None,
        cancellation: TurnCancellation::new(),
        secret_resolver: None,
    });
    assert!(
        resume_result.is_err(),
        "the stale session should end the first Agent process"
    );

    runtime
        .list_sessions(AgentListSessionsRequest {
            wakes_agent: true,
            operation_id: uuid::Uuid::new_v4().to_string(),
            agent_id: "codex".to_string(),
            cwd: Some(cwd_string()),
            cursor: None,
        })
        .expect("listing should relaunch the ended Agent process");

    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/resume", "initialize", "session/list"]
    );
}

#[test]
fn probing_reuses_the_active_agent_process() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "shared-probe-session") else {
        return;
    };
    let session = runtime
        .start_session(start_request("task-shared-probe", cwd_string()))
        .expect("start session");

    runtime
        .probe(crate::agent::AgentProbeRequest {
            agent_id: "codex".to_string(),
        })
        .expect("probe agent");
    runtime
        .close_session(&session.key())
        .expect("close session");

    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/new", "session/close"]
    );
}

#[test]
fn authentication_reuses_the_active_agent_process() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "shared-auth-session") else {
        return;
    };
    runtime
        .start_session(start_request("task-shared-auth", cwd_string()))
        .expect("start session");

    runtime
        .authenticate(crate::agent::AgentAuthenticateRequest {
            agent_id: "codex".to_string(),
            method_id: "test-auth".to_string(),
            env: HashMap::new(),
            secret_env: Vec::new(),
            secret_storage_agent_id: None,
            terminal_confirmed: false,
            terminal_runner: None,
            secret_resolver: None,
            recheck_sign_in: false,
        })
        .expect("authenticate agent");

    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/new", "authenticate"]
    );

    // Closing is covered by the session lifecycle tests. Keep teardown from
    // turning close latency into a failure of this process-reuse contract.
    runtime.shutdown().expect("shut down runtime");
}

#[test]
fn logout_uses_the_advertised_acp_method_and_stops_the_agent_process() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "logout-session") else {
        return;
    };
    runtime
        .probe(crate::agent::AgentProbeRequest {
            agent_id: "codex".to_string(),
        })
        .expect("probe agent");

    runtime.logout("codex").expect("logout agent");
    runtime
        .probe(crate::agent::AgentProbeRequest {
            agent_id: "codex".to_string(),
        })
        .expect("probe after logout");

    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "logout", "initialize"]
    );
}

#[test]
fn account_limits_are_read_without_a_session_and_pushed_ones_are_recorded() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((mut runtime, log_path)) = fixture_runtime(&temp, "limits-session") else {
        return;
    };
    let statuses = crate::agent::status_cache::AgentStatusCache::default();
    runtime.kernel.with_account_limits(statuses.clone());
    // A read uses a running process and never starts one.
    runtime
        .probe(crate::agent::AgentProbeRequest {
            agent_id: "codex".to_string(),
        })
        .expect("start the agent");

    let reading = runtime
        .read_account_limits("codex")
        .expect("read account limits")
        .expect("a reading");

    let crate::agent::events::AgentAccountLimitsChange::Usage { windows, .. } = reading else {
        panic!("a read answers with a full reading");
    };
    assert_eq!(windows[0].used_percent, 41);
    // The notification precedes the response on the wire, so it is recorded by now.
    let pushed = statuses.account_limits("codex").expect("pushed limits");
    assert_eq!(pushed.windows.len(), 2);
    assert_eq!(pushed.windows[0].used_percent, 40);
    assert_eq!(pushed.windows[1].used_percent, 75);
    assert_eq!(pushed.windows[1].resets_at_ms, Some(1_800_000_000_000));
    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "_openaide/accountLimits/read"]
    );
}

#[test]
fn an_agent_without_the_account_limits_extension_reports_the_method_missing() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, _log_path)) = fixture_runtime(&temp, "plain-session") else {
        return;
    };
    runtime
        .probe(crate::agent::AgentProbeRequest {
            agent_id: "codex".to_string(),
        })
        .expect("start the agent");

    assert!(matches!(
        runtime.read_account_limits("codex"),
        Err(RuntimeError::MethodNotFound(_))
    ));
}

#[test]
fn env_var_authentication_relaunches_with_secure_host_values() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    if !python3_available() {
        return;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let (host_bridge, requests) = HostBridge::channel_with_timeout(crate::test_sync::WATCHDOG);
    let response_bridge = host_bridge.clone();
    let host = std::thread::spawn(move || {
        let request = requests
            .recv_timeout(crate::test_sync::WATCHDOG)
            .expect("secret host request");
        assert_eq!(request.method, "agent/secret_env");
        let params = request.params.as_ref().expect("secret params");
        assert_eq!(params["agent_id"], "codex.auth.6170692d6b6579");
        assert_eq!(params["names"], serde_json::json!(["OPENAIDE_SECRET_TEST"]));
        assert!(response_bridge.try_handle_response(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": request.id,
            "result": { "env": { "OPENAIDE_SECRET_TEST": "secure-token" } },
        })));
    });
    let runtime = AcpAgentRuntime::new_with_host(
        AcpAgentConfig {
            agent_id: "codex".to_string(),
            command: "python3".to_string(),
            args: vec![script_path.to_string_lossy().to_string()],
            env: vec![
                (
                    "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                    log_path.to_string_lossy().to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                    "env-auth".to_string(),
                ),
            ],
            secret_env: Vec::new(),
        },
        host_bridge,
    );

    runtime
        .authenticate(crate::agent::AgentAuthenticateRequest {
            agent_id: "codex".to_string(),
            method_id: "test-auth".to_string(),
            env: HashMap::new(),
            secret_env: vec!["OPENAIDE_SECRET_TEST".to_string()],
            secret_storage_agent_id: Some("codex.auth.6170692d6b6579".to_string()),
            terminal_confirmed: false,
            terminal_runner: None,
            secret_resolver: None,
            recheck_sign_in: false,
        })
        .expect("authenticate with env var");
    host.join().expect("secret host");

    assert_eq!(
        read_fixture_methods(&log_path),
        ["secret:secure-token", "initialize", "authenticate"]
    );
}

#[test]
fn env_var_authentication_relaunches_with_typed_client_secret_resolver() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    if !python3_available() {
        return;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let runtime = AcpAgentRuntime::new_with_host(
        AcpAgentConfig {
            agent_id: "codex".to_string(),
            command: "python3".to_string(),
            args: vec![script_path.to_string_lossy().to_string()],
            env: vec![
                (
                    "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                    log_path.to_string_lossy().to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                    "env-auth-resolver".to_string(),
                ),
            ],
            secret_env: Vec::new(),
        },
        HostBridge::disabled(),
    );

    runtime
        .authenticate(crate::agent::AgentAuthenticateRequest {
            agent_id: "codex".to_string(),
            method_id: "test-auth".to_string(),
            env: HashMap::new(),
            secret_env: vec!["OPENAIDE_SECRET_TEST".to_string()],
            secret_storage_agent_id: Some("codex.auth.6170692d6b6579".to_string()),
            terminal_confirmed: false,
            terminal_runner: None,
            secret_resolver: Some(Arc::new(StaticSecretResolver {
                values: HashMap::from([(
                    "OPENAIDE_SECRET_TEST".to_string(),
                    "typed-secure-token".to_string(),
                )]),
            })),
            recheck_sign_in: false,
        })
        .expect("authenticate with typed secret resolver");

    assert_eq!(
        read_fixture_methods(&log_path),
        ["secret:typed-secure-token", "initialize", "authenticate"]
    );
}

#[test]
fn terminal_authentication_reconnects_without_sending_acp_authenticate() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    if !python3_available() {
        return;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let (host_bridge, requests) = HostBridge::channel_with_timeout(crate::test_sync::WATCHDOG);
    let response_bridge = host_bridge.clone();
    let host = std::thread::spawn(move || {
        let request = requests
            .recv_timeout(crate::test_sync::WATCHDOG)
            .expect("visible terminal request");
        assert_eq!(request.method, "agent/auth_terminal");
        let params = request.params.as_ref().expect("terminal params");
        assert_eq!(params["command"], "python3");
        assert_eq!(params["args"].as_array().unwrap().last().unwrap(), "login");
        assert_eq!(params["env"]["LOGIN_MODE"], "1");
        assert!(response_bridge.try_handle_response(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": request.id,
            "result": {"exitCode": 0},
        })));
    });
    let runtime = AcpAgentRuntime::new_with_host(
        AcpAgentConfig {
            agent_id: "codex".to_string(),
            command: "python3".to_string(),
            args: vec![script_path.to_string_lossy().to_string()],
            env: vec![
                (
                    "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                    log_path.to_string_lossy().to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                    "terminal-auth".to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_AUTH_METHOD".to_string(),
                    "terminal".to_string(),
                ),
            ],
            secret_env: Vec::new(),
        },
        host_bridge,
    );

    let authenticated = runtime
        .authenticate(crate::agent::AgentAuthenticateRequest {
            agent_id: "codex".to_string(),
            method_id: "test-auth".to_string(),
            env: HashMap::new(),
            secret_env: Vec::new(),
            secret_storage_agent_id: None,
            terminal_confirmed: false,
            terminal_runner: None,
            secret_resolver: None,
            recheck_sign_in: false,
        })
        .expect("open terminal auth");
    assert!(matches!(
        authenticated.status,
        AgentAuthenticateStatus::Authenticated
    ));
    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "initialize"]
    );
    host.join().expect("visible terminal host");
}

/// A login terminal that stays open until the test releases it or sign-in cancels it.
struct GatedLoginTerminal {
    release: Mutex<mpsc::Receiver<()>>,
    started: mpsc::SyncSender<()>,
    cancelled: Arc<std::sync::atomic::AtomicBool>,
}

impl crate::agent::auth_terminal::AuthTerminalRunner for GatedLoginTerminal {
    fn run(
        &self,
        _config: AcpAgentConfig,
        cancellation: TurnCancellation,
    ) -> Result<(), RuntimeError> {
        let _ = self.started.try_send(());
        let release = self.release.lock().unwrap();
        loop {
            if cancellation.is_cancelled() {
                self.cancelled
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                return Err(RuntimeError::NotReady("login cancelled".into()));
            }
            // timing: poll — re-reads the release gate and the cancellation token.
            if release.recv_timeout(Duration::from_millis(10)).is_ok() {
                return Ok(());
            }
        }
    }
}

fn terminal_auth_runtime_reporting(
    temp: &tempfile::TempDir,
    auth_status: &str,
) -> Option<(
    AcpAgentRuntime,
    crate::agent::status_cache::AgentStatusCache,
    PathBuf,
)> {
    if !python3_available() {
        return None;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let mut runtime = AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "python3".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        env: vec![
            (
                "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                log_path.to_string_lossy().to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_AUTH_METHOD".to_string(),
                "terminal".to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_AUTH_STATUS".to_string(),
                auth_status.to_string(),
            ),
        ],
        secret_env: Vec::new(),
    });
    let statuses = crate::agent::status_cache::AgentStatusCache::default();
    runtime.kernel.with_account_limits(statuses.clone());
    Some((runtime, statuses, log_path))
}

fn gated_login_terminal() -> (
    Arc<GatedLoginTerminal>,
    mpsc::SyncSender<()>,
    mpsc::Receiver<()>,
) {
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let terminal = Arc::new(GatedLoginTerminal {
        release: Mutex::new(release_rx),
        started: started_tx,
        cancelled: Arc::default(),
    });
    (terminal, release_tx, started_rx)
}

fn terminal_sign_in(
    terminal: Arc<GatedLoginTerminal>,
    recheck_sign_in: bool,
) -> crate::agent::AgentAuthenticateRequest {
    crate::agent::AgentAuthenticateRequest {
        agent_id: "codex".to_string(),
        method_id: "test-auth".to_string(),
        env: HashMap::new(),
        secret_env: Vec::new(),
        secret_storage_agent_id: None,
        terminal_confirmed: false,
        terminal_runner: Some(terminal),
        secret_resolver: None,
        recheck_sign_in,
    }
}

#[test]
fn sign_in_recheck_relaunches_and_ends_the_login_when_credentials_already_exist() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, _statuses, log_path)) = terminal_auth_runtime_reporting(&temp, "claude.ai")
    else {
        return;
    };
    // The process that is running predates the login the user made in another terminal.
    runtime
        .probe(AgentProbeRequest {
            agent_id: "codex".to_string(),
        })
        .expect("probe the running process");
    let (terminal, release, _started) = gated_login_terminal();
    let (done_tx, done_rx) = mpsc::channel();
    let worker_terminal = terminal.clone();
    let sign_in = std::thread::spawn(move || {
        let _ = done_tx.send(runtime.authenticate(terminal_sign_in(worker_terminal, true)));
    });
    let outcome = done_rx.recv_timeout(crate::test_sync::WATCHDOG);
    // Unblocks a login the fix failed to end so the failure is reported, not a hang.
    let _ = release.try_send(());
    sign_in.join().expect("sign-in thread");
    let authenticated = outcome
        .expect("sign-in ended without the login terminal")
        .expect("sign in with existing credentials");

    assert!(matches!(
        authenticated.status,
        AgentAuthenticateStatus::Authenticated
    ));
    assert!(terminal.cancelled.load(std::sync::atomic::Ordering::SeqCst));
    // Relaunched once to reread credentials, and not again: the new process already has them.
    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "initialize"]
    );
}

#[test]
fn sign_in_without_recheck_keeps_the_login_open_after_a_signed_in_report() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, statuses, log_path)) = terminal_auth_runtime_reporting(&temp, "claude.ai")
    else {
        return;
    };
    // Observable gate: the process's signed-in report clears this earlier signed-out one.
    statuses.record_reported_sign_in("codex", false);
    let (terminal, release, started) = gated_login_terminal();
    let worker_terminal = terminal.clone();
    let sign_in = std::thread::spawn(move || {
        let result = runtime.authenticate(terminal_sign_in(worker_terminal, false));
        (runtime, result)
    });
    started
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("login terminal started");
    crate::test_sync::wait_until("the process to report credentials", || {
        !statuses.reported_signed_out("codex")
    });
    // An Agent switching accounts is already signed in; only the login decides.
    release.send(()).expect("release the login");
    let (_runtime, result) = sign_in.join().expect("sign-in thread");

    assert!(matches!(
        result.expect("terminal sign-in").status,
        AgentAuthenticateStatus::Authenticated
    ));
    assert!(!terminal.cancelled.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "initialize"]
    );
}

#[test]
fn session_sink_receives_text_update_after_prompt_has_returned() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((_runtime, log_path)) = fixture_runtime(&temp, "session-owned-late-text") else {
        return;
    };
    let script_path = temp.path().join("fixture_agent.py");
    let runtime = AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "python3".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        env: vec![
            (
                "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                log_path.to_string_lossy().to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                "session-owned-late-text".to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_PROMPT_MODE".to_string(),
                "late_text_after_prompt_return".to_string(),
            ),
        ],
        secret_env: Vec::new(),
    });
    let prompt_sink = Arc::new(CapturingEventSink::default());
    let session_sink = Arc::new(CapturingSessionSink::default());
    let session = runtime
        .start_session(start_request("task-session-owned-text", cwd_string()))
        .expect("start session");
    runtime
        .attach_session_event_sink(&session.key(), session_sink.clone())
        .expect("attach session sink");

    runtime
        .prompt(
            AgentPrompt {
                agent_id: "codex".to_string(),
                task_id: "task-session-owned-text".to_string(),
                session_id: session.session_id.clone(),
                text: "hello".to_string(),
                attachments: Vec::new(),
                cancellation: TurnCancellation::new(),
            },
            prompt_sink.clone(),
        )
        .expect("prompt");
    assert!(prompt_sink.events().is_empty());
    // The Agent sends the text only now, after the prompt has returned.
    release_fixture(&log_path, ".release-late-text");
    crate::test_sync::wait_until("late session update timed out", || {
        !session_sink.events().is_empty()
    });
    runtime
        .close_session(&session.key())
        .expect("close session");

    assert!(matches!(
        session_sink.events().as_slice(),
        [AgentEvent::MessageChunk {
            role: AgentMessageRole::Agent,
            part: AgentMessagePart::Text { text },
            ..
        }] if text == "session-owned late text"
    ));
}

#[test]
fn start_session_passes_resolved_secret_env_to_acp_process() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime_with_secret_env(
        &temp,
        "secret-session",
        vec!["OPENAIDE_SECRET_TEST".to_string()],
    ) else {
        return;
    };
    let mut request = start_request("task-secret-env", cwd_string());
    request.secret_resolver = Some(Arc::new(StaticSecretResolver {
        values: HashMap::from([(
            "OPENAIDE_SECRET_TEST".to_string(),
            "resolved-secret".to_string(),
        )]),
    }));

    let session = runtime.start_session(request).expect("start session");
    assert_eq!(session.session_id, "secret-session");
    wait_for_method(&log_path, "secret:resolved-secret");
    runtime.close_session(&session.key()).unwrap();
}

#[test]
fn new_session_request_includes_resolved_mcp_servers() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "mcp-session") else {
        return;
    };
    let mut request = start_request("task-mcp", cwd_string());
    request.secret_resolver = Some(Arc::new(StaticMcpResolver));

    let session = runtime.start_session(request).expect("start session");

    wait_for_method(&log_path, "mcp:Filesystem:resolved-token");
    runtime.close_session(&session.key()).unwrap();
}

#[test]
fn resume_and_attach_session_event_sink_use_active_session_registry() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "resumable-session") else {
        return;
    };

    let session = runtime
        .start_session(start_request("task-resume", cwd_string()))
        .expect("start session");
    let resumed = runtime
        .resume_session(AgentSessionResume {
            agent_id: "codex".to_string(),
            task_id: "task-resume".to_string(),
            session_id: session.session_id.clone(),
            cwd: cwd_string(),
            model_id: None,
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
        .expect("resume active session");
    assert_eq!(resumed.session_id, session.session_id);

    runtime
        .attach_session_event_sink(&session.key(), Arc::new(CapturingSessionSink::default()))
        .expect("attach session sink");
    runtime
        .close_session(&session.key())
        .expect("close session");

    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/new", "session/close"]
    );
}

#[test]
fn resume_of_an_attached_session_republishes_its_current_config_catalog() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "resumable-session") else {
        return;
    };

    let request = || AgentSessionResume {
        agent_id: "codex".to_string(),
        task_id: "task-resume-catalog".to_string(),
        session_id: "resumable-session".to_string(),
        cwd: cwd_string(),
        model_id: None,
        cancellation: TurnCancellation::new(),
        secret_resolver: None,
    };

    let first = runtime.resume_session(request()).expect("first resume");
    assert_eq!(
        first
            .config_catalog
            .as_ref()
            .and_then(|catalog| catalog_id(catalog, "model")),
        Some("gpt-5.6-sol")
    );

    let attached = runtime.resume_session(request()).expect("attached resume");
    assert_eq!(
        attached
            .config_catalog
            .as_ref()
            .and_then(|catalog| catalog_id(catalog, "model")),
        Some("gpt-5.6-sol")
    );

    runtime
        .close_session(&attached.key())
        .expect("close session");
    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/resume", "session/close"]
    );
}

/// Holds the first sink attachment's `session_opened` report, as a contended Task
/// store did after a restart, until the test releases it.
struct BlockedOpenReportSink {
    entered_tx: Mutex<mpsc::Sender<()>>,
    release_rx: Mutex<mpsc::Receiver<()>>,
}

impl AgentSessionEventSink for BlockedOpenReportSink {
    fn config_options_changed(&self, _catalog: ConfigOptionsCatalog) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn commands_changed(&self, _catalog: AgentCommandsCatalog) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn own_session_operation(&self, operation: &'static str) -> Result<(), RuntimeError> {
        if operation == "session_opened" {
            let _ = self
                .entered_tx
                .lock()
                .expect("entered lock poisoned")
                .send(());
            let _ = self
                .release_rx
                .lock()
                .expect("release lock poisoned")
                .recv_timeout(crate::test_sync::WATCHDOG);
        }
        Ok(())
    }
}

#[test]
fn resume_of_an_attached_session_does_not_wait_for_its_busy_event_loop() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, _log_path)) = fixture_runtime(&temp, "resumable-session") else {
        return;
    };
    let request = || AgentSessionResume {
        agent_id: "codex".to_string(),
        task_id: "task-resume-busy-loop".to_string(),
        session_id: "resumable-session".to_string(),
        cwd: cwd_string(),
        model_id: None,
        cancellation: TurnCancellation::new(),
        secret_resolver: None,
    };
    let session = runtime.resume_session(request()).expect("first resume");
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    runtime
        .attach_session_event_sink(
            &session.key(),
            Arc::new(BlockedOpenReportSink {
                entered_tx: Mutex::new(entered_tx),
                release_rx: Mutex::new(release_rx),
            }),
        )
        .expect("attach session sink");
    entered_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("event loop reports the open to the sink");

    // The event loop is still inside the sink, so a snapshot request it had to
    // answer would time out here.
    let attached = runtime.resume_session(request());

    release_tx.send(()).expect("release sink");
    let attached = attached.expect("attached resume while the event loop is busy");
    assert_eq!(
        attached
            .config_catalog
            .as_ref()
            .and_then(|catalog| catalog_id(catalog, "model")),
        Some("gpt-5.6-sol")
    );
    runtime
        .close_session(&attached.key())
        .expect("close session");
}

#[test]
fn attaching_to_a_resumed_session_replays_its_current_config_catalog() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, _log_path)) = fixture_runtime(&temp, "resumable-session") else {
        return;
    };

    let session = runtime
        .resume_session(AgentSessionResume {
            agent_id: "codex".to_string(),
            task_id: "task-attach-catalog".to_string(),
            session_id: "resumable-session".to_string(),
            cwd: cwd_string(),
            model_id: None,
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
        .expect("resume session");
    let sink = Arc::new(CapturingSessionSink::default());

    runtime
        .attach_session_event_sink(&session.key(), sink.clone())
        .expect("attach session sink");

    wait_until(|| sink.current_values() == ["gpt-5.6-sol"]);
    runtime
        .close_session(&session.key())
        .expect("close session");
}

#[test]
fn attaching_to_a_resumed_session_replays_its_current_commands_catalog() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, _log_path)) =
        fixture_runtime_with_resume_commands(&temp, "resumable-session")
    else {
        return;
    };

    let session = runtime
        .resume_session(AgentSessionResume {
            agent_id: "codex".to_string(),
            task_id: "task-attach-commands".to_string(),
            session_id: "resumable-session".to_string(),
            cwd: cwd_string(),
            model_id: None,
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
        .expect("resume session");
    let sink = Arc::new(CapturingSessionSink::default());

    runtime
        .attach_session_event_sink(&session.key(), sink.clone())
        .expect("attach session sink");

    wait_until(|| sink.command_names() == ["web"]);
    runtime
        .close_session(&session.key())
        .expect("close session");
}

#[test]
fn resume_after_runtime_restart_dispatches_to_the_agent() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "resumed-session") else {
        return;
    };

    let resumed = runtime
        .resume_session(AgentSessionResume {
            agent_id: "codex".to_string(),
            task_id: "task-resume-after-restart".to_string(),
            session_id: "resumed-session".to_string(),
            cwd: cwd_string(),
            model_id: None,
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
        .expect("resume inactive session");

    assert_eq!(resumed.session_id, "resumed-session");
    assert_eq!(
        resumed
            .config_catalog
            .as_ref()
            .and_then(|catalog| catalog.options.first())
            .and_then(|option| option.current_value.as_id()),
        Some("gpt-5.6-sol")
    );
    runtime
        .close_session(&resumed.key())
        .expect("close session");
    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/resume", "session/close"]
    );
}

#[test]
fn resume_without_agent_capability_returns_typed_capability_error() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    if !python3_available() {
        return;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let runtime = AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "python3".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        env: vec![
            (
                "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                log_path.to_string_lossy().to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                "unsupported-resume-session".to_string(),
            ),
            ("OPENAIDE_ACP_FIXTURE_RESUME".to_string(), "0".to_string()),
        ],
        secret_env: Vec::new(),
    });

    let error = match runtime.resume_session(AgentSessionResume {
        agent_id: "codex".to_string(),
        task_id: "task-unsupported-resume".to_string(),
        session_id: "unsupported-resume-session".to_string(),
        cwd: cwd_string(),
        model_id: None,
        cancellation: TurnCancellation::new(),
        secret_resolver: None,
    }) {
        Ok(session) => panic!("unexpectedly resumed {}", session.session_id),
        Err(error) => error,
    };

    assert!(matches!(error, RuntimeError::CapabilityMissing(_)));
    assert_eq!(read_fixture_methods(&log_path), ["initialize"]);
}

#[test]
fn config_response_and_prior_updates_reach_the_bound_task_before_the_caller() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, _log_path)) = fixture_runtime_with_prompt_mode(
        &temp,
        "ordered-config-session",
        "config_update_before_config_response",
    ) else {
        return;
    };
    let runtime = Arc::new(runtime);
    let session = runtime
        .start_session(start_request("task-ordered-config", cwd_string()))
        .expect("start session");
    let (update_started_tx, update_started_rx) = mpsc::channel();
    let release_update = Arc::new(Barrier::new(2));
    runtime
        .attach_session_event_sink(
            &session.key(),
            Arc::new(BlockingConfigSessionSink {
                update_started_tx,
                release_update: release_update.clone(),
                received: AtomicUsize::new(0),
            }),
        )
        .expect("attach session sink");

    let (result_tx, result_rx) = mpsc::channel();
    let runtime_for_change = runtime.clone();
    let session_id = session.session_id.clone();
    let change = std::thread::spawn(move || {
        let result =
            runtime_for_change.set_session_config_option(AgentSessionSetConfigOptionRequest {
                agent_id: "codex".to_string(),
                session_id,
                config_id: "model".to_string(),
                value: config_id("gpt-final"),
                diagnostic_operation_id: None,
            });
        result_tx.send(result).expect("report config result");
    });

    let prior_catalog = update_started_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("prior config update should reach the bound session sink");
    let early_result = match result_rx.try_recv() {
        Ok(result) => Some(result),
        Err(mpsc::TryRecvError::Empty) => None,
        Err(mpsc::TryRecvError::Disconnected) => panic!("config result channel disconnected"),
    };
    let response_overtook_update = early_result.is_some();
    release_update.wait();
    let response_catalog = update_started_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("the response catalog should reach the bound session sink");
    let result = early_result.unwrap_or_else(|| {
        result_rx
            .recv_timeout(crate::test_sync::WATCHDOG)
            .expect("config response should follow the prior update")
    });
    change.join().expect("config change thread");
    runtime
        .close_session(&session.key())
        .expect("close session");

    assert_eq!(
        catalog_id(&prior_catalog, "model"),
        Some("gpt-intermediate")
    );
    assert!(
        !response_overtook_update,
        "the Agent response must not overtake a preceding session update"
    );
    assert_eq!(catalog_id(&response_catalog, "model"), Some("gpt-final"));
    assert_eq!(
        catalog_id(&result.expect("set config option"), "model"),
        Some("gpt-final")
    );
}

struct BlockingConfigSessionSink {
    update_started_tx: mpsc::Sender<ConfigOptionsCatalog>,
    release_update: Arc<Barrier>,
    received: AtomicUsize,
}

impl AgentSessionEventSink for BlockingConfigSessionSink {
    fn config_options_changed(&self, catalog: ConfigOptionsCatalog) -> Result<(), RuntimeError> {
        self.update_started_tx
            .send(catalog)
            .map_err(|error| RuntimeError::Internal(error.to_string()))?;
        if self.received.fetch_add(1, Ordering::SeqCst) == 0 {
            self.release_update.wait();
        }
        Ok(())
    }

    fn commands_changed(&self, _catalog: AgentCommandsCatalog) -> Result<(), RuntimeError> {
        Ok(())
    }
}

#[test]
fn authentication_wait_does_not_block_another_agents_session_start() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, agent_a_log, _)) = colliding_session_runtime(&temp, "auth-lock-session")
    else {
        return;
    };
    let runtime = Arc::new(runtime);
    let auth = std::thread::spawn({
        let runtime = runtime.clone();
        move || {
            runtime.authenticate(crate::agent::AgentAuthenticateRequest {
                agent_id: "agent-a".to_string(),
                method_id: "test-auth".to_string(),
                env: HashMap::new(),
                secret_env: Vec::new(),
                secret_storage_agent_id: None,
                terminal_confirmed: false,
                terminal_runner: None,
                secret_resolver: None,
                recheck_sign_in: false,
            })
        }
    });
    wait_for_method(&agent_a_log, "authenticate");
    let (started_tx, started_rx) = mpsc::channel();
    let start = std::thread::spawn({
        let runtime = runtime.clone();
        move || {
            let mut request = start_request("task-independent-agent", cwd_string());
            request.agent_id = "agent-b".to_string();
            let _ = started_tx.send(runtime.start_session(request));
        }
    });
    let early_result = started_rx.recv_timeout(crate::test_sync::WATCHDOG);
    let started_during_authentication = early_result.is_ok();
    runtime
        .cancel_authentication("agent-a")
        .expect("cancel authentication");
    assert!(auth.join().expect("auth thread").is_err());
    let session = early_result
        .unwrap_or_else(|_| {
            started_rx
                .recv_timeout(crate::test_sync::WATCHDOG)
                .expect("start after auth teardown")
        })
        .expect("start independent Agent session");
    start.join().expect("start thread");
    runtime
        .close_session(&session.key())
        .expect("close independent session");
    assert!(
        started_during_authentication,
        "Agent B must start while Agent A awaits user authentication"
    );
}

#[test]
fn different_agents_may_own_the_same_native_session_id() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, agent_a_log, agent_b_log)) =
        colliding_session_runtime(&temp, "shared-native-session")
    else {
        return;
    };
    let runtime = Arc::new(runtime);
    let mut agent_a_request = start_request("task-agent-a", cwd_string());
    agent_a_request.agent_id = "agent-a".to_string();
    let agent_a = runtime
        .start_session(agent_a_request)
        .expect("start Agent A session");
    let mut agent_b_request = start_request("task-agent-b", cwd_string());
    agent_b_request.agent_id = "agent-b".to_string();

    let agent_b = match runtime.start_session(agent_b_request) {
        Ok(session) => session,
        Err(error) => {
            let _ = runtime.shutdown();
            panic!("Agent B must not collide with Agent A's native session id: {error}");
        }
    };

    assert_eq!(agent_a.session_id, "shared-native-session");
    assert_eq!(agent_b.session_id, "shared-native-session");
    assert_eq!(agent_a.agent_id, "agent-a");
    assert_eq!(agent_b.agent_id, "agent-b");

    for (agent_id, task_id) in [("agent-a", "task-agent-a"), ("agent-b", "task-agent-b")] {
        let resumed = runtime
            .resume_session(AgentSessionResume {
                agent_id: agent_id.to_string(),
                task_id: task_id.to_string(),
                session_id: "shared-native-session".to_string(),
                cwd: cwd_string(),
                model_id: None,
                cancellation: TurnCancellation::new(),
                secret_resolver: None,
            })
            .expect("resume the matching Agent session");
        assert_eq!(resumed.agent_id, agent_id);
    }

    let agent_a_sink = Arc::new(CapturingSessionSink::default());
    let agent_b_sink = Arc::new(CapturingSessionSink::default());
    runtime
        .attach_session_event_sink(&agent_a.key(), agent_a_sink.clone())
        .expect("attach Agent A session sink");
    runtime
        .attach_session_event_sink(&agent_b.key(), agent_b_sink.clone())
        .expect("attach Agent B session sink");
    wait_until(|| {
        !agent_a_sink.metadata_updates().is_empty() && !agent_b_sink.metadata_updates().is_empty()
    });
    assert_eq!(
        agent_a_sink.metadata_updates()[0].title,
        AgentMetadataField::Value("agent-a title".to_string())
    );
    assert_eq!(
        agent_b_sink.metadata_updates()[0].title,
        AgentMetadataField::Value("agent-b title".to_string())
    );

    let agent_a_attachment_path = temp.path().join("agent-a.txt");
    let agent_b_attachment_path = temp.path().join("agent-b.txt");
    fs::write(&agent_a_attachment_path, "Agent A context").expect("Agent A attachment");
    fs::write(&agent_b_attachment_path, "Agent B context").expect("Agent B attachment");
    let (agent_a_prompt_tx, agent_a_prompt_rx) = mpsc::channel();
    let agent_a_prompt = std::thread::spawn({
        let runtime = runtime.clone();
        let session_id = agent_a.session_id.clone();
        move || {
            let result = runtime.prompt(
                AgentPrompt {
                    agent_id: "agent-a".to_string(),
                    task_id: "task-agent-a".to_string(),
                    session_id,
                    text: "continue Agent A".to_string(),
                    attachments: vec![Attachment {
                        kind: "file".to_string(),
                        label: "agent-a.txt".to_string(),
                        path: Some(agent_a_attachment_path.to_string_lossy().to_string()),
                        payload: None,
                    }],
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            );
            let _ = agent_a_prompt_tx.send(result);
        }
    });
    let (agent_b_prompt_tx, agent_b_prompt_rx) = mpsc::channel();
    let agent_b_prompt = std::thread::spawn({
        let runtime = runtime.clone();
        let session_id = agent_b.session_id.clone();
        move || {
            let result = runtime.prompt(
                AgentPrompt {
                    agent_id: "agent-b".to_string(),
                    task_id: "task-agent-b".to_string(),
                    session_id,
                    text: "continue Agent B".to_string(),
                    attachments: vec![Attachment {
                        kind: "file".to_string(),
                        label: "agent-b.txt".to_string(),
                        path: Some(agent_b_attachment_path.to_string_lossy().to_string()),
                        payload: None,
                    }],
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            );
            let _ = agent_b_prompt_tx.send(result);
        }
    });
    wait_for_method(&agent_a_log, "session/prompt");
    wait_for_method(&agent_b_log, "session/prompt");

    let agent_a_catalog = runtime
        .set_session_config_option(AgentSessionSetConfigOptionRequest {
            agent_id: "agent-a".to_string(),
            session_id: agent_a.session_id.clone(),
            config_id: "model".to_string(),
            value: config_id("gpt-5.5"),
            diagnostic_operation_id: None,
        })
        .expect("set Agent A config");
    let agent_b_catalog = runtime
        .set_session_config_option(AgentSessionSetConfigOptionRequest {
            agent_id: "agent-b".to_string(),
            session_id: agent_b.session_id.clone(),
            config_id: "model".to_string(),
            value: config_id("gpt-5.6-sol"),
            diagnostic_operation_id: None,
        })
        .expect("set Agent B config");
    assert_eq!(catalog_id(&agent_a_catalog, "model"), Some("gpt-5.5"));
    assert_eq!(catalog_id(&agent_b_catalog, "model"), Some("gpt-5.6-sol"));

    runtime
        .cancel_session(&agent_a.key())
        .expect("cancel Agent A prompt");
    agent_a_prompt_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("Agent A prompt returned")
        .expect("Agent A prompt cancelled cleanly");
    // Agent B's fixture holds its prompt until that session is cancelled.
    assert!(matches!(
        agent_b_prompt_rx.recv_timeout(crate::test_sync::ABSENCE_WINDOW),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    runtime
        .cancel_session(&agent_b.key())
        .expect("cancel Agent B prompt");
    agent_b_prompt_rx
        .recv_timeout(crate::test_sync::WATCHDOG)
        .expect("Agent B prompt returned")
        .expect("Agent B prompt cancelled cleanly");
    agent_a_prompt.join().expect("Agent A prompt thread");
    agent_b_prompt.join().expect("Agent B prompt thread");

    runtime
        .close_session(&agent_a.key())
        .expect("close Agent A session");
    // Only Agent A's process saw the close. Agent B's attachment is still the
    // live one, so resuming it returns that session without reaching the wire.
    wait_for_method(&agent_a_log, "session/close");
    assert!(!read_fixture_methods(&agent_b_log)
        .iter()
        .any(|line| line == "session/close"));
    runtime
        .resume_session(AgentSessionResume {
            agent_id: "agent-b".to_string(),
            task_id: "task-agent-b".to_string(),
            session_id: agent_b.session_id.clone(),
            cwd: cwd_string(),
            model_id: None,
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
        .expect("Agent B remains active after Agent A closes");
    runtime
        .close_session(&agent_b.key())
        .expect("close Agent B session");

    let agent_a_methods = read_fixture_methods(&agent_a_log);
    let agent_b_methods = read_fixture_methods(&agent_b_log);
    for (methods, own_attachment, other_attachment, own_model) in [
        (&agent_a_methods, "agent-a.txt", "agent-b.txt", "gpt-5.5"),
        (
            &agent_b_methods,
            "agent-b.txt",
            "agent-a.txt",
            "gpt-5.6-sol",
        ),
    ] {
        assert!(methods.iter().any(|line| line == "session/prompt"));
        assert!(methods
            .iter()
            .any(|line| line.starts_with("prompt:") && line.contains(own_attachment)));
        assert!(!methods.iter().any(|line| line.contains(other_attachment)));
        assert!(methods
            .iter()
            .any(|line| { line.starts_with("config:") && line.contains(own_model) }));
        assert!(methods.iter().any(|line| line == "session/cancel"));
        assert!(methods.iter().any(|line| line == "session/close"));
    }
}

#[test]
fn session_title_update_before_sink_attachment_is_delivered() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, _log_path)) =
        fixture_runtime_with_prompt_mode(&temp, "metadata-session", "title_after_new")
    else {
        return;
    };
    let session = runtime
        .start_session(start_request("task-metadata", cwd_string()))
        .expect("start session");
    let sink = Arc::new(CapturingSessionSink::default());

    runtime
        .attach_session_event_sink(&session.key(), sink.clone())
        .expect("attach session sink");

    wait_until(|| !sink.metadata_updates().is_empty());
    assert_eq!(
        sink.metadata_updates(),
        vec![AgentSessionMetadataUpdate {
            title: AgentMetadataField::Value("Agent generated title".to_string()),
            updated_at: AgentMetadataField::Unchanged,
        }]
    );
    runtime.close_session(&session.key()).unwrap();
}

#[test]
fn context_usage_reported_before_sink_attachment_is_delivered() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, _log_path)) =
        fixture_runtime_with_prompt_mode(&temp, "usage-session", "usage_after_new")
    else {
        return;
    };
    let session = runtime
        .start_session(start_request("task-usage", cwd_string()))
        .expect("start session");
    let sink = Arc::new(CapturingSessionSink::default());

    runtime
        .attach_session_event_sink(&session.key(), sink.clone())
        .expect("attach session sink");

    let context_usage = || {
        sink.events
            .lock()
            .expect("captured session event lock poisoned")
            .iter()
            .find_map(|event| match event {
                AgentEvent::ContextUsage(usage) => Some(usage.clone()),
                _ => None,
            })
    };
    wait_until(|| context_usage().is_some());
    let usage = context_usage().expect("context usage");
    assert_eq!(
        (usage.used_tokens, usage.capacity_tokens),
        (12_000, 300_000)
    );
    runtime.close_session(&session.key()).unwrap();
}

#[test]
fn session_title_update_during_prompt_is_delivered_to_session_sink() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, _log_path)) =
        fixture_runtime_with_prompt_mode(&temp, "active-metadata-session", "title_during_prompt")
    else {
        return;
    };
    let session = runtime
        .start_session(start_request("task-active-metadata", cwd_string()))
        .expect("start session");
    let sink = Arc::new(CapturingSessionSink::default());
    runtime
        .attach_session_event_sink(&session.key(), sink.clone())
        .expect("attach session sink");

    runtime
        .prompt(
            AgentPrompt {
                agent_id: "codex".to_string(),
                task_id: "task-active-metadata".to_string(),
                session_id: session.session_id.clone(),
                text: "do work".to_string(),
                attachments: Vec::new(),
                cancellation: TurnCancellation::new(),
            },
            Arc::new(CapturingEventSink::default()),
        )
        .expect("prompt");

    wait_until(|| !sink.metadata_updates().is_empty());
    assert_eq!(
        sink.metadata_updates(),
        vec![AgentSessionMetadataUpdate {
            title: AgentMetadataField::Value("Title from active turn".to_string()),
            updated_at: AgentMetadataField::Unchanged,
        }]
    );
    runtime.close_session(&session.key()).unwrap();
}

#[test]
fn inactive_session_registry_reports_stable_binding_errors() {
    let runtime = inactive_runtime();
    let missing_session = AgentSessionKey::new("codex", "missing-session");

    let attach_error = runtime
        .attach_session_event_sink(&missing_session, Arc::new(CapturingSessionSink::default()))
        .expect_err("missing attach should fail")
        .to_string();
    assert_eq!(attach_error, "runtime not ready: ACP session is not active");

    let prompt_error = runtime
        .prompt(
            AgentPrompt {
                agent_id: "codex".to_string(),
                task_id: "task-missing-prompt".to_string(),
                session_id: "missing-session".to_string(),
                text: "hello".to_string(),
                attachments: Vec::new(),
                cancellation: TurnCancellation::new(),
            },
            Arc::new(CapturingEventSink::default()),
        )
        .expect_err("missing prompt should fail")
        .to_string();
    assert_eq!(prompt_error, "runtime not ready: ACP session is not active");

    let delete_error = runtime
        .delete_session(AgentSessionDelete {
            operation_id: uuid::Uuid::new_v4().to_string(),
            agent_id: "codex".to_string(),
            session_id: "missing-session".to_string(),
        })
        .expect_err("missing delete should fail")
        .to_string();
    assert!(
        delete_error.starts_with("agent setup required:"),
        "detached deletion initializes the Agent before dispatch"
    );
}

#[test]
fn inactive_session_cancel_and_close_are_idempotent() {
    let runtime = inactive_runtime();
    let missing_session = AgentSessionKey::new("codex", "missing-session");

    runtime
        .cancel_session(&missing_session)
        .expect("missing cancel remains idempotent");
    runtime
        .close_session(&missing_session)
        .expect("missing close remains idempotent");
}

#[test]
fn cancel_session_dispatches_to_active_prompt() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((_runtime, log_path)) = fixture_runtime(&temp, "cancel-session") else {
        return;
    };
    let script_path = temp.path().join("fixture_agent.py");
    let trace_state = crate::agent::acp_trace::AcpTraceState::disabled(temp.path());
    trace_state.set_enabled(true).expect("enable ACP trace");
    let runtime = AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "python3".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        env: vec![
            (
                "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                log_path.to_string_lossy().to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                "cancel-session".to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_PROMPT_MODE".to_string(),
                "wait_for_cancel".to_string(),
            ),
        ],
        secret_env: Vec::new(),
    })
    .with_trace_state(trace_state);

    let runtime = Arc::new(runtime);
    let session = runtime
        .start_session(start_request("task-cancel", cwd_string()))
        .expect("start session");
    let prompt_session_id = session.session_id.clone();
    let prompt_handle = std::thread::spawn({
        let runtime_for_prompt = runtime.clone();
        move || {
            runtime_for_prompt.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-cancel".to_string(),
                    session_id: prompt_session_id,
                    text: "cancel me".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            )
        }
    });

    wait_for_method(&log_path, "session/prompt");
    runtime
        .cancel_session(&session.key())
        .expect("cancel session");
    let prompt_result = prompt_handle.join().expect("prompt thread");
    prompt_result.expect("prompt should finish after cancel");
    runtime
        .close_session(&session.key())
        .expect("close session");

    assert_eq!(
        read_fixture_methods(&log_path),
        [
            "initialize",
            "session/new",
            "session/prompt",
            "session/cancel",
            "session/close"
        ]
    );

    let trace_dir = temp.path().join("diagnostics").join("acp-traces");
    let trace_path = fs::read_dir(trace_dir)
        .expect("trace directory")
        .next()
        .expect("task trace")
        .expect("trace entry")
        .path();
    let trace = fs::read_to_string(trace_path).expect("trace content");
    assert!(trace.contains("\"event\":\"session/cancel.worker_received\""));
    assert!(trace.contains("\"event\":\"session/cancel.dispatch_started\""));
    assert!(trace.contains("\"event\":\"session/cancel.dispatch_completed\""));
    assert!(trace.contains("\"event\":\"session/cancel.prompt_settled\""));
    assert!(trace.contains("\"elapsed_ms\":"));
}

#[test]
fn cancelled_prompt_settles_before_session_accepts_next_prompt() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime_with_prompt_mode(
        &temp,
        "cancel-then-send-session",
        "hold_first_cancel_response",
    ) else {
        return;
    };
    let runtime = Arc::new(runtime);
    let session = runtime
        .start_session(start_request("task-cancel-then-send", cwd_string()))
        .expect("start session");
    let first_cancellation = TurnCancellation::new();
    let prompt_cancellation = first_cancellation.clone();
    let prompt_session_id = session.session_id.clone();
    let first_prompt = std::thread::spawn({
        let runtime = runtime.clone();
        move || {
            runtime.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-cancel-then-send".to_string(),
                    session_id: prompt_session_id,
                    text: "cancel me".to_string(),
                    attachments: Vec::new(),
                    cancellation: prompt_cancellation,
                },
                Arc::new(CapturingEventSink::default()),
            )
        }
    });

    wait_for_method(&log_path, "session/prompt");
    first_cancellation.cancel();
    runtime
        .cancel_session(&session.key())
        .expect("cancel first prompt");
    let second_session_id = session.session_id.clone();
    let second_prompt = std::thread::spawn({
        let runtime = runtime.clone();
        move || {
            runtime.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-cancel-then-send".to_string(),
                    session_id: second_session_id,
                    text: "continue after cancel".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            )
        }
    });

    // The Agent answers the cancelled prompt only now, after both the session
    // cancel and the next prompt were issued against the unsettled one.
    release_fixture(&log_path, ".release-cancel");

    first_prompt
        .join()
        .expect("first prompt thread")
        .expect("cancelled prompt should settle cleanly");
    second_prompt
        .join()
        .expect("second prompt thread")
        .expect("next prompt should start after cancellation settles");
    runtime
        .close_session(&session.key())
        .expect("close session");

    assert_eq!(
        read_fixture_methods(&log_path),
        [
            "initialize",
            "session/new",
            "session/prompt",
            "session/cancel",
            "session/prompt",
            "session/close"
        ]
    );
}

#[test]
fn prompt_preserves_agent_stop_reason() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, _log_path)) =
        fixture_runtime_with_prompt_mode(&temp, "stop-reason-session", "stop_reason:max_tokens")
    else {
        return;
    };
    let session = runtime
        .start_session(start_request("task-stop-reason", cwd_string()))
        .expect("start session");

    let outcome = runtime
        .prompt(
            AgentPrompt {
                agent_id: "codex".to_string(),
                task_id: "task-stop-reason".to_string(),
                session_id: session.session_id.clone(),
                text: "continue".to_string(),
                attachments: Vec::new(),
                cancellation: TurnCancellation::new(),
            },
            Arc::new(CapturingEventSink::default()),
        )
        .expect("prompt completes");

    assert_eq!(outcome, AgentPromptOutcome::MaxTokens);
    runtime
        .close_session(&session.key())
        .expect("close session");
}

#[test]
fn cancel_session_kills_and_releases_owned_host_terminals_before_returning() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    if !python3_available() {
        return;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let (host_bridge, host_requests) = HostBridge::channel_with_timeout(crate::test_sync::WATCHDOG);
    let (observed, host_handle) = run_terminal_host(host_bridge.clone(), host_requests, 2);
    let runtime = Arc::new(AcpAgentRuntime::new_with_host(
        AcpAgentConfig {
            agent_id: "codex".to_string(),
            command: "python3".to_string(),
            args: vec![script_path.to_string_lossy().to_string()],
            env: vec![
                (
                    "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                    log_path.to_string_lossy().to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                    "terminal-cancel-session".to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_PROMPT_MODE".to_string(),
                    "host_terminal_wait_for_cancel".to_string(),
                ),
            ],
            secret_env: Vec::new(),
        },
        host_bridge,
    ));
    let session = runtime
        .start_session(start_request("task-terminal-cancel", cwd_string()))
        .expect("start session");
    let prompt_session_id = session.session_id.clone();
    let prompt_handle = std::thread::spawn({
        let runtime = runtime.clone();
        move || {
            runtime.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-terminal-cancel".to_string(),
                    session_id: prompt_session_id,
                    text: "run a terminal".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            )
        }
    });

    for _ in 0..2 {
        let create = expect_terminal_host_request(&observed, "terminal/create");
        assert_eq!(create.session_id, session.session_id);
    }
    wait_for_method_count(&log_path, "terminal/create.response", 2);

    runtime
        .cancel_session(&session.key())
        .expect("cancel session");

    let mut killed = HashSet::new();
    for _ in 0..2 {
        let request = expect_terminal_host_request(&observed, "terminal/kill");
        assert_eq!(request.session_id, session.session_id);
        assert!(killed.insert(request.terminal_id.expect("killed terminal id")));
    }
    let mut waited = HashSet::new();
    for _ in 0..2 {
        let wait = expect_terminal_host_request(&observed, "terminal/wait_for_exit");
        assert_eq!(wait.session_id, session.session_id);
        assert!(waited.insert(wait.terminal_id.expect("waited terminal id")));
    }
    let mut released = HashSet::new();
    for _ in 0..2 {
        let release = expect_terminal_host_request(&observed, "terminal/release");
        assert_eq!(release.session_id, session.session_id);
        assert!(released.insert(release.terminal_id.expect("released terminal id")));
    }
    let expected_terminal_ids = HashSet::from([
        "fixture-terminal-1".to_string(),
        "fixture-terminal-2".to_string(),
    ]);
    assert_eq!(killed, expected_terminal_ids);
    assert_eq!(waited, expected_terminal_ids);
    assert_eq!(released, expected_terminal_ids);
    host_handle.join().expect("terminal host thread");
    prompt_handle
        .join()
        .expect("prompt thread")
        .expect("prompt cancelled");
    runtime
        .close_session(&session.key())
        .expect("close session");
}

#[test]
fn timed_out_session_start_cleans_up_terminals_created_during_partial_start() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    if !python3_available() {
        return;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let (host_bridge, host_requests) = HostBridge::channel_with_timeout(crate::test_sync::WATCHDOG);
    let (observed, host_handle) = run_terminal_host(host_bridge.clone(), host_requests, 1);
    let mut manager = AcpActiveSessionManager::new(
        AgentRegistry::codex(AcpAgentConfig {
            agent_id: "codex".to_string(),
            command: "python3".to_string(),
            args: vec![script_path.to_string_lossy().to_string()],
            env: vec![
                (
                    "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                    log_path.to_string_lossy().to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                    "partial-start-session".to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_PROMPT_MODE".to_string(),
                    "host_terminal_during_new_hang".to_string(),
                ),
            ],
            secret_env: Vec::new(),
        }),
        host_bridge,
        AcpAuthMethodCache::default(),
    );
    // TODO: expire the start from the test once the terminal is observed; this
    // allowance is sized against fixture startup, which no gate can order.
    // timing: expiry — the fixture must launch and create its terminal before this expires.
    manager.with_start_timeout(Duration::from_secs(10));

    let error = match manager.start_session(start_request("task-partial-terminal", cwd_string())) {
        Ok(_) => panic!("session start should time out"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("timed out"));

    let create = expect_terminal_host_request(&observed, "terminal/create");
    assert_eq!(create.session_id, "partial-start-session");
    let kill = expect_terminal_host_request(&observed, "terminal/kill");
    assert_eq!(kill.terminal_id.as_deref(), Some("fixture-terminal-1"));
    let wait = expect_terminal_host_request(&observed, "terminal/wait_for_exit");
    assert_eq!(wait.terminal_id.as_deref(), Some("fixture-terminal-1"));
    let release = expect_terminal_host_request(&observed, "terminal/release");
    assert_eq!(release.terminal_id.as_deref(), Some("fixture-terminal-1"));
    host_handle.join().expect("terminal host thread");
}

#[test]
fn second_prompt_is_rejected_while_prior_prompt_is_running() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((_runtime, log_path)) = fixture_runtime(&temp, "sequential-session") else {
        return;
    };
    let script_path = temp.path().join("fixture_agent.py");
    let runtime = Arc::new(AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "python3".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        env: vec![
            (
                "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                log_path.to_string_lossy().to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                "sequential-session".to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_PROMPT_MODE".to_string(),
                "wait_for_cancel".to_string(),
            ),
        ],
        secret_env: Vec::new(),
    }));

    let session = runtime
        .start_session(start_request("task-sequential", cwd_string()))
        .expect("start session");
    let first_session_id = session.session_id.clone();
    let first_prompt = std::thread::spawn({
        let runtime = runtime.clone();
        move || {
            runtime.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-sequential".to_string(),
                    session_id: first_session_id,
                    text: "start work".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            )
        }
    });
    wait_for_method_count(&log_path, "session/prompt", 1);

    let second_session_id = session.session_id.clone();
    let (second_result_tx, second_result_rx) = mpsc::channel();
    let second_prompt = std::thread::spawn({
        let runtime = runtime.clone();
        move || {
            let result = runtime.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-sequential".to_string(),
                    session_id: second_session_id,
                    text: "second prompt".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            );
            let _ = second_result_tx.send(result);
        }
    });

    // The fixture holds the first prompt until cancelled, so the rejection is
    // observed while that prompt is still active.
    let second_result = second_result_rx.recv_timeout(crate::test_sync::WATCHDOG);
    let prompt_method_count = read_fixture_methods(&log_path)
        .iter()
        .filter(|method| method.as_str() == "session/prompt")
        .count();
    runtime
        .cancel_session(&session.key())
        .expect("cancel session");
    first_prompt
        .join()
        .expect("first prompt thread")
        .expect("first prompt should finish after cancel");
    second_prompt.join().expect("second prompt thread");
    runtime
        .close_session(&session.key())
        .expect("close session");

    assert_eq!(
        prompt_method_count, 1,
        "a second prompt must not reach an Agent with an active ACP prompt turn"
    );
    let error = second_result
        .expect("second prompt should be rejected before the active prompt finishes")
        .expect_err("second prompt should be rejected");
    assert!(error.to_string().contains("active prompt"));
    assert_eq!(
        read_fixture_methods(&log_path),
        [
            "initialize",
            "session/new",
            "session/prompt",
            "session/cancel",
            "session/close"
        ]
    );
}

#[test]
fn steering_sends_an_additional_prompt_while_primary_prompt_is_running() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((_runtime, log_path)) = fixture_runtime(&temp, "steering-session") else {
        return;
    };
    let script_path = temp.path().join("fixture_agent.py");
    let runtime = Arc::new(AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "python3".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        env: vec![
            (
                "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                log_path.to_string_lossy().to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                "steering-session".to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_PROMPT_MODE".to_string(),
                "wait_for_cancel".to_string(),
            ),
        ],
        secret_env: Vec::new(),
    }));
    let session = runtime
        .start_session(start_request("task-steering", cwd_string()))
        .expect("start session");
    let primary_session_id = session.session_id.clone();
    let primary = std::thread::spawn({
        let runtime = runtime.clone();
        move || {
            runtime.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-steering".to_string(),
                    session_id: primary_session_id,
                    text: "start work".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            )
        }
    });
    wait_for_method_count(&log_path, "session/prompt", 1);

    runtime
        .steer(AgentPrompt {
            agent_id: "codex".to_string(),
            task_id: "task-steering".to_string(),
            session_id: session.session_id.clone(),
            text: "also inspect tests".to_string(),
            attachments: Vec::new(),
            cancellation: TurnCancellation::new(),
        })
        .expect("steering should be admitted without waiting for its response");
    wait_for_method_count(&log_path, "session/prompt", 2);

    runtime
        .cancel_session(&session.key())
        .expect("cancel primary prompt");
    primary
        .join()
        .expect("primary prompt thread")
        .expect("primary prompt should settle after cancellation");
    runtime
        .close_session(&session.key())
        .expect("close session");
}

#[test]
fn next_prompt_dispatches_before_prior_steering_request_settles() {
    assert_next_prompt_ignores_stale_request("primary_ends_while_steer_pending");
}

#[test]
fn next_prompt_dispatches_before_prior_primary_request_settles() {
    assert_next_prompt_ignores_stale_request("steer_ends_while_primary_pending");
}

fn assert_next_prompt_ignores_stale_request(prompt_mode: &str) {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) =
        fixture_runtime_with_prompt_mode(&temp, "prompt-generation-session", prompt_mode)
    else {
        return;
    };
    let runtime = Arc::new(runtime);
    let session = runtime
        .start_session(start_request("task-prompt-generation", cwd_string()))
        .expect("start session");

    let original_sink = Arc::new(CapturingEventSink::default());
    let primary_session_id = session.session_id.clone();
    let primary = std::thread::spawn({
        let runtime = runtime.clone();
        let sink = original_sink.clone();
        move || {
            runtime.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-prompt-generation".to_string(),
                    session_id: primary_session_id,
                    text: "start first turn".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                sink,
            )
        }
    });
    wait_for_method_count(&log_path, "session/prompt", 1);

    runtime
        .steer(AgentPrompt {
            agent_id: "codex".to_string(),
            task_id: "task-prompt-generation".to_string(),
            session_id: session.session_id.clone(),
            text: "steer first turn".to_string(),
            attachments: Vec::new(),
            cancellation: TurnCancellation::new(),
        })
        .expect("steering should be admitted");
    wait_for_method_count(&log_path, "session/prompt", 2);
    primary
        .join()
        .expect("primary prompt thread")
        .expect("primary response should settle the first turn");

    let next_session_id = session.session_id.clone();
    let next_prompt = std::thread::spawn({
        let runtime = runtime.clone();
        move || {
            runtime.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-prompt-generation".to_string(),
                    session_id: next_session_id,
                    text: "start second turn".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            )
        }
    });

    wait_for_method_count(&log_path, "session/prompt", 3);
    next_prompt
        .join()
        .expect("next prompt thread")
        .expect("next prompt should ignore the stale response waiter");
    // The config request makes the fixture answer the retired generation after
    // the next turn. Its token usage must not overwrite the later turn's state.
    runtime
        .set_session_config_option(AgentSessionSetConfigOptionRequest {
            agent_id: "codex".to_string(),
            session_id: session.session_id.clone(),
            config_id: "model".to_string(),
            value: config_id("gpt-5.5"),
            diagnostic_operation_id: None,
        })
        .expect("config response proves the stale prompt response was consumed");
    assert!(
        !original_sink
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|event| { matches!(event, AgentEvent::TurnUsage(_)) }),
        "a retired prompt must not publish usage into the current turn"
    );
    runtime
        .close_session(&session.key())
        .expect("close session");

    assert_eq!(
        read_fixture_methods(&log_path),
        [
            "initialize",
            "session/new",
            "session/prompt",
            "session/prompt",
            "session/prompt",
            "session/set_config_option",
            "session/close"
        ]
    );
}

#[test]
fn closing_session_accepts_prompt_response_before_close_response() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime_with_prompt_mode(
        &temp,
        "close-response-order-session",
        "prompt_ends_before_close_response",
    ) else {
        return;
    };
    let runtime = Arc::new(runtime);
    let session = runtime
        .start_session(start_request("task-close-response-order", cwd_string()))
        .expect("start session");
    let session_sink = Arc::new(CapturingSessionSink::default());
    runtime
        .attach_session_event_sink(&session.key(), session_sink.clone())
        .expect("attach sink");
    let (prompt_tx, prompt_rx) = mpsc::channel();
    let prompt_thread = std::thread::spawn({
        let runtime = runtime.clone();
        let session_id = session.session_id.clone();
        move || {
            let result = runtime.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-close-response-order".to_string(),
                    session_id,
                    text: "wait for close".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            );
            let _ = prompt_tx.send(result);
        }
    });
    wait_for_method(&log_path, "session/prompt");
    let close_result = runtime.close_session(&session.key());
    let prompt_result = prompt_rx.recv_timeout(crate::test_sync::WATCHDOG);
    close_result.expect("close must receive its response after the prompt response");
    assert!(prompt_result.expect("closed prompt must settle").is_err());
    prompt_thread.join().expect("prompt thread");
    assert!(session_sink.events.lock().unwrap().iter().any(|event| matches!(
        event, AgentEvent::MessageChunk { part: crate::protocol::model::AgentMessagePart::Text { text }, .. }
            if text == "final text before close"
    )), "updates preceding the close response must reach the session owner");
}

#[test]
fn prompt_completion_before_config_response_does_not_block_the_session() {
    assert_config_response_remains_responsive("prompt_ends_before_config_response", false);
}

#[test]
fn cancellation_is_delivered_while_config_response_is_pending() {
    assert_config_response_remains_responsive("config_waits_for_cancel", true);
}

#[test]
fn timed_out_config_response_cannot_deadlock_attachment_reload() {
    let diagnostics = crate::logging::capture_test_logs();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, _)) = fixture_runtime_with_prompt_mode(
        &temp,
        "config-timeout-load-session",
        "config_times_out_before_load",
    ) else {
        return;
    };
    let runtime = Arc::new(runtime);
    let session = runtime
        .start_session(start_request("task-config-timeout-load", cwd_string()))
        .expect("start session");
    let operation_id = "config-timeout-load";
    let config = runtime.set_session_config_option(AgentSessionSetConfigOptionRequest {
        agent_id: "codex".to_string(),
        session_id: session.session_id.clone(),
        config_id: "model".to_string(),
        value: config_id("gpt-5.5"),
        diagnostic_operation_id: Some(operation_id.to_string()),
    });
    assert!(config.is_err(), "the held config request must time out");
    // The caller and owner have separate deadlines. Wait until owner admission
    // reopens, otherwise Load's ordinary pending-request guard hides the bug.
    wait_until(|| {
        diagnostics.snapshot().iter().any(|entry| {
            entry["event"] == "acp_config_option_request_timed_out"
                && entry["fields"]["operation_id"] == operation_id
        })
    });
    let load_request = AgentSessionLoad {
        agent_id: "codex".to_string(),
        task_id: "task-config-timeout-load".to_string(),
        session_id: session.session_id.clone(),
        cwd: cwd_string(),
        model_id: None,
        cancellation: TurnCancellation::new(),
        secret_resolver: None,
    };
    let (load_tx, load_rx) = mpsc::channel();
    let load = std::thread::spawn({
        let runtime = runtime.clone();
        let request = load_request.clone();
        move || {
            let _ = load_tx.send(runtime.load_session(request));
        }
    });
    let early_result = load_rx.recv_timeout(crate::test_sync::WATCHDOG);
    let safely_rejected = matches!(
        &early_result,
        Ok(Err(RuntimeError::NotReady(message))) if message.contains("updating configuration")
    );
    if !safely_rejected {
        // Stop the fixture process before reporting a deadlock; this also releases
        // Load's waiter and avoids leaking its worker from the failing test.
        runtime
            .cancel_authentication("codex")
            .expect("stop fixture process");
    }
    load.join().expect("load thread");
    assert!(
        safely_rejected,
        "Load must reject while a timed-out config response still owns its ACP boundary"
    );

    runtime
        .cancel_session(&session.key())
        .expect("release held config response");
    wait_until(|| {
        diagnostics.snapshot().iter().any(|entry| {
            entry["event"] == "acp_config_option_catalog_published"
                && entry["fields"]["operation_id"] == operation_id
        })
    });
    runtime
        .load_session(load_request)
        .expect("reload after the old config boundary settles");
    runtime
        .close_session(&session.key())
        .expect("close session");
}

fn assert_config_response_remains_responsive(prompt_mode: &str, cancel: bool) {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) =
        fixture_runtime_with_prompt_mode(&temp, "config-response-order-session", prompt_mode)
    else {
        return;
    };
    let runtime = Arc::new(runtime);
    let session = runtime
        .start_session(start_request("task-config-response-order", cwd_string()))
        .expect("start session");
    let (prompt_tx, prompt_rx) = mpsc::channel();
    let prompt_thread = std::thread::spawn({
        let runtime = runtime.clone();
        let session_id = session.session_id.clone();
        move || {
            let result = runtime.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-config-response-order".to_string(),
                    session_id,
                    text: "complete when configuration starts".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            );
            let _ = prompt_tx.send(result);
        }
    });
    wait_for_method(&log_path, "session/prompt");
    let (config_tx, config_rx) = mpsc::channel();
    let config_thread = std::thread::spawn({
        let runtime = runtime.clone();
        let session_id = session.session_id.clone();
        move || {
            let result = runtime.set_session_config_option(AgentSessionSetConfigOptionRequest {
                agent_id: "codex".to_string(),
                session_id,
                config_id: "model".to_string(),
                value: config_id("gpt-5.5"),
                diagnostic_operation_id: None,
            });
            let _ = config_tx.send(result);
        }
    });
    wait_for_method(&log_path, "session/set_config_option");
    if cancel {
        runtime
            .cancel_session(&session.key())
            .expect("cancel session");
    }
    let prompt_result = prompt_rx.recv_timeout(crate::test_sync::WATCHDOG);
    let config_result = config_rx.recv_timeout(crate::test_sync::WATCHDOG);
    // Request teardown before assertions; bounded receive failures must not hang on worker joins.
    runtime.shutdown().expect("shutdown runtime");
    assert_eq!(
        prompt_result
            .expect("prompt completion must remain responsive")
            .unwrap(),
        if cancel {
            AgentPromptOutcome::Cancelled
        } else {
            AgentPromptOutcome::EndTurn
        }
    );
    let catalog = config_result
        .expect("config response must remain responsive")
        .unwrap();
    assert_eq!(catalog_id(&catalog, "model"), Some("gpt-5.5"));
    prompt_thread.join().expect("prompt thread");
    config_thread.join().expect("config thread");
}

#[test]
fn set_config_option_dispatches_while_prompt_is_running() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((_runtime, log_path)) = fixture_runtime(&temp, "config-session") else {
        return;
    };
    let script_path = temp.path().join("fixture_agent.py");
    let runtime = Arc::new(AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "python3".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        env: vec![
            (
                "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                log_path.to_string_lossy().to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                "config-session".to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_PROMPT_MODE".to_string(),
                "wait_for_cancel".to_string(),
            ),
        ],
        secret_env: Vec::new(),
    }));

    let session = runtime
        .start_session(start_request("task-live-config", cwd_string()))
        .expect("start session");
    let prompt_session_id = session.session_id.clone();
    let prompt_handle = std::thread::spawn({
        let runtime_for_prompt = runtime.clone();
        move || {
            runtime_for_prompt.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-live-config".to_string(),
                    session_id: prompt_session_id,
                    text: "keep running".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            )
        }
    });
    wait_for_method(&log_path, "session/prompt");

    let catalog = runtime
        .set_session_config_option(AgentSessionSetConfigOptionRequest {
            agent_id: "codex".to_string(),
            session_id: session.session_id.clone(),
            config_id: "model".to_string(),
            value: config_id("gpt-5.5"),
            diagnostic_operation_id: None,
        })
        .expect("set config option");
    assert_eq!(catalog_id(&catalog, "model"), Some("gpt-5.5"));

    runtime
        .cancel_session(&session.key())
        .expect("cancel session");
    prompt_handle
        .join()
        .expect("prompt thread")
        .expect("prompt cancelled cleanly");
    runtime
        .close_session(&session.key())
        .expect("close session");

    assert!(read_fixture_methods(&log_path)
        .iter()
        .any(|method| method == "session/set_config_option"));
}

#[test]
fn set_config_option_allows_an_agent_response_after_five_seconds() {
    let diagnostic_logs = crate::logging::capture_test_logs();
    let temp = tempfile::TempDir::new().expect("temp dir");
    if !python3_available() {
        eprintln!("skipping ACP active-session runtime fixture: python3 not found");
        return;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let runtime = AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "python3".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        env: vec![
            (
                "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                log_path.to_string_lossy().to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                "slow-config-session".to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_CONFIG_RESPONSE_DELAY".to_string(),
                "5.2".to_string(),
            ),
        ],
        secret_env: Vec::new(),
    });

    let session = runtime
        .start_session(start_request("task-slow-config", cwd_string()))
        .expect("start session");
    let catalog = runtime
        .set_session_config_option(AgentSessionSetConfigOptionRequest {
            agent_id: "codex".to_string(),
            session_id: session.session_id.clone(),
            config_id: "model".to_string(),
            value: config_id("gpt-5.5"),
            diagnostic_operation_id: Some("config-option-test".to_string()),
        })
        .expect("slow config response should remain within the user-visible deadline");

    assert_eq!(catalog_id(&catalog, "model"), Some("gpt-5.5"));
    let config_events = diagnostic_logs
        .snapshot()
        .into_iter()
        .filter(|entry| entry["fields"]["operation_id"] == "config-option-test")
        .collect::<Vec<_>>();
    assert_eq!(
        config_events
            .iter()
            .map(|entry| entry["event"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "acp_config_option_command_queued",
            "acp_config_option_command_received",
            "acp_config_option_request_dispatched",
            "acp_config_option_response_received",
            "acp_config_option_catalog_published",
            "acp_config_option_command_completed",
        ]
    );
    assert!(config_events[1]["fields"]["queue_wait_ms"].is_number());
    assert!(config_events[3]["fields"]["agent_response_ms"].is_number());
    assert!(config_events[5]["fields"]["total_elapsed_ms"].is_number());
    runtime
        .close_session(&session.key())
        .expect("close session");
}

#[test]
fn close_session_dispatches_while_prompt_is_running() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((_runtime, log_path)) = fixture_runtime(&temp, "close-running-prompt") else {
        return;
    };
    let script_path = temp.path().join("fixture_agent.py");
    let runtime = AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "python3".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        env: vec![
            (
                "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                log_path.to_string_lossy().to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                "close-running-prompt".to_string(),
            ),
            (
                "OPENAIDE_ACP_FIXTURE_PROMPT_MODE".to_string(),
                "wait_for_cancel".to_string(),
            ),
        ],
        secret_env: Vec::new(),
    });

    let runtime = Arc::new(runtime);
    let session = runtime
        .start_session(start_request("task-close-running", cwd_string()))
        .expect("start session");
    let prompt_session_id = session.session_id.clone();
    let prompt_handle = std::thread::spawn({
        let runtime_for_prompt = runtime.clone();
        move || {
            runtime_for_prompt.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-close-running".to_string(),
                    session_id: prompt_session_id,
                    text: "close me".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            )
        }
    });

    wait_for_method(&log_path, "session/prompt");
    runtime
        .close_session(&session.key())
        .expect("close running prompt");
    let prompt_error = prompt_handle
        .join()
        .expect("prompt thread")
        .expect_err("prompt should stop because the session closed")
        .to_string();
    assert_eq!(prompt_error, "runtime not ready: ACP session closed");

    assert_eq!(
        read_fixture_methods(&log_path),
        [
            "initialize",
            "session/new",
            "session/prompt",
            "session/close"
        ]
    );
}

#[test]
fn duplicate_active_session_id_keeps_original_session_active() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "duplicate-session") else {
        return;
    };
    let cwd = cwd_string();

    let session = runtime
        .start_session(start_request("task-duplicate-one", cwd.clone()))
        .expect("first start");

    let error = match runtime.start_session(start_request("task-duplicate-two", cwd)) {
        Ok(session) => panic!(
            "duplicate start unexpectedly succeeded: {}",
            session.session_id
        ),
        Err(error) => error.to_string(),
    };

    assert_eq!(error, "invalid params: agent_session_id already active");
    runtime
        .prompt(
            AgentPrompt {
                agent_id: "codex".to_string(),
                task_id: "task-duplicate-one".to_string(),
                session_id: session.session_id.clone(),
                text: "original remains active".to_string(),
                attachments: Vec::new(),
                cancellation: TurnCancellation::new(),
            },
            Arc::new(CapturingEventSink::default()),
        )
        .expect("prompt original session after duplicate rejection");
    runtime
        .close_session(&session.key())
        .expect("close original session");

    assert_eq!(
        read_fixture_methods(&log_path),
        [
            "initialize",
            "session/new",
            "session/new",
            "session/prompt",
            "session/close"
        ]
    );
}

#[test]
fn auth_required_session_open_waits_for_explicit_user_authentication() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((manager, log_path)) = fixture_manager(&temp, "__second_new_error__") else {
        return;
    };
    let cwd = cwd_string();

    let first = manager
        .start_session(start_request("task-open-error-one", cwd.clone()))
        .expect("first start");
    let error = match manager.start_session(start_request("task-open-error-two", cwd)) {
        Ok(session) => panic!(
            "second start unexpectedly succeeded: {}",
            session.session_id
        ),
        Err(error) => error.to_string(),
    };

    // Waiting for authentication instead would end in the start timeout's error.
    assert_eq!(
        error,
        "agent authentication required: Authentication required. Open Settings and authenticate this Agent before starting a Task."
    );

    manager
        .close_session(&first.key())
        .expect("close first session");
    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/new", "session/new", "session/close"]
    );
}

#[test]
fn start_sessions_reuses_agent_process_for_same_agent() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "__counter__") else {
        return;
    };
    let cwd = cwd_string();

    let first = runtime
        .start_session(start_request("task-reuse-one", cwd.clone()))
        .expect("first start");
    let second = runtime
        .start_session(start_request("task-reuse-two", cwd))
        .expect("second start");

    assert_eq!(first.session_id, "counter-session-1");
    assert_eq!(second.session_id, "counter-session-2");
    runtime
        .close_session(&first.key())
        .expect("close first session");
    runtime
        .close_session(&second.key())
        .expect("close second session");

    assert_eq!(
        read_fixture_methods(&log_path),
        [
            "initialize",
            "session/new",
            "session/new",
            "session/close",
            "session/close"
        ]
    );
}

#[test]
fn start_session_while_existing_prompt_is_running_reuses_agent_process() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((_runtime, log_path)) = fixture_runtime(&temp, "running-prompt-session") else {
        return;
    };
    let script_path = temp.path().join("fixture_agent.py");
    let mut manager = AcpActiveSessionManager::new(
        AgentRegistry::codex(AcpAgentConfig {
            agent_id: "codex".to_string(),
            command: "python3".to_string(),
            args: vec![script_path.to_string_lossy().to_string()],
            env: vec![
                (
                    "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                    log_path.to_string_lossy().to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                    "__counter__".to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_PROMPT_MODE".to_string(),
                    "wait_for_cancel".to_string(),
                ),
            ],
            secret_env: Vec::new(),
        }),
        HostBridge::disabled(),
        AcpAuthMethodCache::default(),
    );
    // A start queued behind the held prompt ends in this timeout's error.
    manager.with_start_timeout(crate::test_sync::WATCHDOG);
    let runtime = Arc::new(manager);
    let cwd = cwd_string();

    let first = runtime
        .start_session(start_request("task-running-one", cwd.clone()))
        .expect("first start");
    let first_session_id = first.session_id.clone();
    let prompt_handle = std::thread::spawn({
        let runtime = runtime.clone();
        move || {
            runtime.prompt(
                AgentPrompt {
                    agent_id: "codex".to_string(),
                    task_id: "task-running-one".to_string(),
                    session_id: first_session_id,
                    text: "keep running".to_string(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            )
        }
    });
    wait_for_method(&log_path, "session/prompt");

    let second = runtime
        .start_session(start_request("task-running-two", cwd))
        .expect("second start should not wait for first prompt to finish");

    assert_eq!(first.session_id, "counter-session-1");
    assert_eq!(second.session_id, "counter-session-2");

    runtime
        .cancel_session(&first.key())
        .expect("cancel first prompt");
    prompt_handle
        .join()
        .expect("prompt thread")
        .expect("prompt cancelled cleanly");
    runtime
        .close_session(&first.key())
        .expect("close first session");
    runtime
        .close_session(&second.key())
        .expect("close second session");

    assert_eq!(
        read_fixture_methods(&log_path),
        [
            "initialize",
            "session/new",
            "session/prompt",
            "session/new",
            "session/cancel",
            "session/close",
            "session/close"
        ]
    );
}

#[test]
fn start_and_load_sessions_reuse_agent_process_for_same_agent() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "__counter__") else {
        return;
    };
    let cwd = cwd_string();

    let started = runtime
        .start_session(start_request("task-reuse-start", cwd.clone()))
        .expect("start session");
    let loaded = runtime
        .load_session(AgentSessionLoad {
            agent_id: "codex".to_string(),
            task_id: "task-reuse-load".to_string(),
            session_id: "loaded-session".to_string(),
            cwd,
            model_id: None,
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
        .expect("load session");

    assert_eq!(started.session_id, "counter-session-1");
    assert_eq!(loaded.session.session_id, "loaded-session");
    runtime
        .close_session(&started.key())
        .expect("close started session");
    runtime
        .close_session(&loaded.session.key())
        .expect("close loaded session");

    assert_eq!(
        read_fixture_methods(&log_path),
        [
            "initialize",
            "session/new",
            "session/load",
            "session/close",
            "session/close"
        ]
    );
}

#[test]
fn load_session_reuses_the_attached_native_session() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) =
        fixture_runtime_with_prompt_mode(&temp, "active-load-session", "load_replay")
    else {
        return;
    };
    let cwd = cwd_string();

    let started = runtime
        .start_session(start_request("task-active-load", cwd.clone()))
        .expect("start session");
    let loaded = runtime
        .load_session(AgentSessionLoad {
            agent_id: "codex".to_string(),
            task_id: "task-active-load".to_string(),
            session_id: started.session_id.clone(),
            cwd,
            model_id: None,
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
        .expect("reload history through active session attachment");

    assert_eq!(loaded.session.session_id, started.session_id);
    assert!(matches!(
        &loaded.replayed_messages[..],
        [crate::protocol::model::NormalizedMessage::AgentMessage { parts, .. }]
            if matches!(
                &parts[..],
                [crate::protocol::model::AgentMessagePart::Text { text }]
                    if text == "replayed through active attachment"
            )
    ));
    runtime
        .prompt(
            AgentPrompt {
                agent_id: "codex".to_string(),
                task_id: "task-active-load".to_string(),
                session_id: started.session_id.clone(),
                text: "continue after history reload".to_string(),
                attachments: Vec::new(),
                cancellation: TurnCancellation::new(),
            },
            Arc::new(CapturingEventSink::default()),
        )
        .expect("prompt after history reload");
    runtime
        .close_session(&started.key())
        .expect("close reloaded session");

    assert_eq!(
        read_fixture_methods(&log_path),
        [
            "initialize",
            "session/new",
            "session/load",
            "session/prompt",
            "session/close"
        ]
    );
}

#[test]
fn closed_agent_process_is_reused_for_later_session() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "__counter__") else {
        return;
    };
    let cwd = cwd_string();

    let first = runtime
        .start_session(start_request("task-reuse-before-close", cwd.clone()))
        .expect("first start");
    runtime
        .close_session(&first.key())
        .expect("close first session");
    let second = runtime
        .start_session(start_request("task-reuse-after-close", cwd))
        .expect("second start");
    runtime
        .close_session(&second.key())
        .expect("close second session");

    assert_eq!(first.session_id, "counter-session-1");
    assert_eq!(second.session_id, "counter-session-2");
    assert_eq!(
        read_fixture_methods(&log_path),
        [
            "initialize",
            "session/new",
            "session/close",
            "session/new",
            "session/close"
        ]
    );
}

#[test]
fn load_session_registers_active_session_for_close() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "ignored-new-session") else {
        return;
    };

    let loaded = runtime
        .load_session(AgentSessionLoad {
            agent_id: "codex".to_string(),
            task_id: "task-load".to_string(),
            session_id: "loaded-session".to_string(),
            cwd: cwd_string(),
            model_id: None,
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
        .expect("load session");

    assert_eq!(loaded.session.session_id, "loaded-session");
    assert!(loaded.replayed_messages.is_empty());
    runtime
        .close_session(&loaded.session.key())
        .expect("close loaded session");

    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/load", "session/close"]
    );
}

#[test]
fn rejected_deletion_preserves_the_live_session_for_follow_up() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, _)) = fixture_runtime(&temp, "reject-delete") else {
        return;
    };
    let session = runtime
        .start_session(start_request("task-rejected-delete", cwd_string()))
        .unwrap();
    assert!(runtime
        .delete_session(AgentSessionDelete {
            operation_id: uuid::Uuid::new_v4().to_string(),
            agent_id: session.agent_id.clone(),
            session_id: session.session_id.clone(),
        })
        .is_err());
    runtime
        .prompt(
            AgentPrompt {
                agent_id: session.agent_id,
                task_id: "task-rejected-delete".to_string(),
                session_id: session.session_id,
                text: "continue".to_string(),
                attachments: Vec::new(),
                cancellation: TurnCancellation::new(),
            },
            Arc::new(CapturingEventSink::default()),
        )
        .expect("rejected deletion must not detach the session");
}

#[test]
fn delete_detached_session_does_not_load_or_adopt_it() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "delete-detached") else {
        return;
    };
    runtime
        .delete_session(AgentSessionDelete {
            operation_id: uuid::Uuid::new_v4().to_string(),
            agent_id: "codex".to_string(),
            session_id: "delete-detached".to_string(),
        })
        .expect("delete persisted session without opening it");
    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/delete"]
    );
}

#[test]
fn deletion_reaches_agent_while_history_listing_is_pending() {
    for attached in [false, true] {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let Some((runtime, log_path)) =
            fixture_runtime_with_prompt_mode(&temp, "delete-during-list", "concurrent_list")
        else {
            return;
        };
        let runtime = Arc::new(runtime);
        if attached {
            runtime
                .start_session(start_request("task-delete-during-list", cwd_string()))
                .expect("attach session");
        }
        let discovery = std::thread::spawn({
            let runtime = runtime.clone();
            move || {
                runtime.list_sessions(AgentListSessionsRequest {
                    wakes_agent: true,
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    agent_id: "codex".into(),
                    cwd: Some(cwd_string()),
                    cursor: None,
                })
            }
        });
        wait_for_method(&log_path, "session/list");
        let (deleted_tx, deleted_rx) = mpsc::channel();
        let deletion = std::thread::spawn({
            let runtime = runtime.clone();
            move || {
                let _ = deleted_tx.send(runtime.delete_session(AgentSessionDelete {
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    agent_id: "codex".into(),
                    session_id: "delete-during-list".into(),
                }));
            }
        });
        let early_result = deleted_rx.recv_timeout(crate::test_sync::WATCHDOG);
        let deleted_during_listing = matches!(early_result, Ok(Ok(())));
        // Release discovery and join workers even when Delete incorrectly waits for it.
        release_fixture(&log_path, ".release-list");
        discovery
            .join()
            .expect("discovery thread")
            .expect("discovery");
        early_result
            .unwrap_or_else(|_| {
                deleted_rx
                    .recv_timeout(crate::test_sync::WATCHDOG)
                    .expect("delete after listing")
            })
            .expect("delete session");
        deletion.join().expect("deletion thread");
        runtime.shutdown().expect("shutdown");
        assert!(
            deleted_during_listing,
            "Delete waited for history; attached={attached}"
        );
    }
}

#[test]
fn independent_history_reads_reach_agent_while_another_listing_is_pending() {
    let temp = tempfile::TempDir::new().unwrap();
    let Some((runtime, log_path)) =
        fixture_runtime_with_prompt_mode(&temp, "parallel-history", "concurrent_list")
    else {
        return;
    };
    let runtime = Arc::new(runtime);
    let mut workers = Vec::new();
    for index in 0..3 {
        let runtime = runtime.clone();
        let cwd = temp.path().join(format!("workspace-{index}"));
        workers.push(std::thread::spawn(move || {
            runtime.list_sessions(AgentListSessionsRequest {
                wakes_agent: true,
                operation_id: uuid::Uuid::new_v4().to_string(),
                agent_id: "codex".into(),
                cwd: Some(cwd.to_string_lossy().into_owned()),
                cursor: None,
            })
        }));
    }
    // The fixture acknowledges entry by logging the method and holds every response
    // behind the release file, so three entries prove independent Projects do not
    // queue behind one history read.
    wait_for_method_count(&log_path, "session/list", 3);
    release_fixture(&log_path, ".release-list");
    for worker in workers {
        worker.join().unwrap().unwrap();
    }
    runtime.shutdown().unwrap();
    assert_eq!(
        read_fixture_methods(&log_path)
            .iter()
            .filter(|method| *method == "initialize")
            .count(),
        1,
        "concurrent discovery must share one Agent process"
    );
}

#[test]
fn delete_session_dispatches_to_active_session() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "delete-session") else {
        return;
    };

    let session = runtime
        .start_session(start_request("task-delete", cwd_string()))
        .expect("start session");
    runtime
        .delete_session(AgentSessionDelete {
            operation_id: uuid::Uuid::new_v4().to_string(),
            agent_id: session.agent_id,
            session_id: session.session_id,
        })
        .expect("delete session");

    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/new", "session/delete"]
    );
}

#[test]
fn fork_session_dispatches_and_closes_the_returned_session() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "fork-source") else {
        return;
    };

    let result = runtime
        .fork_session(AgentSessionFork {
            agent_id: "codex".to_string(),
            source_session_id: "fork-source".to_string(),
            cwd: cwd_string(),
            secret_resolver: None,
        })
        .expect("fork session");

    assert_eq!(result.session_id, "forked-session");
    assert!(!result.close_warning);
    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/fork", "session/close"]
    );
}

#[test]
fn active_session_start_timeout_reports_stable_error() {
    let mut manager = AcpActiveSessionManager::new(
        AgentRegistry::codex(AcpAgentConfig {
            agent_id: "codex".to_string(),
            command: "sh".to_string(),
            args: vec!["-c".to_string(), "sleep 30".to_string()],
            env: Vec::new(),
            secret_env: Vec::new(),
        }),
        HostBridge::disabled(),
        AcpAuthMethodCache::default(),
    );
    manager.with_start_timeout(crate::test_sync::EXPIRES);

    let error = match manager.start_session(start_request("task-start-timeout", cwd_string())) {
        Ok(session) => panic!(
            "start unexpectedly succeeded after timeout: {}",
            session.session_id
        ),
        Err(error) => error.to_string(),
    };

    assert_eq!(error, "runtime not ready: ACP session start timed out");
}

#[test]
fn session_start_timeout_preserves_idle_attachment() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((mut manager, log_path)) = fixture_manager(&temp, "timeout-isolation") else {
        return;
    };
    let first = manager
        .start_session(start_request("existing-task", cwd_string()))
        .unwrap();
    let logs = crate::logging::capture_test_logs();
    manager.with_start_timeout(crate::test_sync::EXPIRES);
    let result = manager.start_session(start_request("empty-task", cwd_string()));
    assert!(
        matches!(result, Err(RuntimeError::NotReady(ref reason)) if reason == "ACP session start timed out")
    );
    manager
        .close_session(&first.key())
        .expect("original session still usable");
    assert_eq!(
        read_fixture_methods(&log_path),
        [
            "initialize",
            "session/new",
            "session/new",
            "$/cancel_request",
            "session/close"
        ]
    );
    assert!(logs.snapshot().iter().any(|entry| {
        entry["event"] == "acp_agent_process_stop_deferred"
            && entry["fields"]["stop_reason"] == "session_start_timeout"
            && entry["fields"]["outcome_kind"] == "live_session"
            && entry["fields"]["stopped"] == false
    }));
}

#[test]
fn session_start_timeout_preserves_unrelated_prompt() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((mut manager, log_path)) = fixture_manager(&temp, "timeout-isolation") else {
        return;
    };
    let first = manager
        .start_session(start_request("existing-task", cwd_string()))
        .expect("first session");
    manager.with_start_timeout(crate::test_sync::EXPIRES);

    std::thread::scope(|scope| {
        let prompt = scope.spawn(|| {
            manager.prompt(
                AgentPrompt {
                    agent_id: "codex".into(),
                    task_id: "existing-task".into(),
                    session_id: first.session_id.clone(),
                    text: "keep working".into(),
                    attachments: Vec::new(),
                    cancellation: TurnCancellation::new(),
                },
                Arc::new(CapturingEventSink::default()),
            )
        });
        wait_for_method(&log_path, "session/prompt");
        let result = manager.start_session(start_request("empty-task", cwd_string()));
        release_fixture(&log_path, ".release-prompt");
        assert!(
            matches!(result, Err(RuntimeError::NotReady(ref reason)) if reason == "ACP session start timed out")
        );
        assert_eq!(
            prompt
                .join()
                .unwrap()
                .expect("the original prompt must finish"),
            AgentPromptOutcome::EndTurn
        );
    });
    manager
        .close_session(&first.key())
        .expect("original session still usable");
    assert_eq!(
        read_fixture_methods(&log_path),
        [
            "initialize",
            "session/new",
            "session/prompt",
            "session/new",
            "$/cancel_request",
            "session/close"
        ]
    );
}

#[test]
fn session_start_retry_launches_a_fresh_process_after_timeout() {
    let diagnostic_logs = crate::logging::capture_test_logs();
    let temp = tempfile::TempDir::new().expect("temp dir");
    if !python3_available() {
        return;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let mut manager = AcpActiveSessionManager::new(
        AgentRegistry::codex(AcpAgentConfig {
            agent_id: "codex".to_string(),
            command: "python3".to_string(),
            args: vec![script_path.to_string_lossy().to_string()],
            env: vec![
                (
                    "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                    log_path.to_string_lossy().to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                    "__counter__".to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_PROMPT_MODE".to_string(),
                    "hang_second_new".to_string(),
                ),
            ],
            secret_env: Vec::new(),
        }),
        HostBridge::disabled(),
        AcpAuthMethodCache::default(),
    );
    let first = manager
        .start_session(start_request("task-before-timeout", cwd_string()))
        .expect("first session");
    manager
        .close_session(&first.key())
        .expect("close first session");
    // Only the start the fixture hangs on runs against an expiry.
    manager.with_start_timeout(crate::test_sync::EXPIRES);
    let timeout = match manager.start_session(start_request("task-timeout", cwd_string())) {
        Ok(session) => panic!(
            "reused fixture process unexpectedly started {}",
            session.session_id
        ),
        Err(error) => error,
    };
    assert_eq!(
        timeout.to_string(),
        "runtime not ready: ACP session start timed out"
    );
    let terminal = crate::test_sync::wait_for("requested ACP shutdown diagnostic", || {
        diagnostic_logs.snapshot().into_iter().find(|entry| {
            entry["event"] == "acp_agent_connection_completed"
                && entry["fields"]["outcome_kind"] == "requested_shutdown"
        })
    });
    manager.with_start_timeout(crate::test_sync::WATCHDOG);
    assert_eq!(terminal["fields"]["exit_code"], serde_json::Value::Null);
    assert_eq!(terminal["fields"]["exit_signal"], serde_json::Value::Null);

    let retried = manager
        .start_session(start_request("task-after-timeout", cwd_string()))
        .expect("retry with fresh Agent process");
    assert_eq!(retried.session_id, "counter-session-1");
    assert_eq!(
        read_fixture_methods(&log_path)
            .iter()
            .filter(|method| method.as_str() == "initialize")
            .count(),
        2,
    );
}

#[test]
fn session_start_retries_after_agent_process_ends_during_open() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    if !python3_available() {
        return;
    }
    let script_path = temp.path().join("fixture_agent.py");
    let log_path = temp.path().join("fixture.log");
    fs::write(&script_path, fixture_agent_script()).expect("fixture agent script");
    let manager = AcpActiveSessionManager::new(
        AgentRegistry::codex(AcpAgentConfig {
            agent_id: "codex".to_string(),
            command: "python3".to_string(),
            args: vec![script_path.to_string_lossy().to_string()],
            env: vec![
                (
                    "OPENAIDE_ACP_FIXTURE_LOG".to_string(),
                    log_path.to_string_lossy().to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_SESSION".to_string(),
                    "__counter__".to_string(),
                ),
                (
                    "OPENAIDE_ACP_FIXTURE_EXIT_ON_SECOND_NEW".to_string(),
                    "1".to_string(),
                ),
            ],
            secret_env: Vec::new(),
        }),
        HostBridge::disabled(),
        AcpAuthMethodCache::default(),
    );

    let first = manager
        .start_session(start_request("task-before-process-exit", cwd_string()))
        .expect("first session");
    manager
        .close_session(&first.key())
        .expect("close first session");
    let second = manager
        .start_session(start_request("task-after-process-exit", cwd_string()))
        .expect("retry with fresh Agent process");

    assert_eq!(second.session_id, "counter-session-1");
    assert_eq!(
        read_fixture_methods(&log_path)
            .iter()
            .filter(|method| method.as_str() == "initialize")
            .count(),
        2,
    );
}

fn active_prompt_process_termination(
    prompt_mode: &str,
    expected_exit_code: Option<i64>,
    expected_exit_signal: Option<i64>,
) -> Option<serde_json::Value> {
    let diagnostic_logs = crate::logging::capture_test_logs();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let task_id = format!("task-process-termination-{}", prompt_mode.replace(':', "-"));
    let (runtime, _) = fixture_runtime_with_prompt_mode(&temp, "exiting-session", prompt_mode)?;
    let session = runtime
        .start_session(start_request(&task_id, cwd_string()))
        .expect("start session");

    runtime
        .prompt(
            AgentPrompt {
                agent_id: "codex".to_string(),
                task_id: task_id.clone(),
                session_id: session.session_id,
                text: "trigger fixture exit".to_string(),
                attachments: Vec::new(),
                cancellation: TurnCancellation::new(),
            },
            Arc::new(CapturingEventSink::default()),
        )
        .expect_err("process exit must interrupt the prompt");
    let mut observed = Vec::new();
    let terminal =
        crate::test_sync::wait_for(&format!("ACP terminal diagnostic for {task_id}"), || {
            observed.extend(diagnostic_logs.snapshot());
            observed
                .iter()
                .find(|entry| {
                    let terminal_event = entry["event"] == "acp_agent_connection_completed"
                        || entry["event"] == "acp_agent_connection_failed";
                    let expected_termination = expected_exit_code
                        .is_some_and(|status| entry["fields"]["exit_code"] == status)
                        || expected_exit_signal
                            .is_some_and(|signal| entry["fields"]["exit_signal"] == signal);
                    terminal_event && expected_termination
                })
                .cloned()
        });

    Some(terminal)
}

#[test]
fn active_prompt_process_exit_records_safe_terminal_diagnostics() {
    let Some(terminal) = active_prompt_process_termination("exit_on_prompt:23", Some(23), None)
    else {
        return;
    };

    assert_eq!(terminal["fields"]["outcome_kind"], "process_exit");
    assert_eq!(terminal["fields"]["exit_code"], 23);
    assert_eq!(terminal["fields"]["exit_signal"], serde_json::Value::Null);
    assert_eq!(terminal["fields"]["active_session_count"], 1);
    // Transport failure and prompt cleanup race legitimately: this is a snapshot at
    // connection termination, not a count of prompts interrupted by the exit.
    assert!(matches!(
        terminal["fields"]["active_prompt_count"].as_u64(),
        Some(0 | 1)
    ));
    assert!(terminal["fields"].get("stderr").is_none());
    assert!(terminal["fields"].get("error").is_none());
}

#[cfg(unix)]
#[test]
fn active_prompt_process_signal_records_numeric_signal() {
    let Some(terminal) = active_prompt_process_termination("signal_on_prompt:15", None, Some(15))
    else {
        return;
    };

    assert_eq!(terminal["fields"]["outcome_kind"], "process_exit");
    assert_eq!(terminal["fields"]["exit_code"], serde_json::Value::Null);
    assert_eq!(terminal["fields"]["exit_signal"], 15);
}

#[test]
fn shutdown_closes_active_sessions() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let Some((runtime, log_path)) = fixture_runtime(&temp, "shutdown-session") else {
        return;
    };

    runtime
        .start_session(start_request("task-shutdown", cwd_string()))
        .expect("start session");
    runtime.shutdown().expect("shutdown runtime");

    assert_eq!(
        read_fixture_methods(&log_path),
        ["initialize", "session/new", "session/close"]
    );
}

#[cfg(unix)]
#[test]
fn an_agent_that_keeps_exiting_before_initialize_is_held_back() {
    let runtime = AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "sh".to_string(),
        args: vec!["-c".to_string(), "exit 7".to_string()],
        env: Vec::new(),
        secret_env: Vec::new(),
    });

    // The exit is recorded after the failed start answers, so the count is reached by retrying.
    let held_back = (0..200).any(|_| {
        runtime
            .start_session(start_request("task-early-exit", cwd_string()))
            .err()
            .is_some_and(|error| error.to_string().contains("keeps exiting during startup"))
    });

    assert!(held_back);
}

#[cfg(unix)]
#[test]
fn start_failure_reports_agent_error_instead_of_closed_start_channel() {
    let runtime = AcpAgentRuntime::new(AcpAgentConfig {
        agent_id: "codex".to_string(),
        command: "sh".to_string(),
        args: vec!["-c".to_string(), "exit 7".to_string()],
        env: Vec::new(),
        secret_env: Vec::new(),
    });

    let error = match runtime.start_session(start_request("task-start-failure", cwd_string())) {
        Ok(session) => panic!(
            "start unexpectedly succeeded after failed agent launch: {}",
            session.session_id
        ),
        Err(error) => error.to_string(),
    };

    assert!(
        !error.contains("channel is empty and sending half is closed"),
        "{error}"
    );
    assert!(error.contains("ACP error"), "{error}");
}
