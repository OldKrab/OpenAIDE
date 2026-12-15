//! What quitting would stop, and the question Desktop asks about it.

use serde_json::Value;

/// What ends when this Desktop leaves the App Server it keeps running.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct QuitImpact {
    /// Tasks working now, whoever started them; a phone's counts like any other.
    pub(crate) running_tasks: u64,
    pub(crate) open_terminals: u64,
}

/// The native question before Quit, with the label of the answer that quits.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct QuitWarning {
    pub(crate) message: String,
    pub(crate) confirm_label: &'static str,
}

impl QuitImpact {
    /// Reads a `client/replacementImpact` result. Another same-computer client takes the
    /// App Server over when Desktop leaves (ADR-0062), so then quitting stops nothing.
    pub(crate) fn from_answer(answer: &Value) -> Self {
        let taken_over = answer["otherClients"]
            .as_array()
            .is_some_and(|clients| clients.iter().any(is_other_same_computer_client));
        if taken_over {
            return Self::default();
        }
        Self {
            running_tasks: answer["activeTurns"].as_u64().unwrap_or(0),
            open_terminals: answer["openTerminals"].as_u64().unwrap_or(0),
        }
    }

    pub(crate) fn warning(self) -> Option<QuitWarning> {
        let mut lines = Vec::new();
        if self.running_tasks > 0 {
            lines.push(format!(
                "{} will stop.",
                count(self.running_tasks, "running task")
            ));
        }
        if self.open_terminals > 0 {
            lines.push(format!(
                "{} will close.",
                count(self.open_terminals, "terminal")
            ));
        }
        (!lines.is_empty()).then(|| QuitWarning {
            message: lines.join("\n"),
            confirm_label: if self.running_tasks > 0 {
                "Quit and stop"
            } else {
                "Quit"
            },
        })
    }
}

/// Kinds that only ever run on the App Server's own computer. A Desktop, Web, or Mobile
/// client may be this Desktop's window or a Remote Device, which keeps nothing running, so
/// those never silence the question. A reconnecting client may never come back.
fn is_other_same_computer_client(client: &Value) -> bool {
    client["reconnecting"] != true
        && matches!(
            client["kind"].as_str(),
            Some("terminal" | "keeper" | "vscodeExtension")
        )
}

fn count(value: u64, noun: &str) -> String {
    format!("{value} {noun}{}", if value == 1 { "" } else { "s" })
}

#[cfg(test)]
#[path = "desktop_quit_warning_tests.rs"]
mod tests;
