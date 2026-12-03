//! Exercise a full-duplex call and the actual UI host together without an API key or audio device.
use super::*;
use roomkit_realtime::{
    MockRealtimeProvider, MockRealtimeTransport, SimulateTranscriptionOptions, TranscriptionRole,
};

#[tokio::test]
async fn a_voice_request_and_a_typed_correction_share_one_approved_turn() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![(
        "write",
        json!({"path":"note.txt", "content":"hello"}),
    )])
    .await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let (client, bridge, engine, provider, session) = open(&app, &settings.workspace).await;
    let user = |is_final| SimulateTranscriptionOptions {
        role: TranscriptionRole::User,
        is_final,
    };
    let greeting = "Hello there.";
    provider
        .simulate_transcription(&session, greeting, user(true))
        .await
        .unwrap();
    while !matches!(event(&client).await, Event::Item {item: Item::Message(m), ..} if m.text == greeting)
    {
    }
    assert!(mock.requests.lock().unwrap().is_empty());
    let words = "Write a note.";
    provider
        .simulate_transcription(&session, words, user(false))
        .await
        .unwrap();
    wait_for_indicator(&client, words).await;
    assert!(mock.requests.lock().unwrap().is_empty());
    provider
        .simulate_delegation(&session, "write-1", Default::default())
        .await
        .unwrap();
    provider
        .simulate_transcription(&session, words, user(true))
        .await
        .unwrap();
    let permission = approval(&client).await;
    assert!(
        mock.requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| r["messages"].to_string().contains(words))
    );
    assert!(!project.path().join("note.txt").exists());
    command(
        &client,
        2,
        "main",
        Command::Submit {
            agent: "code".into(),
            text: "Keep it short.".into(),
        },
    );
    while !matches!(event(&client).await, Event::MessageSteered { .. }) {}
    assert!(provider.delegation_outputs().is_empty());
    command(
        &client,
        3,
        "main",
        Command::Decide {
            permission: permission.id,
            decision: roomkit_tui::protocol::Decision::Allow,
        },
    );
    assert_delegation_result(&provider).await;
    provider
        .simulate_transcription(&session, "The note is ready.", Default::default())
        .await
        .unwrap();
    loop {
        if matches!(event(&client).await, Event::Item {item:Item::Message(m), ..} if m.text.contains("🔊 The note is ready."))
        {
            break;
        }
    }
    hang_up(&client, &session).await;
    assert_transcript(&app, words).await;
    assert_eq!(
        std::fs::read_to_string(project.path().join("note.txt")).unwrap(),
        "hello"
    );
    drop(client);
    bridge.await.unwrap();
    engine.await.unwrap().unwrap();
    app.close().await.unwrap();
}

async fn assert_delegation_result(provider: &MockRealtimeProvider) {
    tokio::time::timeout(Duration::from_secs(8), async {
        while provider.delegation_outputs().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let outputs = provider.delegation_outputs();
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0].1, "write-1");
    assert_eq!(outputs[0].2, "Project inspection complete.");
    assert!(outputs[0].3);
}

async fn wait_for_indicator(client: &roomkit_tui::Client, label: &str) {
    loop {
        if matches!(event(client).await, Event::BackgroundChanged {status: Some(status), ..} if status.label.contains(label))
        {
            return;
        }
    }
}

fn control(arg: &str) -> Command {
    Command::Invoke {
        name: "voice".into(),
        arguments: arg.into(),
    }
}

type Attached = (
    roomkit_tui::Client,
    tokio::task::JoinHandle<()>,
    tokio::task::JoinHandle<std::result::Result<(), roomkit_tui_engine::AdapterError>>,
    Arc<MockRealtimeProvider>,
    Arc<voice_engine::voice::VoiceSession>,
);

