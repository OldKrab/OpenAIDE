//! Decides which GitHub release of OpenAIDE updates an installed app.
//!
//! The Windows Desktop App and the Android App ask GitHub for releases the same way
//! and pass the response here, so one rule picks the update for both: the newest
//! published release newer than the installed version, counting prereleases only when
//! the user gets beta releases. The rule never offers an older version, so turning
//! betas off keeps an installed beta until a newer release of the allowed kind exists.
//!
//! Each app keeps its own network requests, download, verification and installation.
//! What this returns is only what GitHub claims: the installer's canonical address,
//! size and SHA-256 digest, which the app proves against the bytes it downloads.

use serde::Deserialize;

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();

const REPOSITORY: &str = "OldKrab/OpenAIDE";
/// GitHub's response is about 24 KB per release; this leaves room for long notes.
pub const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;
/// A minisign signature file is a few hundred bytes.
pub const MAX_SIGNATURE_BYTES: u64 = 4 * 1024;
const MAX_NOTES_BYTES: usize = 64 * 1024;
/// Releases with betas on: prereleases ship in runs, and the highest version wins, so
/// a fix to the stable line published after a beta does not hide the beta.
const RECENT_RELEASES: u32 = 10;

/// The app whose installer a release must carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Platform {
    Android,
    WindowsX64,
    MacosArm64,
    VscodeLinuxX64,
    VscodeWindowsX64,
    VscodeMacosArm64,
}

impl Platform {
    fn installer_name(self, version: &str) -> String {
        match self {
            Self::Android => format!("openaide-android-{version}.apk"),
            Self::WindowsX64 => format!("openaide-desktop-windows-x64-{version}.exe"),
            Self::MacosArm64 => format!("openaide-desktop-macos-arm64-{version}.dmg"),
            Self::VscodeLinuxX64 => format!("openaide-vscode-linux-x64-{version}.vsix"),
            Self::VscodeWindowsX64 => format!("openaide-vscode-win32-x64-{version}.vsix"),
            Self::VscodeMacosArm64 => format!("openaide-vscode-darwin-arm64-{version}.vsix"),
        }
    }

    fn max_installer_bytes(self) -> u64 {
        match self {
            Self::Android => 300 * 1024 * 1024,
            Self::WindowsX64
            | Self::MacosArm64
            | Self::VscodeLinuxX64
            | Self::VscodeWindowsX64
            | Self::VscodeMacosArm64 => 512 * 1024 * 1024,
        }
    }

    /// The Desktop updater verifies a minisign signature published next to the installer.
    fn has_signature_file(self) -> bool {
        self == Self::WindowsX64
    }
}

/// A release that updates this app, with what GitHub reports about its installer.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Offer {
    pub version: String,
    /// Release notes as Markdown, cut to a bounded size.
    pub notes: String,
    pub published_at: Option<String>,
    /// The immutable `releases/download/<tag>/<name>` address of the installer.
    pub url: String,
    pub size_bytes: u64,
    /// Lowercase hex SHA-256 that GitHub computed for the installer.
    pub sha256: String,
    /// The installer's signature file, for platforms whose updater verifies one.
    pub signature_url: Option<String>,
}

/// Why a release cannot be offered; [`ReleaseError::reason`] is a stable log value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Error))]
pub enum ReleaseError {
    #[error("malformed_release")]
    MalformedRelease,
    #[error("asset_missing")]
    AssetMissing,
    #[error("asset_unverified")]
    AssetUnverified,
    #[error("asset_too_large")]
    AssetTooLarge,
    #[error("invalid_version")]
    InvalidVersion,
}

impl ReleaseError {
    pub fn reason(self) -> &'static str {
        match self {
            Self::MalformedRelease => "malformed_release",
            Self::AssetMissing => "asset_missing",
            Self::AssetUnverified => "asset_unverified",
            Self::AssetTooLarge => "asset_too_large",
            Self::InvalidVersion => "invalid_version",
        }
    }
}

/// The GitHub API address to ask. With betas off, GitHub's "latest" is the newest
/// stable release; with betas on, the most recent releases of either kind.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn releases_url(betas: bool) -> String {
    if betas {
        format!("https://api.github.com/repos/{REPOSITORY}/releases?per_page={RECENT_RELEASES}")
    } else {
        format!("https://api.github.com/repos/{REPOSITORY}/releases/latest")
    }
}

/// The most bytes an app reads from [`releases_url`] before giving up.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn response_limit_bytes() -> u64 {
    MAX_RESPONSE_BYTES
}

/// Whether an install gets betas before the user chooses: a beta build keeps getting
/// betas, so someone who installed one by hand does not silently fall off the line.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn betas_by_default(installed: String) -> bool {
    Version::parse(&installed).is_some_and(|version| version.prerelease.is_some())
}

/// The release page that shows `version`'s notes.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn release_notes_url(version: String) -> Result<String, ReleaseError> {
    Version::parse(&version).ok_or(ReleaseError::InvalidVersion)?;
    Ok(format!(
        "https://github.com/{REPOSITORY}/releases/tag/v{version}"
    ))
}

/// The installer file name `platform` downloads for `version`.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn installer_name(version: String, platform: Platform) -> Result<String, ReleaseError> {
    Version::parse(&version).ok_or(ReleaseError::InvalidVersion)?;
    Ok(platform.installer_name(&version))
}

