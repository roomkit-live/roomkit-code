//! The environment variables of a local server and the HTTP headers of a
//! remote one: where each value comes from, how the editor shows it and how it
//! reads it back.
use super::config::{credential, variable};
use roomkit_tui::protocol::{FieldKind, FormField, FormValues, PanelDetail, PanelSection};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(in crate::profiles) type Values = BTreeMap<String, Source>;

/// Where a value comes from. `mcp.json` keeps a host variable as its bare
/// name, the only form it had before values could be saved. No `Debug`: a
/// saved value may be a secret.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(in crate::profiles) enum Source {
    /// A variable of the environment RoomKit starts with.
    Host(String),
    /// A value saved in the private project state.
    Saved { value: String },
    /// A value still to enter, with the example its setup guide gives. Never
    /// saved.
    #[serde(skip)]
    Missing(String),
}

impl Source {
    /// Reads `text` as a person writes it: `${NAME}` is the host's variable
    /// NAME, anything else is the value itself.
    pub(super) fn written(name: &str, text: &str) -> Result<Self, String> {
        if !text.contains("${") {
            return Ok(Self::Saved { value: text.into() });
        }
        text.strip_prefix("${")
            .and_then(|text| text.strip_suffix('}'))
            .map(|host| host.strip_prefix("env:").unwrap_or(host))
            .filter(|host| variable(host))
            .map(|host| Self::Host(host.into()))
            .ok_or_else(|| {
                format!("Use ${{HOST_VARIABLE}} as the whole value of {name}, or enter its value")
            })
    }

    /// Reads `text` as a setup guide publishes it, where an example such as
    /// `<your key>` stands for a value to enter.
    pub(super) fn published(name: &str, text: &str) -> Result<Self, String> {
        if text.trim().is_empty() || is_example(text) {
            return Ok(Self::Missing(text.trim().into()));
        }
        Self::written(name, text)
    }

    pub(super) fn is_missing(&self) -> bool {
        matches!(self, Self::Missing(_))
    }

    /// The value to send, read from the host's environment now if it is there.
    pub(super) fn resolve(&self) -> Result<String, String> {
        match self {
            Self::Host(host) => credential(host),
            Self::Saved { value } => Ok(value.clone()),
            Self::Missing(_) => Err("An MCP variable has no value".into()),
        }
    }

    /// The text the editor shows for `name`; none for a value it masks.
    fn shown(&self, name: &str) -> Option<String> {
        match self {
            Self::Host(host) => Some(format!("${{{host}}}")),
            Self::Saved { value } => is_plain(name, value).then(|| value.clone()),
            Self::Missing(_) => (!is_sensitive(name)).then(String::new),
        }
    }

    fn field(&self, key: String, name: &str) -> FormField {
        let shown = self.shown(name);
        let kind = if shown.is_some() {
            FieldKind::Text
        } else {
            FieldKind::Secret
        };
        let (label, help) = self.guidance(name, shown.is_none());
        let field = FormField::new(key, label, kind)
            .with_help(help)
            .with_value(shown.unwrap_or_default());
        if self.is_missing() {
            field.required()
        } else {
            field
        }
    }

    /// The label of the field of `name`, and what may be entered in it.
    fn guidance(&self, name: &str, masked: bool) -> (String, String) {
        match self {
            Self::Missing(example) => {
                let example = example.chars().filter(|c| !c.is_control()).take(120);
                let mut help: String = example.collect();
                if !help.is_empty() {
                    help = format!("Expected: {help} · ");
                }
                help.push_str("Enter the value, ${HOST_VARIABLE}, or - to remove it.");
                (format!("{name} · to fill in"), help)
            }
            Self::Saved { .. } if masked => (
                format!("{name} · saved"),
                "Leave empty to keep it. Enter a new value, ${HOST_VARIABLE}, or - to remove it."
                    .into(),
            ),
            _ => (
                name.to_owned(),
                "Enter a value, ${HOST_VARIABLE} to read it when connecting, or - to remove it."
                    .into(),
            ),
        }
    }
}

/// Whether `text` is an example to replace: `<client id>`, `YOUR_API_KEY`,
/// `/path/to/folder` or an editor's `${input:key}` prompt.
pub(super) fn is_example(text: &str) -> bool {
    let bracketed = text
        .split_once('<')
        .is_some_and(|(_, rest)| rest.contains('>'));
    let lower = text.to_ascii_lowercase();
    let yours = lower
        .split_whitespace()
        .any(|word| word.starts_with("your-") || word.starts_with("your_"));
    bracketed || yours || lower.contains("/path/to/") || text.contains("${input:")
}

