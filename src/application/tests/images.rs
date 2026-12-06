use super::*;
use roomkit_tui::{
    Client,
    protocol::{ImageMessage, OperationId},
};

async fn next(client: &Client, timeout: Duration) -> Event {
    tokio::time::timeout(timeout, async {
        loop {
            match client.try_recv() {
                Ok(event) => return event,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    tokio::time::sleep(Duration::from_millis(2)).await
                }
                Err(error) => panic!("Attachment disconnected: {error}"),
            }
        }
    })
    .await
    .unwrap()
}
pub(super) async fn attach(
    app: &Application,
    workspace: &std::path::Path,
) -> (
    Client,
    tokio::task::JoinHandle<std::result::Result<(), roomkit_tui_engine::AdapterError>>,
) {
    let (client, host) = connection(NonZeroUsize::new(64).unwrap());
    let handler = crate::sessions::Sessions {
        kit: app.kit.clone(),
        workspace: workspace.to_path_buf(),
        channel: app.channel.id().clone(),
        policy: app.policy.clone(),
        profiles: app.profiles.clone(),
        services: app.services.clone(),
    };
    let task = tokio::spawn(app.session().run_with_commands(host, handler));
    assert!(matches!(
        next(&client, Duration::from_secs(15)).await,
        Event::Snapshot(_)
    ));
    (client, task)
}
pub(super) fn request(app: &Application, command: Command) -> Request {
    Request::new(
        RequestId::new(91),
        OperationId::new(uuid::Uuid::new_v4().to_string()),
        app.view.room.as_str(),
        command,
    )
}
pub(super) async fn completed(client: &Client) -> Vec<Event> {
    completed_with_timeout(client, Duration::from_secs(15)).await
}

