# Release policy

OpenAIDE release versions are deliberately narrower than general Semantic
Versioning. A version must be either `X.Y.Z` or
`X.Y.Z-(alpha|beta|rc).N`, where `N` starts at 1. Every new version must be
greater than the current package version and every existing release tag.

Until version 1.0, minor releases may contain documented breaking changes and
patch releases remain backward-compatible bug and security fixes. Prereleases
are testing builds. They may contain incomplete behavior, change APIs or storage
without migration support, and must not be presented as stable.

## Repository requirements

- Product changes reach `main` through reviewed pull requests. The automated
  release-version commit is the only direct-push exception.
- Require `TypeScript and protocol checks`, `Rust format, lint, and tests`,
  `JavaScript and TypeScript tests`, `Task Chat smoke tests`, and
  `Production build` on pull requests.
- Allow the release GitHub App to push the automated version commit and tag.
- Enable **immutable releases** in repository settings. The release workflow
  stops before registry publication if GitHub does not report the canonical
  release as immutable.
- Configure `RELEASE_APP_CLIENT_ID` and `RELEASE_APP_PRIVATE_KEY`. Stable
  registry publication also requires `VSCE_PAT` and `OVSX_PAT` as repository or
  organization secrets. `RELEASE_APP_ID` is obsolete and should be removed.
- Generated App Server Protocol bindings must be committed and current.

The workflows pin Node, Rust, publishing tools, and third-party actions. Cargo
release builds use the committed lockfile. Dependency/toolchain pin updates are
normal reviewed changes, not release-time downloads of an unspecified latest
version.

## Release build caches

**Warm Release Caches** runs on `main` when Rust dependency manifests, lockfiles,
the pinned toolchain or the cache workflow change. It also runs Mondays and
Thursdays at 04:37 UTC to keep dependencies in use between releases. To refill
caches after an eviction or a long pause, run that workflow manually on `main`.
There is no need to run it before cutting a release.

Each target restores its Rust dependencies using the same setup as the release.
An exact match skips compilation in the maintenance job. A partial match or
miss builds the target and lets the cache action save the dependencies.
Maintenance has no signing keys and publishes no artifacts. The existing
pruning workflow removes superseded entries after maintenance.

Release tags can read `main` caches. They skip npm caching and never save Rust
caches because other tags cannot reuse them. Releases always build and verify
the tagged code, even with an empty cache. For a slow build, check the Rust
cache restore log for the target and compare its key with the last maintenance
run on the same runner platform.

## Open VSX setup

OpenAIDE publishes prereleases through Open VSX's native prerelease channel.
Stable releases are published to Open VSX and the VS Code Marketplace. Do not
backfill `0.0.1`.

Before that release:

