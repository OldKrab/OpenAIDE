//! Signed vendor integrations (ADR-0091). Only trusted metadata selects a package.
//! The catalog can contain many releases above this App Server's compatibility floor.
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};
use ring::signature;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::ManagedAcpRuntime as Runtime;

pub(super) type Result<T> = std::result::Result<T, &'static str>;
const MAX_CATALOG: usize = 4 * 1024 * 1024;
const MAX_PAYLOAD: usize = 32 * 1024 * 1024;

#[derive(Deserialize, Serialize, Clone, Debug)]
pub(super) struct Signed {
    pub manifest: String,
    pub signature: String,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub(super) struct Manifest {
    pub agent: String,
    pub release: u64,
    pub minimum_open_aide_version: String,
    pub runtime_version: String,
    pub sha256: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Payload {
    pub package_json: String,
    pub package_lock: String,
    files: BTreeMap<String, String>,
}

pub(super) struct Candidate {
    pub signed: Signed,
    pub manifest: Manifest,
}

pub(super) struct Selection {
    pub candidate: Option<Candidate>,
    pub minimum: Option<String>,
}

pub(super) trait Source: Send + Sync {
    fn read(&self, agent: &str, release: Option<u64>) -> Result<Vec<u8>>;
}

pub(super) struct Distribution;

impl Source for Distribution {
    fn read(&self, agent: &str, release: Option<u64>) -> Result<Vec<u8>> {
        let (url, max, timeout) = match release {
            None => (
                format!("https://raw.githubusercontent.com/OldKrab/openaide-agents/main/{agent}.json"),
                MAX_CATALOG,
                10,
            ),
            Some(number) => (
                format!("https://github.com/OldKrab/openaide-agents/releases/download/{agent}-v{number}/integration.json"),
                MAX_PAYLOAD,
                60,
            ),
        };
        // Calls run on the updater's own thread, never an ACP executor.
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
                .timeout(Duration::from_secs(timeout))
                .build()
                .map_err(|_| "client")?;
            let mut response = client
                .get(url)
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .map_err(|_| "download")?;
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| "incomplete")? {
                if bytes.len() + chunk.len() > max {
                    return Err("too_large");
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(bytes)
        })
    }
}

pub(super) struct Releases {
    pub source: Box<dyn Source>,
    pub key: Vec<u8>,
    pub version: Version,
}

impl Releases {
    /// Release builds embed a raw Ed25519 verification key. An unconfigured
    /// developer build may install only its embedded baseline.
    pub fn configured() -> Option<Self> {
        #[cfg(test)]
        if let Some(dir) = std::env::var_os("OPENAIDE_TEST_AGENT_DIR") {
            let dir = std::path::PathBuf::from(dir);
            let key = STANDARD
                .decode(fs::read(dir.join("test.pub")).unwrap())
                .unwrap();
            return Some(Self {
                source: Box::new(FixtureSource(dir)),
                key,
                version: Version::parse(env!("CARGO_PKG_VERSION")).unwrap(),
            });
        }
        let key = STANDARD
            .decode(option_env!("OPENAIDE_AGENT_PUBLIC_KEY")?)
            .ok()?;
        if key.len() != 32 {
            return None;
        }
        Some(Self {
            source: Box::new(Distribution),
            key,
            version: Version::parse(env!("CARGO_PKG_VERSION")).ok()?,
        })
    }

    pub fn verify(&self, runtime: Runtime, signed: Signed) -> Result<Candidate> {
        let sig = STANDARD
            .decode(&signed.signature)
            .map_err(|_| "signature")?;
        signature::UnparsedPublicKey::new(&signature::ED25519, &self.key)
            .verify(signed.manifest.as_bytes(), &sig)
            .map_err(|_| "signature")?;
        let manifest: Manifest = serde_json::from_str(&signed.manifest).map_err(|_| "manifest")?;
        if manifest.agent != runtime.agent_id()
            || manifest.release == 0
            || Version::parse(&manifest.runtime_version).is_err()
        {
            return Err("identity");
        }
        Ok(Candidate { signed, manifest })
    }

