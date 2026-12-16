//! The product-pinned ACP adapters App Server installs into per-user storage and
//! launches with Node.js. Each adapter is embedded from its fork submodule
//! (ADR-0079): npm installs only the adapter's dependencies, including its native
//! agent, from a lockfile generated from the fork, and the provisioner unpacks the
//! adapter itself. Locking, publication, leases, and pruning are shared.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use super::embedded::{self, EmbeddedAdapter};

// Generated from each fork submodule by `npm run adapters:lock`; the shared catalog
// (and, for Claude, Android) read the adapter identity from the same file, and
// build.rs refuses an embedded adapter whose commit differs from the one it records.
const CODEX_PACKAGE_JSON: &str = include_str!(
    "../../../../../packages/app-shell-contracts/src/agentCatalog/codex-acp/package.json"
);
const CODEX_PACKAGE_LOCK: &str = include_str!(
    "../../../../../packages/app-shell-contracts/src/agentCatalog/codex-acp/package-lock.json"
);
const CLAUDE_PACKAGE_JSON: &str = include_str!(
    "../../../../../packages/app-shell-contracts/src/agentCatalog/claude-acp/package.json"
);
const CLAUDE_PACKAGE_LOCK: &str = include_str!(
    "../../../../../packages/app-shell-contracts/src/agentCatalog/claude-acp/package-lock.json"
);

const OPENCODE_PACKAGE_JSON: &str = include_str!(
    "../../../../../packages/app-shell-contracts/src/agentCatalog/opencode/package.json"
);
const OPENCODE_PACKAGE_LOCK: &str = include_str!(
    "../../../../../packages/app-shell-contracts/src/agentCatalog/opencode/package-lock.json"
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ManagedAcpRuntime {
    Codex,
    Claude,
    OpenCode,
}

/// The installed package identity. `runtime_id` names the immutable cache directory.
pub(crate) struct ManagedPackage {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) runtime_id: String,
}

impl ManagedAcpRuntime {
    pub(crate) const ALL: [Self; 3] = [Self::Codex, Self::Claude, Self::OpenCode];

    pub(crate) fn for_agent(agent_id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|runtime| runtime.agent_id() == agent_id)
    }

    pub(crate) fn agent_id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude-code",
            Self::OpenCode => "opencode",
        }
    }

    /// The product name used in setup errors.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude",
            Self::OpenCode => "OpenCode",
        }
    }

    /// The adapter compiled into App Server; its `adapters/adapters.json` id.
    pub(super) fn embedded(self) -> &'static EmbeddedAdapter {
        match self {
            Self::Codex => embedded::adapter("codex-acp"),
            Self::Claude => embedded::adapter("claude-agent-acp"),
            Self::OpenCode => unreachable!("OpenCode speaks ACP directly"),
        }
    }

    /// The package the built-in declares; it identifies the locked graph before
    /// the provisioner resolves it to an installation. An embedded adapter has no
    /// npm release, so its fork commit rides as semver build metadata:
    /// `@openaide/claude-agent-acp@1.11.0+30726077a8be`.
    pub(crate) fn declared_spec(self) -> String {
        if self == Self::OpenCode {
            return format!("opencode-ai@{}", self.package().version);
        }
        let adapter = self.embedded();
        format!(
            "{}@{}+{}",
            adapter.name,
            adapter.version,
            adapter.short_commit()
        )
    }

    /// The launcher and arguments of the built-in declaration. An embedded adapter
    /// has nothing for npx to fetch, so it declares `node <spec>`, which only the
    /// provisioner can resolve to an entrypoint; launched unresolved it fails
    /// visibly instead of running other code.
    pub(crate) fn declared_launch(self) -> (&'static str, Vec<String>) {
        ("node", vec![self.declared_spec()])
    }

    pub(super) fn runtimes_dir(self) -> &'static str {
        match self {
            Self::Codex => "codex-acp",
            Self::Claude => "claude-agent-acp",
            Self::OpenCode => "opencode",
        }
    }

    /// The fork commit identifies the embedded code and, through the lockfile
    /// generated from it, the dependency graph.
    pub(super) fn package(self) -> &'static ManagedPackage {
        static CODEX: OnceLock<ManagedPackage> = OnceLock::new();
        static OPENCODE: OnceLock<ManagedPackage> = OnceLock::new();
        static CLAUDE: OnceLock<ManagedPackage> = OnceLock::new();
        let cell = match self {
            Self::Codex => &CODEX,
            Self::Claude => &CLAUDE,
            Self::OpenCode => &OPENCODE,
        };
        cell.get_or_init(|| {
            if self == Self::OpenCode {
                let version = self.baseline_version();
                return ManagedPackage {
                    name: "opencode-ai".into(),
                    runtime_id: version.clone(),
                    version,
                };
            }
            let adapter = self.embedded();
            ManagedPackage {
                name: adapter.name.to_string(),
                version: adapter.version.to_string(),
                runtime_id: adapter.runtime_id(),
            }
        })
    }

    /// The `package.json` and `package-lock.json` npm installs from.
    pub(super) fn installer_files(self) -> (&'static str, &'static str) {
        match self {
            Self::Codex => (CODEX_PACKAGE_JSON, CODEX_PACKAGE_LOCK),
            Self::Claude => (CLAUDE_PACKAGE_JSON, CLAUDE_PACKAGE_LOCK),
            Self::OpenCode => (OPENCODE_PACKAGE_JSON, OPENCODE_PACKAGE_LOCK),
        }
    }

    pub(super) fn dependency(self) -> &'static str {
        match self {
            Self::Codex => "@openai/codex",
            Self::Claude => "@anthropic-ai/claude-agent-sdk",
            Self::OpenCode => "opencode-ai",
        }
    }

    pub(super) fn baseline_version(self) -> String {
        let lock: serde_json::Value =
            serde_json::from_str(self.installer_files().1).expect("embedded lockfile");
        lock["packages"][format!("node_modules/{}", self.dependency())]["version"]
            .as_str()
            .expect("locked vendor version")
            .to_owned()
    }

    /// Bounds one npm install. Claude downloads its native runtime (about 300 MB).
    pub(super) fn install_timeout(self) -> Duration {
        match self {
            Self::Codex => Duration::from_secs(120),
            Self::Claude => Duration::from_secs(10 * 60),
            Self::OpenCode => Duration::from_secs(300),
        }
    }

    pub(super) fn event(self, stage: &str) -> String {
        let prefix = match self {
            Self::Codex => "codex_acp",
            Self::Claude => "claude_acp",
            Self::OpenCode => "opencode_acp",
        };
        format!("{prefix}_provision_{stage}")
    }
}