/// Picks the update from GitHub's response to [`releases_url`]: one release object or
/// a list of them. Drafts, tags that are not an OpenAIDE version, and, with betas off,
/// prereleases do not count. Returns `None` when the newest counted release is not
/// newer than `installed`; an error when it is newer but its installer cannot be trusted.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn choose_update(
    response: String,
    installed: String,
    platform: Platform,
    betas: bool,
) -> Result<Option<Offer>, ReleaseError> {
    let installed = Version::parse(&installed).ok_or(ReleaseError::InvalidVersion)?;
    let value: serde_json::Value =
        serde_json::from_str(&response).map_err(|_| ReleaseError::MalformedRelease)?;
    let releases: Vec<Release> = if value.is_array() {
        serde_json::from_value(value)
    } else {
        serde_json::from_value(value).map(|release| vec![release])
    }
    .map_err(|_| ReleaseError::MalformedRelease)?;

    let newest = releases
        .iter()
        .filter(|release| !release.draft)
        .filter_map(|release| {
            Some((
                Version::parse(release.tag_name.strip_prefix('v')?)?,
                release,
            ))
        })
        .filter(|(version, release)| betas || (!release.prerelease && version.prerelease.is_none()))
        .max_by(|(left, _), (right, _)| left.cmp(right));
    let Some((version, release)) = newest else {
        return Ok(None);
    };
    if version <= installed {
        return Ok(None);
    }
    offer(release, &version.text, platform).map(Some)
}

fn offer(release: &Release, version: &str, platform: Platform) -> Result<Offer, ReleaseError> {
    let name = platform.installer_name(version);
    let installer = release.asset(&name)?;
    let sha256 = installer
        .digest
        .as_deref()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|hex| {
            hex.len() == 64
                && hex
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        })
        .ok_or(ReleaseError::AssetUnverified)?
        .to_string();
    if installer.size == 0 || installer.size > platform.max_installer_bytes() {
        return Err(ReleaseError::AssetTooLarge);
    }
    let signature_url = if platform.has_signature_file() {
        let signature = release.asset(&format!("{name}.sig"))?;
        if signature.size == 0 || signature.size > MAX_SIGNATURE_BYTES {
            return Err(ReleaseError::AssetTooLarge);
        }
        Some(signature.browser_download_url.clone())
    } else {
        None
    };
    Ok(Offer {
        version: version.to_string(),
        notes: bounded_notes(release.body.as_deref().unwrap_or_default()),
        published_at: release
            .published_at
            .clone()
            .filter(|published| !published.is_empty()),
        url: installer.browser_download_url.clone(),
        size_bytes: installer.size,
        sha256,
        signature_url,
    })
}

fn bounded_notes(notes: &str) -> String {
    if notes.len() <= MAX_NOTES_BYTES {
        return notes.to_string();
    }
    let mut end = MAX_NOTES_BYTES;
    while !notes.is_char_boundary(end) {
        end -= 1;
    }
    notes[..end].to_string()
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    body: Option<String>,
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<Asset>,
}

impl Release {
    /// The asset `name` at the release's own immutable address, so a response cannot
    /// point a download anywhere else.
    fn asset(&self, name: &str) -> Result<&Asset, ReleaseError> {
        let asset = self
            .assets
            .iter()
            .find(|asset| asset.name == name)
            .ok_or(ReleaseError::AssetMissing)?;
        let canonical = format!(
            "https://github.com/{REPOSITORY}/releases/download/{}/{name}",
            self.tag_name
        );
        if asset.browser_download_url != canonical {
            return Err(ReleaseError::AssetUnverified);
        }
        Ok(asset)
    }
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

/// An OpenAIDE release version: `X.Y.Z` with an optional `-alpha.N`, `-beta.N` or
/// `-rc.N`. A prerelease precedes the stable version it leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Version {
    core: (u64, u64, u64),
    /// Stage (alpha 0, beta 1, rc 2) and number.
    prerelease: Option<(u8, u64)>,
    text: String,
}

impl Version {
    fn parse(text: &str) -> Option<Self> {
        let (core, prerelease) = match text.split_once('-') {
            Some((core, prerelease)) => (core, Some(prerelease)),
            None => (text, None),
        };
        let mut parts = core.split('.').map(number);
        let core = (parts.next()??, parts.next()??, parts.next()??);
        if parts.next().is_some() {
            return None;
        }
        let prerelease = match prerelease {
            None => None,
            Some(prerelease) => {
                let (stage, count) = prerelease.split_once('.')?;
                let stage = match stage {
                    "alpha" => 0,
                    "beta" => 1,
                    "rc" => 2,
                    _ => return None,
                };
                let count = number(count).filter(|count| *count > 0)?;
                Some((stage, count))
            }
        };
        Some(Self {
            core,
            prerelease,
            text: text.to_string(),
        })
    }
}

/// A decimal number without a sign or a leading zero.
fn number(text: &str) -> Option<u64> {
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    (digits && (text == "0" || !text.starts_with('0'))).then(|| text.parse().ok())?
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| match (self.prerelease, other.prerelease) {
                (None, None) => std::cmp::Ordering::Equal,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                (Some(left), Some(right)) => left.cmp(&right),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests;
