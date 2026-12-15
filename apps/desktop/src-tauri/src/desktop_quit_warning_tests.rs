use serde_json::{Value, json};

use super::QuitImpact;

fn warning(answer: Value) -> Option<(String, &'static str)> {
    QuitImpact::from_answer(&answer)
        .warning()
        .map(|warning| (warning.message, warning.confirm_label))
}

#[test]
fn quitting_with_a_task_running_asks_first() {
    assert_eq!(
        warning(json!({ "activeTurns": 1, "pendingTaskRequests": 0 })),
        Some(("1 running task will stop.".to_string(), "Quit and stop"))
    );
    assert_eq!(
        warning(json!({ "activeTurns": 2, "openTerminals": 1 })),
        Some((
            "2 running tasks will stop.\n1 terminal will close.".to_string(),
            "Quit and stop"
        ))
    );
}

#[test]
fn quitting_with_only_terminals_open_keeps_its_question() {
    assert_eq!(
        warning(json!({ "activeTurns": 0, "openTerminals": 3 })),
        Some(("3 terminals will close.".to_string(), "Quit"))
    );
}

#[test]
fn quitting_with_nothing_running_does_not_ask() {
    assert_eq!(
        warning(json!({ "activeTurns": 0, "openTerminals": 0 })),
        None
    );
    assert_eq!(warning(json!({})), None);
}

#[test]
fn a_remote_device_does_not_silence_the_question() {
    for kind in ["mobile", "desktop", "web"] {
        assert!(
            warning(json!({
                "activeTurns": 1,
                "otherClients": [{ "kind": kind, "reconnecting": false }],
            }))
            .is_some(),
            "{kind}"
        );
    }
}

#[test]
fn another_client_on_this_computer_keeps_the_work_running() {
    let answer = |reconnecting: bool| {
        json!({
            "activeTurns": 1,
            "openTerminals": 1,
            "otherClients": [{ "kind": "terminal", "reconnecting": reconnecting }],
        })
    };
    assert_eq!(warning(answer(false)), None);
    assert!(warning(answer(true)).is_some());
}
