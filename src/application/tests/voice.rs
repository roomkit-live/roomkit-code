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
    let (client, bridge, engine, provider, session, output) = open(&app, &settings, "").await;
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
    wait_for_indicator(&client, &format!("Mic › {words}")).await;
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
    provider.simulate_response_start(&session).await.unwrap();
    let pcm = 640_i16.to_le_bytes().repeat(240);
    provider
        .simulate_audio(&session, pcm.clone().into())
        .await
        .unwrap();
    output.played(&pcm);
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
    hang_up(&client, &session, "stop").await;
    assert_eq!(
        std::fs::read_to_string(project.path().join("note.txt")).unwrap(),
        "hello"
    );
    drop(client);
    bridge.await.unwrap();
    engine.await.unwrap().unwrap();
    assert_transcript(&app, words).await;
    app.close().await.unwrap();
}

#[tokio::test]
async fn a_recoverable_provider_error_keeps_the_call_usable_until_a_terminal_error() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(Vec::new()).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let (client, bridge, engine, provider, session, _) = open(&app, &settings, "").await;
    provider.simulate_error(&session, "invalid_request_error", "private test content");
    loop {
        if let Event::Notice { text, .. } = event(&client).await
            && text.contains("invalid_request_error")
        {
            assert!(!text.contains("private test content"));
            break;
        }
    }
    assert_eq!(session.state(), roomkit::voice::VoiceSessionState::Active);
    provider
        .simulate_transcription(
            &session,
            "Still here.",
            SimulateTranscriptionOptions {
                role: TranscriptionRole::User,
                is_final: true,
            },
        )
        .await
        .unwrap();
    while !matches!(event(&client).await, Event::Item {item: Item::Message(m), ..} if m.text=="Still here.")
    {
    }
    session
        .set_state(roomkit::voice::VoiceSessionState::Ended)
        .unwrap();
    provider.simulate_error(&session, "connection_closed", "private test content");
    loop {
        if let Event::Notice { text, .. } = event(&client).await
            && text.contains("Voice interrupted")
        {
            assert!(text.contains("marin") && text.contains("connection_closed"));
            break;
        }
    }
    drop(client);
    bridge.await.unwrap();
    engine.await.unwrap().unwrap();
    app.close().await.unwrap();
}

#[tokio::test]
async fn an_unavailable_coding_model_allows_voice_transcripts_but_refuses_coding_work() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(Vec::new()).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    let unavailable = "The coding model is unavailable on this platform";
    app.view.submission_error = Some(unavailable.into());
    let (client, bridge, engine, provider, session, _) = open(&app, &settings, "").await;

    let words = "Can you hear me?";
    for is_final in [false, true] {
        provider
            .simulate_transcription(
                &session,
                words,
                SimulateTranscriptionOptions {
                    role: TranscriptionRole::User,
                    is_final,
                },
            )
            .await
            .unwrap();
        if !is_final {
            wait_for_indicator(&client, &format!("Mic › {words}")).await;
        }
    }
    loop {
        match event(&client).await {
            Event::Item {
                item: Item::Message(m),
                ..
            } if m.text == words => break,
            Event::Notice { text, .. } => panic!("{text}"),
            _ => {}
        }
    }
    command(
        &client,
        2,
        "main",
        Command::Answer {
            agent: app.view.agent.as_str().into(),
        },
    );
    loop {
        if let Event::Reply { request, error } = event(&client).await
            && request == RequestId::new(2)
        {
            assert_eq!(error.unwrap().message, unavailable);
            break;
        }
    }
    hang_up(&client, &session, "stop").await;
    drop(client);
    bridge.await.unwrap();
    engine.await.unwrap().unwrap();
    let messages = reopened_messages(&app, state.path()).await;
    assert_eq!(messages.iter().filter(|m| m.text == words).count(), 1);
    assert!(mock.requests.lock().unwrap().is_empty());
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
    Arc<roomkit::voice::VoiceSession>,
    Arc<crate::voice::VoiceOutput>,
);

