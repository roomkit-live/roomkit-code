#![expect(clippy::unwrap_used, reason = "fixture failures fail the test")]
use super::*;
fn skill(root: &Path, name: &str, body: &str) {
    let directory = root.join(name);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: Fixture skill\n---\n{body}"),
    )
    .unwrap();
}
#[tokio::test]
async fn roots_have_deterministic_precedence_and_bad_skills_do_not_hide_valid_ones() {
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    skill(&state.path().join("skills"), "review", "User version");
    skill(
        &workspace.path().join(".agents/skills"),
        "review",
        "Project version",
    );
    skill(
        &workspace.path().join(".roomkit/skills"),
        "review",
        "Native version",
    );
    skill(&workspace.path().join(".agents/skills"), "valid", "Good");
    std::fs::create_dir_all(workspace.path().join(".agents/skills/broken")).unwrap();
    let catalogue = Catalogue::load(workspace.path().into(), state.path().into())
        .await
        .unwrap();
    for old in ["review", "user/review", "agents/review"] {
        assert!(!catalogue.selected(&[old.into()]).unwrap().has_entries());
    }
    assert_eq!(
        catalogue
            .selected(&["roomkit/review".into()])
            .unwrap()
            .get_skill("review")
            .unwrap()
            .unwrap()
            .instructions(),
        "Native version"
    );
    assert!(catalogue.entries["broken"].error().is_some());
    assert_eq!(
        catalogue
            .selected(&["agents/valid".into(), "agents/broken".into()])
            .unwrap()
            .skill_count(),
        1
    );
    // A broken override must not silently reactivate an earlier version.
    std::fs::write(
        workspace.path().join(".roomkit/skills/review/SKILL.md"),
        "invalid",
    )
    .unwrap();
    let catalogue = Catalogue::load(workspace.path().into(), state.path().into())
        .await
        .unwrap();
    assert!(
        !catalogue
            .selected(&["roomkit/review".into()])
            .unwrap()
            .has_entries()
    );
}
#[cfg(unix)]
#[tokio::test]
async fn discovery_refuses_escape_links_and_foreign_invocation_sidecars() {
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    skill(outside.path(), "linked", "Outside");
    let root = workspace.path().join(".agents/skills");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir(workspace.path().join(".roomkit")).unwrap();
    std::os::unix::fs::symlink(outside.path(), workspace.path().join(".roomkit/skills")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("linked"), root.join("linked")).unwrap();
    skill(&root, "policy", "Instructions");
    std::fs::create_dir_all(root.join("policy/agents")).unwrap();
    std::fs::write(
        root.join("policy/agents/openai.yaml"),
        "policy:\n  allow_implicit_invocation: false\n",
    )
    .unwrap();
    let catalogue = Catalogue::load(workspace.path().into(), state.path().into())
        .await
        .unwrap();
    assert!(
        catalogue.entries["linked"]
            .error()
            .unwrap()
            .contains("escapes")
    );
    assert!(catalogue.entries["policy"].error().is_some());
    assert!(
        catalogue
            .notes
            .iter()
            .any(|note| note.contains("escapes the workspace"))
    );
    assert_eq!(catalogue.entries["linked"].source, "Project · .agents");
    assert!(
        !catalogue
            .selected(&["agents/linked".into(), "agents/policy".into()])
            .unwrap()
            .has_entries()
    );
}

