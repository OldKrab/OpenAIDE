# Chat Resolves File References on App Server

Status: accepted

Chat links a path the Agent wrote only after App Server says what it names in the Task Workspace. Before this change, Chat asked `fileViewer/existingFiles` whether a relative path in inline code existed exactly as written, and linked an absolute path on its shape alone. Agents usually write a file's name without its folder (`Composer.tsx`, `task.json:12`), write `~/` paths, name folders, and mention paths in plain sentences. Across 34 Tasks of real use, about 280 file names in inline code were written without their folder and stayed unlinked, no path in plain text was linked at all, and absolute strings such as `/api/me` that name no file were links. Opening a path stays a user action ([ADR-0033](0033-user-initiated-arbitrary-file-opening.md)).

## Choice

- **Request.** Chat sends the path-shaped words of a message to `fileViewer/resolveReferences` with the Task, up to 100 per request. App Server Protocol 5.1 adds the method; App Server keeps `fileViewer/existingFiles` for older clients. A newer client never meets an older App Server, since App Server refuses a newer minor version ([ADR-0062](0062-remote-devices-are-app-server-clients.md)).
- **As written first.** An absolute path, a `~/` path under App Server's home folder, or a path relative to the Task Workspace names what exists there. A relative path never leaves the Task Workspace, through `..` or a symbolic link. A folder outside the Task Workspace is not a match, because the File Viewer cannot browse it.
- **Then by its end.** Otherwise App Server lists the Task Workspace once for the request and matches every file and folder whose path ends with the reference at a `/` boundary, so `model.rs` and `task_journal/model.rs` match `src/storage/task_journal/model.rs` and `del.rs` does not. The listing follows the repository's ignore rules, skips symbolic links, and stops after 20,000 entries or 2 seconds. A path written in full still names an ignored file.
- **Order and size.** Matches come most recently modified first, then the shorter path, then alphabetically, because the file the Agent just mentioned is usually one it just changed. An answer carries at most 20 matches and the total.
- **Presentation.** One match is a link. Several open a chooser at the reference: a menu on a computer and a bottom sheet on a phone, with each file's folder and change time, and a last line counting the files not sent. A path that names nothing, and one waiting for its answer, stays text.
- **Plain text.** In replies and thoughts, a word with a `/` or a short extension is a candidate once the message has finished streaming. Web addresses, email addresses and numbers are not.
- **Which folder opens.** A tap in Chat switches the file panel back to the Task Workspace before opening, since the reference was resolved there.

## Considered Options

- **Keep matching on the client.** The Composer's `@` file index has the paths, but it is built on demand for the Composer, has no bound, and is not available where Chat renders.
- **Keep a listing cache on App Server.** Faster repeated answers, but a cache needs invalidation as the Agent creates and moves files. Requests are batched and rare, so each lists once.
- **Link the first match only.** Simple, but with several same-named files (`index.html`, `.env`) it opens a file the Agent did not mean without saying so.

## Consequences

- A path appears as text and becomes a link when the answer arrives. A path that named nothing is asked again after 15 seconds, since the Agent may create the file after mentioning it.
- A Task Workspace larger than the listing bound may miss matches for a bare name; the answer says the listing was cut short.
- App Server logs `file_references_started` and `file_references_completed` with counts of exact, single, several and missing answers, the entries listed, and whether the listing was cut short, never the paths. Frontend logs `file_references_*` per request and `file_reference_chooser_opened` and `file_reference_chosen` with counts and the chosen rank.
