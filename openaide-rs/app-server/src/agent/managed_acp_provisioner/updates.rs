//! Durable per-Agent selection, serialized with the provisioner's install lock.
//! A staged release becomes known-good only when its process answers initialize.
use super::release::{Candidate, Result};
use super::{ManagedAcpProvisioner as Provisioner, ManagedAcpRuntime as Runtime, *};
use serde::{Deserialize, Serialize};

const PERIOD: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Default, Serialize, Deserialize, Debug)]
struct State {
    // Zero selects the embedded baseline.
    selected: u64,
    working: u64,
    previous: u64,
    rejected: u64,
}

impl State {
    fn read(root: &Path) -> Result<Self> {
        match fs::read(root.join("selection.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| "selection"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err("storage"),
        }
    }

    fn save(&self, root: &Path) -> Result<()> {
        let mut temp = tempfile::NamedTempFile::new_in(root).map_err(|_| "storage")?;
        serde_json::to_writer(&mut temp, self).map_err(|_| "storage")?;
        temp.as_file().sync_all().map_err(|_| "storage")?;
        temp.persist(root.join("selection.json"))
            .map_err(|_| "storage")?;
        Ok(())
    }

    fn prune(&self, root: &Path) {
        let Ok(entries) = fs::read_dir(root) else {
            return;
        };
        for entry in entries.flatten() {
            if let Some(n) = entry
                .file_name()
                .to_str()
                .and_then(|s| s.strip_prefix("release-"))
                .and_then(|s| s.parse::<u64>().ok())
            {
                if ![self.selected, self.working, self.previous].contains(&n) {
                    prune_unleased_version(&entry.path());
                }
            }
        }
    }
}

fn observed<T>(
    runtime: Runtime,
    operation: &str,
    id: &str,
    action: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let start = Instant::now();
    crate::logging::info(
        "agent_update_started",
        json!({"operation":operation,"operation_id":id,"agent_id":runtime.agent_id(),"attempt":1}),
    );
    let result = action();
    crate::logging::info(
        "agent_update_completed",
        json!({
            "operation": operation, "operation_id": id, "agent_id": runtime.agent_id(),
            "attempt": 1, "duration_ms": start.elapsed().as_millis(),
            "outcome": if result.is_ok() { "ok" } else { "failed" },
            "error_kind": result.as_ref().err(),
        }),
    );
    result
}

impl Provisioner {
    pub(crate) fn schedule(self: &Arc<Self>) {
        if self.releases.is_none() {
            // Expected in developer builds. In a released app it explains why built-in
            // Agents stay on their embedded baseline and Settings offers no check.
            crate::logging::info(
                "agent_updates_disabled",
                json!({
                    "operation": "agent/schedule_updates", "outcome": "disabled",
                    "error_kind": "verification_key_unavailable",
                }),
            );
            return;
        }
        let weak = Arc::downgrade(self);
        self.statuses.register_updater(weak.clone());
        thread::spawn(move || {
            while let Some(owner) = weak.upgrade() {
                for runtime in Runtime::ALL {
                    owner.refresh_info(runtime);
                    if owner.installed(runtime) {
                        owner.check(runtime);
                    }
                }
                drop(owner);
                thread::sleep(PERIOD);
            }
        });
    }

    fn installed(&self, runtime: Runtime) -> bool {
        let root = self.runtimes_root(runtime);
        root.join(&runtime.package().runtime_id)
            .join(MANAGED_MARKER)
            .is_file()
            || root.join("selection.json").is_file()
    }

    pub(crate) fn check(self: &Arc<Self>, runtime: Runtime) -> bool {
        if !self.statuses.claim_check(runtime.agent_id()) {
            return false;
        }
        let owner = self.clone();
        thread::spawn(move || owner.update(runtime, false));
        true
    }

    pub(super) fn first_use(&self, runtime: Runtime) {
        if self.releases.is_none() || self.installed(runtime) {
            return;
        }
        let agent = runtime.agent_id();
        if !self.statuses.claim_check(agent) {
            let id = uuid::Uuid::new_v4().to_string();
            let waited = observed(runtime, "agent/join_update", &id, || {
                self.statuses
                    .wait_for_check(agent, runtime.install_timeout())
                    .then_some(())
                    .ok_or("timeout")
            });
            if waited.is_err() || self.installed(runtime) || !self.statuses.claim_check(agent) {
                return;
            }
        }
        // A synchronous launch can itself run within a Tokio executor.
        thread::scope(|scope| {
            scope.spawn(|| self.update(runtime, true));
        });
    }

