//! Nobody watches an Agent's history while its process is stopped. Opening a Task must
//! notice what changed meanwhile before it resumes the session.

use super::*;
use crate::agent::acp::{AcpAgentConfig, AcpAgentRuntime};

/// Reports one session, as `history.json` describes it, without keeping any state.
const HISTORY_AGENT: &str = r#"
import { createInterface } from 'node:readline';
import { appendFileSync, readFileSync } from 'node:fs';
for await (const line of createInterface({ input: process.stdin })) {
    const request = JSON.parse(line);
    if (request.id === undefined) continue;
    const { method, params } = request;
    appendFileSync(process.argv[2], JSON.stringify({ method, params }) + '\n');
    const history = JSON.parse(readFileSync(process.argv[3], 'utf8'));
    const response = { jsonrpc: '2.0', id: request.id };
    const failed = { code: -32603, message: 'Internal error' };
    switch (method) {
        case 'initialize':
            response.result = {
                protocolVersion: 1, authMethods: [],
                agentCapabilities: {
                    loadSession: history.load !== 'unsupported',
                    sessionCapabilities: { resume: {}, close: {}, list: {} },
                },
            };
            break;
        case 'session/list':
            if (history.listing === 'fails') response.error = failed;
            else if (history.listing === 'unsupported')
                response.error = { code: -32601, message: 'Method not found' };
            else response.result = { sessions: [
                { sessionId: 'native-1', cwd: params.cwd, updatedAt: history.updatedAt },
            ] };
            break;
        case 'session/load':
            if (history.load === 'fails') { response.error = failed; break; }
            process.stdout.write(JSON.stringify({
                jsonrpc: '2.0', method: 'session/update',
                params: { sessionId: 'native-1', update: {
                    sessionUpdate: 'agent_message_chunk', messageId: 'elsewhere',
                    content: { type: 'text', text: 'Written elsewhere.' },
                } },
            }) + '\n');
            response.result = {};
            break;
        default:
            response.result = {};
    }
    process.stdout.write(JSON.stringify(response) + '\n');
}
"#;

const TASK: &str = "task-existing";
const LAST_OWN_OPERATION: &str = "2026-01-01T00:00:00.000Z";
const CHANGED_ELSEWHERE: &str = "2026-01-03T00:00:00.000Z";

struct StoppedAgent {
    api: TaskProductApi,
    store: Store,
    agent: Arc<AcpAgentRuntime>,
    requests: std::path::PathBuf,
    history: std::path::PathBuf,
    workspace: String,
    _temp: tempfile::TempDir,
}

