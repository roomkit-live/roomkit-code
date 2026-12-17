use super::*;
use crate::profiles::model::{Authentication, Provider};
use crate::providers::ProviderKind;
use crate::voice::provider::{self, Connections};
use roomkit::voice::VoiceBackend;
use roomkit_tui::protocol::{Event, FormValues};

fn connection(id: &str, kind: ProviderKind, base: &str) -> Provider {
    Provider {
        id: id.into(),
        label: format!("Connection {id}"),
        kind,
        base_url: base.into(),
        llama_binary: None,
        timeout_seconds: 30,
        subscription: None,
        authentication: Authentication::Stored {
            key: "test-key".into(),
        },
    }
}

#[test]
fn voice_requires_an_explicit_compatible_connection_and_never_falls_back() -> crate::Result<()> {
    let official = connection(
        "official",
        ProviderKind::OpenAiApi,
        "https://api.openai.com/v1",
    );
    let proxy = connection("proxy", ProviderKind::OpenAi, "https://proxy.example/v1");
    let gemini = connection(
        "gemini",
        ProviderKind::Gemini,
        "https://generativelanguage.googleapis.com/v1beta",
    );
    let mut all: Connections = [official.clone(), proxy, gemini]
        .into_iter()
        .map(|p| (p.id.clone(), p))
        .collect();
    let mut prefs = VoiceAgent::default();
    assert!(provider::resolve(&prefs, &all).is_err());
    prefs.connection = Some("official".into());
    assert_eq!(provider::resolve(&prefs, &all)?.1.id, "official");
    let mut another = official;
    another.id = "second".into();
    all.insert(another.id.clone(), another);
    prefs.connection = None;
    assert!(provider::resolve(&prefs, &all).is_err());
    prefs.connection = Some("gemini".into());
    let (adapter, _) = provider::resolve(&prefs, &all)?;
    assert_eq!(adapter.id(), "gemini-live");
    assert!(prefs.validate(adapter).is_err());
    prefs.connection = Some("removed".into());
    assert!(provider::resolve(&prefs, &all).is_err());
    prefs.connection = Some("proxy".into());
    prefs.model = "gpt-live-1".into();
    let (adapter, profile) = provider::resolve(&prefs, &all)?;
    let live = adapter.build(&prefs, profile, Arc::new(|_, _| {}))?;
    assert_eq!(live.model_name(), prefs.model);
    assert!(live.supports_integrator_delegation());
    Ok(())
}

fn choose(editor: &mut Editor, dir: &Path, screen: Event, label: &str) -> crate::Result<Event> {
    let Event::Choices { choices, .. } = screen else {
        return Err("Expected a choice list".into());
    };
    let id = choices
        .iter()
        .find(|choice| choice.label.trim_start_matches("● ") == label)
        .ok_or("Missing choice")?;
    editor
        .choose(dir, &id.value)?
        .ok_or_else(|| "Unexpected navigation to providers".into())
}

#[test]
fn named_profiles_use_agent_lists_and_preserve_devices_and_legacy_settings() -> crate::Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let p = connection("studio", ProviderKind::OpenAi, "https://api.openai.com/v1");
    let profiles = Connections::from([(p.id.clone(), p)]);
    let stored = serde_json::json!({"schema":1,"profiles":profiles});
    crate::storage::write_atomic(&dir.join("connections.json"), &serde_json::to_vec(&stored)?)?;
    let old = serde_json::json!({"connection":"studio","model":"gpt-live-1.1","voice":"brise","input":"in:12","output":"out:18"});
    crate::storage::write_atomic(&dir.join("voice.json"), &serde_json::to_vec(&old)?)?;
    let mut editor = Editor::open(dir, "main")?;
    let home = editor.home();
    let Event::Choices { choices, .. } = &home else {
        return Err("expected settings".into());
    };
    assert!(
        choices
            .iter()
            .any(|c| c.label == "Provider connection" && c.description == "Connection studio")
    );
    let quick = choose(&mut editor, dir, home, "Speaking voice")?;
    assert!(
        matches!(quick,Event::Choices{ref choices,..} if choices.iter().any(|c|c.setting.as_ref().is_some_and(|s|s.status=="Selected")))
    );
    let home = editor.home();
    let agents = choose(&mut editor, dir, home.clone(), "Voice agents")?;
    assert!(choose(&mut editor, dir, home, "Voice agents").is_err());
    let connections = choose(&mut editor, dir, agents, "+ Add voice agent")?;
    let models = choose(&mut editor, dir, connections, "Connection studio")?;
    let voices = choose(&mut editor, dir, models, "GPT-Live 1")?;
    let Event::Form { form, .. } = choose(&mut editor, dir, voices, "Sillage (fr)")? else {
        return Err("Expected profile name".into());
    };
    let values: FormValues = [("name", "French studio")].into_iter().collect();
    assert!(editor.submit(dir, "stale", &values).is_err());
    let lease = crate::profiles::profile_edit_lease(&dir.join("connections.json"))?;
    assert!(editor.submit(dir, &form.id, &values).is_err());
    assert_eq!(Settings::load(dir)?.value.agents.len(), 1);
    drop(lease);
    let agents = editor.submit(dir, &form.id, &values)?;
    let saved = Settings::load(dir)?.value;
    let active = saved.active()?;
    assert_eq!(
        (
            &*active.name,
            active.connection.as_deref(),
            &*active.model,
            &*active.voice
        ),
        ("French studio", Some("studio"), "gpt-live-1", "sillage")
    );
    assert_eq!(saved.agents["default"].voice, "brise");
    assert_legacy_audio(&saved);
    let menu = choose(&mut editor, dir, agents, "GPT-Live")?;
    let voice_list = choose(&mut editor, dir, menu, "Change speaking voice")?;
    let agents = choose(&mut editor, dir, voice_list, "Cedar (en)")?;
    assert_eq!(Settings::load(dir)?.value.active()?.voice, "sillage");
    let menu = choose(&mut editor, dir, agents, "GPT-Live")?;
    let _ = choose(&mut editor, dir, menu, "Select agent")?;
    assert_eq!(Settings::load(dir)?.value.active()?.voice, "cedar");
    assert!(!std::fs::read_to_string(dir.join("voice.json"))?.contains("test-key"));
    Ok(())
}

