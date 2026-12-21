use super::super::tests::RecordingInstaller;
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::signature::{Ed25519KeyPair, KeyPair};
use sha2::{Digest, Sha256};
use std::sync::Mutex;

#[derive(Clone, Default)]
struct Local(Arc<Mutex<(Vec<release::Signed>, Vec<u8>)>>);

impl release::Source for Local {
    fn read(&self, _: &str, number: Option<u64>) -> Result<Vec<u8>> {
        let data = self.0.lock().unwrap();
        Ok(if number.is_some() {
            data.1.clone()
        } else {
            serde_json::to_vec(&data.0).unwrap()
        })
    }
}

// Keep these adapter bytes identical across releases. Only the pinned vendor
// dependency determines which model the process advertises over ACP.
const ADAPTER: &str = r#"
const version = require("../../../../package.json").dependencies["@openai/codex"];
const model = "model-" + version;
let session = 0;
require("node:readline").createInterface({input: process.stdin}).on("line", line => {
    const {method, id} = JSON.parse(line);
    if (id === undefined) return;
    let result = {};
    if (method === "initialize") result = {protocolVersion: 1, agentCapabilities: {}};
    if (method === "session/new") result = {
        sessionId: process.pid + "-" + (++session),
        configOptions: [{id: "model", category: "model", type: "select", name: "Model",
            currentValue: model, options: [{value: model, name: model}]}],
    };
    console.log(JSON.stringify({jsonrpc: "2.0", id, result}));
});
"#;

