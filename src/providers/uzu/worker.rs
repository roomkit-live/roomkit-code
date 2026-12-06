//! Run desktop inference in a child process so its Metal submissions are isolated
//! from the window's renderer. The application continues to own rooms and tools.
mod channel;
mod wire;

use roomkit_ai::{
    AiContext, AiProvider, ProviderError, ProviderErrorOptions, ProviderStream, StreamEvent,
};
use roomkit_providers_client::items::next;
use roomkit_providers_python_forms::As;
use roomkit_providers_uzu::{Uzu, UzuConfig};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream as StdStream;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use wire::Reply;

pub(super) struct Worker {
    model: String,
    max_tokens: u32,
    context_window: Option<u32>,
    running: Mutex<Option<Running>>,
    checkpoint_dir: Option<std::path::PathBuf>,
}

struct Running {
    child: Child,
    control: Arc<UnixStream>,
}

impl Worker {
    pub(super) fn new(config: &UzuConfig) -> Self {
        Self {
            model: config.model.clone(),
            checkpoint_dir: config.checkpoint_dir.clone(),
            max_tokens: config.max_tokens,
            context_window: config.context_window,
            running: Mutex::default(),
        }
    }

    fn spawn(&self) -> io::Result<Running> {
        let (control, inherited) = StdStream::pair()?;
        let control = channel::nonblocking(control)?;
        let mut cmd = Command::new(std::env::current_exe()?);
        // Keep Mirai cache, catalogue connectivity and native runtime settings.
        let env = [
            "HOME",
            "TMPDIR",
            "PATH",
            "LANG",
            "LC_ALL",
            "XDG_CACHE_HOME",
            "UZU_BACKEND",
            "UZU_TRACE",
            "UZU_REGISTRY_SHOW_ALL",
            "HTTPS_PROXY",
            "https_proxy",
            "HTTP_PROXY",
            "http_proxy",
            "NO_PROXY",
            "no_proxy",
            "ALL_PROXY",
            "all_proxy",
            "SSL_CERT_FILE",
            "SSL_CERT_DIR",
        ];
        if let Some(window) = self.context_window {
            cmd.arg("--context-window").arg(window.to_string());
        }
        if let Some(dir) = &self.checkpoint_dir {
            cmd.arg("--uzu-checkpoint-dir").arg(dir);
        }
        let child = cmd
            .env_clear()
            .envs(
                env.into_iter()
                    .filter_map(|k| std::env::var_os(k).map(|v| (k, v))),
            )
            .arg("--uzu-worker")
            .arg(&self.model)
            .arg("--max-output-tokens")
            .arg(self.max_tokens.to_string())
            .stdin(Stdio::from(OwnedFd::from(inherited)))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()?;
        Ok(Running {
            child,
            control: Arc::new(control),
        })
    }

    pub(super) async fn close(&self) {
        if let Some(mut running) = self.running.lock().await.take() {
            let _ = running.child.kill().await;
        }
    }

    async fn connect(&self) -> io::Result<UnixStream> {
        let mut state = self.running.lock().await;
        if let Some(running) = state.as_mut()
            && running.child.try_wait()?.is_some()
        {
            *state = None;
        }
        let running = match state.as_ref() {
            Some(running) => running,
            None => state.insert(self.spawn()?),
        };
        let control = Arc::clone(&running.control);
        drop(state);
        channel::open(&control).await
    }

    pub(super) fn events<'a>(&'a self, ctx: &'a AiContext) -> ProviderStream<'a> {
        Box::pin(async_stream::try_stream! {
            // Keep schema validation errors local, including their typed sources.
            roomkit_ai::schema_for_generate(ctx, true, false, "uzu")?;
            let mut socket = self.connect().await.map_err(transport_error)?;
            wire::write(&mut socket, &wire::request(ctx)?).await.map_err(transport_error)?;
            let mut reader = BufReader::new(socket);
            while let Some(line) = wire::read(&mut reader).await.map_err(transport_error)? {
                let reply: Reply = serde_json::from_slice(&line).map_err(|e| transport_error(e.into()))?;
                let As(event) = reply.map_err(ProviderError::from)?;
                let done = matches!(event, StreamEvent::Done(_));
                yield event;
                if done { return; }
            }
            Err(transport_error(io::Error::new(io::ErrorKind::UnexpectedEof, "worker exited before completing the generation")))?;
        })
    }
}

fn transport_error(error: io::Error) -> ProviderError {
    ProviderError::new(
        format!("Local inference process: {error}"),
        ProviderErrorOptions {
            provider: "uzu".into(),
            ..Default::default()
        },
    )
    .with_source(error)
}

/// The private worker entry point, before any application or room is opened.
pub(crate) async fn run(
    model: &str,
    max_tokens: Option<u32>,
    window: Option<u64>,
    checkpoint_dir: Option<std::path::PathBuf>,
) -> crate::Result<()> {
    let control = channel::nonblocking(StdStream::from(
        std::io::stdin().as_fd().try_clone_to_owned()?,
    ))?;
    let config = super::config(model, max_tokens, window, checkpoint_dir.as_deref())?;
    let provider = Arc::new(Uzu::new(config)?);
    while let Some(socket) = channel::accept(&control).await? {
        let provider = provider.clone();
        tokio::spawn(async move {
            let _ = serve(&*provider, socket).await;
        });
    }
    Ok(())
}

async fn serve(provider: &impl AiProvider, mut socket: UnixStream) -> io::Result<()> {
    socket.write_u8(channel::READY).await?;
    let (reader, mut writer) = socket.into_split();
    let mut reader = BufReader::new(reader);
    let Some(line) = wire::read(&mut reader).await? else {
        return Ok(());
    };
    let As(request): As<AiContext> = serde_json::from_slice(&line)?;
    let mut events = provider.generate_structured_stream(&request);
    tokio::select! {
        biased;
        // The client keeps its write half open until the generation is dropped.
        _ = reader.read_u8() => Ok(()),
        result = async {
            while let Some(item) = next(&mut events).await {
                let end = matches!(item, Ok(StreamEvent::Done(_)) | Err(_));
                wire::write(&mut writer, &item.map(As).map_err(wire::Failure::from)).await?;
                if end { break; }
            }
            Ok(())
        } => result,
    }
}

#[cfg(test)]
mod tests;
