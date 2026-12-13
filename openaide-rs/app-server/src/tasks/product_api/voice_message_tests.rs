//! Voice messages through Send, steering, the Message Queue, and model changes (ADR-0090).

use base64::Engine;
use openaide_app_server_protocol::ids::AttachmentHandleId;

use super::*;

const TASK: &str = "task-voice";
/// A WebM recording as far as the upload route can tell.
const RECORDING: &[u8] = b"\x1a\x45\xdf\xa3 a short voice message";
const REFUSAL: &str =
    "The selected model can't hear voice messages. Switch the model or remove them.";

struct Fixture {
    root: tempfile::TempDir,
    store: Store,
    api: TaskProductApi,
    agent: Arc<RecordingAgent>,
    updates: crate::task_events::TaskUpdateReceiver,
}

impl Fixture {
    fn new(agent: RecordingAgent, task: impl FnOnce(&mut TaskRecord)) -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path().join("state")).unwrap();
        let mut record = task_record(TASK, &root.path().join("workspace").to_string_lossy());
        record.supports_audio_input = true;
        task(&mut record);
        store.write_task(&record).unwrap();
        let agent = Arc::new(agent);
        let (notifier, updates) = TaskUpdateNotifier::channel();
        let api = TaskProductApi::new(
            store.clone(),
            Arc::new(StorageProjectResolver::new(store.clone())),
            AgentRegistry::default_built_ins(),
            agent.clone(),
            notifier,
        )
        .unwrap();
        Self {
            root,
            store,
            api,
            agent,
            updates,
        }
    }

    /// A finished recording uploaded through the same runtime call as the upload route.
    fn record(&self, name: &str) -> AttachmentHandleId {
        let path = self.root.path().join(name);
        std::fs::write(&path, RECORDING).unwrap();
        let attachment = self
            .api
            .attachment_runtime()
            .create_uploaded_audio(TaskId::from(TASK), path)
            .unwrap();
        assert_eq!(attachment.label, "Voice message");
        attachment.handle_id
    }

    fn send(&self, text: Option<&str>, attachments: Vec<AttachmentHandleId>) -> TaskSendResult {
        self.api.send(TaskSendParams {
            task_id: TASK.into(),
            queue_selection: None,
            message: ComposerMessage {
                text: text.map(ToString::to_string),
                images: Vec::new(),
                attachments,
            },
        })
    }

    fn user_messages(&self) -> usize {
        self.store
            .read_messages(TASK)
            .unwrap()
            .iter()
            .filter(|message| matches!(message.chat.message, NormalizedMessage::User { .. }))
            .count()
    }

    /// The audio input capability each published Task change carried, in order.
    fn published_audio_capability(&self) -> Vec<bool> {
        std::iter::from_fn(|| self.updates.try_recv().ok())
            .filter_map(|update| match update.kind {
                TaskUpdateKind::Changed(change) => change.changes.input_capabilities,
                _ => None,
            })
            .map(|capabilities| capabilities.audio)
            .collect()
    }
}

type TaskSendResult = Result<TaskSendAccepted, ProtocolError>;

/// A model catalog whose selected `gpt-5` only reads and whose `gpt-5.5` lists nothing, so
/// the Agent-wide capability applies to it.
fn catalog_with_a_model_that_cannot_hear() -> ConfigOptionsCatalog {
    let mut catalog = config_catalog("gpt-5");
    catalog.options[0].values[0].input_modalities = Some(vec!["text".into(), "image".into()]);
    catalog
}

fn assert_delivered_recording(attachment: &Attachment) {
    let payload = attachment.payload.as_ref().unwrap();
    assert_eq!(attachment.kind, "audio");
    assert_eq!(attachment.label, "Voice message");
    assert_eq!(payload["mimeType"], "audio/webm");
    assert_eq!(
        payload["data"],
        base64::engine::general_purpose::STANDARD.encode(RECORDING)
    );
}

