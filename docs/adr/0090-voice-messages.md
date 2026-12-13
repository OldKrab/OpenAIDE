# Voice Messages

Status: accepted; extends [ADR-0075](0075-chat-images-are-references.md) and [ADR-0080](0080-composer-images-upload-before-send.md) to audio

A user can record a voice message in the Composer and send it to an Agent model that hears audio, and the Chat keeps a player for it. ACP carries audio as an `audio` prompt content block, and Codex passes audio to a model whose `inputModalities` list it. Before this change OpenAIDE had no way to record audio, refused audio attachments because no built-in Agent advertised audio prompts, and turned any audio it met in Chat into an unsupported part.

## Choice

- **Recording.** The Composer shows a mic beside Send when the Task's audio capability is on, the App Shell uploads files, and the browser can record. Recording uses the platform's `MediaRecorder` in its default audio container (WebM or Ogg with Opus in Chromium and Firefox, MP4 with AAC in Safari) at a requested 32 kbit/s, so a minute is about 240 KB. A recording ends at ten minutes. Finishing a recording adds a voice tile to the draft that plays and seeks it before Send; review before Send was preferred to sending on stop, because a turn costs more than a tap and a voice message can go with text.
- **Upload.** The tile uploads at once through the upload route with `X-OpenAIDE-Upload-Kind: audio`, with the same progress, Retry, and Send holding as an Image. App Server reads the container from the first bytes and accepts WebM, Ogg, MP4, WAV, and MP3 up to 25 MiB; the client's file name and declared type are not trusted. The upload becomes a pre-Send handle of kind Audio.
- **Send.** App Server reads the file once and produces an `audio` attachment labelled **Voice message**. The Agent receives an ACP `audio` block with the bytes and media type. A message with a voice message requires the Task's audio capability, checked in the same validation pass as Images.
- **Storage.** Chat stores a reference: the recording's id, media type, and size. The bytes live in the Task's content-addressed media store beside Chat images, under the id that is the SHA-256 of the bytes, with the same write order, sweep, and deletion. The directory keeps its `images` name, so no Task directory has to move.
- **Loading.** `task/audio` returns one recording of one Task by id as base64, with the access check `task/image` uses, over the existing connection in every App Shell. Frontend loads a voice message when it is shown, decodes it once for the waveform and duration, and keeps it in a bounded in-memory cache; an id never changes meaning, so a cached recording is never revalidated. Neither the waveform nor the duration is stored: computing them from the bytes gives one path for messages sent here and messages replayed from a Native Session.
- **Capability per model.** At initialize App Server advertises `_meta.openaide.modelInputModalities`. An adapter that supports it puts `_meta.openaide.inputModalities` on each value of its model configuration option. The Task's audio capability is the Agent's ACP audio prompt capability, narrowed by the selected model's list when that value carries one. It changes when the selected model changes, so the mic appears only for a model that hears. The Codex adapter fills the list from Codex's model `inputModalities`.
- **Replay.** During `session/load`, an `audio` user-message chunk becomes the voice message of the User message it belongs to, stored like a sent one.
- **Protocol.** `MessagePart` gains `audio`, `task/audio` is new, and the Task input capabilities gain `audio`, in App Server Protocol 5.2. An older client ignores the new part and shows the rest of the message, so the major version stays.

## Considered Options

- **Send on stop.** One tap fewer, as in a messenger, but nothing can be checked or combined with text before an Agent turn starts.
- **Label only in Chat.** Nothing to store, but the user could never hear again what they asked.
- **Mic for the whole Agent.** Smaller, like Image attach today, but on Codex every model except one would show a mic whose message always fails.
- **Store the waveform and duration with the reference.** A Chat row could draw before loading, but the values would come from the client, and a replayed message would still need them computed from the bytes.
- **Serve recordings over HTTP.** The same reasons ADR-0075 gives for images: VS Code and Desktop content policies, and a second path per App Shell.
- **Transcode to WAV in Frontend.** Every Agent understands WAV, but a minute grows to about 2 MB, and Codex already accepts the recorded containers.

## Consequences

- VS Code shows no mic: its webview cannot upload or record.
- Desktop allows `blob:` and `data:` media in its content policy, which also lets the existing Tool audio player play.
- A voice message counts toward the 20-attachment limit of a message.
- A Queued Message keeps its voice message like other queued attachments and delivers it as audio.
- An Agent without per-model lists keeps the Agent-wide flag, so its mic shows for every model and a model that cannot hear refuses at Send with a visible error.
- Recording, upload, and loading log start and end on both sides: `voice_recording_*` in Frontend, `attachment_upload_*` with kind audio in App Server beside `frontend_composer_upload_*`, and `task_audio_*` with `chat_audio_load_*`, keyed by Task id and recording id, with outcome, size, duration, and classified error.
