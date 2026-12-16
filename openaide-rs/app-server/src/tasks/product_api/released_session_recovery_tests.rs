//! A Task whose Native Session was released keeps what the user sees and asks for.
//! The fake Agent forgets a never-prompted session once it is closed, as real Agents do.

use super::*;
use crate::agent::acp::{AcpAgentConfig, AcpAgentRuntime};

const FORGETFUL_AGENT: &str = r#"
import { createInterface } from 'node:readline';
import { appendFileSync } from 'node:fs';
const sessions = new Map();
let created = 0;
const options = (value) => [{
    id: 'model', name: 'Model', category: 'model', type: 'select', currentValue: value,
    options: ['default', 'fast', 'deep'].map((id) => ({ value: id, name: id })),
}];
for await (const line of createInterface({ input: process.stdin })) {
    const request = JSON.parse(line);
    if (request.id === undefined) continue;
    const { method, params } = request;
    appendFileSync(process.argv[2], JSON.stringify({ method, params }) + '\n');
    const response = { jsonrpc: '2.0', id: request.id };
    const session = sessions.get(params?.sessionId);
    switch (method) {
        case 'initialize':
            response.result = {
                protocolVersion: 1, authMethods: [],
                agentCapabilities: { sessionCapabilities: { resume: {}, close: {} } },
            };
            break;
        case 'session/new': {
            const sessionId = `session-${process.pid}-${++created}`;
            sessions.set(sessionId, { model: 'default', prompted: false });
            response.result = { sessionId, configOptions: options('default') };
            break;
        }
        case 'session/resume':
            if (session) response.result = { configOptions: options(session.model) };
            else response.error = { code: -32002, message: 'Resource not found' };
            break;
        case 'session/close':
            if (session && !session.prompted) sessions.delete(params.sessionId);
            response.result = {};
            break;
        case 'session/set_config_option':
            session.model = params.value;
            response.result = { configOptions: options(session.model) };
            break;
        case 'session/prompt':
            session.prompted = true;
            response.result = { stopReason: 'end_turn' };
            break;
        default:
            response.error = { code: -32601, message: 'Method not found' };
    }
    process.stdout.write(JSON.stringify(response) + '\n');
}
"#;

struct ReleasedSession {
    api: TaskProductApi,
    store: Store,
    agent: Arc<AcpAgentRuntime>,
    workspace: String,
    requests: std::path::PathBuf,
    _temp: tempfile::TempDir,
}

impl ReleasedSession {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open(temp.path().join("state")).unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        // A saved Task is what makes the workspace a known Project.
        store
            .write_task(&task_record("task-known", &workspace))
            .unwrap();
        let script = temp.path().join("agent.mjs");
        std::fs::write(&script, FORGETFUL_AGENT).unwrap();
        let requests = temp.path().join("requests.jsonl");
        let agent = Arc::new(
            AcpAgentRuntime::new(AcpAgentConfig {
                agent_id: "codex".into(),
                command: "node".into(),
                args: vec![
                    script.to_string_lossy().into_owned(),
                    requests.to_string_lossy().into_owned(),
                ],
                env: Vec::new(),
                secret_env: Vec::new(),
            })
            .with_process_idle_timeouts(crate::test_sync::NEVER, crate::test_sync::NEVER),
        );
        let api = TaskProductApi::new(
            store.clone(),
            Arc::new(StorageProjectResolver::new(store.clone())),
            AgentRegistry::default_built_ins(),
            agent.clone(),
            TaskUpdateNotifier::disabled(),
        )
        .unwrap();
        Self {
            api,
            store,
            agent,
            workspace,
            requests,
            _temp: temp,
        }
    }

    fn acquire(&self) -> String {
        self.api
            .create_for_test(TaskAcquireParams {
                project_id: project_id_for_workspace(&self.workspace),
                agent_id: "codex".into(),
                workspace_root: None,
            })
            .unwrap()
            .task
            .task_id
            .into_string()
    }

    /// Acquires a Prepared Task and returns it once Send is ready.
    fn prepare(&self) -> String {
        let task_id = self.acquire();
        self.wait_ready(&task_id);
        task_id
    }

    fn wait_ready(&self, task_id: &str) {
        crate::test_sync::wait_until("preparation to finish", || {
            matches!(
                self.store.read_task(task_id).unwrap().preparation,
                TaskPreparationRecord::Ready
            )
        });
    }

    /// Ends the Task's Native Session in the Agent, like an idle release does.
    fn release(&self, task_id: &str) -> String {
        let session_id = self.session_id(task_id);
        self.agent
            .close_session(&crate::agent::AgentSessionKey::new(
                "codex",
                session_id.clone(),
            ))
            .unwrap();
        session_id
    }

    fn session_id(&self, task_id: &str) -> String {
        self.store
            .read_task(task_id)
            .unwrap()
            .agent_session_id
            .unwrap()
    }

    fn select_model(&self, task_id: &str, model: &str) -> Result<TaskSnapshot, ProtocolError> {
        self.api
            .set_config_option_for_test(TaskSetConfigOptionParams {
                task_id: task_id.into(),
                config_id: "model".into(),
                value: protocol_config_id(model),
                client_mutation_id: format!("select-{model}").into(),
            })
    }

    fn model(&self, task_id: &str) -> Option<String> {
        task_config_id(&self.store.read_task(task_id).unwrap(), "model").map(str::to_string)
    }

    fn requests(&self, method: &str) -> Vec<serde_json::Value> {
        std::fs::read_to_string(&self.requests)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|request| request["method"] == method)
            .map(|request| request["params"].clone())
            .collect()
    }

    /// The values the Agent was last told to use in one session.
    fn agent_model(&self, session_id: &str) -> Option<String> {
        self.requests("session/set_config_option")
            .into_iter()
            .filter(|params| params["sessionId"] == session_id)
            .filter_map(|params| params["value"].as_str().map(str::to_string))
            .next_back()
    }
}