#[test]
fn a_sent_voice_message_is_stored_once_and_reaches_the_agent_as_audio() {
    let f = Fixture::new(RecordingAgent::default(), |_| {});
    let voice = f.record("voice.webm");

    let accepted = f.send(Some("Listen"), vec![voice]).unwrap();

    let MessagePart::Audio {
        media_type,
        audio_id,
        size_bytes,
    } = &accepted.task.chat.items[0].parts[1]
    else {
        panic!("expected an Audio part: {:?}", accepted.task.chat.items[0]);
    };
    assert_eq!(media_type, "audio/webm");
    assert_eq!(*size_bytes, RECORDING.len() as u64);
    assert_eq!(
        f.store.read_chat_image(TASK, audio_id).unwrap().as_deref(),
        Some(RECORDING),
        "Chat names the Task's stored recording instead of carrying its bytes"
    );
    let stored = f.store.read_messages(TASK).unwrap();
    let NormalizedMessage::User { attachments, .. } = &stored[0].chat.message else {
        panic!("expected the User message first");
    };
    let payload = attachments[0].payload.as_ref().unwrap();
    assert_eq!(payload["audioId"], audio_id.as_str());
    assert!(payload.get("data").is_none());
    wait_until(|| f.agent.prompts.load(Ordering::SeqCst) == 1);
    assert_delivered_recording(&f.agent.prompt_attachments.lock().unwrap()[0][0]);
}

#[test]
fn a_voice_message_waits_in_the_draft_until_the_selected_model_hears_it() {
    let f = Fixture::new(RecordingAgent::default(), |task| {
        task.agent_session_id = Some("session-live".to_string());
        task.config_options_catalog = Some(catalog_with_a_model_that_cannot_hear());
    });
    let voice = f.record("voice.webm");

    let refused = f.send(None, vec![voice.clone()]).unwrap_err();
    assert_eq!(refused.code, ProtocolErrorCode::CapabilityUnavailable);
    assert_eq!(refused.message, REFUSAL);
    assert_eq!(f.user_messages(), 0);

    let switched = f
        .api
        .set_config_option_for_test(TaskSetConfigOptionParams {
            task_id: TASK.into(),
            config_id: "model".into(),
            value: protocol_config_id("gpt-5.5"),
            client_mutation_id: "pick-a-model-that-hears".into(),
        })
        .unwrap();
    // Clients see the mic appear with the model change, in the snapshot and the change.
    assert!(switched.input_capabilities.unwrap().audio);
    assert_eq!(f.published_audio_capability().last(), Some(&true));

    // The refused Send left the recording in the draft; it now sends unchanged.
    f.send(None, vec![voice]).unwrap();
    wait_until(|| f.agent.prompts.load(Ordering::SeqCst) == 1);
    assert_delivered_recording(&f.agent.prompt_attachments.lock().unwrap()[0][0]);
}

#[test]
fn an_agent_without_audio_prompts_refuses_a_voice_message_even_when_steering() {
    let f = Fixture::new(
        RecordingAgent {
            block_prompt: true,
            ..RecordingAgent::default()
        },
        |task| task.supports_audio_input = false,
    );
    let voice = f.record("voice.webm");
    assert_eq!(
        f.send(None, vec![voice.clone()]).unwrap_err().code,
        ProtocolErrorCode::CapabilityUnavailable
    );
    f.send(Some("start work"), Vec::new()).unwrap();
    wait_until(|| f.store.read_task(TASK).unwrap().status == TaskStatus::Active);

    let steering = f.send(Some("and this"), vec![voice]).unwrap_err();

    assert_eq!(steering.code, ProtocolErrorCode::CapabilityUnavailable);
    assert_eq!(steering.message, REFUSAL);
    assert_eq!(f.agent.steers.load(Ordering::SeqCst), 0);
    assert_eq!(f.user_messages(), 1);
    f.agent.release_prompt.store(true, Ordering::SeqCst);
}

#[test]
fn a_queued_voice_message_is_delivered_with_its_recording_after_the_turn() {
    let f = Fixture::new(
        RecordingAgent {
            block_prompt: true,
            ..RecordingAgent::default()
        },
        |_| {},
    );
    f.send(Some("start work"), Vec::new()).unwrap();
    wait_until(|| f.store.read_task(TASK).unwrap().status == TaskStatus::Active);
    let voice = f.record("queued.webm");

    f.api
        .queue_append_for_test(TaskQueueAppendParams {
            not_before: None,
            task_id: TASK.into(),
            message: ComposerMessage {
                attachments: vec![voice],
                ..Default::default()
            },
        })
        .unwrap();
    f.agent.release_prompt.store(true, Ordering::SeqCst);

    wait_until(|| f.agent.prompts.load(Ordering::SeqCst) == 2);
    assert_delivered_recording(&f.agent.prompt_attachments.lock().unwrap()[1][0]);
}

