//! When an idle Native Session may be released, and what a caller meets while it ends.

use super::*;
use crate::agent::AgentProcessRun;
use crate::agent::{
    AgentPromptOutcome, AgentSessionResume, AgentSessionSetConfigOptionRequest, TurnCancellation,
};
use crate::test_sync::{outlast, wait_until, EXPIRES, NEVER};

use std::time::Instant;

const SESSION: &str = "session-1";

struct Fixture {
    runtime: Arc<AcpAgentRuntime>,
    directory: tempfile::TempDir,
}

impl Fixture {
    /// The session never expires until a test calls `expire`.
    fn new(mode: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let script = directory.path().join("agent.py");
        fs::write(&script, AGENT).unwrap();
        let runtime = AcpAgentRuntime::new(AcpAgentConfig {
            agent_id: "codex".into(),
            command: "python3".into(),
            args: vec![script.to_string_lossy().into_owned(), mode.into()],
            env: Vec::new(),
            secret_env: Vec::new(),
        })
        .with_session_idle_timeout(NEVER)
        .with_session_idle_close_timeout(NEVER)
        .with_process_idle_timeouts(NEVER, NEVER);
        Self {
            runtime: Arc::new(runtime),
            directory,
        }
    }

    fn resume(&self) -> Result<AgentSession, RuntimeError> {
        self.runtime.resume_session(AgentSessionResume {
            agent_id: "codex".into(),
            task_id: "task-release".into(),
            session_id: SESSION.into(),
            cwd: "/tmp".into(),
            model_id: None,
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
    }

    fn start(&self) -> AgentSession {
        let session = self
            .runtime
            .start_session(AgentSessionStart {
                agent_id: "codex".into(),
                task_id: "task-release".into(),
                cwd: "/tmp".into(),
                model_id: None,
                context: Vec::new(),
                cancellation: TurnCancellation::new(),
                secret_resolver: None,
            })
            .unwrap();
        assert_eq!(session.session_id, SESSION);
        session
    }

    fn prompt(&self) -> Result<AgentPromptOutcome, RuntimeError> {
        self.runtime.prompt(
            AgentPrompt {
                agent_id: "codex".into(),
                task_id: "task-release".into(),
                session_id: SESSION.into(),
                text: "message".into(),
                attachments: Vec::new(),
                cancellation: TurnCancellation::new(),
            },
            Arc::new(CapturingEventSink::default()),
        )
    }

    fn expire(&self) {
        self.runtime.set_session_idle_timeout(EXPIRES);
    }

    fn stop_expiring(&self) {
        self.runtime.set_session_idle_timeout(NEVER);
    }

    /// Lets the fixture pass the point it waits at.
    fn open_gate(&self) {
        fs::write(self.directory.path().join("gate"), "open").unwrap();
    }

    fn requests(&self) -> Vec<String> {
        fs::read_to_string(self.directory.path().join("requests"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn count(&self, method: &str) -> usize {
        self.requests()
            .iter()
            .filter(|seen| *seen == method)
            .count()
    }

    /// Earlier work would have ended the period already, so the release would be immediate.
    fn released_a_full_period_after(&self, worked_at: Instant) {
        self.expire();
        self.wait_for_release();
        // timing: contract — a lower bound on a real timer, so load can only lengthen it.
        assert!(worked_at.elapsed() >= EXPIRES);
    }

    fn wait_for_release(&self) {
        wait_until("the session to be released", || {
            self.count("session/close") == 1
        });
    }
}

/// The Agent may take a while to answer `session/close`. A Send arriving meanwhile must
/// reopen the session instead of being handed to the one that is ending.
#[test]
fn a_send_during_a_release_reopens_the_session() {
    let fixture = Fixture::new("hold_close");
    fixture.resume().unwrap();
    fixture.expire();
    fixture.wait_for_release();
    fixture.stop_expiring();

    thread::scope(|scope| {
        let resumed = scope.spawn(|| fixture.resume());
        // Gives a resume that does not wait the chance to answer with the ending session.
        crate::test_sync::observe_absence();
        fixture.open_gate();
        resumed.join().unwrap().unwrap();
    });

    assert_eq!(fixture.prompt().unwrap(), AgentPromptOutcome::EndTurn);
    assert_eq!(
        fixture.requests(),
        [
            "initialize",
            "session/resume",
            "session/close",
            "session/resume",
            "session/prompt"
        ]
    );
}

#[test]
fn a_held_session_is_released_only_after_the_hold_ends() {
    let fixture = Fixture::new("plain");
    let session = fixture.resume().unwrap();
    let hold = fixture.runtime.hold_session(&session.key());
    assert!(hold.is_some());
    fixture.expire();

    outlast(EXPIRES);
    assert_eq!(fixture.count("session/close"), 0);

    drop(hold);
    fixture.wait_for_release();
}

#[test]
fn an_unanswered_option_change_keeps_the_session() {
    let fixture = Fixture::new("hold_config");
    let session = fixture.resume().unwrap();
    thread::scope(|scope| {
        let changed = scope.spawn(|| {
            fixture
                .runtime
                .set_session_config_option(AgentSessionSetConfigOptionRequest {
                    agent_id: "codex".into(),
                    session_id: session.session_id.clone(),
                    config_id: "model".into(),
                    value: ConfigOptionCurrentValue::id("deep"),
                    diagnostic_operation_id: None,
                })
        });
        wait_until("the option change to reach the Agent", || {
            fixture.count("session/set_config_option") == 1
        });
        fixture.expire();
        outlast(EXPIRES);
        fixture.stop_expiring();
        fixture.open_gate();
        changed.join().unwrap().unwrap();
    });
    assert_eq!(fixture.count("session/close"), 0);
}

/// A command that outlives its turn is still the session's work: closing would kill it.
#[test]
fn a_running_background_command_keeps_the_session() {
    let fixture = Fixture::new("background");
    let session = fixture.resume().unwrap();
    let sink = Arc::new(CapturingSessionSink::default());
    fixture
        .runtime
        .attach_session_event_sink(&session.key(), sink.clone())
        .unwrap();
    // The Agent sends this title after the command's start.
    wait_until("the command's start to arrive", || {
        !sink.metadata_updates().is_empty()
    });
    fixture.expire();
    outlast(EXPIRES);
    assert_eq!(fixture.count("session/close"), 0);

    fixture.open_gate();
    fixture.wait_for_release();
}

/// A command can run silently for longer than the process would be retained.
#[test]
fn a_running_background_command_keeps_the_process() {
    let fixture = Fixture::new("background");
    let session = fixture.resume().unwrap();
    let sink = Arc::new(CapturingSessionSink::default());
    fixture
        .runtime
        .attach_session_event_sink(&session.key(), sink.clone())
        .unwrap();
    // The Agent sends this title after the command's start.
    wait_until("the command's start to arrive", || {
        !sink.metadata_updates().is_empty()
    });
    fixture.runtime.set_process_idle_timeouts(NEVER, EXPIRES);
    outlast(EXPIRES);
    assert_ne!(
        fixture.runtime.process_run("codex"),
        AgentProcessRun::Stopped
    );

    fixture.open_gate();
    wait_until("the process to retire", || {
        fixture.runtime.process_run("codex") == AgentProcessRun::Stopped
    });
}

#[test]
fn a_prompt_restarts_the_time_to_release() {
    let fixture = Fixture::new("plain");
    fixture.resume().unwrap();
    outlast(EXPIRES);

    let worked_at = Instant::now();
    fixture.prompt().unwrap();

    fixture.released_a_full_period_after(worked_at);
}

#[test]
fn an_answered_option_change_restarts_the_time_to_release() {
    let fixture = Fixture::new("hold_config");
    let session = fixture.resume().unwrap();
    let mut worked_at = Instant::now();
    thread::scope(|scope| {
        let changed = scope.spawn(|| {
            fixture
                .runtime
                .set_session_config_option(AgentSessionSetConfigOptionRequest {
                    agent_id: "codex".into(),
                    session_id: session.session_id.clone(),
                    config_id: "model".into(),
                    value: ConfigOptionCurrentValue::id("deep"),
                    diagnostic_operation_id: None,
                })
        });
        wait_until("the option change to reach the Agent", || {
            fixture.count("session/set_config_option") == 1
        });
        outlast(EXPIRES);
        worked_at = Instant::now();
        fixture.open_gate();
        changed.join().unwrap().unwrap();
    });

    fixture.released_a_full_period_after(worked_at);
}

/// An Agent may work without a prompt, so what it reports counts as work too.
#[test]
fn an_agent_update_restarts_the_time_to_release() {
    let fixture = Fixture::new("background");
    let session = fixture.resume().unwrap();
    let sink = Arc::new(CapturingSessionSink::default());
    fixture
        .runtime
        .attach_session_event_sink(&session.key(), sink.clone())
        .unwrap();
    outlast(EXPIRES);

    let worked_at = Instant::now();
    fixture.open_gate();
    wait_until("the command's end to arrive", || {
        sink.metadata_updates().len() == 2
    });

    fixture.released_a_full_period_after(worked_at);
}

/// Looking at a Chat reattaches its view and reuses the open session. Neither is work, so
/// a visible Chat is released on time however often someone returns to it.
#[test]
fn viewing_a_chat_does_not_postpone_its_release() {
    let fixture = Fixture::new("plain");
    let session = fixture.resume().unwrap();
    let sink: Arc<dyn AgentSessionEventSink> = Arc::new(CapturingSessionSink::default());
    fixture.expire();
    wait_until(
        "the session to be released while it is being viewed",
        || {
            let _ = fixture
                .runtime
                .attach_session_event_sink(&session.key(), sink.clone());
            let _ = fixture.resume();
            fixture.count("session/close") > 0
        },
    );
}

/// It holds nothing yet, so a session prepared for a new Task is released like any other.
#[test]
fn a_session_that_was_never_prompted_is_released() {
    let fixture = Fixture::new("plain");
    let session = fixture.start();
    fixture
        .runtime
        .attach_session_event_sink(&session.key(), Arc::new(CapturingSessionSink::default()))
        .unwrap();
    fixture.expire();
    fixture.wait_for_release();
}

/// Nothing proves that the Agent kept what the user typed, so the only copy of the
/// conversation it has is the open session.
#[test]
fn a_session_whose_first_prompt_failed_is_kept() {
    let fixture = Fixture::new("failing_prompt");
    fixture.start();
    fixture.prompt().unwrap_err();
    fixture.expire();
    outlast(EXPIRES);
    assert_eq!(fixture.count("session/close"), 0);

    fixture.open_gate();
    fixture.prompt().unwrap();
    fixture.wait_for_release();
}

/// A failed later prompt leaves the earlier conversation as durable as it was.
#[test]
fn a_failed_later_prompt_does_not_keep_the_session() {
    let fixture = Fixture::new("failing_prompt");
    fixture.resume().unwrap();
    fixture.prompt().unwrap_err();
    fixture.expire();
    fixture.wait_for_release();
}

/// Answers the Agent's question once the test lets it.
#[derive(Default)]
struct AskedSink {
    asked: AtomicBool,
    answered: AtomicBool,
}

impl AgentSessionEventSink for AskedSink {
    fn session_update(&self, _event: AgentEvent) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn config_options_changed(&self, _catalog: ConfigOptionsCatalog) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn commands_changed(&self, _catalog: AgentCommandsCatalog) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn metadata_changed(&self, _update: AgentSessionMetadataUpdate) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn request_question(
        &self,
        _form: openaide_app_server_protocol::server_requests::QuestionRequestParams,
        _cancellation: TurnCancellation,
    ) -> Result<openaide_app_server_protocol::server_requests::QuestionRequestResponse, RuntimeError>
    {
        self.asked.store(true, Ordering::SeqCst);
        crate::test_sync::hold_while(|| !self.answered.load(Ordering::SeqCst));
        Ok(openaide_app_server_protocol::server_requests::QuestionRequestResponse::Cancel)
    }
}

#[test]
fn an_unanswered_question_keeps_the_session() {
    let fixture = Fixture::new("question");
    let session = fixture.resume().unwrap();
    let sink = Arc::new(AskedSink::default());
    fixture
        .runtime
        .attach_session_event_sink(&session.key(), sink.clone())
        .unwrap();
    // The Agent asks outside a turn, once this prompt has ended.
    fixture.prompt().unwrap();
    wait_until("the question to be asked", || {
        sink.asked.load(Ordering::SeqCst)
    });
    fixture.expire();
    outlast(EXPIRES);
    assert_eq!(fixture.count("session/close"), 0);

    sink.answered.store(true, Ordering::SeqCst);
    fixture.wait_for_release();
}

const AGENT: &str = r#"
import json, os, sys, threading, time
mode = sys.argv[1]
here = os.path.dirname(os.path.abspath(__file__))
def emit(value): print(json.dumps(value), flush=True)
def update(session, body):
    emit({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": body}})
def wait_for_gate():
    while not os.path.exists(os.path.join(here, "gate")):
        time.sleep(0.005)  # timing: poll
for line in sys.stdin:
    request = json.loads(line)
    method, params = request.get("method"), request.get("params") or {}
    if method is None or "id" not in request: continue
    with open(os.path.join(here, "requests"), "a") as log: log.write(method + "\n")
    result = {}
    if method == "initialize":
        result = {"protocolVersion": 1, "authMethods": [],
                  "agentCapabilities": {"sessionCapabilities": {"resume": {}, "close": {}, "delete": {}}}}
    elif method == "session/close" and mode == "hold_close":
        wait_for_gate()
    elif method == "session/set_config_option":
        if mode == "hold_config": wait_for_gate()
        result = {"configOptions": []}
    elif method == "session/new":
        result = {"sessionId": "session-1"}
    elif method == "session/prompt":
        if mode == "failing_prompt" and not os.path.exists(os.path.join(here, "gate")):
            emit({"jsonrpc": "2.0", "id": request["id"], "error": {"code": -32603, "message": "failed"}})
            continue
        result = {"stopReason": "end_turn"}
    emit({"jsonrpc": "2.0", "id": request["id"], "result": result})
    if method == "session/resume" and mode == "background":
        update(params["sessionId"], {"sessionUpdate": "async_task_spawned", "asyncTaskId": "command-1", "name": "server"})
        session = params["sessionId"]
        def finish():
            wait_for_gate()
            update(session, {"sessionUpdate": "async_task_state_update", "asyncTaskId": "command-1", "state": "completed"})
            update(session, {"sessionUpdate": "session_info_update", "title": "finished"})
        update(session, {"sessionUpdate": "session_info_update", "title": "started"})
        threading.Thread(target=finish, daemon=True).start()
    if method == "session/prompt" and mode == "question":
        emit({"jsonrpc": "2.0", "id": "question-1", "method": "elicitation/create", "params": {
            "sessionId": params["sessionId"], "mode": "form", "message": "Continue?",
            "requestedSchema": {"type": "object", "properties": {"answer": {"type": "string"}}}}})
"#;
