use super::AcpAgentConfig;
use super::{
    command_not_found_error, process_args, resolve_command_in_paths, windows_command_extensions,
};
use crate::agent::managed_acp_provisioner::ManagedAcpRuntime;
use crate::protocol::errors::RuntimeError;
use std::ffi::OsStr;
use std::fs;

#[test]
fn built_in_agents_declare_the_embedded_adapter_build() {
    for (config, agent_id, package) in [
        (
            AcpAgentConfig::codex_managed_package(),
            "codex",
            "@openaide/codex-acp@",
        ),
        (
            AcpAgentConfig::claude_code(),
            "claude-code",
            "@openaide/claude-agent-acp@",
        ),
    ] {
        assert_eq!(config.agent_id, agent_id);
        // The embedded adapter has no npm release for npx to fetch (ADR-0079).
        assert_eq!(
            std::path::Path::new(&config.command)
                .file_stem()
                .and_then(OsStr::to_str),
            Some("node")
        );
        assert_eq!(config.args.len(), 1);
        let (version, commit) = config.args[0]
            .strip_prefix(package)
            .expect("the built-in must use the OpenAIDE-maintained ACP package")
            .split_once('+')
            .expect("the declaration names the fork commit as build metadata");
        assert_eq!(commit.len(), 12);
        assert!(commit.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let components: Vec<_> = version.split('.').collect();
        assert_eq!(
            components.len(),
            3,
            "the launch policy must pin an exact version"
        );
        for component in components {
            assert!(!component.is_empty());
            assert!(component.bytes().all(|byte| byte.is_ascii_digit()));
            assert!(component == "0" || !component.starts_with('0'));
        }
        assert!(config.env.is_empty());
        assert!(config.secret_env.is_empty());
        assert_eq!(
            config.managed_runtime(),
            ManagedAcpRuntime::for_agent(agent_id)
        );
        assert!(config.managed_runtime().is_some());
    }
}

#[test]
fn replaced_built_in_launch_is_not_managed() {
    let mut config = AcpAgentConfig::claude_code();
    config.args[0] = "@openaide/claude-agent-acp@0.0.1+000000000000".to_string();
    assert_eq!(config.managed_runtime(), None);

    let mut config = AcpAgentConfig::claude_code();
    config.command = "npx".to_string();
    assert_eq!(config.managed_runtime(), None);

    let mut config = AcpAgentConfig::claude_code();
    config.agent_id = "custom".to_string();
    assert_eq!(config.managed_runtime(), None);

    // The npm form the Codex built-in declared before it was embedded.
    let mut config = AcpAgentConfig::codex();
    config.command = "npx".to_string();
    config.args = vec!["-y".to_string(), "@openaide/codex-acp@2.2.4".to_string()];
    assert_eq!(config.managed_runtime(), None);
}

#[test]
fn missing_codex_npx_is_classified_as_node_js_required() {
    assert!(matches!(
        command_not_found_error("codex", "npx"),
        RuntimeError::NodeJsRequired(_)
    ));
}

#[test]
fn missing_claude_code_npx_is_classified_as_node_js_required() {
    assert!(matches!(
        command_not_found_error("claude-code", "npx"),
        RuntimeError::NodeJsRequired(_)
    ));
}

#[test]
fn missing_opencode_npx_is_classified_as_node_js_required() {
    assert!(matches!(
        command_not_found_error("opencode", "npx"),
        RuntimeError::NodeJsRequired(_)
    ));
}

#[test]
fn missing_custom_npx_remains_a_generic_setup_failure() {
    assert!(matches!(
        command_not_found_error("custom.local", "npx"),
        RuntimeError::SetupRequired(_)
    ));
}

#[test]
fn windows_command_lookup_selects_the_cmd_launcher_instead_of_the_posix_shim() {
    let temp = tempfile::tempdir().expect("temporary command directory");
    fs::write(temp.path().join("npx"), "#!/bin/sh\n").expect("write POSIX npm shim");
    fs::write(temp.path().join("npx.cmd"), "@echo off\r\n").expect("write Windows npm shim");

    let resolved = resolve_command_in_paths(
        "npx",
        [temp.path()],
        [OsStr::new(".exe"), OsStr::new(".cmd")],
    );

    assert_eq!(resolved, Some(temp.path().join("npx.cmd")));
}

#[test]
fn command_lookup_does_not_append_an_extension_to_an_explicit_executable_name() {
    let temp = tempfile::tempdir().expect("temporary command directory");
    fs::write(temp.path().join("agent.exe"), "executable").expect("write executable fixture");

    let resolved = resolve_command_in_paths(
        "agent.exe",
        [temp.path()],
        [OsStr::new(".exe"), OsStr::new(".cmd")],
    );

    assert_eq!(resolved, Some(temp.path().join("agent.exe")));
}

#[test]
fn windows_command_extensions_follow_pathext_and_ignore_unsupported_scripts() {
    assert_eq!(
        windows_command_extensions(Some(OsStr::new(".COM;.EXE;.PS1;.BAT;.CMD"))),
        vec![".COM", ".EXE", ".BAT", ".CMD"]
    );
}

#[test]
fn windows_batch_launcher_is_invoked_through_cmd_exe() {
    let args = process_args(
        r"C:\Program Files\nodejs\npx.cmd",
        &["-y".to_string(), "fixture-package@1.0.0".to_string()],
        &[("AGENT_TOKEN".to_string(), "secret".to_string())],
        true,
    );

    assert_eq!(
        args,
        vec![
            "AGENT_TOKEN=secret",
            "cmd.exe",
            "/D",
            "/C",
            r"C:\Program Files\nodejs\npx.cmd",
            "-y",
            "fixture-package@1.0.0",
        ]
    );
}

#[test]
fn discovery_distinguishes_a_local_opencode_binary_from_its_package_fallback() {
    let mut config = AcpAgentConfig {
        agent_id: "opencode".into(),
        command: "npx".into(),
        args: vec!["-y".into(), "opencode-ai".into(), "acp".into()],
        env: Vec::new(),
        secret_env: Vec::new(),
    };
    assert!(config.would_download_opencode());
    config.command = "opencode".into();
    config.args = vec!["acp".into()];
    assert!(!config.would_download_opencode());
}
