# User-Initiated Arbitrary File Opening

Status: accepted

When a user explicitly activates an Agent File Reference, Web and Desktop may open any absolute local file path in the File Viewer, including paths outside the current Project or Task Workspace. Agent File References are user-activated path-like Agent output: markdown file links, path-like inline code, and expanded tool paths. Relative locations resolve on App Server against the Task Workspace. Agent output alone never opens or reads a file; App Server mediates the user-triggered request through an opaque capability, and the Frontend does not receive raw path authority after the first open. This preserves the user's ability to inspect any file while preventing passive Agent text from becoming automatic local-file disclosure.

Project files additionally permits explicit directory browsing, filename/content search, and working-change review inside the authorized Task Workspace. These operations do not accept an alternate root or grant arbitrary-path authority. Activating a discovered file uses the existing open/handle lifecycle. Explicit Agent File References outside the workspace remain supported in the same reader and do not move the navigator root.

Relative path-like inline code becomes an Agent File Reference only after App Server confirms that it names a regular file inside the Task Workspace (`fileViewer/existingFiles`), so any file type qualifies and a name that only looks like a path stays plain code. The check runs when Chat renders Agent output, before any user action. It is bounded to the Task Workspace and returns which of the given paths exist; it reads no contents and reveals nothing outside the workspace. Absolute inline paths are still taken as written.

A reference can name a folder, since an absolute path is linked without a check. App Server answers such an open with the `directory` error, separate from `notAFile`. Project files then opens a folder inside the workspace in its tree, with its parent folders, and scrolls to it; a folder outside the workspace stays a File Tab that says it is a folder, because the tree does not move its root.
