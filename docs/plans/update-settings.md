# Update settings

Putting the action beside the app or computer it affects makes it clear where
OpenAIDE will restart, even when both have updates available.

## General

- Under **App updates**, show the OpenAIDE mark, the installed version, an arrow
  to the offered version, and **Update**. Show download progress within the row
  so **Beta releases** stays in place. Allow cancellation during download.
- **Update OpenAIDE?** shows the version change, download size, what will restart
  on this device, and expandable release notes. Work on other computers continues.
- **Beta releases** applies only to this device. Turning it off keeps an installed
  beta until a newer stable release is available, as specified in
  [ADR-0087](../adr/0087-app-updates-come-from-github-releases.md).
- Under **Appearance**, use one compact System, Light, Dark selector with icons,
  a visible selection, arrow-key navigation, and reduced-motion support.

After verification the user explicitly chooses when to install or restart.
Desktop still checks for active work and connected clients before restarting
([ADR-0056](../adr/0056-native-desktop-owns-update-execution.md)).

## Remote

- Under **Connected to**, a check marks the computer in use. The local client
  remembers installed versions for the other computers as **Last seen**.
- For an active [SSH Computer](../adr/0069-ssh-computers-are-started-like-termux.md),
  **Update** replaces its App Server with the version supplied by this client.
  Review the affected clients, tasks and terminals before confirming.
- For a [paired computer](../adr/0062-remote-devices-are-app-server-clients.md),
  **How to update** explains the steps on that computer. Windows uses General,
  macOS uses the Apple Silicon DMG and VS Code uses Extensions. The release
  link opens the matching GitHub tag. The installer runs on the host.
- Protocol 5.7 adds the read-only `devices/updateInfo` request. The host checks
  stable releases for its own package. A failed check leaves availability
  unknown. Older or ambiguous hosts get general instructions and a link to
  GitHub releases. Pairing permissions stay unchanged.
- **Rename** in the computer menu sets a display name for this client. Restore
  the original from the same dialog. Forgetting clears the local name and
  last seen version. The pairing key and SSH destination stay unchanged.
