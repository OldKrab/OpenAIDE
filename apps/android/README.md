# OpenAIDE Android

The Android app renders the shared Frontend in a WebView and works in one of two ways.
Paired with a **Remote computer**, it is a client of that computer's App Server
([ADR-0062](../../docs/adr/0062-remote-devices-are-app-server-clients.md)): the Frontend
ships in the APK, and execution, projects and authentication stay on the computer.
On **This phone**, it is a client of an App Server running in Termux, started and
reached the way an App Shell on a computer starts and reaches its own; the App Server,
ACP integration, projects and agent authentication stay in Termux. In both modes the
Frontend ships in the APK. Neither mode embeds a standalone execution environment.

## Connections and background work

Choose **This phone** or **Remote computer** once. Connection settings are
available under **Settings → Remote**, with a launcher shortcut
and notification action as recovery paths. There is no persistent native footer. The last connection is
remembered; changing it never migrates or resubmits tasks. Save unsent drafts before
switching. Local work retains its background protection when switching to remote.

Offline, full-screen setup guides Termux installation, one-time command access,
automatic compatibility checks, workspace installation and agent sign-in. It uses
OpenAIDE styling, large touch targets, inline progress/errors and system light/dark appearance,
not a list of Android debug dialogs. **Advanced** contains the setup check and
diagnostics. Android permission grants, initial Termux initialization and agent
sign-in still require user interaction. Local work needs one agent installed in
Termux: Codex or Claude. Dependency installation adds a pinned Termux-compatible
release of each agent that is missing; it does not replace an existing user
installation.

A remote computer needs no address, account or password. On the computer, open
**Settings → Remote → Show code**; on the phone, choose **Remote computer** and scan
the QR code with the camera or paste its text. A code works once and for a few
minutes. Pairing makes the computer trust this phone's key; the
phone keeps its private key encrypted with Android Keystore and remembers the computer's
key and name. Any client of that computer can remove the phone under **Settings → Remote**.

