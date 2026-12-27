#![allow(clippy::unwrap_used)]
use super::*;
use install::COMMAND;
use std::fs;

/// The file of the installed version, as a program started now finds it.
fn started(installation: &Installation) -> PathBuf {
    Installation::detect(&installation.bin.join(COMMAND))
        .unwrap()
        .1
}

#[cfg(unix)]
#[test]
fn a_managed_installation_accepts_an_aliased_parent_directory() {
    let temp = tempfile::tempdir().unwrap();
    let actual = temp.path().join("actual");
    let alias = temp.path().join("alias");
    fs::create_dir(&actual).unwrap();
    std::os::unix::fs::symlink(&actual, &alias).unwrap();
    let installation = Installation {
        bin: alias.join("bin"),
    };
    let source = temp.path().join("binary");
    fs::write(&source, "first binary").unwrap();
    installation
        .activate(&source, "0.1.0", &install::digest(&source).unwrap(), None)
        .unwrap();
    let running = started(&installation);
    installation.ensure_current(&running).unwrap();
    fs::write(&source, "second binary").unwrap();
    installation
        .activate(
            &source,
            "0.2.0",
            &install::digest(&source).unwrap(),
            Some(&running),
        )
        .unwrap();
    assert!(installation.ensure_current(&running).is_err());
    let current = started(&installation);
    installation.rollback(&current, "0.1.0").unwrap();
    assert_eq!(fs::read(&running).unwrap(), b"first binary");
}

#[test]
fn managed_install_update_rollback_and_stale_running_process() {
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("bin");
    let installation = Installation { bin: bin.clone() };
    let first = temp.path().join("first");
    fs::write(&first, b"first binary").unwrap();
    let second = temp.path().join("second");
    fs::write(&second, b"second binary").unwrap();
    installation
        .activate(&first, "0.1.0", &install::digest(&first).unwrap(), None)
        .unwrap();
    let running = started(&installation);
    installation
        .activate(
            &second,
            "0.2.0",
            &install::digest(&second).unwrap(),
            Some(&running),
        )
        .unwrap();
    assert_eq!(fs::read(bin.join(COMMAND)).unwrap(), b"second binary");
    assert_eq!(
        fs::read(&running).unwrap(),
        b"first binary",
        "running binary was rewritten"
    );
    assert!(
        installation.ensure_current(&running).is_err(),
        "stale process must not reactivate its state"
    );
    let next = started(&installation);
    assert_eq!(installation.previous().unwrap(), "0.1.0");
    installation.rollback(&next, "0.1.0").unwrap();
    assert_eq!(fs::read(bin.join(COMMAND)).unwrap(), b"first binary");
    assert_eq!(installation.previous().unwrap(), "0.2.0");
}

#[test]
fn integrity_conflicts_and_concurrent_installations_leave_current_intact() {
    use fs2::FileExt;
    let temp = tempfile::tempdir().unwrap();
    let installation = Installation {
        bin: temp.path().join("bin"),
    };
    let first = temp.path().join("first");
    fs::write(&first, "first").unwrap();
    let hash = install::digest(&first).unwrap();
    installation.activate(&first, CURRENT, &hash, None).unwrap();
    let original = started(&installation);
    let second = temp.path().join("second");
    fs::write(&second, "second").unwrap();
    assert!(
        installation
            .activate(&second, "0.2.0", &hash, Some(&original))
            .is_err()
    );
    let lock = fs::File::open(installation.root().join("install.lock")).unwrap();
    lock.lock_exclusive().unwrap();
    assert!(
        installation
            .activate(
                &second,
                "0.2.0",
                &install::digest(&second).unwrap(),
                Some(&original)
            )
            .is_err()
    );
    drop(lock);
    assert_eq!(fs::read(&original).unwrap(), b"first");
    assert_eq!(started(&installation), original);
    assert!(
        installation
            .activate(&second, "../../bad", &hash, None)
            .is_err()
    );
    fs::write(&original, b"tampered").unwrap();
    assert!(installation.ensure_current(&original).is_err());
    assert!(Installation::detect(&installation.bin.join(COMMAND)).is_none());
    let other = Installation {
        bin: temp.path().join("external"),
    };
    fs::create_dir(&other.bin).unwrap();
    fs::write(other.bin.join(COMMAND), "unmanaged").unwrap();
    assert!(other.activate(&first, CURRENT, &hash, None).is_err());
    assert_eq!(fs::read(other.bin.join(COMMAND)).unwrap(), b"unmanaged");
}

