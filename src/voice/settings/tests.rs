use super::*;
use crate::profiles::model::{Authentication, Provider};
use crate::providers::ProviderKind;

fn connection(id: &str, kind: ProviderKind, base: &str) -> Provider {
    Provider {
        id: id.into(),
        label: format!("Connection {id}"),
        kind,
        base_url: base.into(),
        timeout_seconds: 30,
        subscription: None,
        authentication: Authentication::Stored {
            key: "test-key".into(),
        },
    }
}

#[test]
fn only_realtime_connections_are_offered_and_an_explicit_selection_never_falls_back()
-> crate::Result<()> {
    let official = connection(
        "official",
        ProviderKind::OpenAi,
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
    let mut prefs = Preferences::default();
    assert_eq!(
        provider::resolve(&prefs, &all)?.1.map(|p| p.id.as_str()),
        Some("official")
    );
    let mut another = official;
    another.id = "second".into();
    all.insert(another.id.clone(), another);
    assert!(provider::resolve(&prefs, &all).is_err());
    prefs.connection = Some("gemini".into());
    assert!(provider::resolve(&prefs, &all).is_err());
    prefs.connection = Some("removed".into());
    assert!(provider::resolve(&prefs, &all).is_err());
    prefs.connection = Some("proxy".into());
    prefs.model = "gpt-live-1".into();
    let (adapter, profile) = provider::resolve(&prefs, &all)?;
    let live = adapter.build(&prefs, profile)?;
    assert_eq!(live.model_name(), prefs.model);
    assert!(live.supports_integrator_delegation());
    Ok(())
}

#[test]
fn voice_form_round_trips_profile_voice_and_device_ids_without_copying_the_key() -> crate::Result<()>
{
    let dir = tempfile::tempdir()?;
    let p = connection("studio", ProviderKind::OpenAi, "https://api.openai.com/v1");
    let connections = Connections::from([(p.id.clone(), p)]);
    let stored = serde_json::json!({"schema":1,"profiles":connections});
    crate::storage::write_atomic(
        &dir.path().join("connections.json"),
        &serde_json::to_vec(&stored)?,
    )?;
    let build = || -> crate::Result<Editor> {
        Ok(Editor::new(
            Preferences::load(dir.path())?,
            &connections,
            vec![
                Choice::new("", "System default"),
                Choice::new("in:12", "USB mic"),
            ],
            vec![
                Choice::new("", "System default"),
                Choice::new("out:18", "Headphones"),
            ],
        ))
    };
    let mut editor = build()?;
    let mut stale = build()?;
    let mut values: FormValues = [
        ("connection", "studio"),
        ("model", "gpt-live-1"),
        ("voice", "brise"),
        ("input", "in:12"),
        ("output", "out:18"),
    ]
    .into_iter()
    .collect();
    let token = editor.form.id.clone();
    assert!(editor.save(dir.path(), "old", &values).is_err());
    values.insert("input", "out:18");
    assert!(editor.save(dir.path(), &token, &values).is_err());
    values.insert("input", "in:12");
    editor.save(dir.path(), &token, &values)?;
    assert!(
        stale
            .save(dir.path(), &stale.form.id.clone(), &values)
            .is_err()
    );
    let reopened = build()?;
    assert!(
        reopened
            .form
            .fields
            .iter()
            .all(|field| values.get(&field.name) == Some(field.value.as_str()))
    );
    let opts = reopened.saved.value.audio();
    assert!(matches!(opts.input_device, Some(AudioDevice::Name(ref id)) if id=="in:12"));
    assert!(matches!(opts.output_device, Some(AudioDevice::Name(ref id)) if id=="out:18"));
    assert!(opts.aec.is_some() && !opts.mute_mic_during_playback);
    assert!(!std::fs::read_to_string(dir.path().join("voice.json"))?.contains("test-key"));
    Ok(())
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
    let prefs = Preferences {
        connection: Some(profile.id.clone()),
        voice: "sillage".into(),
        ..Default::default()
    };
    let connections = Connections::from([(profile.id.clone(), profile)]);
    let (adapter, selected) = provider::resolve(&prefs, &connections)?;
    let provider = adapter.build(&prefs, selected)?;
    let call = crate::voice::VoiceCall::open(
        "test-room",
        vec![],
        adapter,
        prefs.voice,
        provider,
        Arc::new(MockRealtimeTransport::new()),
        |_| {},
    )?;
    let headers = timeout(Duration::from_secs(5), requests.recv())
        .await?
        .ok_or("Voice session did not reach the selected endpoint")?;
    assert_eq!(headers["authorization"], "Bearer test-key");
    call.close().await;
    server.abort();
    Ok(())
}
