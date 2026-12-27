# Changelog

## [0.14.0]

### Installers and desktop

- On macOS, install RoomKit Code by dragging it to the Applications folder. `roomkit-code-macOS.dmg` holds one signed and notarized application for Intel and Apple Silicon.
- On Windows, `roomkit-code-Windows-Setup.exe` installs RoomKit Code for your account, with a Start menu shortcut and the `roomkit-code` command.
- Opened from its icon, RoomKit Code asks for a project: pick one of the last folders you opened or choose another. `--choose-project` does the same from a terminal.
- `/update` in the macOS application names the new version and where to download it. Installations made with `install.sh`, `install.ps1` or the Windows installer update themselves as before.

### ACP editors

- Set up RoomKit Code from your editor. When no provider is connected, the account is signed out or its key is missing, a new thread asks you to sign in instead of failing. Editors that support ACP terminal sign-in, such as Zed, open the setup screens in a terminal, which closes once an agent is ready. With other editors, run `roomkit-code --setup`. See [ACP editors](USER_GUIDE.md#acp-editors).

### Hooks

- `TurnEnd` hooks run after the tool hooks of their turn. On a busy machine, a `TurnEnd` hook could start before the turn's last `PostToolUse` hook.

### Windows

- The terminal and the desktop window run on Windows 10 and 11 (x86-64), as an experiment. Install them with the new installer or `install.ps1`, without administrator rights; `/update` and `/update rollback` work as on Linux and macOS. Commands and hooks run in the `sh` of Git for Windows. ChatGPT and Google sign-ins are kept in Windows Credential Manager. Uzu is not available there. See [Windows (experimental)](USER_GUIDE.md#windows-experimental).

### Upgrading from 0.13.1

No data migration is required. Save unsent drafts before restarting. Rolling back restores the previous binary and leaves conversations in place. On Windows, 0.14.0 is the first release: there is no earlier version to roll back to.

The desktop window still needs a Vulkan driver on Linux. The terminal works without a display.

Binaries support Linux x86-64 and ARM64 (glibc 2.35+), macOS Intel and Apple Silicon (macOS 12+) and, as an experiment, Windows x86-64 (Windows 10 version 1803+). Embedded Uzu requires macOS 27+ on Apple Silicon or a Vulkan 1.3 driver on Linux, where Uzu support is experimental. The macOS application is notarized; the binaries that `install.sh` downloads are signed ad hoc. Windows files have no Authenticode signature: SmartScreen asks before it opens the installer.

## [0.13.1]

### Local models

- Run Muse Glimmer 1.5 on your machine. Find `Muse-Glimmer-1.5` with **Search Hugging Face** in the model picker, and turn on **Image input** in the agent profile to send it pictures. Code chooses the matching image projector and llama.cpp build. We tested it on Apple Silicon. Linux builds are available but have not been tested with this model. Intel Macs need your own `llama-server`.
- Other GGUF models now run on llama.cpp 1.2.0, which loads newer architectures such as Qwen4-35B-A3B. Upstream no longer publishes builds for Intel Macs, so they keep the previous one.
- The default llama.cpp output budget is 4,096 tokens, up from 1,024. Reasoning counts against this budget and could use all of it before the answer. An agent with its own **Output budget** keeps it.

### Models and tools

- Claude Opus 5.6 and Sonnet 5.6 can write answers of up to 64,000 tokens when they need the room. They stopped at 32,000.
- When Gemini reports an error partway through a response, Code shows it. The answer used to end empty.
- The reminder sent after three identical groups of tool calls reaches the agent again. In 0.12.0 it was dropped for tools that return structured data, which most tools do.
- On desktops connected through Cua Driver, agents can scroll, double-click, right-click and bring a window to the front.
- MCP output schemas can use JavaScript patterns such as `[^]`. A valid schema containing one could be rejected.
- Error messages also hide a key that a server sends back in escaped form.

### Voice

- Choose **GPT-Live 1.2** or one of ten more GPT-Live voices in **Voice settings**. Existing voice agents keep their model and voice. The exit report has no cost estimate for GPT-Live 1.2.

### Desktop

- Long conversations take less work to draw. In a conversation of 150 replies, a frame takes about a quarter less time while a reply streams and a fifth less while you scroll.

### Upgrading from 0.12.0

No data migration is required. Save unsent drafts before restarting. The first time you use a managed GGUF model, Code downloads the new llama.cpp build. Rolling back restores the previous binary and leaves conversations in place. After a rollback, voice agents that use GPT-Live 1.2 or a new voice need another choice in **Voice settings**.

The desktop window still needs a Vulkan driver on Linux. The terminal works without a display.

Binaries support Linux x86-64 and ARM64 (glibc 2.35+) and macOS Intel and Apple Silicon (macOS 12+). Embedded Uzu requires macOS 27+ on Apple Silicon or a Vulkan 1.3 driver on Linux, where Uzu support is experimental. macOS binaries are signed ad hoc and have not been notarized.

## [0.13.0]

The source was tagged, but the release build failed on Intel Macs. The fix and the features introduced by this tag are included in 0.13.1. [Tagged source](https://github.com/roomkit-live/roomkit-code/tree/v0.13.0)

## [0.12.0]

### Tool execution and diagnostics

- Independent file reads and simple shell inspections can run together when the model requests them in the same response. File changes, other shell commands and mode switches keep their order. Approvals still apply to each call.
- The **Tools** sidebar shows how many calls are running together and how long the last group took. Open `/diagnostics` to see time spent generating responses, running tools and waiting for processes.
- An agent can use `process_status` to wait for a background job. Send a new message to wake the agent while the job keeps running. Interactive `process_read` calls wait up to five seconds.
- Agents can keep checking a process while its output changes. Three consecutive groups of identical calls and results trigger a reminder. After eight unchanged groups the agent must finish the turn. Repeated changes to files and other state still have a separate safeguard.
- Uzu agents get examples of grouping file reads during reviews. The built-in guide can answer queries while a model is still streaming its response.
- File changes mark earlier reads as stale while keeping scoped `AGENTS.md` instructions in view. Desktop actions share a queue for each machine, and successful input invalidates earlier window observations.

### Desktop

- Scroll up to load older messages without losing your place. A stack of tool calls counts as one entry, so long reviews keep the original request visible.
- Rune now uses Metal on macOS and Vulkan on Linux. Live window resizing, streamed Markdown lists and input with an IME work more smoothly.
- Closing **Commands** from settings preserves your draft. Leaving settings on Linux returns you to the conversation.

### Integrations

- MCP supports cancellation over stdio and HTTP, checks declared output schemas and keeps long text available for paging.
- Voice settings include Gemini Live 1 and Gemini Live Duplex 1. Duplex uses native captions and warns when typed chat cannot reach the active call.
- Pooled workers can open PNG references explicitly staged for a delegated task.

### Upgrading from 0.11.0

**Linux desktop users need a Vulkan driver.** The terminal still works without a display. Save unsent drafts before restarting. No data migration is required. Rolling back restores the previous binary and leaves conversations in place.

Binaries support Linux x86-64 and ARM64 (glibc 2.35+) and macOS Intel and Apple Silicon (macOS 12+). Embedded Uzu requires macOS 27+ on Apple Silicon or a Vulkan 1.3 driver on Linux, where Uzu support is experimental. macOS binaries are signed ad hoc and have not been notarized.

## [0.11.0]

- Open conversations in tabs above the chat on desktop. Switch when idle, drag tabs to reorder them and use **+** to start a conversation. Each tab keeps its draft and reading position while the window is open. Closing a tab keeps the conversation in history.
- Desktop opens on **Menu**. Select **Files** to browse the project. File tabs adapt to the available width, and long Markdown replies and tables take less work to render.
- Permission requests separate the agent’s reason from the action’s effects and show when the request expires. **Allow once** covers one request. Changes it makes can last.
- Agent questions show whether you can pick one or several options. You can also type your own answer or add details to a choice.
- The mode selector explains **Ask**, **Plan** and **Yolo** and marks the current mode. The reply area shows the current step, elapsed time and **Interrupt**.
- The context gauge now accounts for how the engine shortens long MCP instructions. It measures the stored-result tool when a request first declares it.

Upgrading from 0.10.0 requires no data migration. Save any unsent drafts before restarting or rolling back. The updater restores the previous binary and leaves your conversation data in place.

Desktop and terminal builds target Linux x86-64 and ARM64 (glibc 2.35+) and macOS Intel and Apple Silicon (macOS 12+). Embedded Uzu needs macOS 27+ on Apple Silicon or a Vulkan 1.3 driver on Linux. Linux support for Uzu is experimental. macOS binaries are signed ad hoc and have not been notarized.

## [0.10.0]

- The desktop Files explorer opens text, code and images in read-only tabs. Open project files from the conversation sidebar or [`/files`](https://github.com/roomkit-live/roomkit-code/blob/v0.10.0/USER_GUIDE.md#changed-files). Tabs flag changes observed by Code until you reload the file. In the icons-only sidebar, **New conversation** sits directly below the logo, above **Files**.
- Local edit, write and patch approvals include a diff when space permits. Code checks the file revision again before applying an edit or replacement. If another program creates a file while you review a proposed creation, Code leaves that file untouched.
- Enable `move`, `copy`, `make_directory` and `trash` in **/agents**. Existing selections stay unchanged. Disable these tools before opening a modified profile with an older version.
- Tool discovery takes the provider's declared tool limit into account, including when compact tools are off.

Desktop and terminal builds target Linux x86-64 and ARM64 (glibc 2.35+) and macOS Intel and Apple Silicon (macOS 12+). Embedded Uzu needs macOS 27+ on Apple Silicon or a Vulkan 1.3 driver on Linux. Linux support for Uzu is experimental. macOS binaries are signed ad hoc and have not been notarized.

## [0.9.0]

- Embedded Uzu is updated to 0.7.12. Mirai models now live in `~/.cache/mirai/models`, in a folder named after each repository. **The first time Uzu starts, it deletes models stored by 0.8.1 and earlier in `~/.cache/mirai/models/mirai`.** Install them again in **/models → Browse Mirai**. Qwen4-35B-A3B-M is downloaded at its new revision. A conversation cache saved by 0.8.1 can be read again from the start on its next turn. On Linux, Uzu 0.7.12 adds experimental Vulkan support for mixture-of-experts models such as Qwen4-35B-A3B-M. [Local Uzu chat](USER_GUIDE.md#local-uzu-chat)
- Rolling back to 0.8.1 after using Uzu requires installing its Mirai models again, because 0.8.1 cannot read the new model folders. Updating again then deletes the models 0.8.1 installed.
- Add an MCP server by pasting the JSON configuration from its setup guide. RoomKit fills in the name, command and variables, and asks only for the values the guide leaves as examples. Advanced settings show one field per environment variable or HTTP header. Values are saved privately for the project, with secrets masked, or read from `${HOST_VARIABLE}`. RoomKit Code 0.8.1 and earlier cannot read `mcp.json` once it holds a saved value.
- Stdio servers configured in `/mcp` now connect when their SDK stops on requests from later MCP revisions, as the Python SDK 1.3 does. RoomKit starts them again with the earlier handshake and remembers it for the next start.
- An MCP tool call is no longer stopped after 30 seconds. It has the same limit as other tool calls: 130 seconds, or an hour in an [unattended run](USER_GUIDE.md#unattended-runs). When a server of MCP 2026-07-28 answers a tool call with a task, RoomKit follows the task to its result, where the call failed with `Unexpected response type`. If the call ends first, the server is asked to cancel the task.
- On Anthropic's API, recent Claude models such as Claude Opus 5.5 and Fable 5.2 no longer stop a turn with HTTP 400 when the instructions, tools or earlier messages changed after Claude reasoned. RoomKit asks the API to drop that reasoning, and the turn goes on.
- When a tool found with `find_tools` fails or is denied, Claude still sees its description and can call it again correctly. It used to guess the arguments without it. A failure with no message now tells Claude that the call failed.
- In a conversation where Claude found tools with `find_tools`, later turns no longer start with a search of their own, which Claude could mention in its answer. This also holds after a restart.
- When a local Uzu model does not fit in the GPU memory, the error says so and suggests lowering the agent's context capacity, closing other applications that use the GPU, or choosing a smaller model. It read "Engine execution failed" before. On a 12 GB card, Qwen3.5-9B-M with its speculator needs about 11 GB while it loads at a 262,144-token capacity, and about 9 GB at 131,072.
- In the desktop app, images in a conversation appear as thumbnails that keep their proportions. Open one to view it larger and save the full PNG.
- In the desktop app, deleting the open conversation from the conversation history keeps the history on screen. It used to switch to a new, empty conversation.
- In the desktop app on macOS, clicking to move the cursor completes an accent typed with a dead key, or any other text being composed.
- In the desktop settings, a long label such as `SPOTIFY_CLIENT_SECRET` no longer runs into its value: the label column widens, or the section stacks its labels above their values.
- On macOS, starting a voice call no longer changes the sample rate of the microphone for the whole system. It could silence the microphone of another application already listening.
- During a voice call, echo cancellation stays in step when the computer briefly falls behind the audio devices. The assistant could hear its own voice for about a second.

Desktop and terminal binaries support Linux x86-64 and ARM64 (glibc 2.35+) and macOS Intel and Apple Silicon (macOS 12+). Embedded Uzu requires macOS 27+ on Apple Silicon, or a Vulkan 1.3 driver on Linux, where it is experimental. Before rolling back to 0.8.1, read the Uzu and MCP items above: 0.8.1 cannot read the new Mirai model folders, nor an `mcp.json` that holds a saved value.

## [0.8.1]

- Claude can continue after a failed tool call that returns an image or references a deferred tool. These results previously caused Anthropic to reject the next request with HTTP 400.
- Linux binaries now include Uzu’s experimental Vulkan backend. To run a local Uzu model, use a GPU and driver that support Vulkan 1.3. Linux source builds enable Vulkan by default and require Rust 1.98 or later, libclang and the Slang shader compiler. The Makefile installs the pinned Slang version.
- Gemini Live can show words in the composer while you speak. Enable **Live microphone captions** in **Voice settings** before starting a call. This opt-in feature uses a separately billed Gemini Transcribe session. Each completed utterance appears once in the conversation.
- Spoken messages stay visible until saved and can be recorded even when the selected coding model is unavailable.
- Fixed startup with a saved executor pool that uses a Redis password on a loopback address such as `127.0.0.1`. Remote Redis connections with credentials require TLS.
- Updated `serde_json` to 1.0.157 for RUSTSEC-2026-0649 and RUSTSEC-2026-0650.

Desktop and terminal binaries support Linux x86-64 and ARM64 (glibc 2.35+) and macOS Intel and Apple Silicon (macOS 12+). Embedded Uzu on Apple Silicon requires macOS 27+. If you enable live captions and plan to roll back to 0.8.0, turn the option off on each affected Gemini voice profile before rolling back so that 0.8.0 can read those profiles.

## [0.8.0]

### Installation and rollback

- **Before upgrading from 0.7.1**, close RoomKit Code and make a private backup of the state directory and any TOML file passed with `--config`. On macOS the default is `~/Library/Application Support/roomkit-code`. On Linux it is `$XDG_DATA_HOME/roomkit-code` or `~/.local/share/roomkit-code`. Back up the actual directory if you use `--state-dir`.
- On first launch, global and project agent files (`agents.json` and `projects/<hash>/agents.json`) migrate to schema 7. Full tool profiles gain `run_tests`. **Rolling the binary back does not roll back these files.** To return to 0.7.1, close all instances, preserve any newer state you want to keep, roll back the binary and restore the backed-up agent files and configuration before opening it. Restoring the entire old state also reverts subsequent conversations.
- On Apple Silicon, embedded Uzu now requires **macOS 27 or later** (0.7.1 supported 26.4). Other providers remain available on earlier supported versions of macOS. Linux source builds can opt into the experimental Vulkan backend.

The release includes desktop and terminal interfaces for Linux x86-64 and ARM64
(glibc 2.35+) and macOS Intel and Apple Silicon (macOS 12+). The macOS
executables are ad-hoc signed.

### Getting started and desktop settings

- Saved MCP connections reopen with the project and an explicit disconnect is remembered. First connection selects the tools the server advertises for the account. The MCP settings show the granted OAuth scopes so you can see which permissions to request if a tool is missing.
- The desktop MCP and skill catalogues have individual switches. Changing tool access or reloading skills keeps the current list open.
- MCP servers have editable display names and stable tool IDs. Paste a local launch command, or open Advanced settings to edit individual arguments and environment references.
- Remote MCP connections support browser-based OAuth 2.0 with PKCE, private project credentials and token renewal, alongside Bearer, Basic, API-key and public endpoints. Both desktop and terminal forms show the fields for the chosen method.
- The welcome screen walks through connecting a provider, choosing a model and sending a first message. In the terminal, press Enter or type `/setup`. Completing a local download can open the first agent’s setup with that model selected.
- Open **Settings** in the sidebar for agents, models, providers, voice, MCP servers, skills, executors and diagnostics. Choose **Fit to window**, **Icons only** or **Expand on hover** under **Sidebar layout**. Conversation history groups entries by date. Click the version in Details to open the updater.
- Providers are grouped into hosted and local connections, with hardware information for local inference. The model library groups Hub GGUFs and Mirai checkpoints by source and shows their downloads. The agent editor offers model selection and direct editing, activation and deletion. Both directories use display names and generate internal IDs automatically.
- Diagnostics groups conversation incidents, earlier runs and technical records. Local checks cover the workspace, history database, diagnostic directory and provider configuration. Conversation errors can be dismissed.

### Project files and scratchpads

- Use `/access` or **Details → File access** to grant native file tools read-only or read/write access to a folder for one conversation or the project. You can return a conversation to project-only access at any time. Shell commands, processes and MCP servers have their own permissions.
- Enable a private scratchpad under `/tmp/roomkit-code` for a conversation’s working files. It can be reopened across sessions until the system clears temporary files. Deleting the conversation also deletes its scratchpad.

### Conversations, agents and voice

- Embedded **Uzu 0.7.10** supports Qwen4, vision on compatible Mirai checkpoints and persistent conversation caches. The inference runtime and compaction use the selected model’s context capacity, including Qwen4’s 1,048,576-token window. Speech recorded during a coding turn is replayed after its answer, so the next turn can reuse the cached conversation. The agent form shows the default output budget. [Local Uzu chat](https://github.com/roomkit-live/roomkit-code/blob/v0.8.0/USER_GUIDE.md#local-uzu-chat)
- Agent profiles can describe their specialty and when to delegate. An open conversation receives changes to skills and MCP tools on the next turn while preserving the earlier prompt prefix for Uzu. The transcript explains token and tool-round limits and shows the command and arguments for test runs.
- Desktop replies render Markdown while streaming. Code blocks and commands have a copy button. Consecutive speech from one speaker is grouped, and dictation and replies use the same text size. The terminal groups voice fragments, formats nonverbal cues and filters accidental interruptions. The exit report separates voice duration and estimated costs from coding usage.
- Uzu can call selected MCP tools by their exact names even when their schemas are loaded on demand. Ask mode still requests approval.
- Open a delegated task to see its conversation, progress and executor placement, then return directly to its parent. The native desktop includes a revised macOS Dock icon and a fix for closing a Wayland window during a session.
- The process monitor shows running commands by conversation and agent. Open **Finished** to revisit a result or copy stdout or stderr from the desktop inspector.

### Executors

- `make docker-executor` runs the signed worker as a non-root user with a read-only filesystem in a distroless container. It receives a private checkout of committed history. The tools overlay adds Git and Rust for `cargo_test`. [Docker executor setup](https://github.com/roomkit-live/roomkit-code/blob/v0.8.0/USER_GUIDE.md#docker-sandbox-for-an-executor)

## [0.7.1]

### Conversations and editors

- **Talk and type in the same conversation.** Press **Ctrl+G** in the terminal or desktop to start or end a call. In `/voice settings`, choose GPT-Live or Gemini Live, an API-key connection, a voice and your audio devices. Ask the voice agent to hand a coding task to the current room’s agent. You can hang up while the work continues and review its tool approvals in the conversation. [Voice setup](https://github.com/roomkit-live/roomkit-code/blob/v0.7.1/USER_GUIDE.md#voice-conversations)
- **Use RoomKit Code from your editor.** ACP v1 editors such as Zed can launch `roomkit-code --acp`, supply stdio MCP servers, approve tool calls and cancel a turn. Reopening a saved thread restores its messages and tool calls. [Editor setup](https://github.com/roomkit-live/roomkit-code/blob/v0.7.1/USER_GUIDE.md#acp-editors)

### Models and agents

- Local Uzu conversations on Apple Silicon now wait for the inference worker to accept the connection before sending a prompt. This fixes an intermittent failure where a reply ended before its first token, including when another conversation was cancelled.
- Open `/models` to search Hugging Face for GGUFs as you type, browse Mirai checkpoints and download models in the background. Apple Silicon Macs running macOS 26.4 or later can run Mirai models locally with the bundled Uzu provider. Choose a checkpoint marked **Tool calling** for coding tasks. [Local model library](https://github.com/roomkit-live/roomkit-code/blob/v0.7.1/USER_GUIDE.md#local-model-library)
- llama.cpp agents remember sampling and reasoning settings for each GGUF. Enable **Image input** on a vision model to send pasted images or window screenshots. For Hub models, the matching vision projector downloads with the first image. Each connection can use its own `llama-server` executable.
- In the desktop **Agents** editor, search for tools by name and enable them individually. In `/providers`, choose **Add OpenAI API** to connect directly with an API key.

### Desktop control and remote work

- Enable **Computer use** in `/agents` and choose a desktop in `/machines`. An agent can inspect a window, click or type with `computer_act`, bring the window to the foreground and read the result. Vision agents can request a screenshot with a coordinate grid. Ask mode shows the machine, window and action for approval. Plan mode allows approved observations and blocks input. Run `roomkit-code --check-computer "NAME"` to test a saved connection. [Local desktops and Cua Spaces](https://github.com/roomkit-live/roomkit-code/blob/v0.7.1/USER_GUIDE.md#desktop-control-with-cua-driver)
- Start a Linux executor with `make docker-executor` to run delegated work in a separate checkout using Docker Compose.

### Installation and rollback

- The same executable opens the terminal or the native desktop. Linux supports x86-64 and ARM64 with glibc 2.35 or later and the ALSA runtime, with desktop support for X11 and Wayland. macOS supports Intel and Apple Silicon from macOS 12.
- Install `minisign` before using `install.sh`. The installer now verifies the signed checksum by default. Project hook approvals also track changes to the scripts they launch, and private state-file reads reject symlinks.
- **Before upgrading from 0.6.0**, privately back up `connections.json`, `agents.json` and each `projects/<project-hash>/agents.json` in your RoomKit Code state directory, plus any TOML launch configuration you edit. These files can contain credentials. `--rollback` restores only the executable. If you save an OpenAI API or Uzu connection, a custom llama-server path, per-model generation settings, the off reasoning effort or desktop tools, close Code and restore the affected 0.6.0 files before reopening it. [Installation and updates](https://github.com/roomkit-live/roomkit-code/blob/v0.7.1/USER_GUIDE.md#binary-installation-and-updates)

## [0.7.0]

The source was tagged, but the Apple Silicon Uzu test failed during the release build. The fix and the features introduced by this tag are included in 0.7.1. [Tagged source](https://github.com/roomkit-live/roomkit-code/tree/v0.7.0)

## [0.6.0]

### Terminal and native desktop

- Run `roomkit-code` for the terminal or `roomkit-code --gui` for the new native desktop. Close a conversation in either interface and reopen it in the other with the same history, agent and provider.
- Search, resume or delete conversations from desktop history. The transcript groups tool calls with their output and folds finished reasoning. Session details show the model, reasoning effort and context usage.
- Use the desktop composer to complete slash commands, recall earlier inputs and select models. Type `@` to address a session, executor or task. **Ctrl+Enter** sends a follow-up immediately. A delegated approval opens the conversation that requested it.

### Providers and tools

- Add Google Gemini or OpenRouter in `/providers` and discover models with an API key. Builds configured for Google sign-in also let you select a Google Cloud quota project and use renewable Gemini credentials.
- Use `--compact-tools` to load specialized tool definitions on demand. The memory tool can find an earlier workspace discussion and cite the messages around a decision.
- MCP connections support the 2026-07-28 discovery handshake and fall back to initialization for older servers. In a skill’s `allowed_tools` or `requires`, quote any tool name containing a colon followed by a space.
- llama.cpp verifies cached GGUF files against their expected SHA-256 before marking them installed. Project command hooks also run for delegated turns, task results and background-process completions.

### Sessions and installation

- `/resume` sorts by the latest message. Pending session mail survives a Redis outage, and after a coordinator restart, follow-ups return to the worker that received the task. Background processes and tool outputs from one conversation can no longer exhaust other conversations’ slots once the work is finished.
- Upgrade a managed terminal installation with `roomkit-code --self-update`. For a desktop built from the 0.5.0 checkout, run the release installer once or rebuild with `make gui install`. `--rollback` restores the previous managed executable and keeps the current application data.
- The combined binary runs on Linux x86-64 and ARM64 with glibc 2.35 or later, and on Intel and Apple Silicon Macs with macOS 12 or later. [December 2, 2026 release](https://github.com/roomkit-live/roomkit-code/releases/tag/v0.6.0)

## [0.5.0]

### Conversations and local models

- Interactive sessions get a title from the active model. Use `/rename` to give a conversation a permanent name. Agents can keep project memory across sessions and linked Git worktrees in local Markdown or a compatible MCP server.
- Run GGUF models with managed llama.cpp. Search Hugging Face in the model picker, download a quantization in the background, or select a cached model offline. Use `/downloads` to follow, cancel or remove a download.
- Set a llama.cpp context window in `/model` and a reasoning level or token budget in `/effort`. The conversation and `/diagnostics` explain when a generation stops at its output or context limit.

### Session messaging and remote executors (beta)

- Type `@` or open `/message` to contact another open project session. Named sessions on different machines can exchange messages through a trusted Redis connection with `--session-group GROUP`. Each session keeps its own workspace, tools and history.
- Use `/executors` to configure a worker pool, inspect machines and opt a workspace into scheduling. Agents can delegate to a Linux or macOS worker by profile or machine requirements. Workers can run Rust tests against a pinned commit in a disposable checkout. Two tasks can consult each other when the parent enables it.
- To authenticate messages and delivery receipts, set the same `ROOMKIT_SESSION_GROUP_KEY` of at least 32 bytes on every group member. Without a key, anyone with write access to the group’s Redis can participate.

### Installation and rollback

- **Before upgrading from 0.4.0**, close the application and back up its state directory, including any directory selected with `--state-dir`. First launch upgrades agent profiles from schema 4 or 5 to schema 6. To go back, restore the 0.4.0 binary **and** the pre-upgrade state.
- Review enabled hooks that launch project scripts once in `/hooks`. Changes to those scripts require another review. If your Redis URL contains credentials, start new executor sessions and use new session addresses. The address calculation now excludes the credentials.
- When initial setup uses `ROOMKIT_API_KEY` or `ANTHROPIC_API_KEY`, the first connection remembers the variable’s name. Keep it set on subsequent launches. Previously stored keys still work. Hooks receive a filtered environment. Use `--inherit-env` to pass a variable a hook needs.
- Beginning with 0.5.0, the updater requires a checksum signed with the project’s minisign key. The 0.5.0 installer verifies the signature when `minisign` is installed. Earlier public binaries have unsigned checksums.
- Binaries support Linux x86-64 and ARM64 with glibc 2.35 or later, and macOS 12 or later on Intel and Apple Silicon. The macOS binaries use ad-hoc signing. [November 27, 2026 release](https://github.com/roomkit-live/roomkit-code/releases/tag/v0.5.0)

## [0.4.0]

### Provider connections

- Model servers behind a private certificate authority can use `SSL_CERT_FILE` or `SSL_CERT_DIR`. With neither set, Code uses the system trust store. An unsupported SOCKS proxy in `ALL_PROXY` is reported when the connection is set up.
- RoomKit Rust 0.3.0 moves its OpenAI and Anthropic integrations into `roomkit-providers`. Existing sign-in, provider settings and conversations carry over. While an agent works, a follow-up reaches its next step, including during delegated work and background-job notifications.
- Updated the URL parser to fix a stack overflow when reading deeply nested `blob:` addresses (RUSTSEC-2026-0592).

### Compatibility

- Conversations and settings remain readable by 0.1.3 through 0.3.1 after restoring an earlier executable. Binaries support Linux x86-64 and ARM64 with glibc 2.35 or later, and macOS 12 or later on Intel and Apple Silicon with ad-hoc signing. [November 23, 2026 release](https://github.com/roomkit-live/roomkit-code/releases/tag/v0.4.0)

## [0.3.1]

- **ChatGPT sign-in from another computer.** After consenting in the browser, copy the full return address, including `http`, even if the browser shows a connection error at `127.0.0.1`. Paste it into RoomKit Code and press **Enter** or **Ctrl+S**. If you paste an address from another attempt, the next paste replaces it.
- This patch keeps the 0.3.0 platform requirements and data formats. Conversations and settings remain readable by 0.1.3 through 0.3.0. [November 21, 2026 release](https://github.com/roomkit-live/roomkit-code/releases/tag/v0.3.1)

## [0.3.0]

### Terminal conversations

- Open web links from question cards, approvals, tool details, reasoning and the sidebar. A question waiting in another conversation now leaves a notice in the task room you are viewing. Long answers wrap in the card, and oversized pastes report the 4 KiB limit.
- Compaction summarizes long conversations in chronological order, carrying the previous summary into the next part. Earlier constraints survive a switch to a model with a smaller context window. Truncated summaries are marked.
- `/files` and the sidebar detect shell edits even when a command preserves the file’s size and modification time. Approval decisions from tasks and other channels are saved immediately, and each conversation shows its own agent’s costs.

### Shell and tool output

- An interactive shell command that exceeds the two-minute foreground limit continues in the background. The receipt shows its lifetime and how to read the output. A finished process frees a slot for another job when the agent reaches its eight-process limit.
- `grep`, `glob` and `patch` return bounded results and identify the limit reached. Outline and plan results take less space in the model’s context, while tool details remain available in the terminal.

### Compatibility

- No data migration is required. Conversations and settings remain readable by 0.1.3 through 0.2.1. Binaries support Linux x86-64 and ARM64 with glibc 2.35 or later, and macOS 12 or later on Intel and Apple Silicon with ad-hoc signing. [November 21, 2026 release](https://github.com/roomkit-live/roomkit-code/releases/tag/v0.3.0)

## [0.2.1]

- **Copy from the terminal on macOS.** Mouse selections now reach the Mac clipboard in Terminal and iTerm2, including when the terminal disables OSC 52 clipboard access. Over SSH, the local terminal still handles copying.
- This patch keeps the 0.2.0 platform requirements and data formats. Conversations and settings remain readable by 0.2.0 and 0.1.3. [November 19, 2026 release](https://github.com/roomkit-live/roomkit-code/releases/tag/v0.2.1)

## [0.2.0]

### Conversations and models

- Selecting a model in `/model` applies the context capacity its server reports. Long conversations also compact by message count, so early turns are summarized even when short messages stay under the token threshold. Resuming a conversation restores its latest summary and project instructions.
- Long pastes appear as a single block in the composer and send their full text. Wrapped web addresses open from code blocks and provider errors. Failed provider requests show the provider’s explanation and any recovery link.
- Kimi K2.7 Code can use tools through OpenCode Go. Skills can declare `allowed_tools` and `requires` to control which tools become available on activation.

### Background work

- In the terminal, long-running shell commands can move to the background automatically at the foreground timeout. An agent can also start one with `run_in_background` and read it in `/processes`. The agent receives a completion notice. Unattended launches stop foreground commands at their timeout.
- Herdr shows a delegated task as working until the agent reports its result and displays a count of background processes while idle. On macOS, closing a hook also cleans up descendants created during shutdown.

### Compatibility

- This release uses RoomKit Rust 0.2.0. It keeps the 0.1.3 conversation and settings formats, so restoring the 0.1.3 executable preserves access to both. Binaries support Linux x86-64 and ARM64 with glibc 2.35 or later, and macOS 12 or later on Intel and Apple Silicon with ad-hoc signing. [November 18, 2026 release](https://github.com/roomkit-live/roomkit-code/releases/tag/v0.2.0)

## [0.1.3]

### First public binary release

- Explore, plan, edit and test a local project from the terminal. Choose Ask, Plan or Yolo permissions, configure an Anthropic, OpenAI-compatible, ChatGPT or OpenCode Go connection, and resume conversations with their history.
- Agents can inspect and change files, run shell commands, delegate tasks, and use project MCP servers, skills and reviewed hooks. The application guide is available from inside a conversation.
- Shell change detection handles coarse timestamps and extracted archives. Compaction finishes writing before shutdown so a session can reopen immediately.

### Installation

- Install a checksummed binary without Rust on Linux x86-64 or ARM64 with glibc 2.35 or later, or macOS 12 or later on Intel or Apple Silicon. The Mac binaries use ad-hoc signatures and ship without Apple notarization. Managed installations can review updates and roll back to the previous executable. [November 12, 2026 release](https://github.com/roomkit-live/roomkit-code/releases/tag/v0.1.3)

## [0.1.2]

Unpublished tag. Native macOS validation found a terminal test that stopped reading output while waiting for shutdown. The fix shipped in 0.1.3.

## [0.1.1]

Unpublished tag. Native validation found a macOS test compilation failure and missed shell file changes on Linux. Both fixes shipped in 0.1.3.

## [0.1.0]

Unpublished tag for the initial managed installer, update and binary rollback work. The first public binaries shipped in 0.1.3. [Tagged source](https://github.com/roomkit-live/roomkit-code/tree/v0.1.0)

## Development history

Before the first binary release, the terminal gained the workflows below. The original engineering notes record the individual fixes and dependency revisions. [Archived development history](https://github.com/roomkit-live/roomkit-code/blob/v0.6.0/CHANGELOG.md#development-history)

- **Conversations.** Create and resume project sessions, keep an agent, model and effort per conversation, steer a running turn, or run a single prompt from the command line with `--prompt` and machine-readable `--json` events.
- **Coding and permissions.** Inspect files and Rust or Python symbols, preview patches, run supervised shell commands and follow delegated tasks. Ask, Plan and Yolo control which calls need approval. Plans, decisions and file changes stay with the conversation.
- **Agents and integrations.** Configure project or global agents, connect MCP servers over stdio or HTTP, enable local skills, review command hooks and inspect scoped project instructions. Vision-enabled agents can receive pasted images.
- **Terminal and diagnostics.** The session sidebar shows context usage, tasks and processes. Tool calls expand to show output. Rotating diagnostics, exit reports and optional Herdr status make it possible to inspect a run after it ends.
