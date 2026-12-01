This directory is the `subagents/` directory of a Task as the App Server wrote it
before Subagent histories became `chat.log` files (ADR-0076 as first released): a
schema 2 `catalog.json` and one history stored as `stream.json` plus a
`chat.snapshot.<generation>` and a `chat.journal.<generation>`.

The history holds one Agent message streamed in 132 text chunks (the snapshot covers
128 of them), then two Tools whose details are inline in the stream (a Read with a
text and an inline PNG, an Execute with a recorded permission outcome), an in-progress
plan and a final chunk. Journal frame 3 carries five operations. The files were
captured from the `Store` API at `0f9a833e` and are stored as bytes so the migration
to `chat.log` is tested against the released format.