    fn refresh_info(&self, runtime: Runtime) {
        let root = self.runtimes_root(runtime);
        let state = State::read(&root).unwrap_or_default();
        let version = self
            .releases
            .as_ref()
            .and_then(|source| {
                let data = fs::read(
                    root.join(format!("release-{}", state.selected))
                        .join(".release.json"),
                )
                .ok()?;
                source
                    .verify(runtime, serde_json::from_slice(&data).ok()?)
                    .ok()
                    .map(|c| c.manifest.runtime_version)
            })
            .unwrap_or_else(|| runtime.baseline_version());
        self.statuses
            .update_integration(runtime.agent_id(), |info| {
                info.runtime_version = version;
                if state.rejected > state.selected {
                    info.failed = true;
                }
            });
    }

    fn update(&self, runtime: Runtime, first: bool) {
        let id = uuid::Uuid::new_v4().to_string();
        let result = observed(runtime, "agent/check_for_updates", &id, || {
            let releases = self.releases.as_ref().ok_or("unconfigured")?;
            let catalog = observed(runtime, "agent/catalog", &id, || {
                releases.source.read(runtime.agent_id(), None)
            })?;
            let selection = observed(runtime, "agent/verify_catalog", &id, || {
                releases.select(runtime, &catalog)
            })?;
            let Some(candidate) = selection.candidate else {
                return Ok(selection.minimum);
            };
            if !first && !self.installed(runtime) {
                return Ok(selection.minimum);
            }
            let number = candidate.manifest.release;
            let root = self.runtimes_root(runtime);
            fs::create_dir_all(&root).map_err(|_| "storage")?;
            let _update_lock = observed(runtime, "agent/update_lock", &id, || {
                lock(runtime, &root, ".update.lock")
            })?;
            // The update lock excludes all live staging directories, including
            // those owned by another App Server sharing this storage root.
            for entry in fs::read_dir(&root).map_err(|_| "storage")?.flatten() {
                if entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".updating-")
                {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
            let state = State::read(&root)?;
            if number <= state.selected || number <= state.rejected {
                return Ok(selection.minimum);
            }
            let bytes = observed(runtime, "agent/download", &id, || {
                releases.source.read(runtime.agent_id(), Some(number))
            })?;
            let payload = observed(runtime, "agent/verify_payload", &id, || {
                candidate.payload(runtime, &bytes)
            })?;
            // Only one updater stages a release. Existing launches can still take
            // the install lock while the download and npm install run.
            let stage = observed(runtime, "agent/install_update", &id, || {
                self.stage(runtime, &root, &candidate, &payload, &bytes)
            })?;
            let _lock = observed(runtime, "agent/install_lock", &id, || {
                lock(runtime, &root, ".install.lock")
            })?;
            let mut state = State::read(&root)?;
            if number <= state.selected || number <= state.rejected {
                return Ok(selection.minimum);
            }
            let dest = root.join(format!("release-{number}"));
            if dest.exists() {
                remove_invalid_installation(runtime, &dest).map_err(|_| "leased")?;
            }
            fs::rename(stage.path(), dest).map_err(|_| "storage")?;
            state.selected = number;
            state.save(&root)?;
            crate::logging::info(
                "agent_update_staged",
                json!({
                    "operation_id": id, "agent_id": runtime.agent_id(), "release": number,
                    "working_release": state.working, "activation": "next_launch",
                }),
            );
            state.prune(&root);
            Ok(selection.minimum)
        });
        self.statuses
            .update_integration(runtime.agent_id(), |info| {
                info.checking = false;
                info.failed = result.is_err();
                if let Ok(minimum) = result {
                    info.minimum_open_aide_version = minimum;
                }
            });
        self.refresh_info(runtime);
    }

    fn stage(
        &self,
        runtime: Runtime,
        root: &Path,
        candidate: &Candidate,
        payload: &release::Payload,
        bytes: &[u8],
    ) -> Result<tempfile::TempDir> {
        let stage = tempfile::Builder::new()
            .prefix(".updating-")
            .tempdir_in(root)
            .map_err(|_| "storage")?;
        let dir = stage.path();
        write_manifest(dir, &payload.package_json, &payload.package_lock)
            .map_err(|_| "manifest")?;
        self.installer.install(runtime, dir).map_err(|_| "npm")?;
        payload.files(&package_root(runtime, dir), true)?;
        validate_platform_runtime(runtime, dir, self.windows).map_err(|_| "platform")?;
        fs::write(dir.join(".integration.json"), bytes).map_err(|_| "storage")?;
        fs::write(
            dir.join(".release.json"),
            serde_json::to_vec(&candidate.signed).map_err(|_| "receipt")?,
        )
        .map_err(|_| "storage")?;
        Ok(stage)
    }

    fn validated_release(&self, runtime: Runtime, n: u64) -> Result<PathBuf> {
        let source = self.releases.as_ref().ok_or("unconfigured")?;
        let dir = self.runtimes_root(runtime).join(format!("release-{n}"));
        let (_, payload) = source.cached(runtime, &dir, n)?;
        payload.files(&package_root(runtime, &dir), false)?;
        validate_platform_runtime(runtime, &dir, self.windows).map_err(|_| "platform")?;
        Ok(dir)
    }

    /// Launch validates once after taking the install lock. This optimistic
    /// read only determines whether the user needs the Installing indicator.
    pub(super) fn has_selection(&self, runtime: Runtime) -> bool {
        self.releases.is_some()
            && State::read(&self.runtimes_root(runtime)).is_ok_and(|s| s.selected != 0)
    }

    /// A passive check must never turn a damaged cache into a network install.
    pub(super) fn has_release(&self, runtime: Runtime) -> bool {
        self.releases.is_some()
            && State::read(&self.runtimes_root(runtime)).is_ok_and(|state| {
                state.selected != 0 && self.validated_release(runtime, state.selected).is_ok()
            })
    }

    /// Under the install lock, prefer the last verified working copy to a cold
    /// install. A downgraded App Server leaves newer selections intact.
    pub(super) fn for_launch(&self, runtime: Runtime) -> Option<(u64, PathBuf)> {
        self.releases.as_ref()?;
        let root = self.runtimes_root(runtime);
        let mut state = State::read(&root).ok()?;
        let n = state.selected;
        if n == 0 {
            return None;
        }
        let error = match self.validated_release(runtime, n) {
            Ok(dir) => return Some((n, dir)),
            Err(e) => e,
        };
        let fallback = [state.working, state.previous]
            .into_iter()
            .filter(|&v| v != 0 && v != n)
            .find_map(|v| self.validated_release(runtime, v).ok().map(|dir| (v, dir)));
        // Corrupt files may be re-downloaded. Only a failed initialize permanently
        // rejects a release. Do not mark a bad cache as a known-good installation.
        let recovered = fallback.as_ref().map_or(0, |(v, _)| *v);
        let saved = if error != "incompatible" {
            state.selected = recovered;
            state.working = recovered;
            if state.previous == recovered {
                state.previous = 0;
            }
            state.save(&root).is_ok()
        } else {
            false
        };
        crate::logging::warn(
            "agent_update_cache_invalid",
            json!({
                "agent_id": runtime.agent_id(), "release": n, "fallback_release": recovered,
                "error_kind": error, "selection_saved": saved,
            }),
        );
        self.refresh_info(runtime);
        self.statuses
            .update_integration(runtime.agent_id(), |info| info.failed = true);
        fallback
    }

    /// The process pool reports only initialization, never a turn outcome.
    /// A late completion must not overwrite another process's newer selection.
    pub(crate) fn finish_release(&self, runtime: Runtime, n: u64, ok: bool) {
        let root = self.runtimes_root(runtime);
        let id = uuid::Uuid::new_v4().to_string();
        let _ = observed(
            runtime,
            if ok {
                "agent/activate"
            } else {
                "agent/rollback"
            },
            &id,
            || {
                let _lock = lock(runtime, &root, ".install.lock")?;
                let mut state = State::read(&root)?;
                if state.selected != n || state.working == n {
                    return Ok(());
                }
                if ok {
                    state.previous = state.working;
                    state.working = n;
                } else {
                    state.rejected = n;
                    state.selected = state.working;
                }
                state.save(&root)?;
                crate::logging::info(
                    "agent_update_selection_changed",
                    json!({
                        "operation_id": id, "agent_id": runtime.agent_id(), "release": n,
                        "selected_release": state.selected, "working_release": state.working,
                    }),
                );
                state.prune(&root);
                self.refresh_info(runtime);
                Ok(())
            },
        );
    }
}

fn lock(runtime: Runtime, root: &Path, name: &str) -> Result<File> {
    let file = open_lock_file(runtime, &root.join(name)).map_err(|_| "storage")?;
    lock_exclusive_until(runtime, &file, Instant::now() + runtime.install_timeout())
        .map_err(|_| "lock_timeout")?;
    Ok(file)
}

#[cfg(test)]
#[path = "updates_tests.rs"]
mod tests;
