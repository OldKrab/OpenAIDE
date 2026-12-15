//! Native Quit: the warning about what it stops, and the fallback that guarantees exit.
//!
//! The WebView owns the graceful path (detach, close the session, end the App Server hold);
//! the fallback ends the process natively when that path cannot finish in time. Quitting the
//! Desktop that keeps its App Server running stops it, with every running Task and Terminal
//! (ADR-0071), so such a Quit asks first. The question comes before the fallback starts, so
//! the user's answer never spends the exit budget. The App Server is asked, with a bound,
//! because a Task may have been started by a client this window never sees.
// TODO: offer "Keep running in background" beside "Quit and stop" once Desktop has the
// background mode ADR-0032 describes; until then Cancel is the only way to keep work running.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use tauri::{Emitter, Manager};

use crate::desktop_quit_warning::{QuitImpact, QuitWarning};

/// The WebView's graceful Quit is bounded by 3 s to detach plus 2 s to close its session.
const QUIT_FALLBACK: Duration = Duration::from_secs(5);
/// Loopback answers at once; the wait only delays quitting beside a hung App Server.
const QUIT_IMPACT_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(crate) struct DesktopQuitState {
    // Native close can arrive before the WebView has registered its command
    // listener. The WebView consumes this latch after crossing that boundary.
    pending: AtomicBool,
    /// Open Terminals of this Desktop's App Server, as last reported by the WebView.
    open_terminals: AtomicU32,
    /// Keeps a second Quit from stacking another question while one is shown.
    confirming: AtomicBool,
}

#[tauri::command]
pub(crate) fn desktop_take_pending_quit(state: tauri::State<'_, DesktopQuitState>) -> bool {
    state.pending.swap(false, Ordering::AcqRel)
}

#[tauri::command]
pub(crate) fn desktop_set_open_terminals(state: tauri::State<'_, DesktopQuitState>, count: u32) {
    state.open_terminals.store(count, Ordering::Release);
}

/// Quit from the native menu, or the window's close on Windows.
pub(crate) fn request_quit(app: &tauri::AppHandle) {
    let state = app.state::<DesktopQuitState>();
    if state.pending.load(Ordering::Acquire) {
        // A repeated Quit is the WebView's force-exit request.
        let _ = app.emit("desktop-command", "quit");
        return;
    }
    if state.confirming.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    // Asking the App Server must not block the native event loop.
    thread::spawn(move || {
        let impact = quit_impact(&app);
        match impact.warning() {
            Some(warning) => confirm_quit(&app, impact, warning),
            None => {
                start_quit(&app);
                app.state::<DesktopQuitState>()
                    .confirming
                    .store(false, Ordering::Release);
            }
        }
    });
}

/// What quitting stops, from the App Server this Desktop keeps running. That one stops even
/// while the window uses another Computer. Without an answer in time, the Terminal count the
/// WebView last pushed decides, so a hung App Server delays Quit but never prevents it.
fn quit_impact(app: &tauri::AppHandle) -> QuitImpact {
    use crate::desktop_app_server_hold::{AppServerHold, HoldError};
    let started_at = Instant::now();
    desktop_log!("desktop_quit_impact_started");
    let hold = app.state::<AppServerHold>().inner().clone();
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(hold.call("client/replacementImpact", serde_json::json!({})));
    });
    let answer = receiver
        .recv_timeout(QUIT_IMPACT_TIMEOUT)
        .unwrap_or(Err(HoldError::Unreachable));
    let outcome = match &answer {
        Ok(_) => "success",
        Err(error) => error.class(),
    };
    let impact = match answer {
        Ok(answer) => QuitImpact::from_answer(&answer),
        Err(_) => QuitImpact {
            running_tasks: 0,
            open_terminals: reported_terminals(app),
        },
    };
    desktop_log!(
        "desktop_quit_impact_completed outcome={outcome} running_tasks={} open_terminals={} duration_ms={}",
        impact.running_tasks,
        impact.open_terminals,
        started_at.elapsed().as_millis()
    );
    impact
}

/// Terminals of this computer's App Server as last pushed; another Computer's outlive Quit.
fn reported_terminals(app: &tauri::AppHandle) -> u64 {
    let uses_other_computer = matches!(
        app.state::<crate::desktop_connection::DesktopConnections>()
            .computer_in_use(),
        Some(Some(_))
    );
    if uses_other_computer {
        return 0;
    }
    app.state::<DesktopQuitState>()
        .open_terminals
        .load(Ordering::Acquire)
        .into()
}

fn confirm_quit(app: &tauri::AppHandle, impact: QuitImpact, warning: QuitWarning) {
    desktop_log!(
        "desktop_quit_confirm_shown running_tasks={} open_terminals={}",
        impact.running_tasks,
        impact.open_terminals
    );
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    let handle = app.clone();
    app.dialog()
        .message(warning.message)
        .title("Quit OpenAIDE?")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            warning.confirm_label.to_string(),
            "Cancel".to_string(),
        ))
        .show(move |quit| {
            desktop_log!(
                "desktop_quit_confirm_answered outcome={}",
                if quit { "quit" } else { "cancelled" }
            );
            if quit {
                start_quit(&handle);
            }
            handle
                .state::<DesktopQuitState>()
                .confirming
                .store(false, Ordering::Release);
        });
}

/// Hands Quit to the WebView and ends the process natively if it does not finish in time.
fn start_quit(app: &tauri::AppHandle) {
    if app
        .state::<DesktopQuitState>()
        .pending
        .swap(true, Ordering::AcqRel)
    {
        return;
    }
    let _ = app.emit("desktop-command", "quit");
    let app = app.clone();
    thread::spawn(move || {
        thread::sleep(QUIT_FALLBACK);
        if app
            .state::<DesktopQuitState>()
            .pending
            .swap(false, Ordering::AcqRel)
        {
            // Startup may not have produced a frontend session that can detach. Never
            // leave an unclosable native app behind.
            desktop_log!("desktop_quit_fallback_exit");
            app.exit(0);
        }
    });
}