/// Whether the name alone tells that the value is a credential.
fn is_sensitive(name: &str) -> bool {
    const HINTS: [&str; 14] = [
        "KEY", "SECRET", "TOKEN", "PASS", "PWD", "PIN", "CRED", "AUTH", "PRIVATE", "COOKIE",
        "SESSION", "WEBHOOK", "DSN", "LICEN",
    ];
    let name = name.to_ascii_uppercase();
    HINTS.iter().any(|hint| name.contains(hint))
}

/// Whether the editor may show `value`. Only what is recognizably harmless is
/// shown: a short setting, or a path or an address made of short parts, where
/// no token fits. The editor must also read it back unchanged.
fn is_plain(name: &str, value: &str) -> bool {
    if is_sensitive(name)
        || value == "-"
        || value.trim() != value
        || value.contains("${")
        || value.chars().any(char::is_control)
    {
        return false;
    }
    let address = || {
        url::Url::parse(value).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
        })
    };
    let short = |text: &str| text.len() <= 16;
    short(value) || (value.starts_with(['/', '~']) || address()) && value.split('/').all(short)
}

/// The names of `values` as the form numbers them: those to fill in come first.
fn in_form_order(values: &Values) -> Vec<String> {
    let (missing, present): (Vec<_>, Vec<_>) =
        values.iter().partition(|(_, source)| source.is_missing());
    missing
        .into_iter()
        .chain(present)
        .map(|(name, _)| name.clone())
        .collect()
}

/// One field per variable of `values`, at most `room`, then one to add others.
/// `key` names the fields: `key` itself for the last one, `key-<n>` before it.
pub(super) fn fields(key: &str, noun: &str, values: &Values, room: usize) -> Vec<FormField> {
    let names = in_form_order(values);
    let mut fields: Vec<FormField> = names
        .iter()
        .take(room)
        .enumerate()
        .filter_map(|(index, name)| Some(values.get(name)?.field(format!("{key}-{index}"), name)))
        .collect();
    let mut help = String::from(
        "One NAME=value per line. NAME=${HOST_VARIABLE} reads the environment RoomKit starts with.",
    );
    if values.len() > room {
        let mut others = names[room..].join(", ");
        others.truncate(others.floor_char_boundary(600));
        help.push_str(&format!(" Also configured: {others}."));
    }
    fields.push(FormField::new(key, format!("Add {noun}"), FieldKind::Multiline).with_help(help));
    fields
}

/// Applies the fields of [`fields`] to the `values` they were made from.
pub(super) fn update(key: &str, values: &mut Values, form: &FormValues) -> Result<(), String> {
    for (index, name) in in_form_order(values).iter().enumerate() {
        let Some(text) = form.get(&format!("{key}-{index}")).map(str::trim) else {
            continue;
        };
        // An empty field keeps a masked value, and what is still to enter.
        let keeps = values
            .get(name)
            .is_some_and(|source| source.is_missing() || source.shown(name).is_none());
        if !text.is_empty() || !keeps {
            set(values, name, text)?;
        }
    }
    for (index, line) in form.get(key).unwrap_or_default().lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // The line is not repeated: it may hold a secret.
        let (name, text) = line
            .split_once('=')
            .ok_or_else(|| format!("Write NAME=value on line {} of the additions", index + 1))?;
        let name = name.trim();
        if !values.contains_key(name) {
            check_name(name)?;
        }
        set(values, name, unquoted(text.trim()))?;
    }
    Ok(())
}

/// Refuses a name too long for the form to show.
pub(super) fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 128 {
        return Err("Use names of 1 to 128 characters for variables and headers".into());
    }
    Ok(())
}

fn set(values: &mut Values, name: &str, text: &str) -> Result<(), String> {
    let source = match text {
        "-" => {
            values.remove(name);
            return Ok(());
        }
        "" => Source::Missing(String::new()),
        text => Source::written(name, text)?,
    };
    values.insert(name.to_owned(), source);
    Ok(())
}