#[test]
fn the_home_picker_links_an_existing_provider_without_opening_provider_management()
-> crate::Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let api = connection("api", ProviderKind::OpenAi, "https://api.openai.com/v1");
    let mut chat = connection("chat", ProviderKind::OpenAi, "https://api.openai.com/v1");
    chat.authentication = Authentication::ChatGpt {
        account: uuid::Uuid::new_v4().to_string(),
    };
    let profiles = Connections::from([(api.id.clone(), api), (chat.id.clone(), chat)]);
    crate::storage::write_atomic(
        &dir.join("connections.json"),
        &serde_json::to_vec(&serde_json::json!({"schema":1,"profiles":profiles}))?,
    )?;
    let mut editor = Editor::open(dir, "main")?;
    let home = editor.home();
    let picker = choose(&mut editor, dir, home, "Provider connection")?;
    let reason = choose(&mut editor, dir, picker, "Unavailable · Connection chat")?;
    assert!(matches!(&reason,Event::Choices {title,..} if title.contains("API key")));
    let view = choose(&mut editor, dir, reason, "Connection api")?;
    assert!(
        matches!(view,Event::Choices {title,..} if title.contains("Voice connection selected"))
    );
    let settings = Settings::load(dir)?.value;
    assert_eq!(settings.active()?.connection.as_deref(), Some("api"));
    assert_eq!(settings.active()?.voice, "marin");
    Ok(())
}

#[test]
fn a_gemini_profile_reuses_an_existing_key_and_offers_native_models_and_voices() -> crate::Result<()>
{
    let dir = tempfile::tempdir()?;
    let google = connection(
        "studio",
        ProviderKind::Gemini,
        ProviderKind::Gemini.info().default_url,
    );
    let profiles = Connections::from([(google.id.clone(), google)]);
    crate::storage::write_atomic(
        &dir.path().join("connections.json"),
        &serde_json::to_vec(&serde_json::json!({"schema":1,"profiles":profiles}))?,
    )?;
    let mut editor = Editor::open(dir.path(), "main")?;
    let home = editor.home();
    let list = choose(&mut editor, dir.path(), home, "Voice agents")?;
    let connections = choose(&mut editor, dir.path(), list, "+ Add voice agent")?;
    let models = choose(&mut editor, dir.path(), connections, "Connection studio")?;
    let voices = choose(&mut editor, dir.path(), models, "Gemini 4 Live")?;
    let Event::Form { form, .. } = choose(&mut editor, dir.path(), voices, "Kore")? else {
        return Err("Expected profile name".into());
    };
    editor.submit(
        dir.path(),
        &form.id,
        &[("name", "Studio Gemini")].into_iter().collect(),
    )?;
    let saved = Settings::load(dir.path())?.value;
    let active = saved.active()?;
    let (adapter, profile) = provider::resolve(active, &profiles)?;
    active.validate(adapter)?;
    assert_eq!(
        adapter
            .build(active, profile, Arc::new(|_, _| {}))?
            .model_name(),
        "gemini-4-live"
    );
    assert_eq!(active.voice, "Kore");
    assert!(!active.live_captions);
    let home = editor.home();
    let enabled = choose(&mut editor, dir.path(), home, "Live microphone captions")?;
    assert!(
        matches!(&enabled, Event::Choices {choices,..} if choices.iter()
        .any(|row| row.label == "Live microphone captions" && row.description.starts_with("On") && row.description.contains("billed")))
    );
    assert!(Settings::load(dir.path())?.value.active()?.live_captions);
    let list = choose(&mut editor, dir.path(), enabled, "Voice agents")?;
    let agent = choose(&mut editor, dir.path(), list, "Studio Gemini")?;
    choose(&mut editor, dir.path(), agent, "Live microphone captions")?;
    assert!(!Settings::load(dir.path())?.value.active()?.live_captions);
    check_duplex_selection(&mut editor, dir.path())?;
    assert_eq!(saved.agents["default"].model, VoiceAgent::default().model);
    let options = saved.audio(adapter);
    assert_eq!(
        (options.input_sample_rate, options.output_sample_rate),
        (16_000, 24_000)
    );
    assert!(roomkit_providers_local_audio::LocalAudioBackend::new(options)?.feeds_aec_reference());
    Ok(())
}

