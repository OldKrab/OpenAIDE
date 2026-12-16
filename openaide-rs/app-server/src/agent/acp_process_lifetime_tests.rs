// timing-file: mocked — every test runs on tokio's paused clock.
use std::time::Duration;

use agent_client_protocol::RawJsonRpcMessage;
use serde_json::json;

use super::{AcpProcessLifetime, ProcessIdleTimeouts};

const SHORT: Duration = Duration::from_secs(10);
const LONG: Duration = Duration::from_secs(100);

fn lifetime() -> AcpProcessLifetime {
    AcpProcessLifetime::new(ProcessIdleTimeouts {
        short: SHORT,
        long: LONG,
    })
}

fn message(value: serde_json::Value) -> RawJsonRpcMessage {
    serde_json::from_value(value).expect("JSON-RPC message")
}

fn request(id: u64, method: &str) -> RawJsonRpcMessage {
    message(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": {} }))
}

fn response(id: u64) -> RawJsonRpcMessage {
    message(json!({ "jsonrpc": "2.0", "id": id, "result": {} }))
}

fn notification(method: &str) -> RawJsonRpcMessage {
    message(json!({ "jsonrpc": "2.0", "method": method, "params": {} }))
}

/// Time is paused, so the elapsed virtual time is exactly the deadline that fired.
async fn expires_after(lifetime: &AcpProcessLifetime) -> Duration {
    let started = tokio::time::Instant::now();
    lifetime.expired(|| false).await;
    started.elapsed()
}

#[test]
fn timeout_retirement_is_exclusive_with_other_admitted_work() {
    let lifetime = lifetime();
    lifetime.mark_initialized();
    let _timed_out = lifetime.acquire().unwrap();
    let other = lifetime.acquire().unwrap();
    assert_eq!(
        lifetime.claim_timeout_stop(SHORT),
        Err("concurrent_operation")
    );
    assert!(!lifetime.is_stopping());
    drop(other);
    lifetime.claim_timeout_stop(SHORT).unwrap();
    assert!(lifetime.acquire().is_none());
}

#[test]
fn listing_alone_keeps_a_process_one_minute_and_session_work_thirty() {
    let timeouts = ProcessIdleTimeouts::default();
    assert_eq!(timeouts.short, Duration::from_secs(60));
    assert_eq!(timeouts.long, Duration::from_secs(30 * 60));
}

#[tokio::test(start_paused = true)]
async fn untouched_process_expires_after_short_retention() {
    let lifetime = lifetime();
    assert_eq!(expires_after(&lifetime).await, SHORT);
    assert!(lifetime.is_stopping());
    assert!(lifetime.acquire().is_none());
}

#[tokio::test(start_paused = true)]
async fn requests_outside_session_work_keep_short_retention() {
    for method in [
        "initialize",
        "session/list",
        "session/close",
        "_claude/accountLimits/read",
    ] {
        let lifetime = lifetime();
        lifetime.observe(&request(1, method), true);
        lifetime.observe(&response(1), false);
        assert_eq!(expires_after(&lifetime).await, SHORT, "{method}");
    }
}

#[tokio::test(start_paused = true)]
async fn session_work_promotes_to_long_retention() {
    for method in [
        "session/new",
        "session/prompt",
        "session/fork",
        "session/set_config_option",
        "session/set_mode",
        "session/set_model",
        "session/delete",
        "session/resume",
        "session/load",
        "_session/steering",
        "_session/async_task/stop",
    ] {
        let lifetime = lifetime();
        lifetime.observe(&request(1, method), true);
        assert_eq!(expires_after(&lifetime).await, LONG, "{method}");
    }
}

#[tokio::test(start_paused = true)]
async fn session_work_is_measured_from_its_answer() {
    let lifetime = lifetime();
    let operation = lifetime.acquire().expect("live process admits work");
    lifetime.observe(&request(1, "session/prompt"), true);
    tokio::time::advance(LONG * 2).await;
    lifetime.observe(&response(1), false);
    drop(operation);
    assert_eq!(expires_after(&lifetime).await, LONG);
}

#[tokio::test(start_paused = true)]
async fn the_agents_own_session_activity_is_session_work() {
    for method in ["session/update", "_session/state_changed"] {
        let lifetime = lifetime();
        lifetime.observe(&request(1, "session/new"), true);
        tokio::time::advance(LONG / 2).await;
        lifetime.observe(&notification(method), false);
        assert_eq!(expires_after(&lifetime).await, LONG, "{method}");
    }
}

#[tokio::test(start_paused = true)]
async fn answering_an_agent_request_is_session_work() {
    let lifetime = lifetime();
    lifetime.observe(&request(1, "session/request_permission"), false);
    tokio::time::advance(LONG * 2).await;
    lifetime.observe(&response(1), true);
    assert_eq!(expires_after(&lifetime).await, LONG);
}

#[tokio::test(start_paused = true)]
async fn listing_does_not_renew_a_process_that_did_no_session_work() {
    let lifetime = lifetime();
    tokio::time::advance(SHORT / 2).await;
    lifetime.observe(&request(1, "session/list"), true);
    lifetime.observe(&response(1), false);
    assert_eq!(expires_after(&lifetime).await, SHORT / 2);
}

#[tokio::test(start_paused = true)]
async fn agent_notifications_outside_sessions_renew_nothing() {
    let lifetime = lifetime();
    tokio::time::advance(SHORT / 2).await;
    lifetime.observe(&notification("_auth/status_update"), false);
    assert_eq!(expires_after(&lifetime).await, SHORT / 2);
}

/// Listing at any cadence never postpones the end of a process whose sessions are idle.
#[tokio::test(start_paused = true)]
async fn listing_does_not_renew_a_process_after_session_work() {
    let lifetime = lifetime();
    lifetime.observe(&request(1, "session/new"), true);
    lifetime.observe(&response(1), false);
    for id in 2..5 {
        tokio::time::advance(SHORT * 2).await;
        lifetime.observe(&request(id, "session/list"), true);
        lifetime.observe(&response(id), false);
    }
    assert_eq!(expires_after(&lifetime).await, LONG - SHORT * 6);
}

#[tokio::test(start_paused = true)]
async fn retention_reports_what_kept_the_process() {
    let lifetime = lifetime();
    lifetime.observe(&request(1, "session/prompt"), true);
    lifetime.observe(&response(1), false);
    tokio::time::advance(SHORT).await;
    lifetime.observe(&request(2, "session/list"), true);
    lifetime.observe(&notification("_auth/status_update"), false);

    let report = lifetime.retention_report();

    assert_eq!(report["last_session_work"], "session/prompt");
    assert_eq!(report["last_session_work_age_ms"], 10_000);
    assert_eq!(report["session_work_count"], 2);
    assert_eq!(report["other_client_message_count"], 1);
    assert_eq!(report["other_agent_message_count"], 1);
}

#[tokio::test(start_paused = true)]
async fn admitted_operation_suspends_expiration_until_released() {
    let lifetime = lifetime();
    let operation = lifetime.acquire().expect("live process admits work");
    let expiry = tokio::spawn({
        let lifetime = lifetime.clone();
        async move { lifetime.expired(|| false).await }
    });
    tokio::time::advance(LONG * 10).await;
    assert!(!expiry.is_finished());
    assert!(!lifetime.is_stopping());

    drop(operation);
    assert_eq!(expiry.await.unwrap(), SHORT);
}

#[tokio::test(start_paused = true)]
async fn background_work_postpones_expiration_by_a_full_period() {
    let lifetime = lifetime();
    lifetime.observe(&request(1, "session/prompt"), true);
    let started = tokio::time::Instant::now();
    lifetime.expired(|| started.elapsed() < LONG * 2).await;
    assert_eq!(started.elapsed(), LONG * 2);
}

#[tokio::test(start_paused = true)]
async fn pending_agent_request_suspends_expiration_until_the_client_responds() {
    let lifetime = lifetime();
    // Both peers may use the same request ID; an Agent response to the client's
    // request must not settle the Agent's own pending request.
    lifetime.observe(&request(7, "session/list"), true);
    lifetime.observe(&request(7, "fs/read_text_file"), false);
    lifetime.observe(&response(7), false);
    let expiry = tokio::spawn({
        let lifetime = lifetime.clone();
        async move { lifetime.expired(|| false).await }
    });
    tokio::time::advance(LONG * 10).await;
    assert!(!expiry.is_finished());

    lifetime.observe(&response(7), true);
    assert_eq!(expiry.await.unwrap(), LONG);
}

#[tokio::test(start_paused = true)]
async fn only_the_last_session_ending_resets_the_short_deadline() {
    let lifetime = lifetime();
    lifetime.observe(&request(1, "session/new"), true);
    lifetime.observe(&response(1), false);
    lifetime
        .active_session_ids()
        .lock()
        .unwrap()
        .extend(["a".into(), "b".into()]);
    lifetime.session_ended("a");
    assert!(lifetime.0.state.lock().unwrap().last_session_work.is_some());
    tokio::time::advance(SHORT).await;
    lifetime.session_ended("b");
    assert_eq!(expires_after(&lifetime).await, SHORT);
}
