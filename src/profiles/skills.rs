//! Application discovery roots and per-agent selection; parsing and activation
//! belong to roomkit-ai. No skill is made available without a host selection.
mod action;

use super::*;
use crate::storage::directory;
use action::Action;
use roomkit_ai::{LoadedSkill, Skill, SkillRegistry};
use roomkit_tui::protocol::{Choice, Event, PanelSection, PanelSpec, SettingRole as Role};
use roomkit_tui_engine::CommandResult;
use rustix::fs::{self as at, AtFlags, FileType, OFlags};
use std::{
    ffi::OsStr,
    fs::File,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

const MAX_ENTRIES: usize = 256;

/// Other assistants' fields saying who may start a skill. The engine keeps
/// them as plain metadata and nothing here enforces them, so a skill
/// declaring one is refused rather than loaded without its restriction.
const INVOCATION_FIELDS: [&str; 4] = [
    "disable-model-invocation",
    "user-invocable",
    "context",
    "agent",
];

/// The skill in `path`, whose directory is named `name`, as the engine
/// loads it, or why the application does not take it. Each skill is loaded
/// in a registry of its own: the engine bounds the manifest of the skills a
/// registry holds together, which is an agent's selection and not all that
/// the roots hold.
fn load(path: &Path, name: &str) -> Result<(Skill, PathBuf), String> {
    let dir = directory::open(path).map_err(|e| e.to_string())?;
    if path.file_name() != Some(OsStr::new(name)) {
        return Err("Skill name must match the directory entry".into());
    }
    match directory::descend(&dir, Path::new("agents"), false) {
        Ok(agents) => {
            if !matches!(
                at::statat(&agents, "openai.yaml", AtFlags::SYMLINK_NOFOLLOW),
                Err(rustix::io::Errno::NOENT)
            ) {
                return Err(
                    "Provider-specific agents/openai.yaml policies are not supported".into(),
                );
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("Cannot verify the skill's agents directory".into()),
    }
    let manifest = manifest_name(&dir)?;
    let resolved = path
        .join(&manifest)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !resolved.starts_with(path) || resolved == path {
        return Err("SKILL.md escapes its skill directory".into());
    }
    let parent = directory::open(resolved.parent().ok_or("Invalid manifest path")?)
        .map_err(|e| e.to_string())?;
    let file = directory::file(
        &parent,
        resolved.file_name().ok_or("Invalid manifest name")?,
        OFlags::RDONLY,
    )
    .map_err(|e| e.to_string())?;
    let bytes = crate::storage::read_limited(file, 256 * 1024).map_err(|e| e.to_string())?;
    let text = std::str::from_utf8(&bytes).map_err(|_| "SKILL.md must be UTF-8")?;
    if let Some(field) = invocation_field(&text.replace("\r\n", "\n").replace('\r', "\n")) {
        return Err(format!(
            "The frontmatter declares an invocation policy this application does not enforce: {field}"
        ));
    }
    // RoomKit validates a directory, so give it a private snapshot of the
    // very bytes checked above. Keep the original path for bundled references.
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let snapshot = temp.path().join(name);
    std::fs::create_dir(&snapshot).map_err(|e| e.to_string())?;
    std::fs::write(snapshot.join("SKILL.md"), bytes).map_err(|e| e.to_string())?;
    let alone = SkillRegistry::default();
    let declared = alone.register(snapshot).map_err(|e| e.to_string())?;
    match alone.get_skill(&declared.name) {
        Ok(Some(LoadedSkill::Local(mut skill))) => {
            skill.path = path.to_owned();
            Ok((skill, path.join(manifest)))
        }
        _ => Err("The engine did not keep the skill it registered".into()),
    }
}

fn manifest_name(dir: &File) -> Result<std::ffi::OsString, String> {
    for name in ["SKILL.md", "skill.md"] {
        match at::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => return Ok(name.into()),
            Err(rustix::io::Errno::NOENT) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    for entry in at::Dir::read_from(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_bytes();
        if name.eq_ignore_ascii_case(b"skill.md") {
            return Ok(OsStr::from_bytes(name).into());
        }
    }
    Err("No SKILL.md found".into())
}

/// The first of [`INVOCATION_FIELDS`] the frontmatter of `manifest` declares,
/// whatever its value: the engine's metadata leaves out a key with no value
/// or with one it does not read whole. The frontmatter and its keys are
/// read as the engine reads them: after a byte order mark, what lies
/// between the opening delimiter and the next line that starts with one,
/// trimmed.
fn invocation_field(manifest: &str) -> Option<&'static str> {
    let manifest = manifest.trim_start_matches('\u{feff}');
    let opened = manifest.strip_prefix("---")?;
    let frontmatter = opened.split("\n---").next().unwrap_or_default();
    frontmatter.trim().lines().find_map(|line| {
        let key = key(line)?;
        INVOCATION_FIELDS.into_iter().find(|field| *field == key)
    })
}

/// The key a top-level frontmatter `line` names, as the engine names one:
/// a word, bare or in quotes, then its colon, spaces between them or not.
fn key(line: &str) -> Option<&str> {
    let quote = line.chars().next().filter(|c| *c == '"' || *c == '\'');
    let (key, after) = match quote {
        Some(quote) => line.get(1..)?.split_once(quote)?,
        None => {
            let word = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
            line.split_at(line.find(|c| !word(c)).unwrap_or(line.len()))
        }
    };
    after.trim_start().starts_with(':').then_some(key)
}

#[derive(Clone)]
struct Entry {
    source: &'static str,
    selection: String,
    /// Its manifest, where the engine finds it.
    manifest: PathBuf,
    /// The skill as it was loaded, or why it was not.
    loaded: Result<Skill, String>,
}

impl Entry {
    fn description(&self) -> &str {
        self.loaded.as_ref().map_or("", Skill::description)
    }

    fn error(&self) -> Option<&str> {
        self.loaded.as_ref().err().map(String::as_str)
    }
}

/// Published skills and their discovery roots. Readers hold a snapshot while
/// a reload prepares the next catalogue from disk.
pub(super) struct Service {
    workspace: PathBuf,
    state_dir: PathBuf,
    current: std::sync::RwLock<Arc<Catalogue>>,
}

impl Service {
    pub(super) async fn open(workspace: PathBuf, state_dir: PathBuf) -> Result<Self, String> {
        let catalogue = Catalogue::load(workspace.clone(), state_dir.clone()).await?;
        Ok(Self {
            workspace,
            state_dir,
            current: std::sync::RwLock::new(Arc::new(catalogue)),
        })
    }

    pub(super) fn snapshot(&self) -> Arc<Catalogue> {
        crate::sync::read(&self.current).clone()
    }

    async fn discover(&self) -> Result<Catalogue, String> {
        Catalogue::load(self.workspace.clone(), self.state_dir.clone()).await
    }

    fn publish(&self, catalogue: Catalogue) {
        *crate::sync::write(&self.current) = Arc::new(catalogue);
    }
}

#[derive(Clone, Default)]
pub(super) struct Catalogue {
    entries: BTreeMap<String, Entry>,
    notes: Vec<String>,
    roots: Vec<PathBuf>,
}

impl Catalogue {
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    pub async fn load(workspace: PathBuf, state: PathBuf) -> Result<Self, String> {
        tokio::task::spawn_blocking(move || {
            let mut catalogue = Self::default();
            for (key, source, root) in [
                ("user", "User", state.join("skills")),
                (
                    "agents",
                    "Project · .agents",
                    workspace.join(".agents/skills"),
                ),
                (
                    "roomkit",
                    "Project · .roomkit",
                    workspace.join(".roomkit/skills"),
                ),
            ] {
                catalogue.scan(
                    key,
                    source,
                    &root,
                    (key != "user").then_some(workspace.as_path()),
                );
                catalogue.roots.push(root);
            }
            catalogue
        })
        .await
        .map_err(|_| "Skill discovery could not finish".into())
    }

    fn scan(&mut self, key: &str, source: &'static str, root: &Path, boundary: Option<&Path>) {
        let resolved = match root.canonicalize() {
            Ok(path) => path,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) => {
                self.notes.push(format!("Cannot scan {}", root.display()));
                return;
            }
        };
        if boundary.is_some_and(|base| {
            !base
                .canonicalize()
                .is_ok_and(|base| resolved != base && resolved.starts_with(base))
        }) {
            self.notes
                .push(format!("{} escapes the workspace", root.display()));
            return;
        }
        let entries = directory::open(&resolved).and_then(|dir| Ok(at::Dir::read_from(dir)?));
        let Ok(children) = entries else {
            self.notes.push(format!("Cannot scan {}", root.display()));
            return;
        };
        let mut paths = Vec::new();
        for child in children {
            let Ok(child) = child else {
                self.notes
                    .push(format!("Cannot inspect {}", root.display()));
                return;
            };
            let name = child.file_name().to_bytes();
            if matches!(name, b"." | b"..") {
                continue;
            }
            if paths.len() == MAX_ENTRIES {
                self.notes.push(format!(
                    "{} exceeds {MAX_ENTRIES} entries; this root was not loaded",
                    root.display()
                ));
                return;
            }
            paths.push((
                resolved.join(OsStr::from_bytes(name)),
                child.file_type() == FileType::RegularFile,
            ));
        }
        paths.sort();
        for (path, regular_file) in paths {
            if regular_file {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()).map(str::to_owned) else {
                continue;
            };
            // Hidden folders are not skill packages. Each skill is one direct child.
            if name.starts_with('.') {
                continue;
            }
            let loaded = path
                .canonicalize()
                .ok()
                .filter(|p| p != &resolved && p.starts_with(&resolved))
                .ok_or_else(|| "Skill directory escapes its discovery root".to_owned())
                .and_then(|path| load(&path, &name));
            let (loaded, manifest) = match loaded {
                Ok((skill, manifest)) => (Ok(skill), manifest),
                Err(error) => (Err(error), path.join("SKILL.md")),
            };
            if self.entries.contains_key(&name) {
                self.notes
                    .push(format!("{name}: {source} overrides the earlier source"));
            }
            let selection = format!("{key}/{name}");
            self.entries.insert(
                name,
                Entry {
                    source,
                    selection,
                    manifest,
                    loaded,
                },
            );
        }
    }

    /// The registry of the valid skills among `names`, as they were loaded:
    /// no file is read again. The engine refuses a selection whose manifest
    /// passes its bound.
    pub fn selected(&self, names: &[String]) -> Result<SkillRegistry, String> {
        let registry = SkillRegistry::default();
        let loaded = names.iter().filter_map(|key| {
            let (_, name) = key.split_once('/')?;
            let entry = self.entries.get(name)?;
            entry
                .loaded
                .as_ref()
                .ok()
                .filter(|_| entry.selection == *key)
        });
        for skill in loaded {
            registry
                .add(skill.clone())
                .map_err(|error| format!("Cannot select the agent's skills: {error}"))?;
        }
        Ok(registry)
    }

    fn detail(
        &self,
        current: &SessionConfig,
        name: &str,
        enabled: bool,
    ) -> Result<CommandResult, String> {
        let entry = self
            .entries
            .get(name)
            .ok_or("Unknown skill; use /skills reload to scan again")?;
        let mut body = format!(
            "{}\nSource: {}\nManifest: {}\nAvailable to this agent: {}\n\n",
            entry.description(),
            entry.source,
            entry.manifest.display(),
            if enabled { "yes" } else { "no" }
        );
        let mut sections = vec![PanelSection::new("Skill information", &body)];
        let mut actions = Vec::new();
        if let Err(error) = &entry.loaded {
            body.push_str(&format!("Unavailable: {error}\n"));
            sections.push(
                PanelSection::new("Loading error", error)
                    .with_tone(roomkit_tui::protocol::SidebarTone::Error),
            );
        } else if let Ok(skill) = &entry.loaded {
            body.push_str("Instructions (preview):\n\n");
            let start = body.len();
            body.extend(skill.instructions.chars().take(12_000));
            if skill.instructions.chars().count() > 12_000 {
                body.push_str("\n… Preview truncated; activation loads the complete instructions.");
            }
            sections.push(PanelSection::new("Instructions", &body[start..]));
            if enabled {
                actions.push(ui::choice(
                    Action::Use { name, task: None }.to_string(),
                    "Use in this conversation",
                    "Ask this agent to load the skill",
                ));
            } else {
                actions.push(ui::choice(
                    Action::Enable(&entry.selection).to_string(),
                    "Enable for this agent",
                    "Allow the model to select these instructions when relevant",
                ));
            }
        }
        if enabled {
            actions.push(ui::choice(
                Action::Disable(name).to_string(),
                "Disable for this agent",
                "Remove from future model requests; earlier conversation text remains",
            ));
        }
        actions.push(
            ui::choice(Action::List.to_string(), "Back to skills", "").with_setting(
                "",
                Role::Back,
                "",
            ),
        );
        Ok(CommandResult::Events(vec![Event::Panel {
            conversation: current.room.as_str().into(),
            panel: PanelSpec::new(
                uuid::Uuid::new_v4().to_string(),
                "skills",
                format!("Skill · {name}"),
                body,
            )
            .with_actions(actions)
            .with_sections(sections)
            .with_dismiss(Action::Close.to_string()),
        }]))
    }
}

fn selection_name(key: &str) -> &str {
    key.split_once('/').map_or(key, |(_, name)| name)
}

/// `/skills`: the skills discovered, each with whether `agent` has it, the
/// ones it selected that are no longer found, and the catalogue's actions.
fn list(
    catalogue: &Catalogue,
    current: &SessionConfig,
    agent: &model::Agent,
    reloaded: bool,
) -> CommandResult {
    let mut choices = vec![
        ui::choice(
            Action::Locations.to_string(),
            "Skill directories and diagnostics",
            "Where to install skills; precedence and loading errors",
        )
        .with_setting("", Role::Toolbar, ""),
        ui::choice(
            Action::Reload.to_string(),
            "Reload skills",
            "Reread skill files for this project",
        )
        .with_setting("", Role::Refresh, ""),
    ];
    for (name, entry) in &catalogue.entries {
        let status = if entry.error().is_some() {
            "unavailable"
        } else if agent.skills.contains(&entry.selection) {
            "enabled"
        } else if agent.skills.iter().any(|key| selection_name(key) == name) {
            "source needs review"
        } else {
            "disabled"
        };
        let mut choice = Choice::new(Action::Open(name).to_string(), format!("{name} · {status}"))
            .with_description(entry.description())
            .with_setting(entry.source, Role::Row, status);
        if matches!(status, "enabled" | "disabled") {
            let enabled = agent.skills.contains(&entry.selection);
            let action = Action::SetInList {
                name: &entry.selection,
                enabled: !enabled,
            };
            choice = choice.with_inline_switch(action.to_string(), enabled);
        }
        choices.push(choice);
    }
    let missing = agent
        .skills
        .iter()
        .filter(|key| !catalogue.entries.contains_key(selection_name(key)));
    for name in missing {
        choices.push(
            ui::choice(
                Action::Disable(name).to_string(),
                format!("{name} · missing (remove)"),
                "No longer found in the skill directories",
            )
            .with_setting("Missing skills", Role::Destructive, "Missing"),
        );
    }
    let mut title = format!(
        "Skills for {} · {} discovered",
        agent.label,
        catalogue.entries.len()
    );
    if reloaded {
        title.push_str(" · Reloaded");
    }
    ui::choices(current, "skills", &title, choices)
}

/// `/skills locations`: where skills are read from, in order, and what
/// reading them reported.
fn locations(catalogue: &Catalogue, current: &SessionConfig) -> CommandResult {
    let mut body =
        "Install each skill as <directory>/<name>/SKILL.md.\nPrecedence (last wins):\n".to_owned();
    for root in &catalogue.roots {
        body.push_str(&format!("  {}\n", root.display()));
    }
    body.push_str("\nEnable a skill once for this agent and project. RoomKit restores the selection when you reopen the project.\nOnly metadata is advertised until the model calls activate_skill.\nReferences use read_skill_reference; scripts are not automatically executed.\nSkills never override Ask/Plan/Yolo permissions. Provider-specific skill sidecars are not supported.\nReload after changing files. Existing active instructions use the new version after reload/restart.\n\n");
    body.push_str(&catalogue.notes.join("\n"));
    CommandResult::Events(vec![Event::Panel {
        conversation: current.room.as_str().into(),
        panel: PanelSpec::new(
            uuid::Uuid::new_v4().to_string(),
            "skills",
            "Skill discovery",
            body,
        )
        .with_sections(vec![
            PanelSection::new("Discovery order", format!("Install each skill as <directory>/<name>/SKILL.md. Later directories take precedence.\n\n{}",catalogue.roots.iter().enumerate().map(|(i,path)|format!("{}. {}",i+1,path.display())).collect::<Vec<_>>().join("\n"))),
            PanelSection::new("Discovery notes",if catalogue.notes.is_empty() {"No loading errors or overrides reported.".into()} else { catalogue.notes.join("\n") }),
            PanelSection::new("Using skills","Enable a skill once for this agent and project. RoomKit remembers your choice across restarts. Reload after changing skill files. The agent’s permission mode still applies."),
        ])
        .with_actions(vec![ui::choice(Action::List.to_string(),"Back to skills","").with_setting("",Role::Back,"")])
        .with_dismiss(Action::Close.to_string()),
    }])
}

impl Profiles {
    pub async fn skills(
        &self,
        kit: &RoomKit<SqliteStore>,
        current: SessionConfig,
        arguments: &str,
    ) -> Result<CommandResult, String> {
        let action = Action::parse(arguments)?;
        if action == Action::Close {
            return Ok(CommandResult::Events(Vec::new()));
        }
        let mut state = self.state.lock().await;
        // Only what writes the profile files or replaces the skills read
        // holds the cross-process edit lease.
        let _lease = action
            .mutates()
            .then(|| state.store.edit_lease())
            .transpose()?;
        // A skill edit invalidates the forms already issued.
        state.pending = None;
        state.reload_agents()?;
        state.reload_providers()?;
        let mut agent = state
            .store
            .agent(current.agent.as_str())
            .ok_or("Configure an agent with /agents first")?
            .clone();
        let name = match action {
            Action::Close => return Ok(CommandResult::Events(Vec::new())),
            Action::Reload => return self.reload_skills(kit, &mut state, current, &agent).await,
            Action::SetInList { name, enabled } => {
                self.set_skill(kit, &mut state, &mut agent, name, enabled)
                    .await?;
                return Ok(list(&self.skills.snapshot(), &current, &agent, false));
            }
            Action::Use { name, task } => return self.skills.use_skill(&agent, name, task),
            Action::List => {
                let catalogue = self.skills.snapshot();
                return Ok(list(&catalogue, &current, &agent, false));
            }
            Action::Locations => {
                let catalogue = self.skills.snapshot();
                return Ok(locations(&catalogue, &current));
            }
            Action::Enable(name) | Action::Disable(name) => {
                let enable = matches!(action, Action::Enable(_));
                self.set_skill(kit, &mut state, &mut agent, name, enable)
                    .await?;
                selection_name(name)
            }
            Action::Open(name) => name,
        };
        let catalogue = self.skills.snapshot();
        if !catalogue.entries.contains_key(name) && matches!(action, Action::Disable(_)) {
            if self.gui {
                return Ok(list(&catalogue, &current, &agent, false));
            }
            return Ok(CommandResult::Events(vec![Event::Notice {
                error: false,
                conversation: current.room.as_str().into(),
                text: format!("Removed missing skill {name} from this agent"),
            }]));
        }
        catalogue.detail(
            &current,
            name,
            catalogue
                .entries
                .get(name)
                .is_some_and(|e| agent.skills.contains(&e.selection)),
        )
    }

    /// `/skills reload`: reads the skill directories again and assembles
    /// the agents anew on what they now hold. A catalogue the current agent
    /// cannot be assembled on is not kept.
    async fn reload_skills(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        current: SessionConfig,
        agent: &model::Agent,
    ) -> Result<CommandResult, String> {
        let next = self.skills.discover().await?;
        let provider = state
            .store
            .provider(&agent.provider)
            .ok_or("Unknown provider")?;
        let (runtime, tools) = self
            .assemble_from(
                agent,
                provider,
                None,
                &agent.id,
                self.executors.inventory(),
                &next,
            )
            .await?;
        let installed = state.runtime.install_when_idle(
            kit,
            &self.resources.tasks,
            &agent.id,
            runtime,
            tools,
        )?;
        self.skills.publish(next);
        if installed {
            self.refit(state, &agent.id).await;
        }
        // The other agents hold the skills as they were read before.
        self.reinstall_others(kit, state, &agent.id, |other| !other.skills.is_empty())
            .await;
        Ok(list(&self.skills.snapshot(), &current, agent, true))
    }

    /// `/skills enable <name>` and `disable <name>`: gives `agent` the
    /// skill, or takes it away, and installs the agent anew.
    async fn set_skill(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        agent: &mut model::Agent,
        name: &str,
        enable: bool,
    ) -> Result<(), String> {
        self.skills.set_selection(agent, name, enable)?;
        self.update_configuration(kit, state, agent).await
    }
}

impl Service {
    fn set_selection(&self, agent: &mut Agent, name: &str, enable: bool) -> Result<(), String> {
        if enable {
            let catalogue = self.snapshot();
            let entry = catalogue
                .entries
                .get(selection_name(name))
                .ok_or("Unknown skill")?;
            if name.contains('/') && name != entry.selection {
                return Err(
                    "The source of this skill changed. Reopen /skills to review it.".into(),
                );
            }
            if entry.error().is_some() {
                return Err("This skill is unavailable; inspect it with /skills".into());
            }
            agent
                .skills
                .retain(|key| selection_name(key) != selection_name(name));
            agent.skills.push(entry.selection.clone());
        } else {
            agent
                .skills
                .retain(|key| selection_name(key) != selection_name(name));
        }
        Ok(())
    }

    /// `/skills use <name> <task>`: the message that has `agent` load the
    /// skill, which it must have enabled, then do `task`.
    fn use_skill(
        &self,
        agent: &model::Agent,
        name: &str,
        task: Option<&str>,
    ) -> Result<CommandResult, String> {
        let task = task.unwrap_or("Load the skill and explain briefly how you can help with it.");
        let catalogue = self.snapshot();
        if !catalogue
            .entries
            .get(name)
            .is_some_and(|entry| entry.loaded.is_ok() && agent.skills.contains(&entry.selection))
        {
            return Err("Enable this skill for the current agent with /skills first".into());
        }
        Ok(CommandResult::Submit(format!(
            "Use the {name} skill. Call activate_skill with name {name:?} before applying its instructions.\n\n{task}"
        )))
    }
}

#[cfg(test)]
mod tests;
