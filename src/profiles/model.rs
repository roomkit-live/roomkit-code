use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Current `agents.json` version; older supported files migrate through `Project::migrate`.
pub(crate) const PROJECT_SCHEMA: u32 = 6;

type ToolGroup = (&'static str, &'static [(&'static str, &'static str)]);

const TOOL_GROUPS: &[ToolGroup] = &[
    (
        "Project exploration",
        &[
            ("code_outline", "Outline code"),
            ("list", "List files"),
            ("glob", "Find files"),
            ("grep", "Search file contents"),
            ("read", "Read files"),
            ("diff", "View changes"),
        ],
    ),
    (
        "File changes",
        &[
            ("write", "Write files"),
            ("edit", "Edit files"),
            ("patch", "Apply patches"),
        ],
    ),
    ("Terminal", &[("shell", "Run shell commands")]),
    (
        "Web",
        &[
            ("web_fetch", "Fetch a page"),
            ("web_search", "Search the web"),
        ],
    ),
    (
        "Processes and output",
        &[
            ("process_start", "Start a process"),
            ("process_status", "Check process status"),
            ("process_read", "Read process output"),
            ("process_write", "Send process input"),
            ("process_stop", "Stop a process"),
            ("output_read", "Read saved output"),
            ("output_forget", "Forget saved output"),
        ],
    ),
    (
        "Planning and memory",
        &[
            ("plan_create", "Create a plan"),
            ("plan_read", "Read a plan"),
            ("plan_list", "List plans"),
            ("plan_update", "Update a plan"),
            ("plan_delete", "Delete a plan"),
            ("memory", "Use project memory"),
        ],
    ),
    (
        "Documentation",
        &[
            ("docs_list", "List guides"),
            ("docs_search", "Search guides"),
            ("docs_read", "Read guides"),
        ],
    ),
];

pub(crate) static TOOLS: std::sync::LazyLock<Vec<&str>> = std::sync::LazyLock::new(|| {
    TOOL_GROUPS
        .iter()
        .flat_map(|(_, tools)| tools.iter().map(|&(id, _)| id))
        .collect()
});

/// Section, stable tool ID, and display name for each tool offered in the agent editor.
pub fn agent_profile_tools() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    TOOL_GROUPS
        .iter()
        .flat_map(|&(section, tools)| tools.iter().map(move |&(id, label)| (section, id, label)))
        .chain([
            (
                "Desktop observation",
                crate::names::COMPUTER_LIST_WINDOWS,
                "List desktop windows",
            ),
            (
                "Desktop observation",
                crate::names::COMPUTER_INSPECT_WINDOW,
                "Inspect a window",
            ),
            ("Pool workers", crate::names::CARGO_TEST, "Run Cargo tests"),
        ])
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Authentication {
    None,
    Stored { key: String },
    Environment { variable: String },
    ChatGpt { account: String },
    Google { account: String, project: String },
}

/// A test's literal key: none when empty, else stored.
#[cfg(test)]
impl From<String> for Authentication {
    fn from(key: String) -> Self {
        if key.is_empty() {
            Self::None
        } else {
            Self::Stored { key }
        }
    }
}

