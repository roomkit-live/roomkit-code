//! Model-specific llama.cpp settings, editable without loading the weights.
use super::*;
use crate::local_models::Generation;

fn number(name: &str, label: &str, saved: Option<impl ToString>, help: &str) -> FormField {
    field(
        name,
        label,
        saved.map_or_else(String::new, |n| n.to_string()),
        help,
        false,
        FieldKind::Text,
    )
}

fn switch(name: &str, label: &str, saved: Option<bool>, help: &str) -> FormField {
    field(
        name,
        label,
        saved.map_or("default", |v| if v { "true" } else { "false" }),
        help,
        true,
        FieldKind::Choice {
            choices: vec![
                choice("default", "Model default", ""),
                choice("true", "Enabled", ""),
                choice("false", "Disabled", ""),
            ],
        },
    )
}

pub(super) fn form(
    state: &mut State,
    view: &SessionConfig,
    dest: &local::Destination,
) -> Result<CommandResult, String> {
    let agent = match dest {
        local::Destination::Current => state.running_agent(view.room.as_str(), view.agent.as_str()),
        local::Destination::Edit(id) => state.store.agent(id),
        _ => return Err("Select an agent and a GGUF first".into()),
    }
    .ok_or("Unknown local agent")?;
    let spec = FormSpec::new(
        uuid::Uuid::new_v4().to_string(),
        dest.command(),
        format!("{} · GGUF generation settings", agent.label),
        fields(&agent),
    )
    .with_description(format!(
        "Settings for {}. Leave a number empty to keep its default.",
        agent.model
    ));
    Ok(open_form(
        state,
        view,
        spec,
        Target::Generation {
            agent: agent.id,
            provider: agent.provider,
            model: agent.model,
        },
    ))
}

pub(super) fn fields(agent: &Agent) -> Vec<FormField> {
    let saved = agent
        .llama_generation
        .get(&agent.model)
        .cloned()
        .unwrap_or_default();
    vec![
        number(
            "temperature",
            "Temperature",
            saved.temperature,
            "Sampling temperature. 0 selects greedy decoding.",
        ),
        number(
            "top_p",
            "Top P",
            saved.top_p,
            "Cumulative probability cutoff, from 0 to 1.",
        ),
        number(
            "top_k",
            "Top K",
            saved.top_k,
            "Number of candidate tokens. 0 disables the cutoff.",
        ),
        number(
            "min_p",
            "Min P",
            saved.min_p,
            "Minimum probability relative to the most likely token, from 0 to 1.",
        ),
        number(
            "presence_penalty",
            "Presence penalty",
            saved.presence_penalty,
            "Penalty for tokens already present.",
        ),
        number(
            "repetition_penalty",
            "Repetition penalty",
            saved.repetition_penalty,
            "Multiplier for repeated tokens. 1 disables the penalty.",
        ),
        field(
            "reasoning_effort",
            "Model reasoning effort",
            saved.reasoning_effort.as_deref().unwrap_or("default"),
            "An explicit agent or conversation effort overrides this model setting.",
            true,
            FieldKind::Choice {
                choices: effort_choices(model::LLAMA_EFFORTS),
            },
        ),
        switch(
            "enable_thinking",
            "Enable thinking",
            saved.enable_thinking,
            "Use the model's thinking switch when its template supports it.",
        ),
        switch(
            "preserve_thinking",
            "Preserve thinking",
            saved.preserve_thinking,
            "Ask the chat template to retain earlier reasoning in the prompt.",
        ),
    ]
}

fn numeric<T: std::str::FromStr>(values: &FormValues, name: &str) -> Result<Option<T>, String> {
    let input = value(values, name).trim();
    if input.is_empty() {
        return Ok(None);
    }
    input
        .parse()
        .map(Some)
        .map_err(|_| format!("Invalid number for {name}"))
}

fn boolean(values: &FormValues, name: &str) -> Result<Option<bool>, String> {
    match value(values, name) {
        "default" => Ok(None),
        "true" => Ok(Some(true)),
        "false" => Ok(Some(false)),
        _ => Err(format!("Invalid choice for {name}")),
    }
}

fn read(values: &FormValues) -> Result<Generation, String> {
    let settings = Generation {
        temperature: numeric(values, "temperature")?,
        top_p: numeric(values, "top_p")?,
        top_k: numeric(values, "top_k")?,
        min_p: numeric(values, "min_p")?,
        presence_penalty: numeric(values, "presence_penalty")?,
        repetition_penalty: numeric(values, "repetition_penalty")?,
        reasoning_effort: match value(values, "reasoning_effort") {
            "default" => None,
            effort => Some(effort.into()),
        },
        enable_thinking: boolean(values, "enable_thinking")?,
        preserve_thinking: boolean(values, "preserve_thinking")?,
    };
    settings.validate()?;
    Ok(settings)
}

pub(super) fn edit(
    state: &mut State,
    agent: &str,
    provider: &str,
    model: &str,
    values: &FormValues,
) -> Result<Agent, String> {
    state.reload_providers()?;
    let mut profile = state.store.agent(agent).ok_or("Unknown agent")?;
    if profile.provider != provider || !state.store.uses_llama_cpp(&profile) {
        return Err("The local connection changed. Reopen the GGUF generation settings.".into());
    }
    apply(&mut profile, model, values)?;
    Ok(profile)
}

/// Bind the editor to the GGUF whose settings were displayed, including a picker
/// selection that has not yet been saved. A blank model is a new, typed selection.
pub(super) fn profile_model(form: &FormSpec, values: &FormValues) -> Option<String> {
    values.get("temperature")?;
    let initial = |name: &str| {
        form.fields
            .iter()
            .find(|f| f.name == name)
            .map(|f| f.value.as_str())
    };
    if initial("provider")? != value(values, "provider") {
        return None;
    }
    let model = initial("model")?;
    Some(if model.is_empty() {
        value(values, "model").trim().to_owned()
    } else {
        model.to_owned()
    })
}

pub(super) fn apply(profile: &mut Agent, model: &str, values: &FormValues) -> Result<(), String> {
    let settings = read(values)?;
    if settings == Default::default() {
        profile.llama_generation.remove(model);
    } else {
        profile.llama_generation.insert(model.into(), settings);
    }
    Ok(())
}