    pub fn select(&self, runtime: Runtime, catalog: &[u8]) -> Result<Selection> {
        let entries: Vec<Signed> = serde_json::from_slice(catalog).map_err(|_| "catalog")?;
        let mut selection = Selection {
            candidate: None,
            minimum: None,
        };
        let mut highest = 0;
        for entry in entries {
            let candidate = self.verify(runtime, entry)?;
            let manifest = &candidate.manifest;
            let minimum =
                Version::parse(&manifest.minimum_open_aide_version).map_err(|_| "minimum")?;
            if manifest.release > highest {
                highest = manifest.release;
                selection.minimum = (minimum > self.version).then(|| minimum.to_string());
            }
            if minimum <= self.version
                && selection
                    .candidate
                    .as_ref()
                    .is_none_or(|c| c.manifest.release < manifest.release)
            {
                selection.candidate = Some(candidate);
            }
        }
        Ok(selection)
    }

    pub fn cached(
        &self,
        runtime: Runtime,
        root: &Path,
        number: u64,
    ) -> Result<(Manifest, Payload)> {
        let signed = fs::read(root.join(".release.json")).map_err(|_| "receipt")?;
        let candidate = self.verify(
            runtime,
            serde_json::from_slice(&signed).map_err(|_| "receipt")?,
        )?;
        if candidate.manifest.release != number
            || Version::parse(&candidate.manifest.minimum_open_aide_version)
                .map_err(|_| "minimum")?
                > self.version
        {
            return Err("incompatible");
        }
        let data = fs::read(root.join(".integration.json")).map_err(|_| "payload")?;
        let payload = candidate.payload(runtime, &data)?;
        Ok((candidate.manifest, payload))
    }
}

impl Candidate {
    pub fn payload(&self, runtime: Runtime, bytes: &[u8]) -> Result<Payload> {
        if Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            != self.manifest.sha256
        {
            return Err("digest");
        }
        let payload: Payload = serde_json::from_slice(bytes).map_err(|_| "payload")?;
        let lock: serde_json::Value =
            serde_json::from_str(&payload.package_lock).map_err(|_| "lock")?;
        let package: serde_json::Value =
            serde_json::from_str(&payload.package_json).map_err(|_| "package")?;
        let packages = &lock["packages"];
        if packages[format!("node_modules/{}", runtime.dependency())]["version"]
            != self.manifest.runtime_version
            || packages[""]["dependencies"] != package["dependencies"]
        {
            return Err("pin");
        }
        if runtime == Runtime::OpenCode {
            if !payload.files.is_empty() {
                return Err("unexpected_adapter");
            }
        } else if !payload.files.contains_key("dist/index.js")
            || !payload.files.contains_key("package.json")
        {
            return Err("entrypoint");
        }
        Ok(payload)
    }
}

impl Payload {
    /// Paths are always relative to the fixed package directory. Checking the
    /// actual bytes on launch catches a modified or partially removed cache.
    pub fn files(&self, root: &Path, write: bool) -> Result<()> {
        for (path, encoded) in &self.files {
            if path.contains(['\\', ':']) || path.split('/').any(|p| matches!(p, "" | "." | "..")) {
                return Err("file_name");
            }
            let file = root.join(path);
            let bytes = STANDARD.decode(encoded).map_err(|_| "file_data")?;
            if write {
                fs::create_dir_all(file.parent().ok_or("file_name")?).map_err(|_| "storage")?;
                fs::write(&file, &bytes).map_err(|_| "storage")?;
            }
            if fs::read(file).map_err(|_| "missing_file")? != bytes {
                return Err("modified_file");
            }
        }
        Ok(())
    }
}

/// Only test binaries can consume the unsigned local transport. Receipts still
/// pass the same signature, digest and compatibility checks as production.
#[cfg(test)]
struct FixtureSource(std::path::PathBuf);

#[cfg(test)]
impl Source for FixtureSource {
    fn read(&self, agent: &str, n: Option<u64>) -> Result<Vec<u8>> {
        let path = if n.is_some() {
            "integration.json".to_owned()
        } else {
            format!("{agent}.json")
        };
        fs::read(self.0.join(path)).map_err(|_| "fixture")
    }
}