1. Create an [Eclipse account](https://accounts.eclipse.org/user/register), sign
   in to [Open VSX](https://open-vsx.org/), connect the same GitHub and Eclipse
   accounts, and accept the Publisher Agreement from the Open VSX profile page.
2. Generate a dedicated CI token from the
   [Open VSX token settings](https://open-vsx.org/user-settings/tokens).
3. With that token available locally as `OVSX_PAT`, run
   `npm exec -- ovsx create-namespace openaide`, then
   [claim namespace ownership](https://github.com/EclipseFdn/open-vsx.org/wiki/Managing-Namespaces).
4. Run `gh secret set OVSX_PAT` and enter the token at the hidden prompt. Never
   pass it in command arguments or commit it to a file.

## Creating a release

1. Confirm that `main` contains exactly the changes to release. Choose a new
   OpenAIDE version without a `v` prefix, such as `0.0.2-beta.1` or `0.0.2`.
2. For a stable release, have the release agent inspect the changes since the
   previous stable release, including everything its prereleases shipped, and
   write concise, user-facing Markdown for this release. The previous stable
   release is the first one listed by
   `gh release list --exclude-drafts --exclude-pre-releases --limit 1`. Pass
   the final notes directly to `Version Bump`; they are not prepared, reviewed,
   or committed as a separate repository file. A prerelease needs no written
   notes; pass them only when testers must act on something, such as an App
   Server Protocol major change.
3. Run `Version Bump` on `main` in GitHub Actions, or dispatch it with:

   ```sh
   # Prerelease: notes list the pull requests merged since the previous release.
   gh workflow run version-bump.yml --ref main -f version=0.0.2-beta.1

   # Stable release: written notes are required.
   gh workflow run version-bump.yml --ref main \
     -f version=0.0.2 \
     -f release_notes="$RELEASE_NOTES"
   ```

4. `Version Bump` is serialized and cannot be cancelled in progress. It checks
   that the exact checked-out `main` commit has a completed successful CI push
   run and validates the monotonic version and any written release notes. For
   a prerelease without written notes, it asks GitHub to generate the list of
   pull requests merged since the previous canonical release and fails if that
   list is empty. The workflow uses those exact notes for the version commit,
   every GitHub Release, and the stable extension changelog; prereleases do not
   add changelog entries.
   It then updates the root package and lockfile, creates the explicit tag, and
   atomically pushes the `main` update and tag.
5. The tag starts `Release`. It rejects tags not reachable from `main`, then
   builds Linux x64, Windows x64, and macOS Apple Silicon VSIX packages plus
   self-contained Windows x64 and macOS Apple Silicon desktop installers, a signed
   Android APK and its ARM64 Termux runtime, and a Linux x64 App Server archive
   holding the same static executable as the Linux VSIX, while
   normal CI validates the exact version commit. Publication requires both to
   succeed; the release workflow does not repeat the CI suite. Prerelease
   packages carry the registry's native prerelease metadata. Each VSIX runner
   inspects the packaged files and exercises its bundled App Server through
   startup and graceful JSON-RPC shutdown before upload. Desktop builds verify
   that Tauri bundled the exact App Server binary built for that platform.
6. The workflow creates a draft GitHub Release, attaches the complete verified
   asset set, publishes the draft, and verifies immutability. Windows Desktop
   installers are unsigned until Authenticode signing is configured. macOS
   Desktop bundles are ad-hoc signed until Developer ID signing and Apple
   notarization are configured. Users must explicitly approve these preview
   installers with the operating system. This GitHub Release is
   the canonical release. Every
   release then reconciles the same downloaded bytes with Open VSX; stable
   releases also reconcile them with the VS Code Marketplace. The Windows
   Desktop and Android apps find updates in GitHub Releases themselves
   (ADR-0087), so publishing the release makes it an update; a prerelease
   reaches only devices with **Get beta releases** on. Stable releases still
   deploy the Pages update feed that older Windows installations read, until
   the bridge release named in the feed job's TODO.
7. Confirm that the Release workflow completed successfully. No manual rebuild
   or replacement of its assets is permitted.

The root `package.json` is the release-version source of truth. VSIX and Desktop
package, Cargo, lockfile, and Tauri manifests stamped only during artifact
creation stay at `0.0.0` in source and must not be updated by hand.

Android builds read the same root version and pin one-tap installation to the matching
canonical release's `openaide-app-server-android-arm64-VERSION.tar.gz` asset and GitHub
SHA-256 digest. Releases up to 0.9.0 published it as `openaide-termux-arm64.tar.gz`.
Canonical publication requires `OPENAIDE_ANDROID_DEBUG_KEYSTORE` and
`OPENAIDE_ANDROID_DEBUG_KEYSTORE_PASSWORD`; it must not substitute a temporary key
or omit the APK. Android APK and runtime assets are attached before the draft is
published, never added to an immutable release afterward.

## macOS runner availability

One Apple Silicon runner builds the macOS App Server, packages and checks the
VSIX, and builds and verifies the desktop installer. Both packages use the
same staged executable. When Desktop is selected, the job also needs the
Linux App Server for its SSH checksum. A macOS-only VSIX build can skip Linux.

**Retry Release on Mac Capacity Failure** checks the latest tagged release
every 15 minutes. It reruns the macOS job and its dependents only if GitHub
explicitly reported a runner acquisition failure, the job acquired no runner,
no steps started, and every other job succeeded or was skipped. The release
keeps its original tag, commit and successful artifacts. Compilation, signing,
test and publication errors require investigation.

Minimum waits after consecutive failures are 15 minutes, 30 minutes, 1 hour,
2 hours, 4 hours and 8 hours. Actual starts depend on the schedule and runner
availability. Manual retries count toward the seven-attempt limit. A final
capacity failure raises a GitHub Actions error. Automatic recovery also stops
when a newer release starts or the run is 48 hours old. To stop pending
automatic retries, disable the recovery workflow in Actions.

## Recovery and registry reconciliation

GitHub assets and registry packages are immutable release facts. A bad artifact
requires a new patch or prerelease version; for example, replace a bad
`0.0.2-beta.1` with `0.0.2-beta.2`.

Tags without a published immutable GitHub Release are failed or incomplete
release attempts, not changelog baselines. If registry publication was merely
interrupted, run **Reconcile Release Registries** with the existing version. It
downloads the immutable GitHub assets
and handles each applicable target independently. Prereleases reconcile only
Open VSX; stable releases reconcile both registries:

- missing package: publish it;
- same version, target, and SHA-256: skip successfully;
- same version and target with a different SHA-256: fail without publishing.

Publisher acceptance completes a missing-package attempt. The reconciler checks
all target digests before publishing, then submits missing platform packages in
parallel. It does not wait for eventually consistent registry indexing or
security scans after publication; a later run verifies the published SHA-256
and fills any target whose earlier publication was interrupted. Recovery
validates the requested release at its immutable tag, then uses the current
reviewed reconciler from `main` so publishing fixes can recover older releases
without rebuilding or changing their assets.

This recovery path resumes incomplete publication; it never rebuilds a release.