/// Native Claude binaries npm may install for this host; the SDK spawns the first
/// present. Linux lists both libc flavors because npm selects the matching one.
/// Empty on hosts the SDK publishes no binary for.
pub(super) fn claude_native_binaries(version_root: &Path, windows: bool) -> Vec<PathBuf> {
    let os = match std::env::consts::OS {
        "linux" => "linux",
        "macos" => "darwin",
        "windows" => "win32",
        _ => return Vec::new(),
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => return Vec::new(),
    };
    let base = format!("@anthropic-ai/claude-agent-sdk-{os}-{arch}");
    let packages = if os == "linux" {
        vec![base.clone(), format!("{base}-musl")]
    } else {
        vec![base]
    };
    let binary = if windows { "claude.exe" } else { "claude" };
    packages
        .into_iter()
        .map(|package| version_root.join("node_modules").join(package).join(binary))
        .collect()
}

/// Native Codex binary npm installs for this Unix host, at the path the
/// `@openai/codex` launcher resolves. None on hosts Codex publishes no binary for.
pub(super) fn unix_codex_binary(version_root: &Path) -> Option<PathBuf> {
    let (package, target) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => ("linux-x64", "x86_64-unknown-linux-musl"),
        ("linux", "aarch64") => ("linux-arm64", "aarch64-unknown-linux-musl"),
        ("macos", "x86_64") => ("darwin-x64", "x86_64-apple-darwin"),
        ("macos", "aarch64") => ("darwin-arm64", "aarch64-apple-darwin"),
        _ => return None,
    };
    Some(
        version_root
            .join("node_modules/@openai")
            .join(format!("codex-{package}"))
            .join("vendor")
            .join(target)
            .join("bin/codex"),
    )
}

/// Use the locked native package directly. The npm launcher normally relies on postinstall.
pub(super) fn opencode_binary(root: &Path) -> PathBuf {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        os => os,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        arch => arch,
    };
    // Official Linux App Servers are static musl executables even on glibc hosts.
    let libc = if cfg!(target_os = "linux")
        && (Path::new("/etc/alpine-release").is_file()
            || Path::new("/lib/ld-musl-x86_64.so.1").exists()
            || Path::new("/lib/ld-musl-aarch64.so.1").exists())
    {
        "-musl"
    } else {
        ""
    };
    #[cfg(target_arch = "x86_64")]
    let flavor = if std::is_x86_feature_detected!("avx2") {
        ""
    } else {
        "-baseline"
    };
    #[cfg(not(target_arch = "x86_64"))]
    let flavor = "";
    root.join("node_modules")
        .join(format!("opencode-{os}-{arch}{flavor}{libc}"))
        .join("bin")
        .join(if cfg!(windows) {
            "opencode.exe"
        } else {
            "opencode"
        })
}