async fn completed_with_timeout(client: &Client, timeout: Duration) -> Vec<Event> {
    let mut events = vec![];
    loop {
        let event = next(client, timeout).await;
        assert!(
            !matches!(&event, Event::Reply { error: Some(_), .. }),
            "{event:?}"
        );
        if let Event::OperationFinished { outcome, .. } = event {
            assert_eq!(outcome, RunOutcome::Completed);
            return events;
        }
        events.push(event);
    }
}
#[tokio::test]
async fn images_reach_the_provider_and_resume_from_private_references() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    assert!(!app.view.can_attach_images);
    edit_profile(&mut app, "agents", "edit:code", &[("vision", "enabled")]).await;
    assert!(app.view.can_attach_images);
    let image = crate::images::tests::fixture().unwrap();
    let (client, task) = attach(&app, root.path()).await;
    client
        .try_send(request(
            &app,
            Command::SubmitImages {
                agent: "code".into(),
                message: Box::new(ImageMessage::new(
                    "Describe this image.",
                    vec![image.clone()],
                )),
            },
        ))
        .unwrap();
    let events = completed(&client).await;
    let payload = format!("data:image/png;base64,{}", image.data);
    assert!(events.iter().any(|event| matches!(event, Event::Item { item: Item::Message(m), .. } if m.text.contains("Image 1"))));
    assert!(!format!("{events:?}").contains(&image.data));
    let first = mock.requests.lock().unwrap().first().unwrap().clone();
    assert!(
        first["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["content"]
                .as_array()
                .is_some_and(|parts| parts.iter().any(|p| p["image_url"]["url"] == payload))),
        "{first}"
    );
    let timeline = app
        .kit
        .get_timeline(&app.view.room, Default::default())
        .await
        .unwrap();
    let stored = serde_json::to_string(&timeline).unwrap();
    assert!(stored.contains("attachment://"));
    assert!(!stored.contains(&image.data));
    drop(client);
    task.await.unwrap().unwrap();
    app.close().await.unwrap();
    drop(app);
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert!(app.view.can_attach_images);
    let (client, task) = attach(&app, root.path()).await;
    client
        .try_send(request(
            &app,
            Command::Submit {
                agent: "code".into(),
                text: "What color is it?".into(),
            },
        ))
        .unwrap();
    completed(&client).await;
    let resumed = mock.requests.lock().unwrap().last().unwrap().clone();
    assert!(resumed["messages"].as_array().unwrap().iter().any(|m| {
        m["content"]
            .as_array()
            .is_some_and(|parts| parts.iter().any(|p| p["image_url"]["url"] == payload))
    }));
    drop(client);
    task.await.unwrap().unwrap();
    app.close().await.unwrap();
}
#[tokio::test]
async fn invalid_images_and_text_only_agents_never_call_the_provider() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    for vision in [false, true] {
        if vision {
            edit_profile(&mut app, "agents", "edit:code", &[("vision", "enabled")]).await;
        }
        let (client, task) = attach(&app, root.path()).await;
        let mut image = crate::images::tests::fixture().unwrap();
        if vision {
            image.width = 3;
        }
        client
            .try_send(request(
                &app,
                Command::SubmitImages {
                    agent: "code".into(),
                    message: Box::new(ImageMessage::new("", vec![image])),
                },
            ))
            .unwrap();
        loop {
            if let Event::Reply { error, .. } = next(&client, Duration::from_secs(15)).await {
                assert!(error.is_some());
                break;
            }
        }
        assert!(mock.requests.lock().unwrap().is_empty());
        assert!(!app._storage.database.with_file_name("attachments").exists());
        drop(client);
        task.await.unwrap().unwrap();
    }
    app.close().await.unwrap();
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[tokio::test]
#[ignore = "requires the local Mirai catalogue and installed Qwen4-35B-A3B-M"]
async fn uzu_accepts_pasted_images_for_the_visual_checkpoint_automatically() -> crate::Result<()> {
    let root = tempfile::tempdir()?;
    for (model, vision) in [
        ("trymirai/Qwen3.5-0.8B-M", false),
        ("trymirai/Qwen4-35B-A3B-M", true),
    ] {
        let state = tempfile::tempdir()?;
        let cli = Cli::try_parse_from([
            "roomkit-code",
            root.path().to_str().unwrap(),
            "--state-dir",
            state.path().to_str().unwrap(),
            "--provider",
            "uzu",
            "--model",
            model,
            "--session",
            "main",
            "--no-auto-title",
            "--max-output-tokens",
            "128",
            "--context-window",
            if vision { "1048576" } else { "8192" },
        ])?;
        let settings = Settings::load(&cli)?;
        let app = Application::open(&settings, String::new()).await?;
        assert_eq!(app.view.can_attach_images, vision);
        if vision {
            let (client, task) = attach(&app, root.path()).await;
            use base64::Engine as _;
            let mut png = Vec::new();
            let mut encoder = png::Encoder::new(&mut png, 224, 224);
            encoder.set_color(png::ColorType::Rgb);
            let mut writer = encoder.write_header()?;
            writer.write_image_data(&[255, 0, 0].repeat(224 * 224))?;
            writer.finish()?;
            let image = roomkit_tui::protocol::ImageUpload::png(
                "sample.png",
                base64::engine::general_purpose::STANDARD.encode(png),
                224,
                224,
            );
            client.try_send(request(
                &app,
                Command::SubmitImages {
                    agent: app.view.agent.as_str().into(),
                    message: Box::new(ImageMessage::new(
                        "What color is the attached image? Answer with one color in English.",
                        vec![image],
                    )),
                },
            ))?;
            completed_with_timeout(&client, Duration::from_secs(120)).await;
            let timeline = app
                .kit
                .get_timeline(&app.view.room, Default::default())
                .await?;
            let answers: Vec<_> = timeline
                .iter()
                .filter(|e| e.source.channel_id.as_str() == app.view.agent.as_str())
                .filter_map(|e| match &e.content {
                    roomkit::model::EventContent::Text(text) => Some(&text.body),
                    _ => None,
                })
                .collect();
            assert!(
                answers
                    .iter()
                    .any(|answer| answer.to_ascii_lowercase().contains("red")),
                "{answers:?}"
            );
            drop(client);
            task.await??;
        }
        app.close().await?;
    }
    Ok(())
}