/// Recovery reapplies the Agent's remembered options to the replacement session before
/// the user's own change runs, and that must not cancel the change.
#[test]
fn an_option_change_on_a_released_prepared_task_reaches_the_replacement_session() {
    let fixture = ReleasedSession::new();
    fixture
        .store
        .write_agent_config_preferences(&config_catalog("fast"))
        .unwrap();
    let task_id = fixture.prepare();
    assert_eq!(fixture.model(&task_id).as_deref(), Some("fast"));
    let released = fixture.release(&task_id);

    fixture.select_model(&task_id, "deep").unwrap();

    let replacement = fixture.session_id(&task_id);
    assert_ne!(replacement, released);
    assert_eq!(fixture.model(&task_id).as_deref(), Some("deep"));
    assert_eq!(fixture.agent_model(&replacement).as_deref(), Some("deep"));
    fixture.api.shutdown().unwrap();
}

/// Another Task may change what the Agent remembers. The replacement session must run the
/// first message with the options this Task shows.
#[test]
fn a_first_message_on_a_released_task_runs_with_the_displayed_options() {
    let fixture = ReleasedSession::new();
    let task_id = fixture.prepare();
    fixture.select_model(&task_id, "deep").unwrap();
    fixture
        .store
        .write_agent_config_preferences(&config_catalog("fast"))
        .unwrap();
    let released = fixture.release(&task_id);

    fixture
        .api
        .send(TaskSendParams {
            task_id: task_id.clone().into(),
            queue_selection: None,
            message: ComposerMessage {
                text: Some("first message".into()),
                ..Default::default()
            },
        })
        .unwrap();

    crate::test_sync::wait_until("the first message to reach the Agent", || {
        !fixture.requests("session/prompt").is_empty()
    });
    let replacement = fixture.session_id(&task_id);
    assert_ne!(replacement, released);
    assert_eq!(
        fixture.requests("session/prompt")[0]["sessionId"],
        replacement.as_str()
    );
    assert_eq!(fixture.agent_model(&replacement).as_deref(), Some("deep"));
    fixture.api.shutdown().unwrap();
}

#[test]
fn idle_expiry_keeps_the_lease_and_reconciles_its_choices_with_a_fresh_agent() {
    let fixture = ReleasedSession::new();
    let task_id = fixture.prepare();
    fixture.select_model(&task_id, "deep").unwrap();
    let owner = crate::attachment_runtime::AttachmentOwner::test_client_instance_id();
    assert_eq!(
        fixture
            .api
            .suspend_draft(&task_id, &"another".into())
            .unwrap(),
        "inactive"
    );
    let released = fixture.session_id(&task_id);
    assert_eq!(
        fixture.api.suspend_draft(&task_id, &owner).unwrap(),
        "suspended"
    );
    let task = fixture.store.read_task(&task_id).unwrap();
    assert!(matches!(task.preparation, TaskPreparationRecord::Needed));
    assert_eq!(task.lifecycle, test_new_task_lifecycle());
    assert_eq!(fixture.requests("session/close").len(), 1);
    fixture
        .store
        .write_agent_config_preferences(&config_catalog("fast"))
        .unwrap();
    assert_eq!(fixture.acquire(), task_id);
    fixture.wait_ready(&task_id);
    assert_ne!(fixture.session_id(&task_id), released);
    assert_eq!(fixture.model(&task_id).as_deref(), Some("deep"));
    fixture.api.shutdown().unwrap();
}