/// Another assistant's invocation field restricts who starts the skill,
/// and nothing here enforces it: the skill is listed with the field as
/// its loading error and reaches no agent, where loading it would drop
/// the restriction without a word. The field refuses whatever its value,
/// one the engine's metadata leaves out included.
#[tokio::test]
async fn a_skill_declaring_another_assistant_s_invocation_field_is_refused() {
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = workspace.path().join(".agents/skills");
    let declared = [
        ("manual", "disable-model-invocation", " true"),
        ("hidden", "user-invocable", " false"),
        ("forked", "context", " fork"),
        ("routed", "agent", " Explore"),
        ("bare", "agent", ""),
        ("nested", "agent", "\n  name: Explore"),
    ];
    for (name, field, value) in declared {
        let directory = root.join(name);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Fixture skill\n{field}:{value}\n---\nBody"),
        )
        .unwrap();
    }
    // The same words in the instructions declare nothing.
    skill(&root, "plain", "agent: Explore");
    let catalogue = Catalogue::load(workspace.path().into(), state.path().into())
        .await
        .unwrap();
    for (name, field, _) in declared {
        let error = catalogue.entries[name].error();
        assert!(
            error.is_some_and(|error| error.contains(field)),
            "{name}: {error:?}"
        );
    }
    let mut names: Vec<String> = declared
        .iter()
        .map(|skill| format!("agents/{}", skill.0))
        .collect();
    names.push("agents/plain".to_owned());
    let selected = catalogue.selected(&names).unwrap();
    assert_eq!(selected.skill_count(), 1);
    assert!(selected.get_skill("plain").unwrap().is_some());
}

/// The field is found as the engine reads a frontmatter's keys: after a
/// byte order mark, before a spaced colon, in quotes. A manifest the engine
/// finds under another case of its name is read too.
#[tokio::test]
async fn an_invocation_field_is_found_however_the_engine_reads_it() {
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = workspace.path().join(".agents/skills");
    let written = [
        ("marked", "SKILL.md", "\u{feff}---\n", "agent: Explore"),
        ("spaced", "SKILL.md", "---\n", "agent : Explore"),
        ("quoted", "SKILL.md", "---\n", "\"agent\": Explore"),
        (
            "commented",
            "SKILL.md",
            "--- # a comment\n",
            "agent: Explore",
        ),
        ("lowered", "skill.md", "---\n", "agent: Explore"),
        ("plain", "skill.md", "---\n", "license: MIT"),
    ];
    for (name, file, opening, line) in written {
        let directory = root.join(name);
        std::fs::create_dir_all(&directory).unwrap();
        let manifest =
            format!("{opening}name: {name}\ndescription: Fixture skill\n{line}\n---\nBody");
        std::fs::write(directory.join(file), manifest).unwrap();
    }
    let catalogue = Catalogue::load(workspace.path().into(), state.path().into())
        .await
        .unwrap();
    for (name, ..) in &written[..5] {
        let error = catalogue.entries[*name].error();
        let refused = error.is_some_and(|error| error.contains("invocation policy"));
        assert!(refused, "{name}: {error:?}");
    }
    assert_eq!(catalogue.entries["plain"].error(), None);
}

/// The engine bounds the manifest of the skills an agent holds together:
/// more skills than one manifest takes are all discovered, and a selection
/// among them is bounded by itself.
#[tokio::test]
async fn the_manifest_bound_is_a_selection_s_not_the_discovery_s() {
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = workspace.path().join(".agents/skills");
    let names: Vec<String> = (0..80).map(|index| format!("skill-{index:02}")).collect();
    for name in &names {
        let directory = root.join(name);
        std::fs::create_dir_all(&directory).unwrap();
        let described = "long ".repeat(200);
        let manifest = format!("---\nname: {name}\ndescription: {described}\n---\nBody");
        std::fs::write(directory.join("SKILL.md"), manifest).unwrap();
    }
    let catalogue = Catalogue::load(workspace.path().into(), state.path().into())
        .await
        .unwrap();
    let refused: Vec<_> = catalogue
        .entries
        .iter()
        .filter_map(|(name, entry)| Some((name, entry.error()?)))
        .collect();
    assert!(refused.is_empty(), "{refused:?}");
    let names: Vec<_> = names
        .into_iter()
        .map(|name| format!("agents/{name}"))
        .collect();
    let few = catalogue.selected(&names[77..]).unwrap();
    assert_eq!(few.skill_count(), 3);
    let all = catalogue.selected(&names);
    assert!(
        all.is_err(),
        "80 KiB of descriptions pass the manifest bound"
    );
}
