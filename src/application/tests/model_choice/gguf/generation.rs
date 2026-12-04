//! The two editors use the agent's own GGUF and the conversation's GGUF respectively.
use super::*;

#[tokio::test]
async fn gguf_generation_settings_follow_the_model_and_survive_reopen() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut app = open_local(root.path(), state.path()).await;
    let action = "gguf - generation";
    let agent_action = "gguf code generation";
    let changes = [
        ("temperature", "1.0"),
        ("top_p", "0.95"),
        ("top_k", "20"),
        ("min_p", "0.0"),
        ("presence_penalty", "0.0"),
        ("repetition_penalty", "1.0"),
        ("reasoning_effort", "high"),
        ("preserve_thinking", "false"),
    ];
    edit_profile(&mut app, "agents", "edit:code", &changes).await;
    assert_eq!(
        app.view.model.as_ref().unwrap().effort.as_deref(),
        Some("high")
    );
    let CommandResult::Switch(off) = invoke(&app, "effort", "off").await else {
        panic!("effort switch")
    };
    assert_eq!(off.model.as_ref().unwrap().effort.as_deref(), Some("off"));
    app.view = *off;
    let CommandResult::Switch(reset) = invoke(&app, "effort", "default").await else {
        panic!("effort reset")
    };
    assert_eq!(
        reset.model.as_ref().unwrap().effort.as_deref(),
        Some("high")
    );
    app.view = *reset;
    let initial = opened(&model(&app, action).await);
    assert_eq!(initial["temperature"], "1");
    assert_eq!(initial["min_p"], "0");
    assert_eq!(initial["preserve_thinking"], "false");
    std::fs::write(root.path().join("other.gguf"), b"fixture").unwrap();
    let CommandResult::Switch(view) = model(&app, "other.gguf").await else {
        panic!("model switch")
    };
    app.view = *view;
    assert_eq!(opened(&model(&app, action).await)["top_k"], "");
    edit_profile(
        &mut app,
        "model",
        action,
        &[("reasoning_effort", "off"), ("temperature", "0.7")],
    )
    .await;
    assert_eq!(opened(&invoke(&app, "agents", agent_action).await), initial);
    let err = submit_profile(&app, "model", action, &[("top_p", "1.1")])
        .await
        .err()
        .unwrap();
    assert!(err.to_string().contains("Top P"));
    assert_eq!(opened(&model(&app, action).await)["top_p"], "");
    app.close().await.unwrap();
    drop(app);
    let mut app = open_local(root.path(), state.path()).await;
    assert_eq!(opened(&invoke(&app, "agents", agent_action).await), initial);
    let clear: Vec<_> = changes
        .iter()
        .map(|&(name, _)| {
            (
                name,
                if matches!(name, "reasoning_effort" | "preserve_thinking") {
                    "default"
                } else {
                    ""
                },
            )
        })
        .collect();
    edit_profile(&mut app, "agents", "edit:code", &clear).await;
    let cleared = opened(&invoke(&app, "agents", agent_action).await);
    assert_eq!(cleared["min_p"], "");
    assert_eq!(cleared["preserve_thinking"], "default");
    app.close().await.unwrap();
}

#[tokio::test]
async fn agent_form_keeps_sampling_bound_to_the_gguf_it_opened_with() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut app = open_local(root.path(), state.path()).await;
    std::fs::write(root.path().join("other.gguf"), b"fixture").unwrap();

    edit_profile(&mut app, "agents", "edit:code", &[("top_k", "20")]).await;
    // The picker opens the agent editor on the unsaved selection.
    let pick = "use-model:code:other.gguf";
    assert_eq!(opened(&invoke(&app, "agents", pick).await)["top_k"], "");
    edit_profile(&mut app, "agents", pick, &[("top_k", "40")]).await;
    // Typing a different model in the open editor keeps its previous sampling values.
    edit_profile(
        &mut app,
        "agents",
        "edit:code",
        &[("model", "initial.gguf"), ("top_k", "32")],
    )
    .await;
    assert_eq!(
        opened(&invoke(&app, "agents", "edit:code").await)["top_k"],
        "20"
    );
    assert_eq!(opened(&invoke(&app, "agents", pick).await)["top_k"], "32");
    app.close().await.unwrap();
}