async fn open(app: &Application, settings: &crate::config::Settings, argument: &str) -> Attached {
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
    let open: crate::voice::OpenCall = Box::new(move |_, room, history| {
        let mut output = None;
        let call = crate::voice::VoiceCall::open(
            room,
            history,
            crate::voice::VoiceAdapter::GptLive,
            "marin".into(),
            |_| Ok(upstream.clone()),
            headset.clone(),
            |o| output = Some(o),
        )?;
        opened
            .send((call.channel.clone(), output.unwrap()))
            .unwrap();
        Ok(call)
    });
    let capacity = NonZeroUsize::new(256).unwrap();
    let (connection_to_engine, host) = connection(capacity);
    let engine = tokio::spawn(
        app.session()
            .run_with_commands(host, app.router(&settings.workspace)),
    );
    let (client, bridge) = crate::voice::connect_with(
        connection_to_engine,
        app.kit.clone(),
        capacity,
        settings.state_dir.clone(),
        open,
    );
    assert!(matches!(event(&client).await, Event::Snapshot(_)));
    command(&client, 1, "main", control(argument));
    let (channel, output) = audio.recv().await.unwrap();
    wait_for_indicator(&client, "listening").await;
    let room = roomkit::model::RoomId::new("main").unwrap();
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
    output.played(&speaker);
    wait_for_indicator(&client, "GPT-Live · speaking").await;
    (client, bridge, engine, provider, session, output)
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
    for message in [words, "Keep it short.", "The note is ready."] {
        assert_eq!(rows.iter().filter(|&&s| s == message).count(), 1);
    }
}

async fn hang_up(
    client: &roomkit_tui::Client,
    session: &roomkit::voice::VoiceSession,
    argument: &str,
) {
    command(client, 4, "main", control(argument));
    let mut cleared = false;
    loop {
        match event(client).await {
            Event::BackgroundChanged { status, .. } => {
                cleared = status.is_none_or(|s| s.command != "voice")
            }
            Event::Notice { text, .. } => assert_ne!(text, "Voice off"),
            Event::Reply {
                request,
                error: None,
            } if request == RequestId::new(4) => break,
            _ => {}
        }
    }
    assert!(cleared);
    assert_eq!(session.state(), roomkit::voice::VoiceSessionState::Ended);
}

#[tokio::test]
async fn hanging_up_preserves_the_last_final_question_before_its_reply() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(Vec::new()).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let (client, bridge, engine, provider, session, _) = open(&app, &settings, "").await;
    provider.simulate_response_start(&session).await.unwrap();
    for (role, words) in [
        (TranscriptionRole::User, "Can you hear me?"),
        (TranscriptionRole::Assistant, "Yes, clearly."),
    ] {
        provider
            .simulate_transcription(
                &session,
                words,
                SimulateTranscriptionOptions {
                    role,
                    is_final: true,
                },
            )
            .await
            .unwrap();
    }
    // Stop in the same tick as the provider callbacks, before the bridge polls them.
    hang_up(&client, &session, "stop").await;
    drop(client);
    bridge.await.unwrap();
    engine.await.unwrap().unwrap();
    let messages = reopened_messages(&app, state.path()).await;
    let words: Vec<_> = messages.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(words, ["Can you hear me?", "Yes, clearly."]);
    assert!(mock.requests.lock().unwrap().is_empty());
    app.close().await.unwrap();
}

#[tokio::test]
async fn a_room_switch_keeps_already_finalized_speech_in_the_previous_room() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(Vec::new()).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let (client, bridge, engine, provider, session, _) = open(&app, &settings, "").await;
    let words = "This belongs to the first room.";
    provider
        .simulate_transcription(
            &session,
            words,
            SimulateTranscriptionOptions {
                role: TranscriptionRole::User,
                is_final: true,
            },
        )
        .await
        .unwrap();
    command(
        &client,
        5,
        "main",
        Command::Invoke {
            name: "new".into(),
            arguments: "fresh".into(),
        },
    );
    loop {
        if let Event::Snapshot(next) = event(&client).await
            && next.conversation.as_str() != "main"
        {
            assert!(
                !next
                    .items
                    .iter()
                    .any(|i| matches!(i, Item::Message(m) if m.text == words))
            );
            break;
        }
    }
    assert_eq!(session.state(), roomkit::voice::VoiceSessionState::Ended);
    drop(client);
    bridge.await.unwrap();
    engine.await.unwrap().unwrap();
    let previous = reopened_messages(&app, state.path()).await;
    assert_eq!(previous.iter().filter(|m| m.text == words).count(), 1);
    app.close().await.unwrap();
}

