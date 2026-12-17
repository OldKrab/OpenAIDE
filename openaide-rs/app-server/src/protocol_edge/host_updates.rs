//! Read-only guidance for paired devices. Only the installation itself can apply an update.
use super::{
    off_lock::{Request, Step},
    RpcGateway,
};
use openaide_app_release::{choose_update, releases_url, Platform, MAX_RESPONSE_BYTES};
use openaide_app_server_protocol::{
    client::ShellKind,
    devices::{DevicesUpdateInfoParams, DevicesUpdateInfoResult, HostInstallation},
};
use serde_json::{json, Value};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

impl RpcGateway {
    pub(super) fn host_update_info(&self, request: Request, params: Value) -> Step {
        let clients = self.client_hub.client_contexts();
        let installation = installation(
            clients
                .iter()
                .filter(|c| !c.connection_id.is_remote_device())
                .map(|c| c.shell.kind),
        );
        let installed = self.probe_facts.app_version.clone();
        self.outside(request, params, move |_, _: DevicesUpdateInfoParams| {
            Ok(info(installation, installed))
        })
    }
}

// More than one local application can share a state root. Don't attribute the server to
// an arbitrary one, or to the phone or Desktop asking from another machine.
fn installation(kinds: impl Iterator<Item = ShellKind>) -> HostInstallation {
    let mut desktop = false;
    let mut vscode = false;
    for kind in kinds {
        desktop |= kind == ShellKind::Desktop;
        vscode |= kind == ShellKind::VscodeExtension;
    }
    match (desktop, vscode, std::env::consts::OS) {
        (false, true, _) => HostInstallation::VscodeExtension,
        (true, false, "macos") => HostInstallation::Macos,
        (true, false, "windows") => HostInstallation::Windows,
        _ => HostInstallation::Other,
    }
}

fn platform(installation: HostInstallation) -> Option<Platform> {
    match (installation, std::env::consts::OS, std::env::consts::ARCH) {
        (HostInstallation::Windows, "windows", "x86_64") => Some(Platform::WindowsX64),
        (HostInstallation::Macos, "macos", "aarch64") => Some(Platform::MacosArm64),
        (HostInstallation::VscodeExtension, "windows", "x86_64") => {
            Some(Platform::VscodeWindowsX64)
        }
        (HostInstallation::VscodeExtension, "macos", "aarch64") => Some(Platform::VscodeMacosArm64),
        (HostInstallation::VscodeExtension, "linux", "x86_64") => Some(Platform::VscodeLinuxX64),
        _ => None,
    }
}

fn info(installation: HostInstallation, installed_version: String) -> DevicesUpdateInfoResult {
    let mut result = DevicesUpdateInfoResult {
        installation,
        installed_version,
        checked: false,
        available_version: None,
    };
    let Some(package) = platform(installation) else {
        return result;
    };
    if cfg!(debug_assertions) || result.installed_version == "0.0.0" {
        return result;
    }
    // A paired device cannot opt its host into betas. Report the stable release only.
    if let Ok(version) = stable_offer(package, &result.installed_version) {
        result.checked = true;
        result.available_version = version;
    }
    result
}

struct CachedRelease {
    until: Instant,
    response: Result<String, &'static str>,
}

// Cache only public metadata. Concurrent clients share one bounded request outside the
// gateway lock. Remember failures briefly so opening Settings cannot flood GitHub.
static LATEST: Mutex<Option<CachedRelease>> = Mutex::new(None);

fn stable_offer(package: Platform, installed: &str) -> Result<Option<String>, &'static str> {
    let start = Instant::now();
    let operation_id = uuid::Uuid::new_v4();
    crate::logging::info(
        "host_update_check_started",
        json!({"operation_id": operation_id,"attempt":1}),
    );
    let mut cache = LATEST.lock().unwrap_or_else(|error| error.into_inner());
    let hit = cache
        .as_ref()
        .is_some_and(|entry| entry.until > Instant::now());
    if !hit {
        let response = fetch();
        let ttl = Duration::from_secs(if response.is_ok() { 1800 } else { 60 });
        *cache = Some(CachedRelease {
            until: Instant::now() + ttl,
            response,
        });
    }
    let response = cache.as_ref().expect("filled above").response.clone();
    drop(cache);
    let outcome = response.and_then(|data| {
        choose_update(data, installed.to_owned(), package, false)
            .map(|offer| offer.map(|offer| offer.version))
            .map_err(|error| error.reason())
    });
    crate::logging::info(
        "host_update_check_completed",
        json!({
            "operation_id":operation_id,"attempt":1,"cached":hit,"duration_ms":start.elapsed().as_millis(),
            "outcome":match outcome {Ok(Some(_))=>"available",Ok(None)=>"current",Err(_)=>"failed"},
            "error_kind":outcome.as_ref().err(),
        }),
    );
    outcome
}

fn fetch() -> Result<String, &'static str> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "runtime")?;
    runtime.block_on(async {
        let tls = iroh::tls::CaTlsConfig::default()
            .client_config(iroh::tls::default_provider())
            .map_err(|_| "tls")?;
        let client = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .user_agent("OpenAIDE")
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| "client")?;
        let mut response = client
            .get(releases_url(false))
            .send()
            .await
            .map_err(|_| "network")?;
        if !response.status().is_success() {
            return Err("http");
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "network")? {
            if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES as usize {
                return Err("too_large");
            }
            bytes.extend_from_slice(&chunk);
        }
        String::from_utf8(bytes).map_err(|_| "invalid_encoding")
    })
}
