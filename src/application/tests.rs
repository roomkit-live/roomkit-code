//! Exercise the assembled product through HTTP, filesystem tools and its UI protocol.

#![expect(clippy::unwrap_used, reason = "fixture failures must fail the test")]
#![expect(
    clippy::panic,
    reason = "an unexpected disconnection must fail the test"
)]

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{Json, Router, extract::State, routing::post};
use clap::Parser;
use roomkit_tui::{
    Session,
    protocol::{Command, Event, Item, Request, RequestId, RunOutcome, ToolState},
};
use serde_json::{Value, json};

use super::*;
use crate::config::Cli;

struct Mock {
    base_url: String,
    summary: Arc<Mutex<String>>,
    /// Held, the summaries wait: a request asked whole is answered once free.
    summaries_held: Arc<tokio::sync::Mutex<()>>,
    /// Held, the turns' requests wait.
    turns_held: Arc<tokio::sync::Mutex<()>>,
    requests: Arc<Mutex<Vec<Value>>>,
    headers: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
struct Fixture {
    reasoning: Option<String>,
    /// What a request asked whole, a compaction's summary, is answered.
    summary: Arc<Mutex<String>>,
    summaries_held: Arc<tokio::sync::Mutex<()>>,
    turns_held: Arc<tokio::sync::Mutex<()>>,
    answer: String,
    calls: Vec<(&'static str, Value)>,
    usage: Vec<Option<Value>>,
    requests: Arc<Mutex<Vec<Value>>>,
    headers: Arc<Mutex<Vec<String>>>,
}

impl Mock {
    async fn start(calls: Vec<(&'static str, Value)>) -> Self {
        Self::with_answer(calls, "Project inspection complete.").await
    }

    async fn with_answer(calls: Vec<(&'static str, Value)>, answer_text: &str) -> Self {
        Self::with_reports(calls, answer_text, vec![]).await
    }

    async fn with_reports(
        calls: Vec<(&'static str, Value)>,
        answer_text: &str,
        usage: Vec<Option<Value>>,
    ) -> Self {
        Self::serving(calls, answer_text, usage, None).await
    }

    /// A server whose summaries, the requests asked whole, read `summary`.
    async fn summarizing(answer_text: &str, summary: &str) -> Self {
        let mock = Self::serving(vec![], answer_text, vec![], None).await;
        *mock.summary.lock().unwrap() = summary.into();
        mock
    }

    /// A server that writes `reasoning` apart from each of its answers.
    async fn reasoning(
        calls: Vec<(&'static str, Value)>,
        answer_text: &str,
        reasoning: &str,
    ) -> Self {
        Self::serving(calls, answer_text, vec![], Some(reasoning.into())).await
    }

    async fn serving(
        calls: Vec<(&'static str, Value)>,
        answer_text: &str,
        usage: Vec<Option<Value>>,
        reasoning: Option<String>,
    ) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let headers = Arc::new(Mutex::new(Vec::new()));
        let summary = Arc::new(Mutex::new(SUMMARY.to_owned()));
        let (summaries_held, turns_held) = (Arc::default(), Arc::default());
        let router = Router::new()
            .route("/v1/chat/completions", post(answer))
            .route(
                "/v1/models",
                axum::routing::get(|| async {
                    Json(json!({"data":[{"id":"discovered-model","max_model_len":32768}]}))
                }),
            )
            .with_state(Fixture {
                reasoning,
                summary: summary.clone(),
                summaries_held: Arc::clone(&summaries_held),
                turns_held: Arc::clone(&turns_held),
                answer: answer_text.into(),
                calls,
                usage,
                requests: requests.clone(),
                headers: headers.clone(),
            });
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        Self {
            base_url,
            summary,
            summaries_held,
            turns_held,
            requests,
            headers,
            task,
        }
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The call's name that makes the mock server refuse a request, as it would
/// a credential: a failure the provider does not try again.
const REFUSED: &str = "!refused";

async fn answer(
    State(fixture): State<Fixture>,
    headers: axum::http::HeaderMap,
    Json(request): Json<Value>,
) -> (
    axum::http::StatusCode,
    [(&'static str, &'static str); 1],
    String,
) {
    use axum::http::StatusCode;
    fixture.headers.lock().unwrap().push(
        headers
            .get("authorization")
            .and_then(|h| h.to_str().ok())
            .unwrap_or_default()
            .into(),
    );
    let whole = request["stream"] != true;
    let index = {
        let mut requests = fixture.requests.lock().unwrap();
        let index = requests.len();
        requests.push(request);
        index
    };
    // A compaction's summary is asked whole, apart from the agent's turns.
    if whole {
        let _held = fixture.summaries_held.lock().await;
        let summary = json!({
            "choices": [{"index": 0, "message": {"role": "assistant", "content": *fixture.summary.lock().unwrap()}, "finish_reason": "stop"}],
        });
        let json = [("content-type", "application/json")];
        return (StatusCode::OK, json, summary.to_string());
    }
    let _held = fixture.turns_held.lock().await;
    if matches!(fixture.calls.get(index), Some((name, _)) if *name == REFUSED) {
        let refusal = json!({"error":{"message":"private server details"}}).to_string();
        let json = [("content-type", "application/json")];
        return (StatusCode::UNAUTHORIZED, json, refusal);
    }
    // A call named "" answers: a later request may call a tool.
    let (delta, reason) = match fixture.calls.get(index) {
        Some(("!batch", calls)) => {
            let batch: Vec<_> = calls.as_array().unwrap().iter().enumerate().map(|(n, call)| {
                json!({"index":n,"id":format!("call-{index}-{n}"),"type":"function","function":{"name":call[0],"arguments":call[1].to_string()}})
            }).collect();
            (json!({"tool_calls":batch}), "tool_calls")
        }
        Some((name, args)) if !name.is_empty() => (
            json!({"tool_calls":[{"index":0,"id":format!("call-{index}"),"type":"function","function":{"name":name,"arguments":args.to_string()}}]}),
            "tool_calls",
        ),
        _ => (json!({"content":fixture.answer}), "stop"),
    };
    let report = fixture
        .usage
        .get(index)
        .and_then(Option::as_ref)
        .map(|usage| format!("data: {}\n\n", json!({"choices":[], "usage":usage})))
        .unwrap_or_default();
    let reasoning = fixture
        .reasoning
        .as_ref()
        .map(|text| {
            let delta = json!({"reasoning_content":text});
            format!(
                "data: {}\n\n",
                json!({"choices":[{"index":0,"delta":delta}]})
            )
        })
        .unwrap_or_default();
    let body = format!(
        "{reasoning}data: {}\n\ndata: {}\n\n{report}data: [DONE]\n\n",
        json!({"choices":[{"index":0,"delta":delta}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":reason}]})
    );
    (
        StatusCode::OK,
        [("content-type", "text/event-stream")],
        body,
    )
}

/// What the mock server answers a request asked whole: a compaction's summary.
const SUMMARY: &str = "SUMMARY_OF_THE_EARLIER_TURNS";

/// The engine's own tools, which every agent declares beside the application's:
/// `read_stored_result` pages through an outcome the engine stored (roomkit-rs
/// RMK-1228); the delegation tools hand a task to another agent and follow it
/// (RMK-1532).
const ENGINE_TOOLS: [&str; 5] = [
    "ask_user",
    "read_stored_result",
    "delegate_task",
    "task_status",
    "cancel_task",
];

/// Application tools on an interactive default profile, independent of the engine tools.
fn interactive_tools() -> BTreeSet<&'static str> {
    crate::tool_catalog::DEFAULT_TOOL_IDS
        .iter()
        .chain(&crate::permissions::MODE_TOOLS)
        .copied()
        .chain(["send_message"])
        .collect()
}

fn settings(workspace: &std::path::Path, state: &std::path::Path, base: &str) -> Settings {
    let cli = Cli::try_parse_from([
        "roomkit-code",
        workspace.to_str().unwrap(),
        "--state-dir",
        state.to_str().unwrap(),
        "--base-url",
        base,
        "--model",
        "fixture-model",
        "--no-auto-title",
        "--session",
        "main",
    ])
    .unwrap();
    Settings::load(&cli).unwrap()
}

async fn turn(app: &Application) -> Session {
    turn_operation(app, "inspect-project").await
}

async fn turn_operation(app: &Application, operation: &str) -> Session {
    submit_prompt(app, operation, "Inspect the project.").await
}

async fn submit_prompt(app: &Application, operation: &str, prompt: &str) -> Session {
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let task = tokio::spawn(app.session().run(host));
    let limit = Duration::from_secs(13 + hooks::HOOK_SECONDS);
    let session = tokio::time::timeout(limit, async {
        let mut session = Session::default();
        let mut submitted = false;
        loop {
            match client.try_recv() {
                Ok(event) => {
                    if let Event::RunFinished { outcome, .. } = &event {
                        assert_eq!(*outcome, RunOutcome::Completed);
                    }
                    // A streamed run can finish before admission/delivery cleanup.
                    // Reattach or edit profiles only at the operation boundary.
                    let finished = if let Event::OperationFinished {
                        operation: id,
                        outcome,
                        ..
                    } = &event
                    {
                        assert_eq!(id.as_str(), operation);
                        assert_eq!(*outcome, RunOutcome::Completed);
                        true
                    } else {
                        false
                    };
                    session.apply(event);
                    if !submitted && let Some(snapshot) = session.snapshot() {
                        client
                            .try_send(Request::new(
                                RequestId::new(1),
                                operation,
                                snapshot.conversation.clone(),
                                Command::Submit {
                                    agent: snapshot.selected_agent.clone(),
                                    text: prompt.into(),
                                },
                            ))
                            .unwrap();
                        submitted = true;
                    }
                    if finished {
                        break session;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    tokio::time::sleep(Duration::from_millis(1)).await
                }
                Err(error) => panic!("Unexpected attachment failure: {error}"),
            }
        }
    })
    .await
    .unwrap();
    drop(client);
    task.await.unwrap().unwrap();
    session
}

/// Windows takes seconds to refuse a connection to a closed port, and the
/// provider tries several times: its next event can be that far away.
async fn event(client: &roomkit_tui::Client) -> Event {
    let limit = Duration::from_secs(if cfg!(windows) { 30 } else { 5 });
    tokio::time::timeout(limit, async {
        loop {
            match client.try_recv() {
                Ok(event) => return event,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    tokio::time::sleep(Duration::from_millis(1)).await
                }
                Err(error) => panic!("Unexpected disconnection: {error}"),
            }
        }
    })
    .await
    .unwrap()
}

fn command(client: &roomkit_tui::Client, id: u64, room: &str, command: Command) {
    client
        .try_send(Request::new(
            RequestId::new(id),
            format!("operation-{id}").as_str(),
            room,
            command,
        ))
        .unwrap();
}

async fn approval(client: &roomkit_tui::Client) -> roomkit_tui::protocol::Permission {
    loop {
        if let Event::PermissionRequested { permission, .. } = event(client).await {
            return permission;
        }
    }
}

/// Whether request `id` was refused. State the live updates restate, and
/// progress items such as a call shown again once its decision is asked, are
/// skipped; a reply to another request, or an action going on, is not.
async fn refused(client: &roomkit_tui::Client, id: u64) -> bool {
    loop {
        match event(client).await {
            Event::Reply { request, error, .. } => {
                return request == RequestId::new(id) && error.is_some();
            }
            Event::PermissionRequested { .. }
            | Event::RunStarted { .. }
            | Event::RunFinished { .. } => return false,
            _ => {}
        }
    }
}

async fn command_event(
    client: &roomkit_tui::Client,
    conversation: &str,
    name: &str,
    arguments: &str,
    id: u64,
) -> Event {
    client
        .try_send(Request::new(
            RequestId::new(id),
            format!("command-{id}").as_str(),
            conversation,
            Command::Invoke {
                name: name.into(),
                arguments: arguments.into(),
            },
        ))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match client.try_recv() {
                Ok(
                    event @ (Event::Snapshot(_)
                    | Event::Choices { .. }
                    | Event::Notice { .. }
                    | Event::Reply { error: Some(_), .. }),
                ) => return event,
                Ok(_) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    tokio::time::sleep(Duration::from_millis(1)).await
                }
                Err(error) => panic!("Controller disconnected: {error}"),
            }
        }
    })
    .await
    .unwrap()
}

fn saved_provider_id(settings: &Settings) -> String {
    let json: Value = serde_json::from_slice(
        &std::fs::read(settings.state_dir.join("connections.json")).unwrap(),
    )
    .unwrap();
    json["profiles"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone()
}

async fn profile_command(
    app: &Application,
    command: Command,
) -> Result<roomkit_tui_engine::CommandResult> {
    Ok(app
        .profiles
        .handle(
            &app.kit,
            app.channel.id(),
            Request::new(
                RequestId::new(99),
                "profile-operation",
                app.view.room.as_str(),
                command,
            ),
            app.view.clone(),
        )
        .await?)
}

async fn edit_profile(
    app: &mut Application,
    command: &str,
    action: &str,
    changes: &[(&str, &str)],
) {
    use roomkit_tui_engine::CommandResult;
    let CommandResult::Switch(view) = submit_profile(app, command, action, changes).await.unwrap()
    else {
        panic!("Expected refreshed view")
    };
    app.view = *view;
}

/// Adds a connection through its form, which then offers its models.
async fn add_connection(app: &Application, changes: &[(&str, &str)]) {
    use roomkit_tui_engine::CommandResult;
    let result = submit_profile(app, "providers", "add", changes).await;
    let Ok(CommandResult::Events(events)) = result else {
        panic!("Expected the new connection's models")
    };
    assert!(
        matches!(&events[..], [Event::Choices { title, .. }] if title.starts_with("Connected")),
        "{events:?}"
    );
}

/// Opens the `command` form for `action`, changes `changes` and submits it.
async fn submit_profile(
    app: &Application,
    command: &str,
    action: &str,
    changes: &[(&str, &str)],
) -> Result<roomkit_tui_engine::CommandResult> {
    use roomkit_tui::protocol::FormValues;
    use roomkit_tui_engine::CommandResult;
    let CommandResult::Events(events) = profile_command(
        app,
        Command::Invoke {
            name: command.into(),
            arguments: action.into(),
        },
    )
    .await
    .unwrap() else {
        panic!("Expected a form")
    };
    let form = events
        .into_iter()
        .find_map(|event| match event {
            Event::Form { form, .. } => Some(form),
            _ => None,
        })
        .unwrap();
    let mut values = form
        .fields
        .iter()
        .map(|field| (field.name.clone(), field.value.clone()))
        .collect::<FormValues>();
    for (name, value) in changes {
        values.insert(*name, *value);
    }
    profile_command(
        app,
        Command::SubmitForm {
            name: form.command,
            form: form.id,
            values: Box::new(values),
        },
    )
    .await
}

mod accounts;
mod anthropic;
mod anthropic_recovery;
mod approvals;
mod ask_user;
mod breakdown;
mod catalogue;
mod compaction;
mod conversation_agent;
mod conversation_settings;
mod delegation;
mod docs;
mod exit_summary;
mod file_access;
mod files;
mod global_agents;
mod history;
mod hooks;
mod hosted_providers;
mod images;
mod instructions;
mod intents;
mod machines;
mod mcp;
mod model_choice;
mod multi_session;
mod plan_modes;
mod plans;
mod processes;
mod profile_deletion;
mod profiles;
mod project_memory;
mod provider_errors;
mod provider_retries;
mod rename;
mod routing;
mod shell;
mod skills;
mod stale_agents;
mod startup;
mod steering;
mod subscriptions;
mod tool_execution;
mod tool_failures;
mod turn_ends;
mod usage;
mod voice;