#[tokio::test]
async fn toggling_voice_off_leaves_the_pending_approval_and_keyboard_attached() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![(
        "write",
        json!({"path":"note.txt", "content":"approved after hangup"}),
    )])
    .await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let (client, bridge, engine, provider, session, _output) =
        open(&app, &settings, "toggle").await;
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
    hang_up(&client, &session, "toggle").await;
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

/// A caption begins before the coding run, but its final arrives after the written answer.
#[tokio::test]
async fn a_streaming_voice_acknowledgement_keeps_its_place_on_resume() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(Vec::new()).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let (client, bridge, engine, provider, session, output) = open(&app, &settings, "").await;
    let words = "Review this module.";
    let user = |is_final| SimulateTranscriptionOptions {
        role: TranscriptionRole::User,
        is_final,
    };
    let assistant = |is_final| SimulateTranscriptionOptions {
        role: TranscriptionRole::Assistant,
        is_final,
    };

    provider
        .simulate_transcription(&session, words, user(false))
        .await
        .unwrap();
    provider.simulate_response_start(&session).await.unwrap();
    provider
        .simulate_transcription(&session, "Je ", assistant(false))
        .await
        .unwrap();
    let first = voice_line(&client, "Je ").await;
    // Neither the previous response's playback nor a block of silence is evidence for this one.
    output.played(&[0; 480]);
    provider
        .simulate_transcription(&session, "regarde", assistant(false))
        .await
        .unwrap();
    let second = voice_line(&client, "Je regarde").await;
    assert_eq!(first.id, second.id);

    provider
        .simulate_transcription(&session, words, user(true))
        .await
        .unwrap();
    provider
        .simulate_delegation(&session, "inspection", Default::default())
        .await
        .unwrap();
    let written = loop {
        if let Event::MessageFinalized { message, .. } = event(&client).await
            && message.actor.as_str() == "code"
            && !message.text.is_empty()
        {
            break message;
        }
    };
    provider
        .simulate_transcription(&session, "Je regarde.", assistant(true))
        .await
        .unwrap();
    let ack = voice_line(&client, "Je regarde.").await;
    assert_eq!(ack.id, first.id);
    assert!(ack.position.unwrap().key() < written.position.unwrap().key());
    hang_up(&client, &session, "stop").await;
    drop(client);
    bridge.await.unwrap();
    engine.await.unwrap().unwrap();

    // Reattach through the same bridge a fresh terminal uses on resume.
    let lines = reopened_messages(&app, &settings.state_dir).await;
    let at = |id: &str| lines.iter().position(|m| m.id.as_str() == id).unwrap();
    assert_eq!(lines.iter().filter(|m| m.id == ack.id).count(), 1);
    let human = lines.iter().position(|m| m.text == words).unwrap();
    assert!(human < at(ack.id.as_str()) && at(ack.id.as_str()) < at(written.id.as_str()));
    assert_eq!(lines[at(ack.id.as_str())].text, "Je regarde.");
    app.close().await.unwrap();
}

async fn voice_line(client: &roomkit_tui::Client, words: &str) -> roomkit_tui::protocol::Message {
    loop {
        if let Event::Item {
            item: Item::Message(m),
            ..
        } = event(client).await
            && m.actor.as_str() == "voice:gpt-live"
            && m.text == words
        {
            return m;
        }
    }
}