async fn open(app: &Application, workspace: &std::path::Path) -> Attached {
    let provider = Arc::new(MockRealtimeProvider::new(
        roomkit_realtime::MockRealtimeProviderOptions {
            full_duplex: true,
            ..Default::default()
        },
    ));
    let transport = Arc::new(MockRealtimeTransport::new());
    let (opened, mut audio) = tokio::sync::mpsc::unbounded_channel();
    let upstream = provider.clone();
    let headset = transport.clone();
    let open: crate::voice::OpenCall = Box::new(move |room, history| {
        let call = crate::voice::VoiceCall::open(room, history, upstream.clone(), headset.clone())?;
        opened.send(call.channel.clone()).unwrap();
        Ok(call)
    });
    let capacity = NonZeroUsize::new(256).unwrap();
    let (connection_to_engine, host) = connection(capacity);
    let engine = tokio::spawn(app.session().run_with_commands(host, app.router(workspace)));
    let (client, bridge) =
        crate::voice::connect_with(connection_to_engine, app.kit.clone(), capacity, open);
    assert!(matches!(event(&client).await, Event::Snapshot(_)));
    command(&client, 1, "main", control(""));
    let channel = audio.recv().await.unwrap();
    wait_for_indicator(&client, "listening").await;
    let room = voice_engine::model::RoomId::new("main").unwrap();
    let session = channel.get_room_sessions(&room).pop().unwrap();
    let mic = 400_i16.to_le_bytes().repeat(240);
    transport
        .simulate_client_audio(&session, mic.clone().into())
        .await
        .unwrap();
    assert!(
        provider
            .sent_audio()
            .iter()
            .any(|(_, data)| data.as_ref() == mic)
    );

    provider.simulate_response_start(&session).await.unwrap();
    wait_for_indicator(&client, "speaking").await;
    let speaker = 640_i16.to_le_bytes().repeat(240);
    provider
        .simulate_audio(&session, speaker.clone().into())
        .await
        .unwrap();
    provider.simulate_response_end(&session).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), channel.drain_media(&session))
        .await
        .unwrap();
    assert!(
        transport
            .sent_audio()
            .iter()
            .any(|(_, data)| data.as_ref() == speaker)
    );
    (client, bridge, engine, provider, session)
}

async fn assert_transcript(app: &Application, words: &str) {
    let snapshot = app.session().snapshot().await.unwrap();
    let rows = snapshot
        .items
        .iter()
        .filter_map(|item| {
            if let Item::Message(m) = item {
                Some(m.text.as_str())
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    for message in [words, "Keep it short.", "🔊 The note is ready."] {
        assert_eq!(rows.iter().filter(|&&s| s == message).count(), 1);
    }
}

async fn hang_up(client: &roomkit_tui::Client, session: &voice_engine::voice::VoiceSession) {
    command(client, 4, "main", control("stop"));
    while !matches!(event(client).await, Event::Reply {request, error:None} if request == RequestId::new(4))
    {
    }
    assert_eq!(
        session.state(),
        voice_engine::voice::VoiceSessionState::Ended
    );
}

#[tokio::test]
async fn hanging_up_leaves_the_pending_approval_and_keyboard_attached() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![(
        "write",
        json!({"path":"note.txt", "content":"approved after hangup"}),
    )])
    .await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let (client, bridge, engine, provider, session) = open(&app, &settings.workspace).await;
    for is_final in [false, true] {
        provider
            .simulate_transcription(
                &session,
                "Write the note.",
                SimulateTranscriptionOptions {
                    role: TranscriptionRole::User,
                    is_final,
                },
            )
            .await
            .unwrap();
    }
    while !matches!(event(&client).await, Event::Item {item: Item::Message(m), ..} if m.text == "Write the note.")
    {
    }
    assert!(mock.requests.lock().unwrap().is_empty());
    provider
        .simulate_delegation(&session, "write-2", Default::default())
        .await
        .unwrap();
    let permission = approval(&client).await;
    hang_up(&client, &session).await;
    assert!(!project.path().join("note.txt").exists());
    command(
        &client,
        5,
        "main",
        Command::Decide {
            permission: permission.id,
            decision: roomkit_tui::protocol::Decision::Allow,
        },
    );
    while !matches!(event(&client).await, Event::RunFinished { .. }) {}
    assert_eq!(
        std::fs::read_to_string(project.path().join("note.txt")).unwrap(),
        "approved after hangup"
    );
    drop(client);
    bridge.await.unwrap();
    engine.await.unwrap().unwrap();
    app.close().await.unwrap();
}
