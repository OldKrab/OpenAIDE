use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use futures_util::future::{AbortHandle, Abortable};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::Update;

use crate::desktop_update_receipt::{
    ReceiptOutcome, UpdateAttemptReceipt, classify_receipt, read_receipt, write_receipt,
};
use crate::desktop_update_release::{FoundUpdate, find_update};
use crate::desktop_update_security::{has_install_capacity, sha256_hex};

const UPDATE_EVENT: &str = "desktop-update-snapshot";
/// Matches the shared release rule's Windows installer limit; a download that grows past it stops.
const MAX_ARTIFACT_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(crate) struct DesktopUpdateConfig {
    pub(crate) release_public_key: String,
}

impl DesktopUpdateConfig {
    fn for_build() -> Option<Self> {
        if cfg!(debug_assertions)
            || !cfg!(target_os = "windows")
            || option_env!("OPENAIDE_DESKTOP_UPDATE_ENABLED_BUILD") != Some("1")
        {
            return None;
        }
        let release_public_key = option_env!("OPENAIDE_DESKTOP_UPDATE_RELEASE_PUBLIC_KEY")?;
        if release_public_key.is_empty() {
            return None;
        }
        Some(Self {
            release_public_key: release_public_key.to_string(),
        })
    }
}

/// The user's update choices, saved by this Desktop App alone: another device may differ.
#[derive(Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DesktopUpdatePreferences {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) beta_releases: Option<bool>,
}

pub(crate) fn read_preferences(path: &Path) -> DesktopUpdatePreferences {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(crate) fn write_preferences(
    path: &Path,
    preferences: &DesktopUpdatePreferences,
) -> std::io::Result<()> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    let staged = path.with_extension("json.tmp");
    std::fs::write(&staged, serde_json::to_vec(preferences)?)?;
    std::fs::rename(staged, path)
}

