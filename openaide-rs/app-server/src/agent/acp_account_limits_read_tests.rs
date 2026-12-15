use super::*;

#[test]
fn only_claude_retries_an_unknown_account_limits_method_with_the_legacy_name() {
    use agent_client_protocol::{Agent, Client};

    #[derive(
        Clone, Debug, serde::Serialize, serde::Deserialize, agent_client_protocol::JsonRpcRequest,
    )]
    #[request(method = "_claude/accountLimits/read", response = serde_json::Value)]
    struct LegacyRead {}

    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let agent = Agent.v1().on_receive_request(
            async move |_: LegacyRead, responder, _| {
                responder.respond(json!({"accountLimits": {"windows": [
                    {"type": "five_hour", "utilization": 42}
                ]}}))
            },
            agent_client_protocol::on_receive_request!(),
        );
        Client
            .v1()
            .connect_with(agent, async |connection| {
                assert!(matches!(
                    read_account_limits_on_shared_process(&connection, "codex").await,
                    Err(RuntimeError::MethodNotFound(_))
                ));
                let reading = read_account_limits_on_shared_process(&connection, "claude-code")
                    .await
                    .expect("legacy read");
                let Some(AgentAccountLimitsChange::Usage { windows, .. }) = reading else {
                    panic!("expected a Claude reading");
                };
                assert_eq!(windows[0].used_percent, 42);
                Ok(())
            })
            .await
            .unwrap();
    });
}
