//! Hooks in the shell of Git for Windows, whose processes are held together
//! by `roomkit-tools-process`: this crate has no unsafe code of its own.
use super::*;
use roomkit_tools_process::{
    CommandEnv, ProcessEnd, ProcessLimits, ProcessReadInput, ProcessSession, ProcessStartInput,
    ProcessState, ProcessStatus, ProcessStatusInput, ProcessWriteInput,
};
use tokio_util::sync::CancellationToken;

type Outcome = (RunStatus, Vec<u8>, Vec<u8>);
type Failure = Box<dyn std::error::Error + Send + Sync>;

const KEPT: usize = 32_768;

/// Dropping the future drops the session, which stops what the hook started.
pub(super) async fn execute(
    hook: &CommandHook,
    cwd: &Path,
    inherit_env: &[String],
    input: &[u8],
) -> Outcome {
    match attempt(hook, cwd, inherit_env, input).await {
        Ok(outcome) => outcome,
        Err(_error) => {
            // Keep the cause in native tests, never hook content.
            #[cfg(test)]
            eprintln!("Hook process failure: {_error}");
            (RunStatus::Failed, Vec::new(), Vec::new())
        }
    }
}

async fn attempt(
    hook: &CommandHook,
    cwd: &Path,
    inherit_env: &[String],
    input: &[u8],
) -> Result<Outcome, Failure> {
    let timeout = hook.timeout * 1000;
    let limits = ProcessLimits {
        max_output_bytes: KEPT,
        max_read_bytes: KEPT,
        max_write_bytes: MAX_INPUT_BYTES,
        write_timeout_ms: timeout,
        default_timeout_ms: timeout,
        max_timeout_ms: timeout,
        ..ProcessLimits::default()
    };
    let project = cwd.to_str().ok_or("The project's path is not Unicode")?;
    let env = CommandEnv {
        inherit_env: inherit_env.to_vec(),
        env: [("ROOMKIT_PROJECT_DIR".into(), project.into())].into(),
    };
    let session = ProcessSession::new(cwd)
        .await?
        .with_limits(limits)?
        .with_env(env)?;
    let cancel = CancellationToken::new();
    let start = ProcessStartInput::new(&hook.command);
    let id = session.start(None, start, &cancel).await?.data.process_id;
    let text = ProcessWriteInput {
        text: std::str::from_utf8(input)?.to_owned(),
        close_stdin: true,
        ..ProcessWriteInput::new(&id)
    };
    // A command may end without reading its input: only its end is awaited.
    let status = tokio::select! {
        status = finished(&session, &cancel) => status?,
        () = async {
            let _written = session.write(None, text, &cancel).await;
            std::future::pending().await
        } => return Err("The hook's input never ended".into()),
    };
    let read = session
        .read(None, ProcessReadInput::new(&id), &cancel)
        .await?
        .data;
    let over = [&read.stdout, &read.stderr]
        .iter()
        .any(|stream| stream.total_bytes > KEPT as u64);
    let outcome = match (over, status.end, status.exit_code) {
        (true, ..) => RunStatus::OutputLimit,
        (_, Some(ProcessEnd::TimedOut), _) => RunStatus::TimedOut,
        (_, Some(ProcessEnd::Exited), Some(code)) => RunStatus::Exited(code),
        _ => RunStatus::Failed,
    };
    Ok((outcome, read.stdout.bytes, read.stderr.bytes))
}

async fn finished(
    session: &ProcessSession,
    cancel: &CancellationToken,
) -> Result<ProcessStatus, Failure> {
    let mut changes = session.subscribe();
    loop {
        changes.borrow_and_update();
        let status = session.status(None, ProcessStatusInput::default(), cancel);
        let status = status.await?.data.processes.pop().ok_or("No process")?;
        if status.state == ProcessState::Finished {
            return Ok(status);
        }
        changes.changed().await?;
    }
}