#[test]
fn release_versions_are_numeric_and_reject_paths_and_prereleases() {
    assert!(version("0.10.0").unwrap() > version("v0.9.9").unwrap());
    for bad in [
        "../1.0.0",
        "1.0.0-beta",
        "01.2.3",
        "1.2",
        "v1.2.3\n",
        "1.0.0+dev",
    ] {
        assert!(version(bad).is_err(), "{bad}");
    }
}

fn managed_updates(
    temp: &std::path::Path,
    installation: Installation,
    exe: PathBuf,
) -> Arc<Updates> {
    let diagnostics =
        crate::diagnostics::Diagnostics::open(temp.join("diagnostics.jsonl"), false).unwrap();
    let mut updates = Updates::new(diagnostics);
    let unique = Arc::get_mut(&mut updates).unwrap();
    unique.exe = exe;
    unique.installation = Some(installation);
    updates
}

#[test]
fn an_application_names_the_new_version_and_leaves_its_installation_to_the_person() {
    let temp = tempfile::tempdir().unwrap();
    let diagnostics =
        crate::diagnostics::Diagnostics::open(temp.path().join("diagnostics.jsonl"), false)
            .unwrap();
    let mut updates = Updates::new(diagnostics);
    assert!(!updates.managed_elsewhere().contains(LATEST));
    Arc::get_mut(&mut updates).unwrap().application = true;
    assert!(updates.managed_elsewhere().contains(LATEST));
    assert!(!updates.managed_elsewhere().contains("Available"));
    updates.state().release = Some(Release {
        tag_name: "v10.0.0".into(),
        draft: false,
        prerelease: false,
        assets: vec![],
    });
    assert!(updates.managed_elsewhere().contains("Available: v10.0.0"));
}

#[test]
fn a_failed_check_saves_the_last_release_without_blocking_readers_and_close_waits_for_it() {
    let temp = tempfile::tempdir().unwrap();
    let installation = Installation {
        bin: temp.path().join("bin"),
    };
    fs::create_dir_all(installation.root()).unwrap();
    let updates = managed_updates(temp.path(), installation, temp.path().join("binary"));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let release = Release {
            tag_name: "v10.0.0".into(),
            draft: false,
            prerelease: false,
            assets: vec![],
        };
        updates.finish_check(Ok(Some(release.clone()))).await;
        updates.finish_check(Ok(None)).await;
        assert!(updates.read_cache().release.is_none());
        assert!(updates.state().release.is_none());
        updates.finish_check(Ok(Some(release))).await;
        assert!(updates.sidebar(true).title.ends_with("v10.0.0 available"));
        assert_eq!(updates.read_cache().release.unwrap().tag_name, "v10.0.0");

        fs::remove_file(updates.cache().unwrap()).unwrap();

        // Hold the only disk worker until the failed check has yielded and close is waiting.
        let (resume, paused) = tokio::sync::oneshot::channel();
        let worker = tokio::task::spawn_blocking(move || paused.blocking_recv());
        let changes = updates.changes.subscribe();
        let checking = updates.clone();
        let (entered, started) = tokio::sync::oneshot::channel();
        updates.spawn(async move {
            entered.send(()).unwrap();
            checking
                .finish_check(Err("release service unavailable".into()))
                .await;
        });
        started.await.unwrap();
        assert!(!changes.has_changed().unwrap());
        assert!(updates.state.try_lock().is_ok());

        let mut close = std::pin::pin!(updates.close());
        let polled =
            std::future::poll_fn(|cx| std::task::Poll::Ready(close.as_mut().poll(cx))).await;
        assert!(polled.is_pending());
        resume.send(()).unwrap();
        worker.await.unwrap().unwrap();
        close.await;
        assert!(changes.has_changed().unwrap());
        assert_eq!(updates.read_cache().release.unwrap().tag_name, "v10.0.0");
    });
}