impl StoppedAgent {
    /// One Task whose Agent has no process yet and lists its session as given.
    fn listing(listing: &str, updated_at: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open(temp.path().join("state")).unwrap();
        let mut task = task_record(TASK, &temp.path().to_string_lossy());
        task.agent_session_id = Some("native-1".into());
        task.native_session_own_activity_at = Some(LAST_OWN_OPERATION.into());
        store.write_task(&task).unwrap();
        let script = temp.path().join("agent.mjs");
        std::fs::write(&script, HISTORY_AGENT).unwrap();
        let requests = temp.path().join("requests.jsonl");
        let history = temp.path().join("history.json");
        let agent = Arc::new(
            AcpAgentRuntime::new(AcpAgentConfig {
                agent_id: "codex".into(),
                command: "node".into(),
                args: [&script, &requests, &history]
                    .map(|path| path.to_string_lossy().into_owned())
                    .to_vec(),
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
        let fixture = Self {
            api,
            store,
            agent,
            requests,
            history,
            workspace: temp.path().to_string_lossy().into_owned(),
            _temp: temp,
        };
        fixture.set_history(listing, "works", updated_at);
        fixture
    }

    fn set_history(&self, listing: &str, load: &str, updated_at: &str) {
        std::fs::write(
            &self.history,
            serde_json::json!({ "listing": listing, "load": load, "updatedAt": updated_at })
                .to_string(),
        )
        .unwrap();
    }

    /// Opens the Task and returns the requests of its recovery.
    fn open(&self) -> Vec<String> {
        let before = self.requests().len();
        self.api
            .open_for_test(TaskOpenParams {
                task_id: TASK.into(),
            })
            .unwrap();
        crate::test_sync::wait_until("the session to be restored", || {
            self.requests()[before..]
                .iter()
                .any(|request| request == "resume" || request == "load")
        });
        self.requests()[before..].to_vec()
    }

    /// Every session request the Agent received, in order.
    fn requests(&self) -> Vec<String> {
        std::fs::read_to_string(&self.requests)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter_map(|request| {
                request["method"]
                    .as_str()?
                    .strip_prefix("session/")
                    .map(str::to_string)
            })
            .collect()
    }

    fn chat(&self) -> String {
        self.store
            .read_messages(TASK)
            .unwrap()
            .iter()
            .filter_map(|message| match &message.chat.message {
                NormalizedMessage::AgentMessage { parts, .. } => Some(parts),
                _ => None,
            })
            .flatten()
            .map(|part| match part {
                AgentMessagePart::Text { text } => text.as_str(),
                _ => "",
            })
            .collect()
    }
}

#[test]
fn opening_after_the_agent_was_stopped_shows_what_was_written_elsewhere() {
    let fixture = StoppedAgent::listing("works", CHANGED_ELSEWHERE);

    assert_eq!(fixture.open(), ["list", "load"]);

    crate::test_sync::wait_until("the replayed Chat", || {
        fixture.chat() == "Written elsewhere."
    });
    fixture.api.shutdown().unwrap();
}

/// Nothing says whether the stored Chat is current, so only a replay is safe.
#[test]
fn opening_replays_the_history_when_it_cannot_be_listed() {
    for listing in ["fails", "unsupported"] {
        let fixture = StoppedAgent::listing(listing, CHANGED_ELSEWHERE);

        assert_eq!(fixture.open(), ["list", "load"]);

        crate::test_sync::wait_until("the replayed Chat", || {
            fixture.chat() == "Written elsewhere."
        });
        fixture.api.shutdown().unwrap();
    }
}

/// The user did not ask for this replay, so its failure must not write into their Chat
/// each time they open the Task, for example while the Agent is signed out.
#[test]
fn a_replay_that_fails_on_open_leaves_the_chat_alone() {
    let fixture = StoppedAgent::listing("fails", CHANGED_ELSEWHERE);
    fixture.set_history("fails", "fails", CHANGED_ELSEWHERE);

    assert_eq!(fixture.open(), ["list", "load"]);

    crate::test_sync::wait_until("the failed recovery to settle", || {
        !fixture
            .store
            .read_task(TASK)
            .unwrap()
            .native_session_data_freshness
            .is_recovering()
    });
    fixture.api.shutdown().unwrap();
    assert!(fixture.store.read_messages(TASK).unwrap().is_empty());
}

/// An Agent that can neither list nor load still has sessions to continue.
#[test]
fn opening_resumes_when_the_agent_can_only_resume() {
    let fixture = StoppedAgent::listing("unsupported", CHANGED_ELSEWHERE);
    fixture.set_history("unsupported", "unsupported", CHANGED_ELSEWHERE);

    assert_eq!(fixture.open(), ["list", "resume"]);

    crate::test_sync::wait_until("a session that is no longer synchronizing", || {
        fixture.api.native_sessions.is_live(TASK)
            && matches!(
                fixture.api.history_sync.history_sync_snapshot(TASK),
                TaskHistorySyncSnapshot::Idle { .. }
            )
    });
    fixture.api.shutdown().unwrap();
}

/// While one process runs, the periodic listing notices changes, so opening does not wait.
#[test]
fn opening_lists_again_only_after_the_agent_process_ended() {
    let fixture = StoppedAgent::listing("works", LAST_OWN_OPERATION);
    let project_id = project_id_for_workspace(&fixture.workspace);
    // Fails for the other built-in Agents, which this runtime does not have.
    let _ = fixture
        .api
        .refresh_native_session_project_trees(Some(project_id.as_str()), None);
    assert_eq!(fixture.open(), ["resume"]);
    crate::test_sync::wait_until("the restored session", || {
        fixture.api.native_sessions.is_live(TASK)
    });

    fixture.agent.shutdown_agent("codex").unwrap();
    crate::test_sync::wait_until("the session to end with its process", || {
        !fixture.api.native_sessions.is_live(TASK)
    });

    assert_eq!(fixture.open(), ["list", "resume"]);
    fixture.api.shutdown().unwrap();
}