fn publish(local: &Local, key: &Ed25519KeyPair, n: u64, min: &str) {
    let version = format!("1.0.{n}");
    let deps = json!({"@openai/codex":version});
    let payload=serde_json::to_vec(&json!({
        "packageJson":json!({"dependencies":deps}).to_string(),
        "packageLock":json!({"packages":{"":{"dependencies":deps},"node_modules/@openai/codex":{"version":version}}}).to_string(),
        "files":{"dist/index.js":STANDARD.encode(ADAPTER),"package.json":STANDARD.encode("{}")}
    })).unwrap();
    let digest: String = Sha256::digest(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let manifest=json!({"agent":"codex","runtimeVersion":version,"minimumOpenAideVersion":min,"release":n,"sha256":digest}).to_string();
    let signature = STANDARD.encode(key.sign(manifest.as_bytes()));
    let mut entries = local.0.lock().unwrap();
    entries.0.push(release::Signed {
        manifest,
        signature,
    });
    entries.1 = payload;
}

fn fixture(dir: &Path, local: &Local, key: &Ed25519KeyPair) -> Provisioner {
    let mut owner =
        Provisioner::with_installer(dir.into(), Arc::new(RecordingInstaller::default()));
    owner.releases = Some(Arc::new(release::Releases {
        source: Box::new(local.clone()),
        key: key.public_key().as_ref().to_vec(),
        version: "1.0.0-beta.2".parse().unwrap(),
    }));
    owner
}

#[test]
fn signed_catalog_checks_identity_signature_and_prerelease_compatibility() {
    let dir = tempfile::tempdir().unwrap();
    let local = Local::default();
    let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    let owner = fixture(dir.path(), &local, &key);
    let feed = owner.releases.as_ref().unwrap();
    publish(&local, &key, 1, "1.0.0-beta.1");
    for n in 2..=20 {
        publish(&local, &key, n, "1.0.0");
    }
    let catalog = serde_json::to_vec(&local.0.lock().unwrap().0).unwrap();
    let selection = feed.select(Runtime::Codex, &catalog).unwrap();
    assert_eq!(selection.minimum.as_deref(), Some("1.0.0"));
    assert_eq!(selection.candidate.unwrap().manifest.release, 1);
    assert!(feed.select(Runtime::Claude, &catalog).is_err());
    let mut bad = local.0.lock().unwrap().0[0].clone();
    bad.manifest.push(' ');
    assert!(feed.verify(Runtime::Codex, bad).is_err());
}

#[test]
fn runtime_only_update_preserves_the_lease_and_rolls_back_across_restart() {
    let dir = tempfile::tempdir().unwrap();
    let local = Local::default();
    let key = Ed25519KeyPair::from_seed_unchecked(&[8; 32]).unwrap();
    let owner = fixture(dir.path(), &local, &key);
    let r = Runtime::Codex;
    publish(&local, &key, 1, "0.9.0");
    owner.update(r, false);
    assert!(!owner.is_provisioned(r));
    let first = owner.prepare(AcpAgentConfig::codex()).unwrap();
    assert_eq!(first.candidate, Some((r, 1)));
    owner.finish_release(r, 1, true);
    publish(&local, &key, 2, "0.9.0");
    owner.update(r, false);
    let second = owner.prepare(AcpAgentConfig::codex()).unwrap();
    assert_eq!(second.candidate, Some((r, 2)));
    assert_ne!(second.config.args, first.config.args);
    assert!(Path::new(&first.config.args[0]).is_file());
    owner.finish_release(r, 1, false);
    assert_eq!(owner.for_launch(r).unwrap().0, 2);
    owner.finish_release(r, 2, false);
    let restart = fixture(dir.path(), &local, &key);
    restart.update(r, false);
    assert_eq!(
        restart
            .prepare(AcpAgentConfig::codex())
            .unwrap()
            .config
            .args,
        first.config.args
    );
    assert!(restart.statuses.integration("codex").unwrap().failed);
    publish(&local, &key, 3, "0.9.0");
    local.0.lock().unwrap().1.pop();
    restart.update(r, false);
    assert_eq!(restart.for_launch(r).unwrap().0, 1);
    publish(&local, &key, 4, "0.9.0");
    restart.update(r, false);
    assert_eq!(restart.for_launch(r).unwrap().0, 4);
    assert!(!restart.statuses.integration("codex").unwrap().failed);
}

#[test]
fn damaged_working_copy_falls_back_and_can_be_reinstalled() {
    let dir = tempfile::tempdir().unwrap();
    let local = Local::default();
    let key = Ed25519KeyPair::from_seed_unchecked(&[9; 32]).unwrap();
    let owner = fixture(dir.path(), &local, &key);
    let runtime = Runtime::Codex;
    for n in 1..=2 {
        publish(&local, &key, n, "0.9.0");
        owner.update(runtime, true);
        owner.finish_release(runtime, n, true);
    }
    let root = owner.runtimes_root(runtime);
    let interrupted = root.join(".updating-abandoned");
    fs::create_dir(&interrupted).unwrap();
    fs::write(root.join("release-2/.integration.json"), b"broken").unwrap();
    assert!(!owner.is_provisioned(runtime));
    let launch = owner.prepare(AcpAgentConfig::codex()).unwrap();
    assert_eq!(launch.candidate, Some((runtime, 1)));
    assert!(owner.statuses.integration("codex").unwrap().failed);
    owner.update(runtime, false);
    assert!(!interrupted.exists());
    assert_eq!(owner.for_launch(runtime).unwrap().0, 2);
    assert!(!owner.statuses.integration("codex").unwrap().failed);
}

#[test]
fn runtime_only_release_changes_the_model_on_the_next_natural_launch() {
    use crate::agent::{
        acp_runtime_kernel::AcpRuntimeKernel, registry::AgentRegistry,
        registry_handle::AgentRegistryHandle, AgentProcessRun, AgentSessionStart, TurnCancellation,
    };
    use crate::protocol::host::HostBridge;
    use crate::test_sync::{wait_until, EXPIRES, NEVER};
    let dir = tempfile::tempdir().unwrap();
    let local = Local::default();
    let key = Ed25519KeyPair::from_seed_unchecked(&[10; 32]).unwrap();
    let owner = fixture(dir.path(), &local, &key);
    let statuses = owner.statuses.clone();
    publish(&local, &key, 1, "0.9.0");
    let mut kernel = AcpRuntimeKernel::new(
        AgentRegistryHandle::new(AgentRegistry::default_built_ins()),
        HostBridge::disabled(),
    );
    kernel.with_process_idle_timeouts(NEVER, NEVER);
    kernel.with_managed_provisioner(owner);
    let start = || {
        let session = kernel
            .start_session(AgentSessionStart {
                agent_id: "codex".into(),
                task_id: uuid::Uuid::new_v4().to_string(),
                cwd: dir.path().to_string_lossy().to_string(),
                model_id: None,
                context: vec![],
                cancellation: TurnCancellation::new(),
                secret_resolver: None,
            })
            .unwrap();
        let catalog = session.config_catalog.unwrap();
        let model = catalog.options.iter().find(|o| o.id == "model").unwrap();
        (
            session.session_id.split('-').next().unwrap().to_owned(),
            model.values[0].id.clone(),
        )
    };
    let first = start();
    assert_eq!(first.1, "model-1.0.1");
    publish(&local, &key, 2, "0.9.0");
    let updater = statuses.updater().unwrap();
    let check = || {
        updater.check(Runtime::Codex);
        wait_until("staged runtime", || {
            statuses
                .integration("codex")
                .is_some_and(|i| !i.checking && i.runtime_version == "1.0.2")
        });
    };
    check();
    assert_eq!(start(), first);
    kernel.set_process_idle_timeouts(EXPIRES, EXPIRES);
    wait_until("ordinary process expiry", || {
        kernel.process_run("codex") == AgentProcessRun::Stopped
    });
    check();
    assert!(matches!(
        kernel.read_account_limits("codex"),
        Err(RuntimeError::AgentStopped(_))
    ));
    assert_eq!(kernel.process_run("codex"), AgentProcessRun::Stopped);
    kernel.set_process_idle_timeouts(NEVER, NEVER);
    let second = start();
    assert_ne!(first.0, second.0);
    assert_eq!(second.1, "model-1.0.2");
    kernel.shutdown().unwrap();
}

#[test]
fn managed_opencode_launch_uses_the_locked_native_binary() {
    let storage = tempfile::tempdir().unwrap();
    let owner = Provisioner::with_installer(
        storage.path().into(),
        Arc::new(RecordingInstaller::default()),
    );
    let launch = owner.prepare(AcpAgentConfig::opencode()).unwrap();
    assert!(Path::new(&launch.config.command).starts_with(storage.path()));
    assert_eq!(launch.config.args, ["acp"]);
    assert!(launch.lease.is_some());
    assert!(owner.is_provisioned(Runtime::OpenCode));
}

#[test]
fn a_build_without_a_verification_key_reports_that_updates_are_disabled() {
    let storage = tempfile::tempdir().unwrap();
    let owner = Arc::new(Provisioner::with_installer(
        storage.path().into(),
        Arc::new(RecordingInstaller::default()),
    ));
    let logs = crate::logging::capture_test_logs();
    owner.schedule();
    assert!(owner.statuses.updater().is_none());
    let logs = logs.snapshot();
    let event = logs
        .iter()
        .find(|entry| entry["event"] == "agent_updates_disabled")
        .expect("disabled updates must be diagnosable from the log");
    assert_eq!(
        event["fields"]["error_kind"],
        "verification_key_unavailable"
    );
}
