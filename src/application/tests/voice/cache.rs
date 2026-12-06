use super::*;

async fn speak(app: &Application, project: &std::path::Path) {
    use roomkit::model::{ChannelType, EventSource, RoomEvent, TextContent};
    let mut voice = EventSource::new(app.view.agent.clone(), ChannelType::AI);
    voice.provider = Some("gpt-live".into());
    let mut speech = RoomEvent::new(
        app.view.room.clone(),
        voice,
        TextContent::new("Spoken acknowledgement."),
    );
    speech.metadata.insert("voice_speech".into(), true.into());
    app.kit
        .commit_event(&app.view.room, speech, Default::default())
        .await
        .unwrap();
    crate::voice::record(
        &app.router(project),
        &app.view,
        &"voice-heard-fixture".into(),
        "Spoken follow-up.",
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn speech_arriving_during_inference_extends_the_model_history_after_reopen() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![("list", json!({"path":"."}))]).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let held = mock.turns_held.lock().await;
    let speaking = async {
        tokio::time::timeout(Duration::from_secs(5), async {
            while mock.requests.lock().unwrap().is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        speak(&app, project.path()).await;
        drop(held);
    };
    tokio::join!(turn_operation(&app, "while-speaking"), speaking);
    app.close().await.unwrap();
    drop(app);
    let reopened = Application::open(&settings, String::new()).await.unwrap();
    submit_prompt(&reopened, "followup", "Continue after the voice call.").await;
    submit_prompt(&reopened, "another-turn", "And now?").await;
    {
        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests.len(), 4);
        let generated = requests[1]["messages"].as_array().unwrap();
        let replayed = requests[2]["messages"].as_array().unwrap();
        assert!(
            replayed.starts_with(generated),
            "the first request and tool round must remain a prefix"
        );
        let suffix = &replayed[generated.len()..];
        assert_eq!(suffix[0]["content"], "Project inspection complete.");
        assert_eq!(suffix[1]["content"], "Spoken acknowledgement.");
        assert_eq!(suffix[2]["content"], "Spoken follow-up.");
        assert!(
            requests[3]["messages"]
                .as_array()
                .unwrap()
                .starts_with(replayed)
        );
    }
    reopened.close().await.unwrap();
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the local Mirai catalogue and installed Qwen3.5-0.8B-M"]
async fn native_uzu_restores_the_kv_prefix_after_a_voice_delegation() -> crate::Result<()> {
    use super::super::images;
    use roomkit::model::EventType;
    let project = tempfile::tempdir()?;
    let state = tempfile::tempdir()?;
    let cli = Cli::try_parse_from([
        "roomkit-code",
        project.path().to_str().unwrap(),
        "--state-dir",
        state.path().to_str().unwrap(),
        "--provider",
        "uzu",
        "--model",
        "trymirai/Qwen3.5-0.8B-M",
        "--session",
        "main",
        "--no-auto-title",
        "--max-output-tokens",
        "96",
    ])?;
    let settings = Settings::load(&cli)?;
    let app = Application::open(&settings, String::new()).await?;
    crate::voice::record(
        &app.router(project.path()),
        &app.view,
        &"voice-heard-request".into(),
        "What is two plus two? Answer with one word.",
    )
    .await
    .unwrap();
    let (client, task) = images::attach(&app, project.path()).await;
    client.try_send(images::request(
        &app,
        Command::Answer {
            agent: app.view.agent.as_str().into(),
        },
    ))?;
    tokio::time::timeout(Duration::from_secs(20), async {
        while !app
            .kit
            .get_timeline(&app.view.room, Default::default())
            .await
            .unwrap()
            .iter()
            .any(|row| row.r#type == EventType::InstructionRead)
        {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await?;
    speak(&app, project.path()).await;
    images::completed_with_timeout(&client, Duration::from_secs(120)).await;
    drop(client);
    task.await??;
    let rows = app
        .kit
        .get_timeline(&app.view.room, Default::default())
        .await?;
    let heard = rows
        .iter()
        .find(|r| r.metadata.contains_key("voice_speech"))
        .unwrap();
    let reply = rows
        .iter()
        .find(|r| r.metadata.contains_key("ai_last_usage"))
        .unwrap();
    assert!(
        reply.metadata[crate::voice::history::READ_THROUGH]
            .as_u64()
            .unwrap()
            < heard.index
            && heard.index < reply.index
    );
    let before = reply.metadata["ai_last_usage"]["input_tokens"]
        .as_u64()
        .unwrap();
    app.close().await?;
    drop(app);

    let app = Application::open(&settings, String::new()).await?;
    submit_prompt(&app, "followup", "Reply with one word.").await;
    let rows = app
        .kit
        .get_timeline(&app.view.room, Default::default())
        .await?;
    let reply = rows
        .iter()
        .rev()
        .find(|r| r.metadata.contains_key("ai_last_usage"))
        .unwrap();
    let usage = &reply.metadata["ai_last_usage"];
    let restored = reply.metadata.get("uzu_checkpoint_restore");
    eprintln!("First prefill {before} tokens, follow-up {usage}, checkpoint {restored:?}");
    assert!(
        restored.is_some(),
        "Uzu miss: {:?}",
        reply.metadata.get("uzu_cache_miss")
    );
    assert!(usage["cache_read_input_tokens"].as_u64().unwrap() >= before);
    app.close().await?;
    Ok(())
}