#[tokio::test]
async fn legacy_speaker_prefixes_are_attributed_by_source_on_resume() {
    use roomkit::model::{ChannelType, EventSource, RoomEvent, TextContent};
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(Vec::new()).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let room = &app.view.room;
    let agent = EventSource::new(app.view.agent.clone(), ChannelType::AI);
    let mut voice = agent.clone();
    voice.provider = Some("gpt-live".into());
    // The original build placed the decorator in both the historic voice text
    // and, when the coding model imitated it, in the model's ordinary answer.
    let mut row = RoomEvent::new(
        room.clone(),
        voice,
        TextContent::new("🔊 Je vais regarder."),
    );
    row.metadata.insert("gpt_live_speech".into(), true.into());
    let spoken = app
        .kit
        .commit_event(room, row, Default::default())
        .await
        .unwrap();
    let mut row = RoomEvent::new(room.clone(), agent, TextContent::new("🔊 Voici le code."));
    row.metadata.insert(
        "follows_index".into(),
        spoken.index.saturating_sub(1).into(),
    );
    let written = app
        .kit
        .commit_event(room, row, Default::default())
        .await
        .unwrap();
    let capacity = NonZeroUsize::new(256).unwrap();
    let (client, host) = connection(capacity);
    let engine = tokio::spawn(app.session().run(host));
    let (client, bridge) = crate::voice::connect(
        client,
        app.kit.clone(),
        capacity,
        settings.state_dir.clone(),
    );
    let Event::Snapshot(snapshot) = event(&client).await else {
        panic!("expected snapshot")
    };
    let rows: Vec<_> = snapshot
        .items
        .iter()
        .filter_map(|i| {
            if let Item::Message(m) = i {
                Some(m)
            } else {
                None
            }
        })
        .collect();
    let at = |id: &str| rows.iter().position(|m| m.id.as_str() == id).unwrap();
    let (v, w) = (at(spoken.id.as_str()), at(written.id.as_str()));
    assert!(v < w);
    assert_eq!(rows[v].actor.as_str(), "voice:gpt-live");
    assert_eq!(rows[v].text, "Je vais regarder.");
    assert_eq!(rows[w].actor.as_str(), "code");
    assert_eq!(rows[w].text, "Voici le code.");
    drop(client);
    bridge.await.unwrap();
    engine.await.unwrap().unwrap();
    app.close().await.unwrap();
}

#[tokio::test]
async fn a_late_user_transcription_precedes_its_already_streaming_answer() {
    use roomkit_tui::{
        Session,
        protocol::{Actor, Snapshot},
    };
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(Vec::new()).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let (client, bridge, engine, provider, session, _) = open(&app, &settings, "").await;
    let mut view = Session::default();
    let mut bootstrap = Snapshot::new("main", "Test", Actor::new("code", "Code"));
    bootstrap.local_actor = Some("person:local-user".into());
    view.apply(Event::Snapshot(bootstrap));
    let user = |is_final| SimulateTranscriptionOptions {
        role: TranscriptionRole::User,
        is_final,
    };
    let partial = SimulateTranscriptionOptions {
        role: TranscriptionRole::Assistant,
        is_final: false,
    };
    let question = "T’as répondu d’accord à quoi ?";
    let answer = "À « laisse-moi y réfléchir ».";
    provider
        .simulate_transcription(&session, question, user(false))
        .await
        .unwrap();
    provider.simulate_response_start(&session).await.unwrap();
    provider
        .simulate_transcription(&session, "À « laisse-moi", partial)
        .await
        .unwrap();
    let initial = voice_line(&client, "À « laisse-moi").await;
    view.apply(Event::Item {
        conversation: "main".into(),
        item: Item::Message(initial),
    });
    provider
        .simulate_transcription(&session, question, user(true))
        .await
        .unwrap();
    loop {
        let next = event(&client).await;
        let heard = matches!(&next,Event::Item{item:Item::Message(m),..} if m.text==question);
        view.apply(next);
        if heard {
            break;
        }
    }
    assert!(
        matches!(view.snapshot().unwrap().items.as_slice(),[Item::Message(q),Item::Message(a)] if q.text==question && a.text=="À « laisse-moi")
    );
    provider
        .simulate_transcription(&session, answer, Default::default())
        .await
        .unwrap();
    let corrected = voice_line(&client, answer).await;
    view.apply(Event::Item {
        conversation: "main".into(),
        item: Item::Message(corrected),
    });
    assert!(
        matches!(view.snapshot().unwrap().items.as_slice(),[Item::Message(q),Item::Message(a)] if q.text==question && a.text==answer)
    );
    hang_up(&client, &session, "stop").await;
    drop(client);
    bridge.await.unwrap();
    engine.await.unwrap().unwrap();
    app.close().await.unwrap();
}

