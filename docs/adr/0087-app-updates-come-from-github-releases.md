# App updates come from GitHub Releases through one shared rule

Status: accepted; supersedes the Desktop Update Feed, Desktop Update Graph, Recovery Key, and install-time revalidation of [ADR-0055](0055-desktop-updates-have-platform-release-and-recovery-keys.md), and the Pages feed and separate prerelease channel of [ADR-0058](0058-windows-updates-may-launch-before-authenticode.md)

The Windows Desktop App read a version-aware feed generated onto GitHub Pages, while the Android App asked GitHub's API for the latest release directly: two implementations of one decision, and the feed could not publish prereleases without deleting the stable one. Since [ADR-0078](0078-older-app-servers-rebuild-a-newer-chat-from-its-native-session.md) removed per-edge compatibility evidence, every feed file only said "go to the newest release", so the feed added a publish step and nothing else.

Both apps now ask the GitHub Releases API of the canonical repository and pass the response to one Rust rule (`openaide-rs/app-release`): the update is the newest published release newer than the installed version, counting prereleases only when this device has Beta Releases on. The rule never offers an older version, so turning betas off keeps an installed beta until a newer stable release exists. It accepts only the release's own installer at its immutable `releases/download/<tag>/` address with the SHA-256 digest GitHub computed; the app proves size and digest against the downloaded bytes. Each app keeps its own requests, download, and installation, and the Android App calls the rule through UniFFI like its other Rust libraries.

Windows additionally downloads the release's `.exe.sig` and hands Tauri's updater an update description built in memory (`restore_update`), so the updater still verifies the minisign signature against the compiled Release Key and requires the version signed into it to match the offered version. The unused Recovery Key path and the second request before install are gone: releases are immutable, and Android never had either.

Beta Releases is a per-device choice kept by each app, not App Server state, because the device that installs the update owns it. It defaults to on for a beta build and off for a stable one.

## Consequences

Installations from before this change only know the Pages feed. The feed keeps being published for the first stable release that contains this rule, so those installations update to it and read GitHub from then on; the feed job and its scripts are removed afterward, and Pages keeps serving that last deployment.

Unauthenticated GitHub API requests are limited to 60 per hour per address. Each app checks at most a few times a day, so this matters only behind a shared address with many devices.