The paired connection is end-to-end encrypted between the two keys by
[iroh](https://www.iroh.computer). It uses a direct path when the networks allow one
and otherwise a public relay that sees only ciphertext. A computer that uses an Own
Relay shows a code that names it, with a password; the phone keeps that line encrypted
with the computer and dials the computer only through that relay
([ADR-0085](../../docs/adr/0085-a-computer-can-use-its-own-relay.md)). The WebView loads the bundled
Frontend from a gateway inside the app, on `127.0.0.1:5475` for a paired computer and
`127.0.0.1:5476` for this phone, so each workspace keeps its own stored drafts and
preferences. The gateway carries App Server requests to the App Server, one stream
per request to the computer, and answers only requests that hold the per-process
cookie given to the app's own WebView. A lost connection is
reopened on the next request, and the Frontend's resumable session continues from
where it stopped. Android stops a hidden app's network within seconds, and the
connection library cannot observe that on Android, so the app does not wait for
the old endpoint to recover: after more than a few seconds off screen it binds a
new one on return, dials the relay the computer was last reached through, and
makes up to three attempts within 24 seconds before reporting the computer as
unreachable. While hidden it makes one attempt per request and no more. The computer must be running OpenAIDE; the phone and the computer
must speak the same App Server Protocol major version.

## SSH computers

An **SSH computer** is a Linux x64 computer the phone signs in to over SSH and starts
OpenAIDE on, as Desktop does ([ADR-0069](../../docs/adr/0069-ssh-computers-are-started-like-termux.md)).
Nothing needs to be installed there first. Add one from **Settings → Remote → Add SSH
computer** or the first setup screen, as `user@host` or `user@host:port`. The phone
shows the computer's host key fingerprint once to accept; that key is then pinned,
and a different one blocks the connection until the computer is forgotten and added
again. The phone has its own SSH key, an ed25519 key kept encrypted with Android
Keystore like its pairing key, and shows its public key to add to
`~/.ssh/authorized_keys` there. Instead, a password may be entered once and the phone
adds the key itself; the password is not kept. Jump hosts and SSH configuration files
are not used.

The SSH client is the `openaide-rs/android-ssh` Rust library, which runs the same
launcher as Desktop. On first use of a version, the phone downloads the canonical
`openaide-app-server-linux-x64-VERSION.tar.gz` release, keeps the binary only if its
SHA-256 is the one built into the APK, and uploads it over SSH. The App Server there
stays running under its keeper while agents work, so work continues with the phone
locked or the app closed; **Stop** in Settings ends the keeper. When the computer runs
an App Server too old for this app, the phone asks before replacing it, because
replacing it interrupts every other app using it. The WebView loads the Frontend from
`127.0.0.1:5477`; the gateway carries each request through the SSH forward with the
App Server's token, which never reaches the WebView. The background service watches
that App Server's Tasks for notifications, as it watches local ones.

Opening the local workspace runs the App Server in Termux in its handoff mode: it
attaches to the server already serving the state or launches one, and prints its
loopback address and per-process token. The app keeps that token in memory, never
gives it to the WebView, and adds it to each request the gateway carries. The app is
itself a client of the server and sends a heartbeat while its process lives. The
App Server stops as it does on a computer: after its last client has left. Closing
the view with background work enabled keeps the app's process, and so the server,
alive while agents work; once the app is gone, the server ends. There is no
supervisor and no start after reboot: opening OpenAIDE starts the server again.
A server that stopped while the workspace was open is started again by the next request.

The Android service reads metadata-only task counts from the App Server as that
same client, independently of WebView. Active local work holds a bounded, renewed wake lock; idle work releases it.
When the view is hidden and local work becomes idle, monitoring stops. A short
settling period protects a send immediately followed by screen lock. Temporary
status failures have a two-minute recovery grace, followed by a visible recovery
notification rather than an unbounded wake lock. The same task reads carry each Task's
attention event: a task that finishes or needs you while the app is hidden gets its own
notification, which opens that task.

With a paired computer, the same service keeps a watch on the computer's attention
events instead, so its tasks notify too. It holds no wake lock and does not stop when
idle: one `taskAttention/wait` stays open over the paired connection, and the computer
answers when the set changes or after 25 seconds. Its notification shows **Connected**,
**Reconnecting…**, or why it stopped (phone removed, versions differ, computer too old).
**Turn off** ends it, as for local work; Settings shows the same switch as **Task notifications** while a computer is in use. A lost connection is retried at once, then at
growing intervals up to a minute; while the phone sleeps, retries wait until Android
next lets the app run. There is no push service: notifications stop when the app
process is gone.

While you work on a computer from multiple OpenAIDE clients, only the client you
used most recently can alert you about its tasks. This includes questions,
permission requests, completions, stops and failures. After two minutes of
inactivity, new events can notify on all enabled clients again.

Hidden WebView timers pause; returning resumes the existing transport and draft.
Idle foreground checks run less frequently, status reads coalesce, and ordinary
browser console output is not copied into Android diagnostics. Background safety
does not depend on rendering the chat or keeping its WebView awake.

The installer obtains the runtime URL and SHA-256 automatically from the canonical
`v<APK version>` release in `OldKrab/OpenAIDE`, checks the exact artifact URL and digest,
and verifies the archive before extraction. Users do not enter checksums or package lists.
The canonical release includes the signed APK and matching
`openaide-app-server-android-arm64-VERSION.tar.gz` asset together, enabling fresh-phone one-tap installation. Until that version is published,
the app reports an unavailable download without installing unverified content.

A test build can carry the archive instead, so local work can be tried before its
version is published: `gradle -PopenaideBundledRuntime=/path/to/openaide-app-server-android-arm64.tar.gz`.
CI does this for every build that is not a release. Termux cannot read the app's
files, so setup hands the archive over on loopback at a random, short-lived address,
and the installer accepts it only with the digest fixed when the APK was built. Such
a build expects exactly its own archive, so installing a newer test APK replaces the
runtime even when the version number is unchanged.
The runtime is the App Server binary and a `VERSION` file, and must be the app's own
version. After an app update, setup offers the matching runtime; installing it stops
a server left running from the old one and replaces the runtime directory. Tasks and
history live in the state directory beside it and are kept.

## Install

Use Android 8 or newer and Termux 0.118 or newer with Node.js, npm, Git and at least
one agent command that works in Termux: `codex` or `claude`. The managed Codex
integration pins Codex 0.153.3; use a compatible Termux build. Neither agent
publishes an Android build, so setup installs one that runs in Termux when it is
missing. Codex is a pinned community build. Claude Code ships only as a glibc binary:
setup installs the binary of the Claude SDK version the app's Claude adapter
runtime lockfile pins, keeps it in `$PREFIX/opt/openaide-claude`, and installs a `claude`
command that starts it with Termux's glibc packages. Two things make it behave like
any other program there. The binary names Termux's glibc loader, written into unused
padding because tools that move the file's contents break it; started as an argument
of the loader instead, its built-in `grep` and `find` fail. And one `LD_PRELOAD` path
gives Claude the glibc build of `termux-exec` and the Android programs it starts the
ordinary one, so `#!/usr/bin/env` scripts run from its shell. The adapter is pointed
at that command instead of its bundled runtime. A phone that cannot start the binary
keeps working with Codex; the step that failed is in
`~/.local/share/openaide-android/install.log`. Authenticate the agent in Termux.
The runtime artifact currently targets ARM64 phones only.

1. Run the **Android** GitHub Actions workflow with **Include the App Servers** checked.
2. Download and unzip the `app-server-android-arm64` and `android` artifacts, and
   install `openaide-android.apk`.
3. Transfer `openaide-app-server-android-arm64.tar.gz` into Termux and extract it:

   ```sh
   mkdir -p ~/.local/share/openaide-android
   tar -xzf openaide-app-server-android-arm64.tar.gz -C ~/.local/share/openaide-android
   ```

4. Set `allow-external-apps=true` in `~/.termux/termux.properties`. This allows
   apps granted Termux's command permission to execute commands in Termux.
5. Open OpenAIDE, choose **This phone**, and follow the one-time setup.
   Later launches connect automatically. Use **Advanced → Check this phone**
   if Android no longer prompts.

The APK sends its bundled scripts through Intent stdin; it does not need access to
Termux's private directory. The App Server binds a loopback port of its own choosing
and accepts only its per-process token, which reaches the app in the start command's
result. No agent credential is copied into the APK. App backup is disabled.

A command started from another app does not get the `termux-exec` library that a
Termux terminal preloads, so the start script sets it: without it the server cannot
start an adapter through `npx`, and agents cannot run `#!/usr/bin/env` scripts.

Android may kill Termux processes; return to OpenAIDE to start the server again.
To stop it explicitly, close OpenAIDE or stop its process in Termux.

Logs: `~/.local/share/openaide-android/state/launcher.log`. A development build
installed beside the app with an application id suffix keeps its runtime and state in
its own folder, `openaide-android-<suffix>`, so the two never share a server. State is kept beside
the runtime directory so replacing runtime files does not delete task history.

## Build and validation

Use JDK 17, Gradle 8.13, Android SDK 35 and NDK 27.2.12479018, and Rust with the
`aarch64-linux-android` target: the build compiles the SSH library and the Remote
Device node and generates their Kotlin bindings. The APK ships the shared Frontend, so build it first:

```sh
npm run build:typescript-deps && npm run build --workspace openaide-frontend
gradle -p apps/android testDebugUnitTest lintDebug assembleDebug
```

The APK is built for ARM64 only. The Remote Device node, which carries iroh, adds about 14 MB.

A release pins the published Linux App Server with `-PopenaideSshAppServerSha256=HEX`;
a build with neither property leaves SSH computers out. CI test builds carry the
Linux App Server built from the same commit, about 48 MB more. A local test build can
carry an archive too, with the version its binary reports:
`gradle -PopenaideSshAppServerArchive=/path/to/openaide-app-server-linux-x64.tar.gz -PopenaideSshAppServerVersion=0.0.0 assembleDebug`.

A CI run that includes the App Servers also cross-compiles the App Server with the
Android NDK and packages it as the Termux runtime.
A pull request that touches the Android app, `android-ssh`, `android-remote`, `remote-client`
or `remote-core` runs the
Android unit tests and lint and compiles the instrumentation tests; it builds no APK and
uploads only its unit/lint reports, as `android-apk-diagnostics`, when it fails. The shared
Frontend and transport tests run in `ci.yml` on every pull request. Device tests still
require a configured phone; CI compilation is not a substitute for executing them via ADB.
A push builds nothing. Only a manual run of the Android workflow (or of Build artifacts
with Android selected) and a release build the APK. With the persistent signing secrets
configured, a manual run produces `android/openaide-android.apk`, a non-debuggable user
build signed with the stable key, and also the unzipped `openaide-android.apk` artifact,
which a phone can install from its link. A run that includes the App Servers also uploads
the ARM64 Termux runtime as `app-server-android-arm64`. Runs without the secrets upload no
APK, since a per-runner debug key cannot update an
installed app. Store distribution still needs
its own signing/review process; the current persistent development certificate is
retained for in-place updates on existing test phones.
The canonical Release workflow also requires a signed user APK and matching runtime
before publishing its immutable draft. The APK takes its version from root `package.json`;
its sideload version code is `major * 1000000 + minor * 1000 + patch`. Prereleases
share their base version code; Play Store distribution is not configured.

For installable updates, configure repository secrets
`OPENAIDE_ANDROID_DEBUG_KEYSTORE` (base64-encoded PKCS12, alias `openaide-debug`)
and `OPENAIDE_ANDROID_DEBUG_KEYSTORE_PASSWORD`. Keep the signing key private and
backed up. These secrets sign user builds. Debug and device-test APKs use a temporary
debug key; subsequent debug APKs may require uninstalling the previous app. Without
the secrets, CI does not publish a user APK. Switching from the initial
temporary key requires a one-time reinstall; Termux task history is unaffected,
and the phone must be paired with its computer again.

On a device, verify permission denial and grant, first startup, authenticated
task creation, streaming, tool approvals, attachments, Back navigation, rotation,
reconnection, and recovery after Termux is stopped. APK compilation alone does
not establish working Codex execution on Android.

Push notifications after the app process is gone and automatic runtime-update application
are not implemented; app updates are described in [App updates](#app-updates). Shared task and settings behavior stays
in the existing Frontend and App Server.

Android Back navigates page history, then backgrounds the app. Returning wakes
the existing transport rather than reloading the page, preserving unsent drafts.
Stalled HTTP uploads retry the same sequenced frame, not a new user command.

Background mode uses a foreground service and a task-aware partial wake lock, with a visible
notification and **Turn off** action. It keeps the CPU awake, not the screen, and
uses additional battery. Enable unrestricted battery use for **both OpenAIDE and
Termux** in Android settings; Doze, vendor restrictions, force-stop, reboot or
memory pressure can still interrupt execution. This is not a guarantee against
Android killing processes. Turning off background mode releases protection; it
does not cancel tasks or stop the Termux server. The service uses the `specialUse`
type for user-enabled local agent execution and for the paired-computer watch, which
requires review before store distribution.

Use **Settings → Remote** (or long-press the launcher icon
and choose **App settings**) for setup, battery controls and
**Advanced → Share diagnostics**. In the workspace, the same log is in
**Settings → Troubleshooting → Logs from this phone → Share**.
Logs include picker readability/delivery and WebView error
metadata, but exclude file names, URLs, message content and secrets.
To explain a missing Task notification, they record each new attention event as
shown, blocked (app or channel), suppressed (startup baseline or in sight) or
withdrawn, the notification permission answer, and why background work stopped.
The paired-computer watch records `remote_attention` when it starts, when it first
watches, each persisting retry with its cause, and how it ended.

Downloads the workspace starts (File Viewer, sent files, support exports) are
fetched again by the app through its gateway and saved to Downloads; Android 8–9
asks where to save instead of requiring a storage permission. The WebView saves
nothing itself, and only downloads from the workspace's own origin are accepted.
The gateway cookie stays in the app, so the system download manager is not used.
Diagnostics record each download's outcome and duration, not its name or URL.

The Android document and photo pickers grant access only to selected, readable
`content:` URIs. The WebView resource policy allows those exact documents while continuing
to block arbitrary providers, local files and external network resources.

A WebView never opens the camera for a file input, so the app does it for the
composer's **Take photo**, an image input with `capture`. The camera writes the
photo to the app's cache through the app's own provider, and it is delivered as
a selected document. Android refuses the camera to an app that declares the camera
permission (pairing scans with it) until that permission is granted, so Take photo
asks for it; **Attach images** opens the photo picker, or the document picker on
a phone without one, and never asks.

Existing Codex sessions are grouped by their original working directory. A CLI
session started in Termux home appears under the home Project, even if commands
later operate inside a repository. Add that original folder as a Project to find
the session; changing command working directories does not move its history.

Termux API: https://github.com/termux/termux-app/wiki/RUN_COMMAND-Intent

## Shell boundary

Connection is a shell-owned submenu in shared Settings. It reuses the existing
Settings navigation, typography, rows, switches and forms; ordinary browsers and
other app shells keep their existing Settings UI. Selecting a workspace previews
its options; an explicit Connect action verifies and switches the connection.

The Android Web Shell advertises a narrow typed capability through a versioned
user-agent token. Native code transfers a message port only to the main frame of
the selected origin, and checks the visible Activity and exact Connection settings
route on every command. Commands are fixed actions, not arbitrary shell scripts.
Remote workspaces cannot run local setup or change local power preferences; the
user must first switch to this phone, which replaces the remote document and port.
Keys are never returned in settings snapshots. The workspace does not get
an `addJavascriptInterface` object. Pairing itself happens in the offline setup
Activity, because it must work before any workspace is reachable.

Offline onboarding and connection recovery retain a separate, non-exported Activity
because shared Settings requires a reachable workspace. Its JavaScript interface
is present **only** in the offline setup WebView, which serves three exact APK-owned
assets, rejects all other resources/navigation, disables file/provider access, and
applies a CSP that forbids network requests, frames and inline scripts. The camera
scanner is a separate native screen that returns only the code's text. See
[Android WebView bridge security guidance](https://developer.android.com/privacy-and-security/risks/insecure-webview-native-bridges).

## App updates

The app updates itself from GitHub Releases through the release rule it shares with
the Windows Desktop App (`openaide-rs/app-release`, ADR-0087): the newest published
release newer than the installed version. Prereleases count only when **Get beta
releases** is on in Settings → Updates; that choice is saved on the phone, starts on
for a beta build, and turning it off never offers an older version. Drafts are never
offered. It checks when it starts, at most every 12 hours, and
once a day while closed, through a persisted `JobScheduler` job. A newer version
posts one notification; tapping it opens Settings → General → Updates. Nothing is
downloaded or installed until the user taps there.

The release must carry `openaide-android-<version>.apk` at its canonical download
address with a GitHub `sha256` digest. The app streams it to its cache, checks the
size and digest, then checks that the archive's package, version and signing
certificate match the installed app before offering Install. Install hands the APK
to Android's package installer. Android asks once for **Install unknown apps**, and
may ask to confirm the update; Android 12 and newer can skip that confirmation.
Debug and side-by-side builds show updates as unavailable, because their package
or signature differs from the release.

Only the APK is replaced. The App Server in Termux keeps running; when the new
app opens, setup offers the matching runtime as it does after a manual update.
A phone that uses a paired computer never downloads a runtime. Each check,
download, install and notification logs `app_update_*` start and terminal events
with the version, outcome and a classified reason.

## Device validation

System Back gives the shared UI first refusal: dismiss the top popup or drawer,
return from a Settings section to its index, then return to the workspace. Closing
Settings does not push another copy of the previous workspace into history. Android
13+ uses the platform Back callback; older versions retain the Activity callback.
A rightward swipe that starts anywhere on the workspace opens navigation, because
with gesture navigation Android keeps both screen edges for its own Back and never
passes an edge swipe to the page. Swipes that start on dialogs, text fields, drag
grips, opt-out pages such as the terminal, or content scrolled sideways stay with
that content. Vertical scrolling and zooming stay with the browser. Touch handling
is set on the actual scrolling surfaces, not only their parent shell.

With a debug APK, run `node apps/android/scripts/check-navigation-device.mjs` after
forwarding WebView DevTools to port 9222. It checks real Android Back presses, the
Settings hierarchy, repeated renderer touch swipes and the wide navigation layout.
Keep OpenAIDE unlocked and visible. `--renderer-only` avoids all system key input
and checks the renderer Back event instead; it is not a physical Back-button test.

`DeviceChecks` exercises native status reads from the local App Server, the gateway's
refusal of requests without the shell's cookie, the real Termux PendingIntent callback, selected-image and captured-photo result delivery,
Android wake-lock release and offline setup network isolation. Build the instrumentation APK and run:

```sh
adb shell am instrument -w -r -e class io.openaide.android.DeviceChecks \
  io.openaide.android.test/android.test.InstrumentationTestRunner
```

The checks require an initialized local installation; they do not submit paid agent
prompts. All generated artifacts remain ignored.

For power validation, test both active and idle states, lock/unlock, forced Doze,
launcher crashes, opening without a terminal UI, and restored connectivity. Restore
`dumpsys deviceidle unforce` and `dumpsys battery reset` after forced-idle tests.
A short successful test is not proof of overnight survival or a battery benchmark.

Run `node --test apps/android/scripts/setup-ui.test.mjs` for guided setup interactions,
pairing screens and error rendering, and the frontend `ConnectionSettings`
and `androidConnectionSettings` tests for default/Android composition. Verify the
rendered workspace and setup at narrow/wide sizes in light/dark themes on an unlocked
device before release. A passing DOM or instrumentation test is not visual approval.

With a debug APK and the local workspace open, forward the app's WebView DevTools
socket to port 9222 and run `node apps/android/scripts/check-settings-device.mjs`.
It opens the shared Connection submenu, changes and restores the native background
preference, and verifies the workspace document survives without opening a separate
Activity or receiving the offline setup JavaScript interface. The script restores
the previous workspace route and does not send agent messages.