impl Authentication {
    pub(super) fn account(&self) -> Option<(crate::accounts::Service, &str)> {
        use crate::accounts::Service;
        match self {
            Self::ChatGpt { account } => Some((Service::ChatGpt, account)),
            Self::Google { account, .. } => Some((Service::Google, account)),
            _ => None,
        }
    }
    pub fn key(&self) -> Result<String, String> {
        match self {
            Self::ChatGpt { .. } => {
                Err("ChatGPT credentials must be resolved through the account manager".into())
            }
            Self::Google { .. } => {
                Err("Google credentials must be resolved through the account manager".into())
            }
            Self::None => Ok(String::new()),
            Self::Stored { key } => Ok(key.clone()),
            Self::Environment { variable } => std::env::var(variable)
                .ok()
                .filter(|key| !key.is_empty())
                .ok_or_else(|| {
                    "The provider's credential environment variable is missing or empty".into()
                }),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Provider {
    #[serde(default)]
    pub kind: crate::providers::ProviderKind,
    /// The subscription a connection with a pasted key belongs to; an account
    /// credential names its own. Written only when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription: Option<String>,
    pub id: String,
    pub label: String,
    pub base_url: String,
    pub authentication: Authentication,
    pub timeout_seconds: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Agent {
    pub id: String,
    pub label: String,
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub vision: bool,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub mcp: BTreeMap<String, Vec<String>>,
    pub context_window: Option<u64>,
    /// The most tokens one model reply may write; `None` sends no limit and
    /// the endpoint decides. Written only when set, so a file without it
    /// stays readable by earlier versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    /// llama.cpp reasoning tokens within the total generation budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_budget: Option<u32>,
    pub instructions: String,
    pub tools: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Providers {
    pub schema: u32,
    pub profiles: BTreeMap<String, Provider>,
}
/// The most connections the profiles hold.
pub(super) const MAX_PROVIDERS: usize = 128;
/// What a connection past [`MAX_PROVIDERS`] is refused with.
pub(super) const TOO_MANY_PROVIDERS: &str = "Maximum of 128 provider profiles reached";

impl Providers {
    /// Refuses one more connection once [`MAX_PROVIDERS`] are saved.
    pub(super) fn check_room(&self) -> Result<(), String> {
        if self.profiles.len() >= MAX_PROVIDERS {
            return Err(TOO_MANY_PROVIDERS.into());
        }
        Ok(())
    }
}

impl Default for Providers {
    fn default() -> Self {
        Self {
            schema: 1,
            profiles: BTreeMap::new(),
        }
    }
}

/// A project's own choices for a global agent: the MCP servers configured in
/// this project and the skills it enables there.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Extension {
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub mcp: BTreeMap<String, Vec<String>>,
}

/// A project's agents (`projects/<hash>/agents.json`) or the global ones
/// shared by every project (`agents.json` beside `connections.json`).
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Project {
    pub schema: u32,
    pub selected: Option<String>,
    pub agents: BTreeMap<String, Agent>,
    /// In a project file, its choices for global agents, by agent ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, Extension>,
}
impl Project {
    /// Keep restricted inventories intact. Profiles using every previous default gain memory.
    pub(super) fn migrate(&mut self) -> Result<bool, String> {
        match self.schema {
            PROJECT_SCHEMA => Ok(false),
            4 | 5 => {
                for agent in self.agents.values_mut() {
                    if agent.tools.len() == TOOLS.len() - 1
                        && TOOLS
                            .iter()
                            .filter(|t| **t != "memory")
                            .all(|old| agent.tools.iter().any(|t| t == old))
                    {
                        agent.tools.push("memory".into());
                    }
                }
                self.schema = PROJECT_SCHEMA;
                Ok(true)
            }
            _ => Err("Unsupported profile file version".into()),
        }
    }
}

impl Default for Project {
    fn default() -> Self {
        Self {
            schema: PROJECT_SCHEMA,
            selected: None,
            agents: BTreeMap::new(),
            extensions: BTreeMap::new(),
        }
    }
}

/// The channel IDs an agent cannot take: the terminal's, the person's, and
/// the engine's own, which posts made without a channel and the records
/// the engine writes itself come from.
const RESERVED_IDS: [&str; 4] = [
    crate::names::TERMINAL,
    crate::names::PERSON,
    roomkit_core::model::HOST_CHANNEL_ID,
    "system",
];

pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && !RESERVED_IDS.contains(&id)
}

fn text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

impl Provider {
    pub fn validate(&self) -> Result<(), String> {
        if !valid_id(&self.id) || !text(&self.label, 128) {
            return Err(
                "Use a short provider name and an ID containing letters, digits, - or _".into(),
            );
        }
        if matches!(
            self.kind,
            crate::providers::ProviderKind::LlamaCpp | crate::providers::ProviderKind::Uzu
        ) {
            if !self.base_url.is_empty()
                || !matches!(self.authentication, Authentication::None)
                || self.subscription.is_some()
            {
                return Err(format!(
                    "Local {} requires an empty URL and no authentication",
                    if self.kind == crate::providers::ProviderKind::Uzu {
                        "Uzu"
                    } else {
                        "llama.cpp"
                    }
                ));
            }
            return self.validate_timeout();
        }
        self.validate_api_connection()?;
        let url = url::Url::parse(&self.base_url).map_err(|_| "Invalid provider URL")?;
        if self.base_url.len() > 2048
            || !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err("Use an HTTP(S) API root without credentials, query or fragment".into());
        }
        self.validate_timeout()?;
        self.validate_subscription()?;
        match &self.authentication {
            Authentication::ChatGpt { account } if uuid::Uuid::parse_str(account).is_err() => {
                return Err("Invalid ChatGPT account ID".into());
            }
            Authentication::Google { account, project } => {
                if self.kind != crate::providers::ProviderKind::Gemini
                    || self.base_url != self.kind.default_url()
                {
                    return Err(
                        "Google account connections require the Gemini Developer API".into(),
                    );
                }
                if uuid::Uuid::parse_str(account).is_err() {
                    return Err("Invalid Google account ID".into());
                }
                if !valid_google_project(project) {
                    return Err("Enter a Google Cloud project ID (6–30 lowercase letters, digits or hyphens, starting with a letter and ending with a letter or digit)".into());
                }
            }
            Authentication::Stored { key } if !text(key, 8192) => {
                return Err("Enter a nonempty API key without control characters".into());
            }
            Authentication::Environment { variable }
                if !text(variable, 128)
                    || !variable
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    || variable.starts_with(|c: char| c.is_ascii_digit()) =>
            {
                return Err("Enter a valid environment variable name".into());
            }
            _ => {}
        }
        Ok(())
    }
}

impl Provider {
    /// Refuses a connection that would send a key unencrypted to a host
    /// outside this machine and its local network. Checked as a connection
    /// is created or edited, not as saved ones are read: a profile saved
    /// before this check still opens.
    pub fn check_credential_transport(&self) -> Result<(), String> {
        let sends_key = !matches!(self.authentication, Authentication::None);
        if sends_key && crate::http_client::plaintext_to_remote(&self.base_url) {
            return Err(crate::http_client::PLAINTEXT_CREDENTIAL.into());
        }
        Ok(())
    }

    /// The subscription this connection goes through, if any: an account
    /// credential belongs to its service, a pasted key to the one the
    /// connection names.
    pub fn subscription(&self) -> Option<&'static super::subscriptions::Subscription> {
        match self.authentication {
            Authentication::ChatGpt { .. } => Some(&super::subscriptions::CHATGPT),
            _ => self
                .subscription
                .as_deref()
                .and_then(super::subscriptions::find),
        }
    }

    fn validate_api_connection(&self) -> Result<(), String> {
        use crate::providers::ProviderKind;
        self.kind.check_endpoint(&self.base_url)?;
        if self.base_url.trim_end_matches('/') == self.kind.default_url()
            && matches!(self.authentication, Authentication::None)
        {
            match self.kind {
                ProviderKind::OpenAiApi => return Err("Choose a stored OpenAI API key or a named environment variable".into()),
                ProviderKind::Gemini => return Err("Choose a stored Gemini API key or an environment variable such as GEMINI_API_KEY".into()),
                ProviderKind::OpenRouter => return Err("Choose a stored OpenRouter API key or an environment variable such as OPENROUTER_API_KEY".into()),
                _ => {}
            }
        }
        Ok(())
    }

    fn validate_timeout(&self) -> Result<(), String> {
        if !(1..=86_400).contains(&self.timeout_seconds) {
            return Err("Timeout must be between 1 and 86400 seconds".into());
        }
        Ok(())
    }

    /// A subscription's connection reaches only its service, with the kind
    /// of credential it takes.
    fn validate_subscription(&self) -> Result<(), String> {
        use super::subscriptions::{Credential, find};
        if let Some(id) = &self.subscription {
            let named = find(id).ok_or("Unknown subscription")?;
            let pasted_key = matches!(
                self.authentication,
                Authentication::Stored { .. } | Authentication::Environment { .. }
            );
            if !matches!(named.credential, Credential::Key { .. }) || !pasted_key {
                return Err(format!("{} connections take an API key", named.name));
            }
        }
        // Its credential may only go to the subscription's own API.
        if let Some(subscription) = self.subscription()
            && (self.kind != subscription.kind || self.base_url != subscription.base_url)
        {
            return Err(format!(
                "{} connections use only {}'s own API, {}",
                subscription.name, subscription.name, subscription.base_url
            ));
        }
        Ok(())
    }
}

fn valid_google_project(id: &str) -> bool {
    (6..=30).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && !id.ends_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl Agent {
    pub fn validate(&self) -> Result<(), String> {
        if self.mcp.len() > 32
            || self.mcp.values().map(Vec::len).sum::<usize>() > 64
            || self.mcp.iter().any(|(id, names)| {
                !super::mcp::valid_id(id)
                    || names
                        .iter()
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        != names.len()
                    || names.iter().any(|name| {
                        name.is_empty()
                            || format!("mcp__{id}__{name}").len() > 128
                            || !name
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                    })
            })
        {
            return Err("Select at most 64 valid MCP tools across 32 servers; use individual tool selection for large catalogues".into());
        }

        if self.skills.len() > 128
            || self.skills.iter().any(|key| {
                let name = match key.split_once('/') {
                    Some(("user" | "agents" | "roomkit", name)) => name,
                    Some(_) => return true,
                    None => key.as_str(), // Older selections require an explicit source on re-enable.
                };
                name.is_empty()
                    || name.len() > 64
                    || !name
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            })
        {
            return Err("Skills must contain at most 128 valid skill names".into());
        }
        if self
            .reasoning_effort
            .as_deref()
            .is_some_and(|e| !EFFORTS.contains(&e))
        {
            return Err("Choose a supported reasoning effort or provider default".into());
        }
        if !valid_id(&self.id)
            || !text(&self.label, 128)
            || !valid_id(&self.provider)
            || !text(&self.model, 256)
        {
            return Err("Supply valid agent/provider IDs, a name and a model identifier".into());
        }
        if self.context_window == Some(0) || self.context_window.is_some_and(|n| n > 1_000_000_000)
        {
            return Err(
                "Context capacity must be between 1 and 1000000000 tokens, or empty".into(),
            );
        }
        if self.max_output_tokens == Some(0) {
            return Err("Max output tokens must be a positive number of tokens, or empty".into());
        }
        if self.instructions.len() > 8192
            || self
                .instructions
                .chars()
                .any(|c| c.is_control() && c != '\n' && c != '\t')
        {
            return Err("Instructions must contain at most 8192 bytes of text".into());
        }
        let unique: std::collections::BTreeSet<_> = self.tools.iter().collect();
        if unique.len() != self.tools.len()
            || self
                .tools
                .iter()
                .any(|tool| !agent_profile_tools().any(|(_, id, _)| id == tool))
        {
            return Err("Choose distinct tool names from the available inventory".into());
        }
        Ok(())
    }
}

pub(crate) const EFFORTS: &[&str] = &["minimal", "low", "medium", "high", "xhigh", "max"];

#[cfg(test)]
mod tests {
    /// An agent is a channel of the engine under its ID: it cannot take the
    /// terminal's, the person's or the engine's own.
    #[test]
    fn an_agent_cannot_take_a_channel_the_application_or_the_engine_holds() {
        let system = roomkit::model::ChannelId::system();
        for reserved in ["terminal", "local-user", "host", system.as_str()] {
            assert!(!super::valid_id(reserved), "{reserved}");
        }
        assert!(super::valid_id("code") && super::valid_id("hosted-review"));
    }

    #[test]
    fn existing_connections_without_a_kind_keep_the_openai_protocol() {
        let value = serde_json::json!({"id":"local", "label":"Local", "base_url":"http://localhost:8000/v1", "authentication":{"kind":"none"}, "timeout_seconds":600});
        assert!(
            serde_json::from_value::<super::Provider>(value)
                .is_ok_and(|p| p.kind == crate::providers::ProviderKind::OpenAi)
        );
    }
}
