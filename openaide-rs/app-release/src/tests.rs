use serde_json::{json, Value};

use super::*;

const DIGEST: &str = "sha256:abababababababababababababababababababababababababababababababab";

fn asset(tag: &str, name: &str, size: u64) -> Value {
    json!({
        "name": name,
        "browser_download_url": format!("https://github.com/OldKrab/OpenAIDE/releases/download/{tag}/{name}"),
        "size": size,
        "digest": DIGEST,
    })
}

fn release(version: &str) -> Value {
    let tag = format!("v{version}");
    json!({
        "tag_name": tag,
        "draft": false,
        "prerelease": version.contains('-'),
        "body": "## Faster",
        "published_at": "2026-10-01T00:00:00Z",
        "assets": [
            asset(&tag, &format!("openaide-android-{version}.apk"), 1024),
            asset(&tag, &format!("openaide-desktop-windows-x64-{version}.exe"), 2048),
            asset(&tag, &format!("openaide-desktop-windows-x64-{version}.exe.sig"), 460),
        ],
    })
}

fn choose(response: Value, installed: &str, betas: bool) -> Result<Option<Offer>, ReleaseError> {
    choose_update(
        response.to_string(),
        installed.to_string(),
        Platform::Android,
        betas,
    )
}

fn offered(response: Value, installed: &str, betas: bool) -> Option<String> {
    choose(response, installed, betas)
        .unwrap()
        .map(|offer| offer.version)
}

#[test]
fn offers_a_newer_stable_release_with_its_verified_installer() {
    let offer = choose(release("0.11.0"), "0.10.0", false).unwrap().unwrap();
    assert_eq!(offer.version, "0.11.0");
    assert_eq!(
        offer.url,
        "https://github.com/OldKrab/OpenAIDE/releases/download/v0.11.0/openaide-android-0.11.0.apk"
    );
    assert_eq!(offer.sha256, "ab".repeat(32));
    assert_eq!(offer.size_bytes, 1024);
    assert_eq!(offer.notes, "## Faster");
    assert_eq!(offer.published_at.as_deref(), Some("2026-10-01T00:00:00Z"));
    assert_eq!(offer.signature_url, None);
}

#[test]
fn windows_offers_carry_the_signature_file() {
    let offer = choose_update(
        release("0.11.0").to_string(),
        "0.10.0".into(),
        Platform::WindowsX64,
        false,
    )
    .unwrap()
    .unwrap();
    assert!(offer
        .url
        .ends_with("/v0.11.0/openaide-desktop-windows-x64-0.11.0.exe"));
    assert_eq!(
        offer.signature_url.as_deref(),
        Some("https://github.com/OldKrab/OpenAIDE/releases/download/v0.11.0/openaide-desktop-windows-x64-0.11.0.exe.sig")
    );
    let mut unsigned = release("0.11.0");
    unsigned["assets"].as_array_mut().unwrap().pop();
    assert_eq!(
        choose_update(
            unsigned.to_string(),
            "0.10.0".into(),
            Platform::WindowsX64,
            false
        ),
        Err(ReleaseError::AssetMissing)
    );
}

#[test]
fn never_offers_the_installed_or_an_older_version() {
    assert_eq!(offered(release("0.10.0"), "0.10.0", false), None);
    assert_eq!(offered(release("0.9.9"), "0.10.0", false), None);
    // Turning betas off keeps an installed beta until a newer stable release exists.
    assert_eq!(offered(release("0.11.0"), "0.12.0-beta.2", false), None);
    assert_eq!(
        offered(release("0.12.0"), "0.12.0-beta.2", false).as_deref(),
        Some("0.12.0")
    );
}

#[test]
fn betas_count_only_when_the_user_gets_them() {
    let list = json!([
        release("0.12.0-beta.2"),
        release("0.12.0-beta.1"),
        release("0.11.0")
    ]);
    assert_eq!(offered(list.clone(), "0.11.0", false), None);
    assert_eq!(
        offered(list.clone(), "0.10.0", false).as_deref(),
        Some("0.11.0")
    );
    assert_eq!(
        offered(list, "0.11.0", true).as_deref(),
        Some("0.12.0-beta.2")
    );
    // A release GitHub marks as a prerelease stays one even with a stable-looking tag.
    let mut marked = release("0.13.0");
    marked["prerelease"] = json!(true);
    assert_eq!(offered(json!([marked]), "0.12.0", false), None);
}

#[test]
fn the_highest_version_wins_over_the_most_recent_release() {
    // A fix to the stable line published after a beta does not hide the beta.
    let list = json!([release("0.11.1"), release("0.12.0-beta.1")]);
    assert_eq!(
        offered(list, "0.11.0", true).as_deref(),
        Some("0.12.0-beta.1")
    );
}

#[test]
fn drafts_and_foreign_tags_do_not_count() {
    let mut draft = release("0.13.0");
    draft["draft"] = json!(true);
    let mut foreign = release("0.14.0");
    foreign["tag_name"] = json!("relay-v0.14.0");
    assert_eq!(
        offered(json!([draft, foreign, release("0.12.0")]), "0.11.0", true).as_deref(),
        Some("0.12.0")
    );
}

