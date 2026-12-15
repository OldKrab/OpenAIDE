use super::*;

#[test]
fn an_unregistered_method_has_no_handler() {
    assert!(client_notification_handler("client/unknown").is_none());
}

fn rejections(logs: &[Value]) -> Vec<Value> {
    logs.iter()
        .filter(|line| line["event"] == json!("client_notification_rejected"))
        // The capture includes every concurrent gateway in the process.
        .filter(|line| line["fields"]["method"] == "client/unregisteredLogTest")
        .map(|line| line["fields"]["reason_code"].clone())
        .collect()
}

#[test]
fn an_unanswerable_notification_is_logged_and_changes_nothing() {
    let logs = crate::logging::capture_test_logs();
    let mut gateway = super::super::tests::initialized_gateway("client-1", "conn-1");

    let unknown = gateway.handle_client_notification(
        ConnectionId::new("conn-1"),
        "client/unregisteredLogTest".to_string(),
        json!({}),
        AppServerTime(2),
    );
    let uninitialized = gateway.handle_client_notification(
        ConnectionId::new("conn-2"),
        "client/unregisteredLogTest".to_string(),
        json!({}),
        AppServerTime(2),
    );

    assert_eq!(unknown, GatewayOutcome::Noop);
    assert_eq!(uninitialized, GatewayOutcome::Noop);
    assert_eq!(
        rejections(&logs.snapshot()),
        [json!("unknown_method"), json!("not_initialized")]
    );
}

#[test]
fn last_interaction_claims_notifications_even_between_two_web_clients_until_idle_or_detach() {
    use super::super::tests::{init_params, initialized_gateway};
    let mut gateway = initialized_gateway("first", "one");
    gateway.client_hub.initialize(
        ConnectionId::new("two"),
        init_params("second"),
        AppServerTime(1),
    );
    let dispatcher = gateway.dispatcher.clone();
    let first = uuid::Uuid::new_v4().to_string();
    let second = uuid::Uuid::new_v4().to_string();
    let mut report = |connection: &str, id: &str, at| {
        gateway.handle_client_notification(
            ConnectionId::new(connection),
            CLIENT_USER_ACTIVITY.into(),
            json!({"notificationClientId": id}),
            AppServerTime(at),
        );
    };
    report("one", &first, 100);
    assert_eq!(
        dispatcher.notification_client(&"task".into(), "event", AppServerTime(101)),
        Some(first.clone())
    );
    report("two", &second, 102);
    report("one", "invalid", 103);
    assert_eq!(
        dispatcher.notification_client(&"task".into(), "event", AppServerTime(104)),
        Some(second.clone())
    );
    report("two", &second, 10_000);
    assert_eq!(
        dispatcher.notification_client(&"task".into(), "event", AppServerTime(129_999)),
        Some(second)
    );
    assert_eq!(
        dispatcher.notification_client(&"task".into(), "event", AppServerTime(130_000)),
        None
    );
    report("one", &first, 140_000);
    dispatcher.detach(&"first".into(), "client_detached");
    assert_eq!(
        dispatcher.notification_client(&"task".into(), "event", AppServerTime(140_001)),
        None
    );
}