/// `text` without the quotes a `.env` file puts around a value.
fn unquoted(text: &str) -> &str {
    ['"', '\'']
        .into_iter()
        .find_map(|quote| text.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(text)
}

/// Checks where each value comes from; the names are the transport's to check.
pub(super) fn validate(values: &Values) -> Result<(), String> {
    for (name, source) in values {
        match source {
            Source::Missing(_) => {
                return Err(format!(
                    "Enter a value for {name} in Advanced settings, or - to remove it"
                ));
            }
            Source::Host(host) if !variable(host) => {
                return Err(format!(
                    "The value of {name} must reference a host variable name"
                ));
            }
            Source::Saved { value } if value.is_empty() || value.contains('\0') => {
                return Err(format!("The value saved for {name} is invalid"));
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn any_missing(values: &Values) -> bool {
    values.values().any(Source::is_missing)
}

/// Adds to `values` what only `current` has, and gives the missing ones the
/// value they have there. `same` compares names. Whether it took any.
pub(super) fn complete(
    values: &mut Values,
    current: &Values,
    same: fn(&str, &str) -> bool,
) -> bool {
    let mut kept = false;
    for (name, known) in current {
        let found = values.iter_mut().find(|(other, _)| same(other, name));
        if let Some((_, source)) = found {
            if source.is_missing() && !known.is_missing() {
                *source = known.clone();
                kept = true;
            }
        } else {
            values.insert(name.clone(), known.clone());
            kept = true;
        }
    }
    kept
}

/// Whether the HTTP `headers` carry their own authorization.
pub(super) fn authorizes(headers: &Values) -> bool {
    headers
        .keys()
        .any(|name| name.eq_ignore_ascii_case("authorization"))
}

/// What tells `values` apart from others, without the values: the name of a
/// host variable, nothing more for a saved one.
pub(super) fn identities(values: &Values) -> BTreeMap<&str, String> {
    let identity = |source: &Source| match source {
        Source::Host(host) => host.clone(),
        Source::Saved { .. } | Source::Missing(_) => String::new(),
    };
    values
        .iter()
        .map(|(name, source)| (name.as_str(), identity(source)))
        .collect()
}

/// Where each value comes from, for a server's panel; never the values.
pub(super) fn section(title: &str, values: &Values) -> Option<PanelSection> {
    let origin = |source: &Source| match source {
        Source::Saved { .. } => "Saved privately for this project".to_owned(),
        Source::Missing(_) => "To fill in".into(),
        Source::Host(host) if std::env::var_os(host).is_none() => {
            format!("From ${{{host}}} · not set in RoomKit’s environment")
        }
        Source::Host(host) => format!("From ${{{host}}}"),
    };
    let details: Vec<PanelDetail> = values
        .iter()
        .map(|(name, source)| PanelDetail::new(name, origin(source)))
        .collect();
    (!details.is_empty()).then(|| PanelSection::from_details(title, details))
}

#[cfg(test)]
mod tests {
    #![expect(clippy::unwrap_used, reason = "fixture failures must fail the test")]
    use super::*;

    fn saved(value: &str) -> Source {
        Source::Saved {
            value: value.into(),
        }
    }

    fn edited(values: &Values, entries: &[(&str, &str)]) -> Result<Values, String> {
        let mut values = values.clone();
        update(
            "environment",
            &mut values,
            &entries.iter().copied().collect(),
        )?;
        Ok(values)
    }

    #[test]
    fn a_host_reference_keeps_its_saved_form_and_a_value_is_told_apart() {
        let values: Values =
            serde_json::from_str(r#"{"A":"HOST_NAME","B":{"value":"HOST_NAME"}}"#).unwrap();
        assert!(values["A"] == Source::Host("HOST_NAME".into()));
        assert!(values["B"] == saved("HOST_NAME"));
        assert_eq!(
            serde_json::to_string(&values).unwrap(),
            r#"{"A":"HOST_NAME","B":{"value":"HOST_NAME"}}"#
        );
        assert!(serde_json::from_str::<Source>(r#"{"value":"a","other":1}"#).is_err());
    }

    /// An OAuth grant is bound to these: one given before values could be
    /// saved must still be recognized.
    #[test]
    fn identities_keep_host_names_and_hide_saved_values() {
        let host = Values::from([("X-Key".into(), Source::Host("MY_KEY".into()))]);
        assert_eq!(
            serde_json::to_string(&identities(&host)).unwrap(),
            r#"{"X-Key":"MY_KEY"}"#
        );
        let one = Values::from([("X-Key".into(), saved("fixture-secret"))]);
        assert_eq!(
            serde_json::to_string(&identities(&one)).unwrap(),
            r#"{"X-Key":""}"#
        );
    }

    #[test]
    fn the_editor_masks_what_may_be_secret_and_never_carries_it() {
        let values = Values::from([
            ("CLIENT_ID".into(), saved("0123456789abcdef0123")),
            ("CLIENT_SECRET".into(), saved("short")),
            ("DATABASE_URL".into(), saved("https://user:pass@db.test/")),
            ("HOST_KEY".into(), Source::Host("MY_KEY".into())),
            ("LOG_LEVEL".into(), saved("debug")),
            (
                "NOTIFY_URL".into(),
                saved("https://hooks.test/services/T0/B0/0123456789abcdef0123"),
            ),
            ("REDIRECT".into(), saved("http://127.0.0.1:8080/callback")),
        ]);
        let fields = fields("environment", "variables", &values, 26);
        let shown: Vec<(&str, &str, bool)> = fields
            .iter()
            .map(|f| {
                (
                    f.label.as_str(),
                    f.value.as_str(),
                    f.kind == FieldKind::Secret,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("CLIENT_ID · saved", "", true),
                ("CLIENT_SECRET · saved", "", true),
                ("DATABASE_URL · saved", "", true),
                ("HOST_KEY", "${MY_KEY}", false),
                ("LOG_LEVEL", "debug", false),
                ("NOTIFY_URL · saved", "", true),
                ("REDIRECT", "http://127.0.0.1:8080/callback", false),
                ("Add variables", "", false),
            ]
        );
        // Submitted as it was shown, the form changes nothing.
        let untouched: FormValues = fields.iter().map(|f| (&f.name, &f.value)).collect();
        let mut after = values.clone();
        update("environment", &mut after, &untouched).unwrap();
        assert!(after == values);
        // The panel tells the origin only.
        let panel = format!("{:?}", section("Environment variables", &values).unwrap());
        assert!(panel.contains("MY_KEY") && panel.contains("not set"));
        assert!(!panel.contains("0123456789abcdef") && !panel.contains("127.0.0.1"));
    }

    #[test]
    fn fields_replace_remove_and_add_values() {
        let values = Values::from([
            ("A_KEY".into(), saved("old")),
            ("B".into(), saved("b")),
            ("C".into(), saved("c")),
        ]);
        let after = edited(
            &values,
            &[
                ("environment-0", " new "),
                ("environment-1", "-"),
                (
                    "environment",
                    "# from .env\nD=\"d e\"\n\nE=${HOST_E}\nC=x=y",
                ),
            ],
        )
        .unwrap();
        let expected = Values::from([
            ("A_KEY".into(), saved("new")),
            ("C".into(), saved("x=y")),
            ("D".into(), saved("d e")),
            ("E".into(), Source::Host("HOST_E".into())),
        ]);
        assert!(after == expected);
        // A visible value that was erased is asked for again.
        let erased = edited(&values, &[("environment-1", "")]).unwrap();
        assert!(validate(&erased).unwrap_err().contains("for B "));
        for (text, reason) in [
            ("fixture-secret", "line 1"),
            ("F=a${HOST}", "whole value of F"),
        ] {
            let error = edited(&values, &[("environment", text)]).err().unwrap();
            assert!(error.contains(reason), "{error}");
            assert!(!error.contains("fixture-secret"));
        }
    }

    #[test]
    fn more_variables_than_the_form_holds_are_kept_and_named() {
        let values: Values = (0..30).map(|n| (format!("V{n:02}"), saved("x"))).collect();
        let fields = fields("environment", "variables", &values, 26);
        assert_eq!(fields.len(), 27);
        // One still to fill in has its field, wherever its name sorts.
        let mut incomplete = values.clone();
        incomplete.insert("Z".into(), Source::Missing(String::new()));
        let first = &super::fields("environment", "variables", &incomplete, 26)[0];
        assert_eq!(first.label, "Z · to fill in");
        let filled = edited(
            &incomplete,
            &[("environment-0", "z"), ("environment-1", "-")],
        );
        let filled = filled.unwrap();
        assert!(filled["Z"] == saved("z") && !filled.contains_key("V00"));
        assert!(fields[26].help.contains("V26, V27, V28, V29"));
        let after = edited(&values, &[("environment", "V29=-\nV28=z")]).unwrap();
        assert_eq!(after.len(), 29);
        assert!(after["V28"] == saved("z"));
    }
}
