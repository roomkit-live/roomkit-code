use std::{path::Path, time::Duration};

use crate::CommandHook;

/// Cleanup budget for remaining output and reaping after a handler exits or is killed.
pub const OUTPUT_DRAIN_MILLIS: u64 = 250;
const MAX_INPUT_BYTES: usize = 1_048_576;

/// Bounded subprocess outcome, separate from a policy decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunStatus {
    /// Normal process exit, including nonzero codes.
    Exited(i32),
    /// The time bound expired; remaining process-group members were killed.
    TimedOut,
    /// Captured output exceeded its byte bound.
    OutputLimit,
    /// The host cancelled the execution; the dropped future cleans up its group.
    Cancelled,
    /// Command could not start, its pipes failed, or process cleanup failed.
    Failed,
}

impl RunStatus {
    /// Safe summary containing no command or output content.
    pub fn label(&self) -> String {
        match self {
            Self::Exited(code) => format!("exit {code}"),
            Self::TimedOut => "timed out".into(),
            Self::OutputLimit => "output limit exceeded".into(),
            Self::Cancelled => "cancelled".into(),
            Self::Failed => "process error".into(),
        }
    }
}

/// Captured output is for explicit inspection, not automatic diagnostic logging.
#[derive(Clone, Debug)]
pub struct Report {
    /// Process outcome.
    pub status: RunStatus,
    /// At most 32 KiB, decoded lossily. Oversized output is never parsed as a decision.
    pub stdout: String,
    /// At most 32 KiB, decoded lossily.
    pub stderr: String,
    /// Wall-clock duration including cleanup.
    pub elapsed: Duration,
}

/// Execute a validated hook with one JSON object and newline on stdin.
/// No user text is interpolated into the command. The command starts with
/// the host variables named in `inherit_env` that are set, and no other:
/// the host's credentials stay out of it unless the host lists them. Both
/// streams are drained concurrently. Unix process groups are killed on timeout, normal exit and
/// future cancellation; this is cleanup, not a sandbox against escaping children.
pub async fn run(
    hook: &CommandHook,
    cwd: &Path,
    inherit_env: &[String],
    input: &serde_json::Value,
) -> Report {
    let started = std::time::Instant::now();
    let failed = || Report {
        status: RunStatus::Failed,
        stdout: String::new(),
        stderr: String::new(),
        elapsed: started.elapsed(),
    };
    if !input.is_object()
        || !(1..=30).contains(&hook.timeout)
        || hook.kind != "command"
        || hook.command.trim().is_empty()
        || hook.command.len() > 8192
        || hook.command.contains('\0')
    {
        return failed();
    }
    let Ok(mut bytes) = serde_json::to_vec(input) else {
        return failed();
    };
    if bytes.len() >= MAX_INPUT_BYTES {
        return failed();
    }
    bytes.push(b'\n');
    let result = execute(hook, cwd, inherit_env, &bytes).await;
    Report {
        status: result.0,
        stdout: decoded(&result.1),
        stderr: decoded(&result.2),
        elapsed: started.elapsed(),
    }
}

fn decoded(bytes: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(bytes).into_owned();
    text.truncate(text.floor_char_boundary(32_768.min(text.len())));
    text
}

#[cfg(unix)]
mod unix;

#[cfg(unix)]
use unix::execute;

#[cfg(not(unix))]
async fn execute(
    _: &CommandHook,
    _: &Path,
    _: &[String],
    _: &[u8],
) -> (RunStatus, Vec<u8>, Vec<u8>) {
    (RunStatus::Failed, Vec::new(), Vec::new())
}