/// Whether this installation gets beta releases: the saved choice, or a beta build's default.
pub(crate) fn beta_releases(preferences: &DesktopUpdatePreferences) -> bool {
    preferences.beta_releases.unwrap_or_else(|| {
        openaide_app_release::betas_by_default(env!("CARGO_PKG_VERSION").to_string())
    })
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DesktopUpdateSnapshot {
    revision: u64,
    installed_version: String,
    kind: DesktopUpdateKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    unavailable_reason: Option<DesktopUpdateUnavailableReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offer: Option<DesktopUpdateOffer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    progress: Option<DesktopUpdateProgress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<DesktopUpdateError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_checked_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    updated_version: Option<String>,
    /// Whether checks count prerelease versions; the user's switch in Settings.
    beta_releases: bool,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum DesktopUpdateKind {
    Unavailable,
    Idle,
    Checking,
    Available,
    Downloading,
    ReadyToUpdate,
    Applying,
    Failed,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum DesktopUpdateUnavailableReason {
    DevelopmentBuild,
    NotConfigured,
    UnsupportedInstallation,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DesktopUpdateOffer {
    version: String,
    notes: String,
    size_bytes: u64,
    published_at: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DesktopUpdateProgress {
    downloaded_bytes: u64,
    total_bytes: u64,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum DesktopUpdateError {
    Network,
    InvalidManifest,
    UntrustedArtifact,
    ArtifactTooLarge,
    InsufficientSpace,
    DownloadFailed,
    InstallFailed,
    Configuration,
    IncompleteUpdate,
    ShutdownFailed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum AbortReason {
    User,
    ArtifactTooLarge,
}

#[derive(Clone)]
struct Candidate {
    update: Update,
    offer: DesktopUpdateOffer,
    expected_sha256: String,
}

struct DesktopUpdateRuntime {
    snapshot: DesktopUpdateSnapshot,
    candidate: Option<Candidate>,
    bytes: Option<Vec<u8>>,
    download_abort: Option<AbortHandle>,
    abort_reason: Option<AbortReason>,
}

pub(crate) struct DesktopUpdateState {
    config: Option<DesktopUpdateConfig>,
    receipt_path: PathBuf,
    preferences_path: PathBuf,
    runtime: Mutex<DesktopUpdateRuntime>,
}

impl DesktopUpdateState {
    /// `directory` holds the update receipt and the user's update preferences.
    pub(crate) fn for_build(directory: &Path) -> Self {
        let config = DesktopUpdateConfig::for_build();
        let unavailable_reason = if config.is_some() {
            None
        } else if cfg!(debug_assertions) {
            Some(DesktopUpdateUnavailableReason::DevelopmentBuild)
        } else if !cfg!(target_os = "windows") {
            Some(DesktopUpdateUnavailableReason::UnsupportedInstallation)
        } else {
            Some(DesktopUpdateUnavailableReason::NotConfigured)
        };
        Self::new(config, directory, unavailable_reason)
    }

    pub(crate) fn new(
        config: Option<DesktopUpdateConfig>,
        directory: &Path,
        unavailable_reason: Option<DesktopUpdateUnavailableReason>,
    ) -> Self {
        let preferences_path = directory.join("desktop-update-preferences.json");
        let beta_releases = beta_releases(&read_preferences(&preferences_path));
        let kind = if config.is_some() {
            DesktopUpdateKind::Idle
        } else {
            DesktopUpdateKind::Unavailable
        };
        Self {
            config,
            receipt_path: directory.join("desktop-update-receipt.json"),
            preferences_path,
            runtime: Mutex::new(DesktopUpdateRuntime {
                snapshot: DesktopUpdateSnapshot {
                    revision: 0,
                    installed_version: env!("CARGO_PKG_VERSION").to_string(),
                    kind,
                    unavailable_reason,
                    offer: None,
                    progress: None,
                    error: None,
                    last_checked_at_ms: None,
                    updated_version: None,
                    beta_releases,
                },
                candidate: None,
                bytes: None,
                download_abort: None,
                abort_reason: None,
            }),
        }
    }

    pub(crate) fn snapshot(&self) -> Result<DesktopUpdateSnapshot, String> {
        self.runtime
            .lock()
            .map(|runtime| runtime.snapshot.clone())
            .map_err(|_| "Desktop Update state is unavailable.".to_string())
    }

    fn mutate(
        &self,
        app: &AppHandle,
        update: impl FnOnce(&mut DesktopUpdateRuntime),
    ) -> Result<DesktopUpdateSnapshot, String> {
        let snapshot = {
            let mut runtime = self
                .runtime
                .lock()
                .map_err(|_| "Desktop Update state is unavailable.".to_string())?;
            update(&mut runtime);
            runtime.snapshot.revision += 1;
            runtime.snapshot.clone()
        };
        let _ = app.emit(UPDATE_EVENT, &snapshot);
        Ok(snapshot)
    }

    fn fail(
        &self,
        app: &AppHandle,
        error: DesktopUpdateError,
    ) -> Result<DesktopUpdateSnapshot, String> {
        self.mutate(app, |runtime| {
            runtime.snapshot.kind = DesktopUpdateKind::Failed;
            runtime.snapshot.error = Some(error);
            runtime.snapshot.progress = None;
            runtime.bytes = None;
            runtime.download_abort = None;
            runtime.abort_reason = None;
        })
    }
}

#[tauri::command]
pub(crate) fn desktop_update_snapshot(
    state: tauri::State<'_, DesktopUpdateState>,
) -> Result<DesktopUpdateSnapshot, String> {
    state.snapshot()
}

#[tauri::command]
pub(crate) async fn desktop_check_for_update(
    app: AppHandle,
    state: tauri::State<'_, DesktopUpdateState>,
) -> Result<DesktopUpdateSnapshot, String> {
    check_for_update(app, state.inner()).await
}

#[tauri::command]
pub(crate) async fn desktop_auto_check_for_update(
    app: AppHandle,
    state: tauri::State<'_, DesktopUpdateState>,
) -> Result<DesktopUpdateSnapshot, String> {
    if state.config.is_none() || !check_is_eligible(state.snapshot()?.kind) {
        return state.snapshot();
    }
    // Every interactive startup checks, even if a previous launch checked recently.
    let result = check_for_update(app.clone(), state.inner()).await?;
    let succeeded = result.kind != DesktopUpdateKind::Failed;
    if succeeded {
        Ok(result)
    } else {
        // Automatic failures are diagnostic-only. Manual Check for Updates is
        // the explicit path that promotes a classified error into product UI.
        state.mutate(&app, |runtime| {
            runtime.snapshot.kind = DesktopUpdateKind::Idle;
            runtime.snapshot.error = None;
        })
    }
}

fn check_is_eligible(kind: DesktopUpdateKind) -> bool {
    matches!(
        kind,
        DesktopUpdateKind::Idle | DesktopUpdateKind::Available | DesktopUpdateKind::Failed
    )
}

async fn check_for_update(
    app: AppHandle,
    state: &DesktopUpdateState,
) -> Result<DesktopUpdateSnapshot, String> {
    let current = state.snapshot()?;
    if matches!(
        current.kind,
        DesktopUpdateKind::Unavailable
            | DesktopUpdateKind::Checking
            | DesktopUpdateKind::Downloading
            | DesktopUpdateKind::ReadyToUpdate
            | DesktopUpdateKind::Applying
    ) {
        return Ok(current);
    }
    let Some(config) = state.config.clone() else {
        return Ok(current);
    };
    state.mutate(&app, |runtime| {
        runtime.snapshot.kind = DesktopUpdateKind::Checking;
        runtime.snapshot.error = None;
        runtime.snapshot.updated_version = None;
    })?;

    let operation_id = format!("desktop-update-check-{}", uuid::Uuid::new_v4());
    let started_at = Instant::now();
    let betas = current.beta_releases;
    desktop_log!("desktop_update_check_started operation_id={operation_id} beta_releases={betas}");
    let found = match find_update(&app, &config.release_public_key, betas, &operation_id).await {
        Ok(found) => found,
        Err(error) => {
            log_terminal("check", &operation_id, "failure", started_at, Some(error));
            return state.fail(&app, error);
        }
    };

    let checked_at = unix_time_ms();
    let Some(found) = found else {
        log_terminal("check", &operation_id, "current", started_at, None);
        return state.mutate(&app, |runtime| {
            runtime.snapshot.kind = DesktopUpdateKind::Idle;
            runtime.snapshot.offer = None;
            runtime.snapshot.last_checked_at_ms = Some(checked_at);
            runtime.candidate = None;
            runtime.bytes = None;
        });
    };
    let candidate = candidate_from_found(found);
    let offer = candidate.offer.clone();
    desktop_log!(
        "desktop_update_check_offer operation_id={operation_id} target_version={}",
        offer.version
    );
    log_terminal("check", &operation_id, "available", started_at, None);
    state.mutate(&app, |runtime| {
        runtime.snapshot.kind = DesktopUpdateKind::Available;
        runtime.snapshot.offer = Some(offer);
        runtime.snapshot.last_checked_at_ms = Some(checked_at);
        runtime.snapshot.error = None;
        runtime.candidate = Some(candidate);
        runtime.bytes = None;
    })
}

/// Saves whether checks count beta releases. An offer found under the old choice no
/// longer applies, so it is dropped, including a downloaded installer, and the next
/// check runs at once. While a check, download or install is running the choice
/// cannot change; Settings disables the switch then.
#[tauri::command]
pub(crate) async fn desktop_set_beta_releases(
    app: AppHandle,
    state: tauri::State<'_, DesktopUpdateState>,
    enabled: bool,
) -> Result<DesktopUpdateSnapshot, String> {
    let current = state.snapshot()?;
    if current.beta_releases == enabled
        || !matches!(
            current.kind,
            DesktopUpdateKind::Idle
                | DesktopUpdateKind::Available
                | DesktopUpdateKind::ReadyToUpdate
                | DesktopUpdateKind::Failed
                | DesktopUpdateKind::Unavailable
        )
    {
        return Ok(current);
    }
    let preferences = DesktopUpdatePreferences {
        beta_releases: Some(enabled),
    };
    if let Err(error) = write_preferences(&state.preferences_path, &preferences) {
        desktop_log!(
            "desktop_update_preferences_saved outcome=failure error_kind={:?}",
            error.kind()
        );
        return Err("The update preference could not be saved.".to_string());
    }
    desktop_log!(
        "desktop_update_preferences_saved outcome=success beta_releases={enabled} dropped_offer={}",
        current.offer.is_some()
    );
    let unavailable = current.kind == DesktopUpdateKind::Unavailable;
    let updated = state.mutate(&app, |runtime| {
        runtime.snapshot.beta_releases = enabled;
        if !unavailable {
            runtime.snapshot.kind = DesktopUpdateKind::Idle;
            runtime.snapshot.offer = None;
            runtime.snapshot.error = None;
            runtime.candidate = None;
            runtime.bytes = None;
        }
    })?;
    if unavailable {
        return Ok(updated);
    }
    check_for_update(app, state.inner()).await
}

#[tauri::command]
pub(crate) async fn desktop_download_update(
    app: AppHandle,
    state: tauri::State<'_, DesktopUpdateState>,
) -> Result<DesktopUpdateSnapshot, String> {
    let candidate = {
        let runtime = state
            .runtime
            .lock()
            .map_err(|_| "Desktop Update state is unavailable.".to_string())?;
        if runtime.snapshot.kind != DesktopUpdateKind::Available {
            return Ok(runtime.snapshot.clone());
        }
        runtime.candidate.clone()
    };
    let Some(candidate) = candidate else {
        return state.fail(&app, DesktopUpdateError::InvalidManifest);
    };
    if !has_install_capacity(&state.receipt_path, candidate.offer.size_bytes) {
        return state.fail(&app, DesktopUpdateError::InsufficientSpace);
    }
    let (abort_handle, abort_registration) = AbortHandle::new_pair();
    let oversize_abort = abort_handle.clone();
    state.mutate(&app, |runtime| {
        runtime.snapshot.kind = DesktopUpdateKind::Downloading;
        runtime.snapshot.error = None;
        runtime.snapshot.progress = Some(DesktopUpdateProgress {
            downloaded_bytes: 0,
            total_bytes: candidate.offer.size_bytes,
        });
        runtime.download_abort = Some(abort_handle);
        runtime.abort_reason = None;
    })?;

    let operation_id = format!("desktop-update-download-{}", uuid::Uuid::new_v4());
    let started_at = Instant::now();
    desktop_log!(
        "desktop_update_download_started operation_id={operation_id} target_version={}",
        candidate.offer.version
    );
    let mut downloaded = 0_u64;
    let download = candidate.update.download(
        |chunk_size, _content_length| {
            downloaded = downloaded.saturating_add(chunk_size as u64);
            if downloaded > MAX_ARTIFACT_BYTES {
                if let Ok(mut runtime) = state.runtime.lock() {
                    runtime.abort_reason = Some(AbortReason::ArtifactTooLarge);
                }
                oversize_abort.abort();
                return;
            }
            let _ = state.mutate(&app, |runtime| {
                runtime.snapshot.progress = Some(DesktopUpdateProgress {
                    downloaded_bytes: downloaded.min(candidate.offer.size_bytes),
                    total_bytes: candidate.offer.size_bytes,
                });
            });
        },
        || {},
    );
    let result = Abortable::new(download, abort_registration).await;
    match result {
        Ok(Ok(bytes)) => {
            if bytes.len() as u64 != candidate.offer.size_bytes
                || sha256_hex(&bytes) != candidate.expected_sha256
            {
                log_terminal(
                    "download",
                    &operation_id,
                    "failure",
                    started_at,
                    Some(DesktopUpdateError::UntrustedArtifact),
                );
                return state.fail(&app, DesktopUpdateError::UntrustedArtifact);
            }
            log_terminal("download", &operation_id, "success", started_at, None);
            state.mutate(&app, |runtime| {
                runtime.snapshot.kind = DesktopUpdateKind::ReadyToUpdate;
                runtime.snapshot.progress = None;
                runtime.bytes = Some(bytes);
                runtime.download_abort = None;
                runtime.abort_reason = None;
            })
        }
        Ok(Err(_)) => {
            log_terminal(
                "download",
                &operation_id,
                "failure",
                started_at,
                Some(DesktopUpdateError::DownloadFailed),
            );
            state.fail(&app, DesktopUpdateError::DownloadFailed)
        }
        Err(_) => {
            let reason = state
                .runtime
                .lock()
                .ok()
                .and_then(|runtime| runtime.abort_reason);
            if reason == Some(AbortReason::ArtifactTooLarge) {
                return state.fail(&app, DesktopUpdateError::ArtifactTooLarge);
            }
            log_terminal("download", &operation_id, "cancelled", started_at, None);
            state.mutate(&app, |runtime| {
                runtime.snapshot.kind = DesktopUpdateKind::Available;
                runtime.snapshot.progress = None;
                runtime.download_abort = None;
                runtime.abort_reason = None;
                runtime.bytes = None;
            })
        }
    }
}

#[tauri::command]
pub(crate) fn desktop_cancel_update_download(
    app: AppHandle,
    state: tauri::State<'_, DesktopUpdateState>,
) -> Result<DesktopUpdateSnapshot, String> {
    let abort = {
        let mut runtime = state
            .runtime
            .lock()
            .map_err(|_| "Desktop Update state is unavailable.".to_string())?;
        if runtime.snapshot.kind != DesktopUpdateKind::Downloading {
            return Ok(runtime.snapshot.clone());
        }
        runtime.abort_reason = Some(AbortReason::User);
        runtime.download_abort.clone()
    };
    abort.map(|handle| handle.abort());
    state.snapshot()
}

#[tauri::command]
pub(crate) async fn desktop_install_update(
    app: AppHandle,
    state: tauri::State<'_, DesktopUpdateState>,
) -> Result<DesktopUpdateSnapshot, String> {
    let (candidate, bytes) = {
        let runtime = state
            .runtime
            .lock()
            .map_err(|_| "Desktop Update state is unavailable.".to_string())?;
        if runtime.snapshot.kind != DesktopUpdateKind::ReadyToUpdate {
            return Ok(runtime.snapshot.clone());
        }
        (runtime.candidate.clone(), runtime.bytes.clone())
    };
    let (Some(candidate), Some(bytes)) = (candidate, bytes) else {
        state.fail(&app, DesktopUpdateError::DownloadFailed)?;
        return Err("The downloaded update is unavailable.".to_string());
    };
    if sha256_hex(&bytes) != candidate.expected_sha256 {
        state.fail(&app, DesktopUpdateError::UntrustedArtifact)?;
        return Err("The downloaded update could not be verified.".to_string());
    }
    if !has_install_capacity(&state.receipt_path, candidate.offer.size_bytes) {
        state.fail(&app, DesktopUpdateError::InsufficientSpace)?;
        return Err("There is not enough storage to install the update.".to_string());
    }
    state.mutate(&app, |runtime| {
        runtime.snapshot.kind = DesktopUpdateKind::Applying;
        runtime.snapshot.error = None;
    })?;
    // This computer's App Server runs whichever computer the window uses, and
    // the update replaces it. A paired computer's App Server is not this
    // Desktop's to stop; its gateway ends with this process.
    if let Some(local) = app
        .state::<crate::desktop_connection::DesktopConnections>()
        .local()
    {
        let endpoint_url = local.endpoint_url;
        // The window's client detached before this command, or never used this
        // App Server; ending the native hold is what lets it stop.
        let hold = app
            .state::<crate::desktop_app_server_hold::AppServerHold>()
            .inner()
            .clone();
        let _ = tauri::async_runtime::spawn_blocking(move || hold.end("update")).await;
        if crate::desktop_update_shutdown::wait_for_app_server_shutdown(endpoint_url)
            .await
            .is_err()
        {
            state.fail(&app, DesktopUpdateError::ShutdownFailed)?;
            return Err("The App Server did not shut down cleanly.".to_string());
        }
    }
    if write_receipt(
        &state.receipt_path,
        &UpdateAttemptReceipt {
            previous_version: env!("CARGO_PKG_VERSION").to_string(),
            target_version: candidate.offer.version.clone(),
            attempted_at_ms: unix_time_ms(),
        },
    )
    .is_err()
    {
        state.fail(&app, DesktopUpdateError::InstallFailed)?;
        return Err("The update receipt could not be recorded.".to_string());
    }
    let operation_id = format!("desktop-update-install-{}", uuid::Uuid::new_v4());
    let started_at = Instant::now();
    desktop_log!(
        "desktop_update_install_started operation_id={operation_id} target_version={}",
        candidate.offer.version
    );
    if candidate.update.install(&bytes).is_err() {
        log_terminal(
            "install",
            &operation_id,
            "failure",
            started_at,
            Some(DesktopUpdateError::InstallFailed),
        );
        state.fail(&app, DesktopUpdateError::InstallFailed)?;
        return Err("The platform installer could not apply the update.".to_string());
    }
    log_terminal("install", &operation_id, "handoff", started_at, None);
    app.restart();
}

#[tauri::command]
pub(crate) fn desktop_update_mark_interactive(
    app: AppHandle,
    state: tauri::State<'_, DesktopUpdateState>,
) -> Result<DesktopUpdateSnapshot, String> {
    let current = env!("CARGO_PKG_VERSION");
    match classify_receipt(current, read_receipt(&state.receipt_path).as_ref()) {
        ReceiptOutcome::None => state.snapshot(),
        ReceiptOutcome::Updated(version) => {
            let _ = std::fs::remove_file(&state.receipt_path);
            state.mutate(&app, |runtime| {
                runtime.snapshot.updated_version = Some(version);
            })
        }
        ReceiptOutcome::Incomplete => state.fail(&app, DesktopUpdateError::IncompleteUpdate),
    }
}

fn candidate_from_found(found: FoundUpdate) -> Candidate {
    let FoundUpdate { update, offer } = found;
    Candidate {
        update,
        offer: DesktopUpdateOffer {
            version: offer.version,
            notes: offer.notes,
            size_bytes: offer.size_bytes,
            published_at: offer.published_at,
        },
        expected_sha256: offer.sha256,
    }
}

fn unix_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn log_terminal(
    operation: &str,
    operation_id: &str,
    outcome: &str,
    started_at: Instant,
    error: Option<DesktopUpdateError>,
) {
    let error = error
        .map(|error| format!(" error_kind={}", format!("{error:?}").to_ascii_lowercase()))
        .unwrap_or_default();
    desktop_log!(
        "desktop_update_{operation}_completed operation_id={operation_id} outcome={outcome} duration_ms={}{}",
        started_at.elapsed().as_millis(),
        error
    );
}