#[tokio::test]
async fn a_spoken_interruption_splits_a_response_and_survives_resume() {
    // The final may arrive while the local speaker still has audio queued.
    for finalized in [false, true] {
        let project = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let mock = Mock::start(Vec::new()).await;
        let settings = settings(project.path(), state.path(), &mock.base_url);
        let app = Application::open(&settings, String::new()).await.unwrap();
        let (client, bridge, engine, provider, session, output) = open(&app, &settings, "").await;
        let partial = |role| SimulateTranscriptionOptions {
            role,
            is_final: false,
        };
        let first = "La première étape";
        let user = "Attends. Oui, continue.";
        let next = " consiste à lancer les tests.";
        let original =
            play_spoken_reply(&client, &provider, &session, &output, first, finalized).await;
        provider.simulate_speech_start(&session).await.unwrap();
        // The real provider opens the boundary on the first transcript delta.
        for delta in ["A", "ttends. Oui, continue."] {
            provider
                .simulate_transcription(&session, delta, partial(TranscriptionRole::User))
                .await
                .unwrap();
        }
        let cut = voice_line(&client, &format!("⏸ {first}")).await;
        assert_eq!(original.id, cut.id);
        if finalized {
            provider.simulate_response_end(&session).await.unwrap();
            provider.simulate_response_start(&session).await.unwrap();
        }
        // Fast replies can begin before the caller's final transcript is available.
        provider
            .simulate_transcription(&session, next, partial(TranscriptionRole::Assistant))
            .await
            .unwrap();
        let resumed = voice_line(&client, next).await;
        assert_ne!(cut.id, resumed.id);
        provider
            .simulate_transcription(
                &session,
                user,
                SimulateTranscriptionOptions {
                    role: TranscriptionRole::User,
                    is_final: true,
                },
            )
            .await
            .unwrap();
        provider.simulate_speech_end(&session).await.unwrap();
        // With no quiet interval, the real provider reports both halves as one final.
        let whole = if finalized {
            next.to_string()
        } else {
            format!("{first}{next}")
        };
        provider
            .simulate_transcription(&session, &whole, Default::default())
            .await
            .unwrap();
        provider.simulate_response_end(&session).await.unwrap();
        let question = question_before_reply(&client, user, resumed.clone()).await;
        assert!(cut.position.unwrap().key() < question.position.unwrap().key());
        assert!(
            provider
                .injected_texts()
                .iter()
                .any(|(_, text, _)| text.contains(first))
        );
        hang_up(&client, &session, "stop").await;
        drop(client);
        bridge.await.unwrap();
        engine.await.unwrap().unwrap();

        assert_eq!(
            reopened_messages(&app, &settings.state_dir)
                .await
                .iter()
                .map(|m| (&m.id, m.text.as_str()))
                .collect::<Vec<_>>(),
            [
                (&cut.id, cut.text.as_str()),
                (&question.id, user),
                (&resumed.id, next)
            ]
        );
        assert!(mock.requests.lock().unwrap().is_empty());
        app.close().await.unwrap();
    }
}

#[tokio::test]
async fn a_single_gpt_live_character_is_recorded_without_cutting_the_spoken_reply() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(Vec::new()).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let (client, bridge, engine, provider, session, output) = open(&app, &settings, "").await;
    let first = "On peut penser à";
    let original = play_spoken_reply(&client, &provider, &session, &output, first, false).await;
    provider.simulate_speech_start(&session).await.unwrap();
    for is_final in [false, true] {
        provider
            .simulate_transcription(
                &session,
                "O",
                SimulateTranscriptionOptions {
                    role: TranscriptionRole::User,
                    is_final,
                },
            )
            .await
            .unwrap();
    }
    provider.simulate_speech_end(&session).await.unwrap();
    let whole = "On peut penser à une page.";
    provider
        .simulate_transcription(&session, whole, Default::default())
        .await
        .unwrap();
    provider.simulate_response_end(&session).await.unwrap();
    assert_eq!(
        voice_line(&client, &format!("🔊 {whole}")).await.id,
        original.id
    );
    hang_up(&client, &session, "stop").await;
    drop(client);
    bridge.await.unwrap();
    engine.await.unwrap().unwrap();
    let messages = reopened_messages(&app, &settings.state_dir).await;
    assert!(messages.iter().any(|m| m.text == "O"));
    assert!(messages.iter().all(|m| !m.text.starts_with("⏸ ")));
    assert!(
        provider
            .injected_texts()
            .iter()
            .all(|(_, text, _)| !text.contains("interrupted"))
    );
    app.close().await.unwrap();
}