#[tokio::test]
async fn rollback_requires_a_fresh_confirmation_scoped_to_the_view() {
    use roomkit_tui::protocol::Event;
    use roomkit_tui_engine::{CommandResult, SessionConfig};
    let temp = tempfile::tempdir().unwrap();
    let installation = Installation {
        bin: temp.path().join("bin"),
    };
    let first = temp.path().join("a");
    fs::write(&first, "first").unwrap();
    let second = temp.path().join("b");
    fs::write(&second, "second").unwrap();
    installation
        .activate(&first, "0.0.1", &install::digest(&first).unwrap(), None)
        .unwrap();
    installation
        .activate(&second, CURRENT, &install::digest(&second).unwrap(), None)
        .unwrap();
    let exe = started(&installation);
    let updates = managed_updates(temp.path(), installation.clone(), exe.clone());
    let view = SessionConfig::new(
        roomkit::model::RoomId::new("a").unwrap(),
        roomkit::model::ChannelId::new("code").unwrap(),
        "user",
    );
    let mut changes = updates.changes.subscribe();
    let result = updates.handle(&view, "rollback").unwrap();
    assert!(
        matches!(result, CommandResult::Events(events) if matches!(&events[0], Event::Panel { .. }))
    );
    tokio::time::timeout(std::time::Duration::from_secs(2), changes.changed())
        .await
        .unwrap()
        .unwrap();
    let token = updates.state().pending.as_ref().unwrap().1.clone();
    assert_eq!(
        started(&installation),
        exe,
        "review must not activate rollback"
    );
    assert!(updates.handle(&view, "confirm wrong").is_err());
    updates.handle(&view, "dismiss").unwrap();
    assert!(updates.handle(&view, &format!("confirm {token}")).is_err());
    updates.handle(&view, "rollback").unwrap();
    changes.changed().await.unwrap();
    let token = updates.state().pending.as_ref().unwrap().1.clone();
    let other = SessionConfig::new(
        roomkit::model::RoomId::new("b").unwrap(),
        view.agent.clone(),
        "user",
    );
    assert!(updates.handle(&other, &format!("confirm {token}")).is_err());
    updates.handle(&view, &format!("confirm {token}")).unwrap();
    changes.changed().await.unwrap();
    assert_eq!(fs::read(installation.bin.join(COMMAND)).unwrap(), b"first");
    assert!(updates.label().contains("restart"));
    assert!(updates.sidebar(true).title.contains("restart"));
    assert!(updates.handle(&view, &format!("confirm {token}")).is_err());
    updates.close().await;
}

#[test]
fn updates_keep_only_the_current_and_previous_versions() {
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("bin");
    let installation = Installation { bin: bin.clone() };
    let versions = installation.root().join("versions");
    let listed = || {
        let mut names: Vec<String> = fs::read_dir(&versions)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let mut first_running = None;
    for (index, release) in ["0.1.0", "0.2.0", "0.3.0"].into_iter().enumerate() {
        if index == 1 {
            first_running = Some(started(&installation));
        }
        let binary = temp.path().join(release);
        fs::write(&binary, format!("binary {index}")).unwrap();
        if index == 2 {
            // An interrupted installation's staging goes with the next update.
            fs::create_dir_all(versions.join(".stage-interrupted")).unwrap();
        }
        installation
            .activate(&binary, release, &install::digest(&binary).unwrap(), None)
            .unwrap();
    }
    let names = listed();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(
        names.iter().all(|name| !name.starts_with("0.1.0")),
        "{names:?}"
    );
    // A process still running the removed version is told to restart.
    let stale = installation.ensure_current(&first_running.unwrap());
    assert!(
        stale
            .unwrap_err()
            .to_string()
            .contains("Restart RoomKit Code")
    );
    // The kept previous version still rolls back.
    let current = started(&installation);
    assert_eq!(installation.previous().unwrap(), "0.2.0");
    installation.rollback(&current, "0.2.0").unwrap();
    assert_eq!(fs::read(bin.join(COMMAND)).unwrap(), b"binary 1");
}

/// Windows neither rewrites nor removes the file of a running program.
#[cfg(windows)]
#[test]
fn a_running_program_is_updated_twice_and_its_version_installs_again() {
    let temp = tempfile::tempdir().unwrap();
    let installation = Installation {
        bin: temp.path().join("bin"),
    };
    let install = |source: &std::path::Path, version: &str| {
        installation.activate(source, version, &install::digest(source).unwrap(), None)
    };
    // It waits for its input, as a session does.
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
    let first = system.join("findstr.exe");
    install(&first, "0.1.0").unwrap();
    let mut running = std::process::Command::new(installation.bin.join(COMMAND))
        .arg("text")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    for version in ["0.2.0", "0.3.0"] {
        let next = temp.path().join(version);
        fs::write(&next, version).unwrap();
        install(&next, version).unwrap();
        assert_eq!(
            fs::read(installation.bin.join(COMMAND)).unwrap(),
            version.as_bytes()
        );
    }
    let versions = || {
        fs::read_dir(installation.root().join("versions"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| !name.starts_with('.'))
            .count()
    };
    assert_eq!(versions(), 2, "what is left of 0.1.0 passes for a version");
    install(&first, "0.1.0").unwrap();
    assert_eq!(installation.previous().unwrap(), "0.3.0");
    assert!(running.try_wait().unwrap().is_none());
    drop(running.stdin.take());
    running.wait().unwrap();
    // Once it ended, the next update removes what it kept.
    let last = temp.path().join("0.4.0");
    fs::write(&last, "0.4.0").unwrap();
    install(&last, "0.4.0").unwrap();
    let left = fs::read_dir(installation.root().join("versions")).unwrap();
    assert_eq!(left.count(), 2);
}
