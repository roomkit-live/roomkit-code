//! The environment of the person's terminal. The Finder starts an application
//! with the system's own `PATH`: no Homebrew, no Cargo, no Node. Commands that
//! an agent runs need what the shell's startup files add.

use std::{
    ffi::{OsStr, OsString},
    io::{self, Read, Write},
    os::unix::ffi::{OsStrExt, OsStringExt},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

/// How long the startup files may take, counted from the launch.
const WITHIN: Duration = Duration::from_secs(8);

/// Variables that describe the shell that was asked, not the person's setup.
const OF_THE_SHELL: [&str; 4] = ["_", "SHLVL", "PWD", "OLDPWD"];

type Variables = Vec<(OsString, OsString)>;

/// An environment being read while the person chooses a project.
pub(super) struct Environment {
    read: mpsc::Receiver<Option<Variables>>,
    until: Instant,
}

impl Environment {
    pub(super) fn read() -> Self {
        let (tx, read) = mpsc::channel();
        std::thread::spawn(move || tx.send(from_shell()));
        Self {
            read,
            until: Instant::now() + WITHIN,
        }
    }

    /// The shell's variables, or none when it failed or took too long.
    pub(super) fn variables(self) -> Variables {
        let left = self.until.saturating_duration_since(Instant::now());
        self.read
            .recv_timeout(left)
            .ok()
            .flatten()
            .unwrap_or_default()
    }
}

/// Start the person's shell as a terminal does, and have it run this program,
/// which writes the environment it was given.
fn from_shell() -> Option<Variables> {
    let program = std::env::current_exe().ok()?;
    let program = shlex::try_quote(program.to_str()?).ok()?.into_owned();
    // Startup files can write too.
    let mark = uuid::Uuid::new_v4().simple().to_string();
    let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/zsh".into());
    let mut child = Command::new(shell)
        .args(["-i", "-l", "-c"])
        .arg(format!("{program} --print-environment {mark}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let found = between(child.stdout.take()?, mark.as_bytes());
    let _ = child.wait();
    Some(parse(&found?))
}

/// What `output` holds between two `mark`s. It is not read to its end: a
/// program that a startup file left running can keep it open.
fn between(mut output: impl Read, mark: &[u8]) -> Option<Vec<u8>> {
    let find = |bytes: &[u8]| bytes.windows(mark.len()).position(|part| part == mark);
    let (mut read, mut part) = (Vec::new(), [0; 8192]);
    loop {
        let size = output.read(&mut part).ok().filter(|size| *size > 0)?;
        read.extend_from_slice(&part[..size]);
        if let Some(start) = find(&read).map(|at| at + mark.len())
            && let Some(length) = find(&read[start..])
        {
            return Some(read[start..start + length].to_vec());
        }
    }
}

fn parse(environment: &[u8]) -> Variables {
    environment
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let equals = entry.iter().position(|byte| *byte == b'=')?;
            let (name, value) = (&entry[..equals], &entry[equals + 1..]);
            let kept = !name.is_empty()
                && !OF_THE_SHELL
                    .iter()
                    .any(|shell| OsStr::new(shell).as_bytes() == name);
            kept.then(|| {
                (
                    OsString::from_vec(name.to_vec()),
                    OsString::from_vec(value.to_vec()),
                )
            })
        })
        .collect()
}

pub(super) fn print(mark: &str) -> io::Result<()> {
    let mut output = io::stdout().lock();
    output.write_all(mark.as_bytes())?;
    for (name, value) in std::env::vars_os() {
        for part in [name.as_bytes(), b"=", value.as_bytes(), b"\0"] {
            output.write_all(part)?;
        }
    }
    output.write_all(mark.as_bytes())?;
    output.flush()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_is_read_between_its_marks_whatever_the_shell_writes() {
        let written = b"Welcome\nMARKPATH=/opt/bin:/bin\0TEXT=a\nb=c\0SHLVL=2\0EMPTY=\0MARK bye";
        let variables = parse(&between(&written[..], b"MARK").unwrap());
        let text = |name: &str, value: &str| (OsString::from(name), OsString::from(value));
        assert_eq!(
            variables,
            [
                text("PATH", "/opt/bin:/bin"),
                text("TEXT", "a\nb=c"),
                text("EMPTY", "")
            ]
        );
        assert!(between(&b"MARKPATH=/bin"[..], b"MARK").is_none());
        assert!(between(&b""[..], b"MARK").is_none());
    }
}