#[test]
fn rejects_installers_it_cannot_trust() {
    let tag = "v0.11.0";
    let name = "openaide-android-0.11.0.apk";
    let with_asset = |asset: Value| {
        let mut release = release("0.11.0");
        release["assets"] = json!([asset]);
        choose(release, "0.10.0", false)
    };
    let mut foreign = asset(tag, name, 1024);
    foreign["browser_download_url"] = json!(format!("https://example.com/{name}"));
    assert_eq!(with_asset(foreign), Err(ReleaseError::AssetUnverified));
    let mut moved = asset(tag, name, 1024);
    moved["browser_download_url"] = json!(format!(
        "https://github.com/OldKrab/OpenAIDE/releases/download/v0.10.0/{name}"
    ));
    assert_eq!(with_asset(moved), Err(ReleaseError::AssetUnverified));
    let mut weak = asset(tag, name, 1024);
    weak["digest"] = json!("sha1:abc");
    assert_eq!(with_asset(weak), Err(ReleaseError::AssetUnverified));
    let mut undigested = asset(tag, name, 1024);
    undigested["digest"] = Value::Null;
    assert_eq!(with_asset(undigested), Err(ReleaseError::AssetUnverified));
    assert_eq!(
        with_asset(asset(tag, "openaide-android.apk", 1024)),
        Err(ReleaseError::AssetMissing)
    );
    assert_eq!(
        with_asset(asset(tag, name, 300 * 1024 * 1024 + 1)),
        Err(ReleaseError::AssetTooLarge)
    );
    assert_eq!(
        with_asset(asset(tag, name, 0)),
        Err(ReleaseError::AssetTooLarge)
    );
    assert_eq!(
        choose(json!({}), "0.10.0", false),
        Err(ReleaseError::MalformedRelease)
    );
    assert_eq!(
        choose_update("not json".into(), "0.10.0".into(), Platform::Android, false),
        Err(ReleaseError::MalformedRelease)
    );
}

#[test]
fn long_notes_are_cut_on_a_character_boundary() {
    let mut long = release("0.11.0");
    long["body"] = json!("é".repeat(40_000));
    let notes = choose(long, "0.10.0", false).unwrap().unwrap().notes;
    assert!(notes.len() <= 64 * 1024);
    assert!(notes.chars().all(|character| character == 'é'));
}

#[test]
fn versions_order_like_releases() {
    let order = [
        "0.9.99",
        "0.10.0-alpha.1",
        "0.10.0-beta.3",
        "0.10.0-rc.9",
        "0.10.0-rc.10",
        "0.10.0",
        "1.0.0",
    ];
    for pair in order.windows(2) {
        assert!(
            Version::parse(pair[0]).unwrap() < Version::parse(pair[1]).unwrap(),
            "{pair:?}"
        );
    }
    for invalid in [
        "1.0",
        "1.0.0.0",
        "01.0.0",
        "1.0.0-beta",
        "1.0.0-beta.0",
        "1.0.0-dev.1",
        "1.0.0-beta.01",
        "v1.0.0",
    ] {
        assert_eq!(Version::parse(invalid), None, "{invalid}");
    }
}

#[test]
fn defaults_and_addresses() {
    assert!(betas_by_default("0.12.0-beta.2".into()));
    assert!(!betas_by_default("0.11.0".into()));
    assert_eq!(
        releases_url(false),
        "https://api.github.com/repos/OldKrab/OpenAIDE/releases/latest"
    );
    assert_eq!(
        releases_url(true),
        "https://api.github.com/repos/OldKrab/OpenAIDE/releases?per_page=10"
    );
    assert_eq!(
        release_notes_url("0.11.0".into()).unwrap(),
        "https://github.com/OldKrab/OpenAIDE/releases/tag/v0.11.0"
    );
    assert_eq!(
        release_notes_url("0.11.0/../../evil".into()),
        Err(ReleaseError::InvalidVersion)
    );
    assert_eq!(
        installer_name("0.12.0-beta.1".into(), Platform::Android).unwrap(),
        "openaide-android-0.12.0-beta.1.apk"
    );
}

#[test]
fn remote_guidance_requires_the_matching_published_package() {
    for (platform, file) in [
        (
            Platform::MacosArm64,
            "openaide-desktop-macos-arm64-1.0.0.dmg",
        ),
        (
            Platform::VscodeWindowsX64,
            "openaide-vscode-win32-x64-1.0.0.vsix",
        ),
        (
            Platform::VscodeLinuxX64,
            "openaide-vscode-linux-x64-1.0.0.vsix",
        ),
        (
            Platform::VscodeMacosArm64,
            "openaide-vscode-darwin-arm64-1.0.0.vsix",
        ),
    ] {
        let mut data = release("1.0.0");
        let check = |data: &Value| choose_update(data.to_string(), "0.9.0".into(), platform, false);
        assert_eq!(check(&data), Err(ReleaseError::AssetMissing));
        data["assets"] = json!([asset("v1.0.0", file, 128)]);
        assert_eq!(check(&data).unwrap().unwrap().version, "1.0.0");
    }
}
