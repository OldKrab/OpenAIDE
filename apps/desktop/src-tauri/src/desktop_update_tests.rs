use crate::desktop_update_security::{sha256_hex, trusted_redirect_url, validate_artifact_url};
use url::Url;

use crate::desktop_update::{
    DesktopUpdateError, DesktopUpdatePreferences, beta_releases, read_preferences,
    write_preferences,
};
use crate::desktop_update_receipt::{
    ReceiptOutcome, UpdateAttemptReceipt, classify_receipt, read_receipt, write_receipt,
};

#[test]
fn only_immutable_repository_release_urls_are_eligible() {
    assert!(
        validate_artifact_url(
            &Url::parse(
                "https://github.com/OldKrab/OpenAIDE/releases/download/v1.2.3/OpenAIDE.exe"
            )
            .unwrap()
        )
        .is_ok()
    );
    for rejected in [
        "http://github.com/OldKrab/OpenAIDE/releases/download/v1.2.3/OpenAIDE.exe",
        "https://github.com/OldKrab/Other/releases/download/v1.2.3/OpenAIDE.exe",
        "https://example.test/OldKrab/OpenAIDE/releases/download/v1.2.3/OpenAIDE.exe",
        "https://user@github.com/OldKrab/OpenAIDE/releases/download/v1.2.3/OpenAIDE.exe",
    ] {
        assert_eq!(
            validate_artifact_url(&Url::parse(rejected).unwrap()),
            Err(DesktopUpdateError::UntrustedArtifact)
        );
    }
}

#[test]
fn redirects_stay_on_github_release_infrastructure() {
    assert!(trusted_redirect_url(
        &Url::parse("https://github.com/OldKrab/OpenAIDE/releases/download/v1/app.exe").unwrap()
    ));
    assert!(trusted_redirect_url(
        &Url::parse("https://release-assets.githubusercontent.com/github-production-release-asset")
            .unwrap()
    ));
    assert!(!trusted_redirect_url(
        &Url::parse("https://oldkrab.github.io/OpenAIDE/v1/stable/windows/x86_64/1.0.0.json")
            .unwrap()
    ));
    assert!(!trusted_redirect_url(
        &Url::parse("https://example.test/update.exe").unwrap()
    ));
    assert!(!trusted_redirect_url(
        &Url::parse("http://github.com/OldKrab/OpenAIDE/releases/download/v1/app.exe").unwrap()
    ));
    assert!(!trusted_redirect_url(
        &Url::parse("https://user@github.com/OldKrab/OpenAIDE/releases/download/v1/app.exe")
            .unwrap()
    ));
}

#[test]
fn beta_choice_round_trips_and_defaults_from_the_installed_build() {
    let directory =
        std::env::temp_dir().join(format!("openaide-update-prefs-{}", uuid::Uuid::new_v4()));
    let path = directory.join("desktop-update-preferences.json");

    let missing = read_preferences(&path);
    assert_eq!(missing, DesktopUpdatePreferences::default());
    // Without a saved choice, a beta build gets betas and a stable build does not.
    assert_eq!(
        beta_releases(&missing),
        env!("CARGO_PKG_VERSION").contains('-')
    );

    for enabled in [true, false] {
        let preferences = DesktopUpdatePreferences {
            beta_releases: Some(enabled),
        };
        write_preferences(&path, &preferences).unwrap();
        assert_eq!(read_preferences(&path), preferences);
        assert_eq!(beta_releases(&read_preferences(&path)), enabled);
    }
    std::fs::write(&path, b"not json").unwrap();
    assert_eq!(read_preferences(&path), DesktopUpdatePreferences::default());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn receipt_proves_success_only_when_the_target_is_running() {
    let receipt = UpdateAttemptReceipt {
        previous_version: "1.0.0".to_string(),
        target_version: "1.1.0".to_string(),
        attempted_at_ms: 42,
    };

    assert_eq!(
        classify_receipt("1.1.0", Some(&receipt)),
        ReceiptOutcome::Updated("1.1.0".to_string())
    );
    assert_eq!(
        classify_receipt("1.0.0", Some(&receipt)),
        ReceiptOutcome::Incomplete
    );
    assert_eq!(
        classify_receipt("1.2.0", Some(&receipt)),
        ReceiptOutcome::Incomplete
    );
    assert_eq!(classify_receipt("1.0.0", None), ReceiptOutcome::None);
}

#[test]
fn receipt_commit_round_trips_without_artifact_metadata() {
    let directory =
        std::env::temp_dir().join(format!("openaide-update-test-{}", uuid::Uuid::new_v4()));
    let path = directory.join("receipt.json");
    let receipt = UpdateAttemptReceipt {
        previous_version: "1.0.0".to_string(),
        target_version: "1.1.0".to_string(),
        attempted_at_ms: 42,
    };

    write_receipt(&path, &receipt).unwrap();
    let restored = read_receipt(&path).unwrap();

    assert_eq!(restored.previous_version, "1.0.0");
    assert_eq!(restored.target_version, "1.1.0");
    assert_eq!(restored.attempted_at_ms, 42);
    let bytes = std::fs::read_to_string(&path).unwrap();
    assert!(!bytes.contains("url"));
    assert!(!bytes.contains("path"));
    assert!(!bytes.contains("signature"));
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn artifact_digest_is_stable() {
    assert_eq!(
        sha256_hex(b"OpenAIDE"),
        "0b9279285b121aa0b38a184a0c232fef15b3cb0cfd952292658bb60966f64d43"
    );
}