#[tokio::test]
async fn the_exit_report_includes_the_closed_calls_final_usage_once() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(Vec::new()).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let (client, bridge, engine, provider, session, _) = open(&app, &settings, "").await;
    for seconds in [10, 60, 60] {
        provider
            .simulate_usage(
                &session,
                0,
                0,
                roomkit_realtime::SimulateUsageOptions {
                    details: Some(
                        [("live_seconds".into(), seconds.into())]
                            .into_iter()
                            .collect(),
                    ),
                },
            )
            .await;
    }
    // Closing the TUI directly must also drain the final provider report.
    drop(client);
    bridge.await.unwrap();
    engine.await.unwrap().unwrap();
    let summary = crate::exit_summary::collect(
        &app.kit,
        &app.profiles.resources.processes,
        Some(("main".into(), None)),
        Some(app.view.clone()),
    )
    .await;
    let lines: Vec<_> = summary
        .conversation_report()
        .into_iter()
        .filter(|s| s.starts_with("Voice usage"))
        .collect();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("1m 00s (reported)"));
    assert!(!lines[0].contains("partial"));
    app.close().await.unwrap();
}

async fn play_spoken_reply(
    client: &roomkit_tui::Client,
    provider: &MockRealtimeProvider,
    session: &Arc<roomkit::voice::VoiceSession>,
    output: &crate::voice::VoiceOutput,
    first: &str,
    finalized: bool,
) -> roomkit_tui::protocol::Message {
    provider.simulate_response_start(session).await.unwrap();
    provider
        .simulate_transcription(
            session,
            first,
            SimulateTranscriptionOptions {
                role: TranscriptionRole::Assistant,
                is_final: finalized,
            },
        )
        .await
        .unwrap();
    let original = voice_line(client, first).await;
    let pcm = 640_i16.to_le_bytes().repeat(240);
    provider
        .simulate_audio(session, pcm.clone().into())
        .await
        .unwrap();
    output.played(&pcm);
    original
}

async fn question_before_reply(
    client: &roomkit_tui::Client,
    user: &str,
    mut reply: roomkit_tui::protocol::Message,
) -> roomkit_tui::protocol::Message {
    let mut question: Option<roomkit_tui::protocol::Message> = None;
    loop {
        match event(client).await {
            Event::Item {
                item: Item::Message(m),
                ..
            } if m.text == user => question = Some(m),
            Event::Item {
                item: Item::Message(m),
                ..
            } if m.id == reply.id => reply = m,
            _ => continue,
        }
        if question
            .as_ref()
            .is_some_and(|q| q.position.unwrap().key() < reply.position.unwrap().key())
        {
            return question.unwrap();
        }
    }
}

async fn reopened_messages(
    app: &Application,
    state_dir: &std::path::Path,
) -> Vec<roomkit_tui::protocol::Message> {
    let capacity = NonZeroUsize::new(256).unwrap();
    let (connection, host) = connection(capacity);
    let engine = tokio::spawn(app.session().run(host));
    let (client, bridge) =
        crate::voice::connect(connection, app.kit.clone(), capacity, state_dir.to_owned());
    let Event::Snapshot(snapshot) = event(&client).await else {
        panic!("expected snapshot")
    };
    let rows = snapshot
        .items
        .into_iter()
        .filter_map(|i| match i {
            Item::Message(m) => Some(m),
            _ => None,
        })
        .collect();
    drop(client);
    bridge.await.unwrap();
    engine.await.unwrap().unwrap();
    rows
}

mod cache;