#[test]
fn preparing_a_released_task_again_keeps_the_displayed_options() {
    let fixture = ReleasedSession::new();
    let task_id = fixture.prepare();
    fixture.select_model(&task_id, "deep").unwrap();
    fixture
        .store
        .write_agent_config_preferences(&config_catalog("fast"))
        .unwrap();
    let released = fixture.release(&task_id);

    assert_eq!(fixture.acquire(), task_id, "the leased Task is reused");

    crate::test_sync::wait_until("a replacement session to be ready", || {
        let task = fixture.store.read_task(&task_id).unwrap();
        task.agent_session_id.as_deref() != Some(&released)
            && matches!(task.preparation, TaskPreparationRecord::Ready)
    });
    assert_eq!(fixture.model(&task_id).as_deref(), Some("deep"));
    assert_eq!(
        fixture
            .agent_model(&fixture.session_id(&task_id))
            .as_deref(),
        Some("deep")
    );
    fixture.api.shutdown().unwrap();
}

/// Releases its session as soon as nothing holds it, as an idle timer may at any moment.
#[derive(Default)]
struct ReleasesUnheldSession {
    holds: Arc<AtomicUsize>,
    prompted: AtomicBool,
}

struct Hold(Arc<AtomicUsize>);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl crate::agent::AgentRuntime for ReleasesUnheldSession {
    fn hold_session(
        &self,
        _session: &crate::agent::AgentSessionKey,
    ) -> Option<crate::agent::AgentSessionHold> {
        self.holds.fetch_add(1, Ordering::SeqCst);
        Some(Box::new(Hold(self.holds.clone())))
    }

    fn start_session(
        &self,
        request: crate::agent::AgentSessionStart,
    ) -> Result<crate::agent::AgentSession, RuntimeError> {
        Ok(crate::agent::AgentSession::new(
            request.agent_id,
            "started".to_string(),
        ))
    }

    fn resume_session(
        &self,
        request: crate::agent::AgentSessionResume,
    ) -> Result<crate::agent::AgentSession, RuntimeError> {
        Ok(crate::agent::AgentSession::new(
            request.agent_id,
            request.session_id,
        ))
    }

    fn prompt(
        &self,
        _prompt: crate::agent::AgentPrompt,
        _sink: Arc<dyn crate::agent::AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        if self.holds.load(Ordering::SeqCst) == 0 {
            return Err(RuntimeError::NotReady(
                "Native Session attachment stopped".to_string(),
            ));
        }
        self.prompted.store(true, Ordering::SeqCst);
        Ok(crate::agent::AgentPromptOutcome::EndTurn)
    }
}

#[test]
fn a_message_holds_its_session_until_the_agent_has_it() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("state")).unwrap();
    let mut task = task_record("task-held", &temp.path().to_string_lossy());
    task.agent_session_id = Some("session-held".into());
    store.write_task(&task).unwrap();
    let agent = Arc::new(ReleasesUnheldSession::default());
    let api = TaskProductApi::new(
        store.clone(),
        Arc::new(StorageProjectResolver::new(store.clone())),
        AgentRegistry::default_built_ins(),
        agent.clone(),
        TaskUpdateNotifier::disabled(),
    )
    .unwrap();

    api.send(TaskSendParams {
        task_id: "task-held".into(),
        queue_selection: None,
        message: ComposerMessage {
            text: Some("message".into()),
            ..Default::default()
        },
    })
    .unwrap();

    crate::test_sync::wait_until("the turn to settle", || {
        store
            .read_task("task-held")
            .unwrap()
            .active_turn_id
            .is_none()
    });
    assert!(agent.prompted.load(Ordering::SeqCst));
    crate::test_sync::wait_until("the hold to end with the turn", || {
        agent.holds.load(Ordering::SeqCst) == 0
    });
    api.shutdown().unwrap();
}
