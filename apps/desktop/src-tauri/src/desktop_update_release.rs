//! Finds the Desktop update on GitHub Releases, the way the Android App does.
//!
//! The shared `openaide-app-release` rule picks the release from GitHub's API; this
//! module only fetches the response and the installer's minisign signature, then
//! hands Tauri's updater an update description built in memory. The updater checks
//! the signature against the compiled release key and requires the version signed
//! into it to match, so GitHub's response alone cannot pair a newer version number
//! with an older signed installer.

use std::time::{Duration, Instant};

use openaide_app_release::{
    MAX_RESPONSE_BYTES, MAX_SIGNATURE_BYTES, Offer, Platform, choose_update, releases_url,
};
use tauri::AppHandle;
use tauri_plugin_updater::{Update, UpdaterExt};
use url::Url;

use crate::desktop_update::DesktopUpdateError;
use crate::desktop_update_security::{trusted_redirect_url, validate_artifact_url};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 5;
// GitHub's API rejects requests without a User-Agent.
const USER_AGENT: &str = concat!("OpenAIDE-Desktop/", env!("CARGO_PKG_VERSION"));

/// The update GitHub offers this installation, verified as far as possible before download.
pub(crate) struct FoundUpdate {
    pub(crate) update: Update,
    pub(crate) offer: Offer,
}

/// Asks GitHub for releases and returns the update, if any. `operation_id` ties the
/// stage logs to the check that started them.
pub(crate) async fn find_update(
    app: &AppHandle,
    release_public_key: &str,
    betas: bool,
    operation_id: &str,
) -> Result<Option<FoundUpdate>, DesktopUpdateError> {
    let started_at = Instant::now();
    let response = fetch_text(&releases_url(betas), MAX_RESPONSE_BYTES, false).await;
    log_stage(
        operation_id,
        "releases",
        started_at,
        response.as_ref().err().copied(),
    );
    let response = response?;
    let offer = match choose_update(
        response,
        env!("CARGO_PKG_VERSION").to_string(),
        Platform::WindowsX64,
        betas,
    ) {
        Ok(Some(offer)) => offer,
        Ok(None) => return Ok(None),
        Err(rejected) => {
            desktop_log!(
                "desktop_update_release_rejected operation_id={operation_id} reason={}",
                rejected.reason()
            );
            return Err(match rejected {
                openaide_app_release::ReleaseError::AssetTooLarge => {
                    DesktopUpdateError::ArtifactTooLarge
                }
                openaide_app_release::ReleaseError::AssetUnverified => {
                    DesktopUpdateError::UntrustedArtifact
                }
                _ => DesktopUpdateError::InvalidManifest,
            });
        }
    };
    let signature_url = offer
        .signature_url
        .clone()
        .ok_or(DesktopUpdateError::InvalidManifest)?;
    let started_at = Instant::now();
    let signature = fetch_text(&signature_url, MAX_SIGNATURE_BYTES, true).await;
    log_stage(
        operation_id,
        "signature",
        started_at,
        signature.as_ref().err().copied(),
    );
    let signature = signature?;

    let manifest = serde_json::json!({
        "version": offer.version,
        "notes": offer.notes,
        "pub_date": offer.published_at,
        "url": offer.url,
        "signature": signature.trim(),
    });
    let update = updater(app, release_public_key)?
        .restore_update(manifest)
        .map_err(|error| {
            desktop_log!(
                "desktop_update_release_rejected operation_id={operation_id} reason=updater_{}",
                updater_error_class(&error)
            );
            DesktopUpdateError::InvalidManifest
        })?
        // The shared rule already found the release newer; the updater agrees or the
        // two version comparisons disagree, which is a defect, not "up to date".
        .ok_or(DesktopUpdateError::InvalidManifest)?;
    validate_artifact_url(&update.download_url)?;
    Ok(Some(FoundUpdate { update, offer }))
}

/// An updater that trusts only the compiled release key and follows downloads only
/// through GitHub's release hosts. `restore_update` makes no request, but the builder
/// still requires an endpoint, so it names the API address that was asked.
fn updater(
    app: &AppHandle,
    release_public_key: &str,
) -> Result<tauri_plugin_updater::Updater, DesktopUpdateError> {
    let endpoint =
        Url::parse(&releases_url(false)).map_err(|_| DesktopUpdateError::Configuration)?;
    app.updater_builder()
        .endpoints(vec![endpoint])
        .map_err(|_| DesktopUpdateError::Configuration)?
        .pubkey(release_public_key)
        .timeout(REQUEST_TIMEOUT)
        .configure_client(|client| client.redirect(trusted_redirects()))
        .build()
        .map_err(|_| DesktopUpdateError::Configuration)
}

fn trusted_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS || !trusted_redirect_url(attempt.url()) {
            attempt.stop()
        } else {
            attempt.follow()
        }
    })
}

/// GETs `url` as text of at most `max_bytes`. The API answers directly; a release
/// asset redirects to GitHub's storage host, so only asset downloads follow redirects.
async fn fetch_text(
    url: &str,
    max_bytes: u64,
    follow_redirects: bool,
) -> Result<String, DesktopUpdateError> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(REQUEST_TIMEOUT)
        .user_agent(USER_AGENT)
        .redirect(if follow_redirects {
            trusted_redirects()
        } else {
            reqwest::redirect::Policy::none()
        })
        .build()
        .map_err(|_| DesktopUpdateError::Configuration)?;
    let mut response = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| DesktopUpdateError::Network)?;
    if !response.status().is_success() {
        return Err(DesktopUpdateError::Network);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| DesktopUpdateError::Network)?
    {
        if body.len() as u64 + chunk.len() as u64 > max_bytes {
            return Err(DesktopUpdateError::InvalidManifest);
        }
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body).map_err(|_| DesktopUpdateError::InvalidManifest)
}

/// A metadata-only name for an updater error; the error text may carry addresses.
fn updater_error_class(error: &tauri_plugin_updater::Error) -> &'static str {
    use tauri_plugin_updater::Error;
    match error {
        Error::MissingSignedVersion => "missing_signed_version",
        Error::SignedVersionMismatch { .. } => "signed_version_mismatch",
        Error::TargetNotFound(_) | Error::TargetsNotFound(_) => "target_not_found",
        Error::Serialization(_) => "malformed_manifest",
        _ => "other",
    }
}

fn log_stage(
    operation_id: &str,
    stage: &str,
    started_at: Instant,
    error: Option<DesktopUpdateError>,
) {
    let outcome = error
        .map(|error| {
            format!(
                "failure error_kind={}",
                format!("{error:?}").to_ascii_lowercase()
            )
        })
        .unwrap_or_else(|| "success".to_string());
    desktop_log!(
        "desktop_update_fetch_completed operation_id={operation_id} stage={stage} outcome={outcome} duration_ms={} attempt_count=1",
        started_at.elapsed().as_millis()
    );
}
