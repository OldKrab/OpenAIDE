//! Run against an isolated provider and a signed, unpublished integration in release CI.
use super::*;
use crate::agent::{AgentPromptOutcome, TurnCancellation};

#[test]
#[ignore = "requires an isolated local provider and a signed integration"]
fn qualify_agent_release() {
    let agent = env::var("OPENAIDE_TEST_AGENT").unwrap();
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().to_string_lossy().to_string();
    let statuses = AgentStatusCache::default();
    let create = || {
        AcpAgentRuntime::new_with_managed_runtimes(
            AgentRegistryHandle::new(AgentRegistry::default_built_ins()),
            HostBridge::disabled(),
            root.path().to_path_buf(),
            statuses.clone(),
        )
    };
    let runtime = create();
    let session = runtime
        .start_session(AgentSessionStart {
            agent_id: agent.clone(),
            task_id: "test".into(),
            cwd: cwd.clone(),
            model_id: None,
            context: vec![],
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
        .expect("start integration session");
    let status = statuses.integration(&agent).unwrap();
    assert!(!status.failed);
    assert_eq!(
        status.runtime_version,
        env::var("OPENAIDE_TEST_VERSION").unwrap()
    );
    let catalog = session.config_catalog.unwrap();
    let model = catalog
        .options
        .iter()
        .find(|o| matches!(o.category, Some(ConfigOptionCategory::Model)))
        .expect("model picker");
    let value = model
        .values
        .iter()
        .find(|v| v.id.contains(&env::var("OPENAIDE_TEST_MODEL").unwrap()))
        .expect("test model");
    let selected = runtime
        .set_session_config_option(AgentSessionSetConfigOptionRequest {
            agent_id: agent.clone(),
            session_id: session.session_id.clone(),
            config_id: model.id.clone(),
            value: ConfigOptionCurrentValue::id(&value.id),
            diagnostic_operation_id: None,
        })
        .unwrap();
    assert!(selected
        .options
        .iter()
        .any(|o| o.id == model.id && o.current_value.as_id() == Some(value.id.as_str())));
    let sink = Arc::new(CapturingEventSink::default());
    let result = runtime
        .prompt(
            AgentPrompt {
                agent_id: agent.clone(),
                task_id: "test".into(),
                session_id: session.session_id.clone(),
                text: "Check the integration fixture.".into(),
                attachments: vec![],
                cancellation: TurnCancellation::new(),
            },
            sink.clone(),
        )
        .unwrap();
    assert!(matches!(
        result,
        AgentPromptOutcome::EndTurn | AgentPromptOutcome::Cancelled
    ));
    assert!(
        !sink.permissions.lock().unwrap().is_empty(),
        "permission request was not delivered"
    );
    drop(runtime);
    let restored = create()
        .load_session(AgentSessionLoad {
            agent_id: agent,
            task_id: "test".into(),
            cwd,
            session_id: session.session_id.clone(),
            model_id: None,
            cancellation: TurnCancellation::new(),
            secret_resolver: None,
        })
        .unwrap();
    assert_eq!(restored.session.session_id, session.session_id);
    assert!(!restored.replayed_messages.is_empty());
}
