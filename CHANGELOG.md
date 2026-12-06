# Changelog

## Unreleased

- The welcome screen guides new users from connecting a provider to choosing a model and sending their first message. In the terminal, press Enter or type `/setup` to continue.

- Update local Uzu to 0.7.10 and add the experimental Linux Vulkan build option for both editions.

- Uzu agents automatically accept image attachments and tool screenshots when their selected Mirai checkpoint supports vision.
- The Uzu runtime uses the agent’s configured context capacity in both the desktop and terminal editions, including Qwen4’s full 1,048,576-token window.

- When an agent’s tools change, its next turn in an open conversation receives the current tool list and discovery setting alongside the user’s message.

- Desktop Voice settings, MCP servers and Skills have dedicated pages for audio devices, voice profiles, server tools and per-agent skill access.
- Diagnostics separates conversation incidents, earlier runs, application activity and technical records. Run local checks for the workspace, conversation database, diagnostic directory and provider configuration.

- The desktop transcript groups consecutive speech by speaker and call. Dictation and spoken replies use the same text size.
- The desktop model library groups Hugging Face and Mirai browsing and installed models by source, with downloads in the header. Provider connections receive automatic IDs and the desktop editor uses their display names.

- Provider setup actions sit above the desktop directory. Supported services and local runtimes show their brand marks.

- The desktop Providers page lists the connection type, endpoint and authentication method. Open a connection or its models directly. Agents and providers use a continuous row highlight under the pointer.

- The desktop agent directory shows connection names and compact GGUF model names, grouped by global or project scope.

- Desktop agent replies format Markdown as they arrive. Recipient suggestions in the `@` menu can be selected at the right edge.

- Agent profiles have optional **Description** and **When to delegate** fields. The conversation agent can identify a specialist by name and use their profile when handing over work.

- Click the version number at the bottom of the desktop Details panel to open the updater.

- In the desktop app, clicking a delegated task opens its conversation directly. The task list shows the assignment, state, duration and executor placement when available. A fixed button in the task room returns to the parent conversation.

- Desktop code blocks and shell commands have a copy button. Edit, activate or delete agents directly from the desktop catalogue. The agent editor lists models for the selected connection and links to the model library. RoomKit generates an internal UUID for each new agent. The desktop configuration pages group provider fields and keep search and actions above the scrolling list.

- The conversation status explains when a response reaches its token limit, exhausts its tool rounds, or ends after tool use without an answer. The macOS Dock icon has an opaque background and standard padding, and the sidebar logo sits below the window controls with more clearance. The desktop message editor uses the same text size as agent replies. Sent user messages use the compact text style.

- The terminal and desktop embed Uzu 0.7.9 for local Qwen4 chat and coding. Uzu now requires Apple Silicon and macOS 27 or later. Its agent form shows the default output budget when the field is empty. [Local Uzu chat](USER_GUIDE.md#local-uzu-chat)

- The terminal groups consecutive voice fragments from the same speaker and italicizes cues such as *[chuckle]*. A stray single character or a nonverbal cue alone no longer cuts off GPT-Live playback.
- The exit report shows voice usage separately from coding costs, including call duration and an estimated charge for supported OpenAI calls. Older sessions show their recorded fragment counts.
- `make docker-executor` runs the worker from the signed release binary in a distroless sandbox: non-root, read-only, without capabilities or a shell, on a private checkout of your committed history. Add `docker-compose.tools.yml` for Git and Rust to run `cargo_test`. [Docker sandbox](USER_GUIDE.md#docker-sandbox-for-an-executor)
- Closing the native desktop window on a Wayland session no longer crashes RoomKit Code before it ends the call and the session.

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