fn check_duplex_selection(editor: &mut Editor, dir: &Path) -> crate::Result<()> {
    let home = editor.home();
    let home = choose(editor, dir, home, "Live microphone captions")?;
    let list = choose(editor, dir, home, "Voice agents")?;
    let agent = choose(editor, dir, list, "Studio Gemini")?;
    let models = choose(editor, dir, agent, "Change model")?;
    choose(editor, dir, models, "Gemini Live Duplex 1")?;
    let updated = Settings::load(dir)?.value;
    assert_eq!(updated.active()?.model, provider::DUPLEX);
    assert!(!updated.active()?.live_captions);
    assert!(
        matches!(editor.home(), Event::Choices {choices,..} if choices.iter()
        .all(|row| row.label != "Live microphone captions"))
    );
    Ok(())
}

#[test]
fn deleting_an_active_profile_requires_confirmation_and_concurrent_edits_are_rejected()
-> crate::Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let mut first = Editor::open(dir, "main")?;
    let mut second = Editor::open(dir, "second")?;
    fn confirm(editor: &mut Editor, dir: &Path) -> crate::Result<Event> {
        let home = editor.home();
        let list = choose(editor, dir, home, "Voice agents")?;
        let agent = choose(editor, dir, list, "GPT-Live")?;
        choose(editor, dir, agent, "Delete agent")
    }
    let a = confirm(&mut first, dir)?;
    let b = confirm(&mut second, dir)?;
    assert!(Settings::load(dir)?.value.active().is_ok());
    let list = choose(&mut first, dir, a, "Delete voice agent")?;
    assert!(Settings::load(dir)?.value.active().is_err());
    assert!(choose(&mut second, dir, b, "Delete voice agent").is_err());
    let new = choose(&mut first, dir, list, "+ Add voice agent")?;
    let Event::Choices { choices, .. } = new else {
        return Err("Expected provider connections".into());
    };
    let manage = choices
        .iter()
        .find(|c| c.label == "+ Add API connection")
        .ok_or("Missing provider manager")?;
    assert!(first.choose(dir, &manage.value)?.is_none());
    Ok(())
}

fn assert_legacy_audio(saved: &Settings) {
    assert_eq!(saved.input.as_deref(), Some("in:12"));
    assert_eq!(saved.output.as_deref(), Some("out:18"));
    let opts = saved.audio(Adapter::GptLive);
    assert!(matches!(opts.input_device,Some(AudioDevice::Name(ref id)) if id=="in:12"));
    assert!(matches!(opts.output_device,Some(AudioDevice::Name(ref id)) if id=="out:18"));
    assert!(opts.aec.is_some() && !opts.mute_mic_during_playback);
}

#[tokio::test]
async fn gpt_live_dials_the_selected_connections_api_base_with_its_stored_key() -> crate::Result<()>
{
    use axum::{Router, http::StatusCode, routing::get};
    use roomkit_realtime::MockRealtimeTransport;
    use std::time::Duration;
    use tokio::{net::TcpListener, sync::mpsc, time::timeout};

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}/gateway/v1/", listener.local_addr()?);
    let (sent, mut requests) = mpsc::channel(1);
    let router = Router::new().route(
        "/gateway/v1/live/sessions",
        get(move |headers: axum::http::HeaderMap| async move {
            let _ = sent.send(headers).await;
            StatusCode::UNAUTHORIZED
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await });
    let profile = connection("studio", ProviderKind::OpenAi, &base);
    let prefs = VoiceAgent {
        connection: Some(profile.id.clone()),
        voice: "sillage".into(),
        ..Default::default()
    };
    let connections = Connections::from([(profile.id.clone(), profile)]);
    let (adapter, selected) = provider::resolve(&prefs, &connections)?;
    let mut call = crate::voice::VoiceCall::open(
        "test-room",
        vec![],
        adapter,
        prefs.voice.clone(),
        |preview| adapter.build(&prefs, selected, preview),
        Arc::new(MockRealtimeTransport::new()),
        |_| {},
    )?;
    let headers = timeout(Duration::from_secs(5), requests.recv())
        .await?
        .ok_or("Voice session did not reach the selected endpoint")?;
    assert_eq!(headers["authorization"], "Bearer test-key");
    let stopped = timeout(Duration::from_secs(5), call.events.recv()).await?;
    assert!(
        matches!(stopped, Some(crate::voice::audio::Heard::Ended(ref s)) if s.contains("Voice could not start (gpt-live-1.1 · sillage)") && s.contains("HTTP 401") && s.contains("/providers"))
    );
    while call.closing_event().await.is_some() {}
    server.abort();
    Ok(())
}