#[test]
fn a_queued_voice_message_pauses_the_queue_after_a_switch_to_a_model_that_cannot_hear() {
    let f = Fixture::new(
        RecordingAgent {
            block_prompt: true,
            ..RecordingAgent::default()
        },
        |_| {},
    );
    f.send(Some("start work"), Vec::new()).unwrap();
    wait_until(|| f.store.read_task(TASK).unwrap().status == TaskStatus::Active);
    let voice = f.record("queued.webm");
    f.api
        .queue_append_for_test(TaskQueueAppendParams {
            not_before: None,
            task_id: TASK.into(),
            message: ComposerMessage {
                attachments: vec![voice],
                ..Default::default()
            },
        })
        .unwrap();
    // The model changes while the turn runs: the Agent reports a catalog whose selection only reads.
    f.api
        .mutations
        .commit_existing_task(TASK, super::super::response_snapshot_options(), |ctx| {
            ctx.task_mut().config_options_catalog = Some(catalog_with_a_model_that_cannot_hear());
            Ok(TaskMutationResult::Changed)
        })
        .unwrap();
    assert_eq!(f.published_audio_capability().last(), Some(&false));

    f.agent.release_prompt.store(true, Ordering::SeqCst);

    wait_until(|| {
        f.store.read_task(TASK).unwrap().message_queue.pause
            == Some(TaskMessageQueuePauseRecord::AttachmentUnavailable)
    });
    assert_eq!(f.agent.prompts.load(Ordering::SeqCst), 1);
    assert_eq!(
        f.store.read_task(TASK).unwrap().message_queue.items.len(),
        1
    );
}

#[test]
fn a_queued_voice_message_taken_back_to_the_composer_sends_unchanged() {
    let f = Fixture::new(
        RecordingAgent {
            block_prompt: true,
            ..RecordingAgent::default()
        },
        |_| {},
    );
    f.send(Some("start work"), Vec::new()).unwrap();
    wait_until(|| f.store.read_task(TASK).unwrap().status == TaskStatus::Active);
    let voice = f.record("queued.webm");
    let appended = f
        .api
        .queue_append_for_test(TaskQueueAppendParams {
            not_before: None,
            task_id: TASK.into(),
            message: ComposerMessage {
                text: Some("revise".into()),
                attachments: vec![voice],
                ..Default::default()
            },
        })
        .unwrap();

    let taken = f
        .api
        .queue_take_for_test(TaskQueueTakeParams {
            task_id: TASK.into(),
            queued_message_id: appended.message_queue.items[0].queued_message_id.clone(),
            queue_revision: appended.message_queue.revision,
            client_mutation_id: "edit-in-composer".into(),
        })
        .unwrap();
    assert!(taken.message.images.is_empty());
    assert_eq!(taken.message.attachments.len(), 1);
    assert_eq!(taken.message.attachments[0].label, "Voice message");
    f.agent.release_prompt.store(true, Ordering::SeqCst);
    wait_until(|| f.store.read_task(TASK).unwrap().status == TaskStatus::Inactive);

    let accepted = f
        .send(
            Some("revise"),
            vec![taken.message.attachments[0].handle_id.clone()],
        )
        .unwrap();

    wait_until(|| f.agent.prompts.load(Ordering::SeqCst) == 2);
    assert_delivered_recording(&f.agent.prompt_attachments.lock().unwrap()[1][0]);
    let user = accepted
        .task
        .chat
        .items
        .iter()
        .rfind(|item| item.role == openaide_app_server_protocol::snapshot::ChatRole::User)
        .unwrap();
    assert!(
        matches!(&user.parts[..], [MessagePart::Text { text }, MessagePart::Audio { media_type, .. }]
            if text == "revise" && media_type == "audio/webm"),
        "{user:?}"
    );
}
