# RoomKit Code

RoomKit Code is a Rust coding assistant for the terminal and the desktop.
Use the model you choose to explore a codebase, plan changes, edit files and run tests.
Both interfaces run the same engine and share local conversation history,
provider connections and project settings. You can start a conversation in
one interface and continue it in the other.

[Website](https://www.roomkit.live/code/) · [User guide](USER_GUIDE.md) ·
[Releases](https://github.com/roomkit-live/roomkit-code/releases) ·
[Contributing](CONTRIBUTING.md)

| Terminal | Desktop |
| --- | --- |
| [<img src="assets/screenshot.png" width="450" alt="Terminal showing the test results and completed plan for an invoice rounding change">](assets/screenshot.png) | [<img src="assets/desktop.png" width="450" alt="Desktop showing the invoice rounding conversation, file reads and session details">](assets/desktop.png) |

## What it does

- **Choose your provider:** Gemini, OpenRouter, Anthropic Messages, OpenAI-compatible endpoints,
  ChatGPT and Google sign-in, OpenCode Go or local models with llama.cpp or Uzu. Configure
  connections and agents in the app.
- **Review changes** in Ask mode with a preview of local edits, writes and patches.
  Plan limits the agent to investigation and planning. Yolo runs selected tools
  without approval prompts. These modes do not provide an operating-system sandbox.
- **Switch conversations** in desktop tabs when idle. Each tab keeps its draft
  and reading position while the window is open.
- **Browse project files** in read-only desktop tabs. Open a file from
  [`/files`](USER_GUIDE.md#changed-files) and reload it when Code reports a change.
- **Work through a task:** file and code tools, shell commands, plans, delegated
  tasks, streamed answers and visible tool results.
- Talk to GPT-Live or Gemini Live, connect an ACP editor, or give an agent access to a selected desktop with Cua Driver.
- **Keep your work:** local conversation history, resume, input recall,
  context and token usage, and a sidebar showing changed files.
- **Extend the agent:** project `AGENTS.md`, skills, MCP servers and command hooks.

## Install

One release executable includes both interfaces, since 0.6.0 on Linux and macOS and since 0.14.0 on Windows.
Run `roomkit-code` for the terminal or `roomkit-code --gui` for the desktop.
You can also [build from source](#desktop-window) or download a
[release binary](https://github.com/roomkit-live/roomkit-code/releases).

| Platform | Architectures | Minimum system |
| --- | --- | --- |
| Linux | x86-64, ARM64 | glibc 2.35, libstdc++ and the ALSA runtime (`libasound.so.2`) |
| macOS | Intel, Apple Silicon | macOS 12 |
| Windows, experimental | x86-64 | Windows 10 version 1803, [Git for Windows](https://gitforwindows.org) |

Starting with 0.12.0, the [desktop window](#desktop-window) uses Metal on macOS
and requires a Vulkan driver on Linux. On Windows it uses DirectX 12, or the
processor when the graphics card does not support it. The terminal works without a display.

### macOS

Download [roomkit-code-macOS.dmg](https://github.com/roomkit-live/roomkit-code/releases/latest/download/roomkit-code-macOS.dmg),
open it and drag **RoomKit Code** to the Applications folder. The application
runs on Intel and Apple Silicon, and it is signed and notarized. It asks for a
project folder when it opens. To install the command for your terminal instead,
or as well, follow the Linux steps.

### Windows

Install [Git for Windows](https://gitforwindows.org), then download and run
[roomkit-code-Windows-Setup.exe](https://github.com/roomkit-live/roomkit-code/releases/latest/download/roomkit-code-Windows-Setup.exe).
It installs for your account, without administrator rights, adds RoomKit Code to
the Start menu and `roomkit-code` to your `PATH`. The installer has no
Authenticode signature: when Windows SmartScreen stops it, choose **More info**,
then **Run anyway**. You can [check its signature](USER_GUIDE.md#windows-experimental)
first. See [Windows](USER_GUIDE.md#windows-experimental) for what differs there.

### Linux, or a terminal on macOS

Install `minisign`, then download the latest stable release's installer:

```sh
roomkit_install_dir=$(mktemp -d)
curl --proto '=https' --proto-redir '=https' -fsSL \
  https://github.com/roomkit-live/roomkit-code/releases/latest/download/install.sh \
  -o "$roomkit_install_dir/install.sh"
sh "$roomkit_install_dir/install.sh"
```

The installer verifies the binary's SHA-256 checksum and version, and the
checksum's signature with `minisign`, then installs
in `~/.local/bin`. Rust and sudo are not required. Add that directory to `PATH`
if the installer asks. `ROOMKIT_CODE_BIN_DIR` selects another directory.

### From a Windows terminal

Install Git and `minisign`:

```powershell
winget install --id Git.Git
winget install --id jedisct1.minisign
```

Then open a new terminal and run the installer:

```powershell
curl.exe -fsSL https://github.com/roomkit-live/roomkit-code/releases/latest/download/install.ps1 -o "$env:TEMP\roomkit-install.ps1"
powershell -ExecutionPolicy Bypass -File "$env:TEMP\roomkit-install.ps1" -AddToPath
```

It makes the same checks and installs in `%LOCALAPPDATA%\Programs\roomkit-code`,
like the graphical installer. `-AddToPath` adds that folder to your own `PATH`.

The macOS binaries that `install.sh` downloads have an ad-hoc signature: only the
application is signed with an Apple Developer ID and notarized. Windows files have
no Authenticode signature. The downloads include individual checksums and the
MIT license. See [installation and updates](USER_GUIDE.md#binary-installation-and-updates)
for manual downloads, private releases and installation details.

## Start a session

```sh
# Terminal
roomkit-code /path/to/project

# Desktop
roomkit-code --gui /path/to/project
```

1. Choose **Set up your first agent** on the welcome screen. In the terminal, press **Enter** or type `/setup`.
2. Choose your connection. For local inference, choose **Set up Uzu** (Mirai) or **Set up llama.cpp** (GGUF). For a hosted model, choose an account, API key or **Other API or server**.
3. Choose a model and save your agent. You can keep the suggested name. Try asking “What does this project do?” in the conversation.

ChatGPT and Google sign-in show a browser link and a private field for the return URL.
You can open the link on your laptop when RoomKit Code runs on a remote machine.
For Gemini, choose **Sign in with Google**, connect the account, and enter the ID
of the Google Cloud project whose quota you want to use. Enable the Generative
Language API on that project and give the account the Service Usage Consumer
role (or equivalent permission). The project is saved with the connection.
The next time you open the project form, its saved ID is prefilled. On first use
the form can take its default from `GOOGLE_CLOUD_QUOTA_PROJECT`.

To run a local model, select **Set up llama.cpp** in `/providers`, then search Hugging Face from the model picker. For a new project with a GGUF already on disk:

```sh
roomkit-code /path/to/project --provider llamacpp --model /path/to/model.gguf
```

For a local OpenAI-compatible server, you can also start with:

```sh
ROOMKIT_BASE_URL=http://localhost:8000/v1 ROOMKIT_MODEL=your-model \
  roomkit-code /path/to/project
```

Open **Settings → Models** on desktop or **/models** in the terminal to browse the [local model library](USER_GUIDE.md#local-model-library), download in the background and manage installed models.

For [local chat and coding with Uzu](USER_GUIDE.md#local-uzu-chat), use Apple Silicon with macOS 27 or later, or Linux with a Vulkan 1.3 driver, where Uzu is experimental. The Mirai catalogue marks models that support tool calling. Provider access and charges
are governed by your provider account; RoomKit Code does not include inference.

| Action | Terminal | Desktop |
| --- | --- | --- |
| Resume a conversation | `/resume` | Click its tab or select it under **Conversations** |
| Start a conversation | `/new` | **+** next to the tabs or **New conversation** |
| Change model or reasoning effort | `/model`, `/effort` | **Model** or **Effort** below the editor |
| Recall earlier inputs | Up / Down | Up / Down |
| Add a newline | Alt+Enter | Shift+Enter |
| Inspect tool results | F2 | Click the tool call |
| Interrupt work | Esc | **Interrupt** or Esc in the editor |
| Exit | Ctrl+D | Close the window |

The [user guide](USER_GUIDE.md) covers modes, configuration, images, shell commands,
MCP, skills, hooks and both interfaces.

### Talk to the coding agent

Launch `roomkit-code` in your project, or `roomkit-code --gui` for the desktop window.
The microphone opens when you start a call.

Open `/voice settings` → **Voice agents**. Choose **+ Add voice agent**, pick a
connection from `/providers`, then a realtime model and a speaking voice. Name
the profile and press Ctrl+S to save and select it. Open an existing profile to
edit it or select it for the next call. The previous voice configuration
appears as the initial GPT-Live profile.

Choose **Microphone** and **Speaker or headphones** in the main voice settings
menu. Each can follow the system default. Devices apply across voice agents
and projects on this machine.

To link the active voice agent to an existing connection, open **Provider
connection** in the main voice settings menu and select its name. The choice
applies to the next call. **+ Add API connection** opens the shared provider
form and returns to voice setup after saving.

Gemini Live uses an existing **Google Gemini** connection with a Gemini Developer API key.
Choose **Gemini 4 Live** and a speaking voice such as **Kore**. GPT-Live uses an
**OpenAI API** connection. Both use a stored key or
the credential variable named in that connection. A custom OpenAI-compatible
endpoint must serve the GPT-Live protocol at `<API base>/live/sessions`.
ChatGPT subscription sign-in uses different credentials.

Press **Ctrl+G** in either interface to connect the selected microphone and speaker.
Press it again to hang up and keep your current draft. On desktop, the waveform
button starts a call from the welcome field or the far right of the toolbar below
a reply. Its chevron opens voice settings, and **End voice** hangs up.
You can also type `/voice` to connect.
Local WebRTC echo cancellation is active by default. It uses speaker playback
to reduce echo in the microphone signal, so you can interrupt a spoken reply
on speakers or a headset.
Microphone audio and recent conversation text go to the selected voice provider. Each finished
utterance appears once in the conversation. The voice agent handles small talk and
delegates project requests to the selected coding agent, using
the conversation's usual tools and approvals. Your provisional words appear in
italics inside the composer, alongside any text you type. Gemini 4 Live may first
return words after you pause. To see them while speaking, enable **Live microphone
captions** in **Voice settings** before starting the call. This sends microphone
audio to a separately billed Gemini Transcribe session on the same connection.
The option is off by default for each profile. The agent’s spoken response
appears as it streams and keeps its place when the coding agent answers. The
terminal uses its accent color for voice. A quiet, fixed `Voice` label at the right
edge of the composer indicates an open voice session. In narrow terminals it
becomes a single dot. A compact waveform beside `Gemini Live · audio` or `GPT-Live · audio` marks replies
played through the speaker.
When you interrupt a spoken reply, the reply is marked `interrupted`.
Your words and the next part of the conversation follow it
in the same room. You can ask the voice agent to continue by voice or carry on typing.
Tool output stays on screen. Voice runs one delegated coding request
at a time. Use the keyboard to steer it
while it runs.

Use `/voice stop` to hang up. A running coding turn continues in the conversation.
Switching conversations also closes the microphone.

### Use RoomKit Code in an ACP editor

Configure the editor to launch `roomkit-code` with `["--acp"]`. Each thread
opens a Code conversation in the editor’s project. Tool calls, one-time
approvals and cancellation are available in the editor.
If no provider is set up yet, the editor offers to do it in a terminal, or run
`roomkit-code --setup`. See the [Zed configuration example](USER_GUIDE.md#acp-editors).

### Desktop window

Open RoomKit Code from the Applications folder on macOS or the Start menu on
Windows, then choose a recent project or another folder. From a terminal, the
installed release opens a window with `roomkit-code --gui`. On Linux the
window requires a graphical session and a Vulkan driver. Software Vulkan
works for testing. To run a development build from this checkout:

```sh
make gui
./desktop/target/debug/roomkit-code --gui /path/to/project --session my-work
```

To install both frontends as `roomkit-code` in `~/.local/bin`, build the
desktop release from the checkout:

```sh
make gui install
roomkit-code --gui .
```

Use `roomkit-code --self-update` to upgrade a managed installation to the
next stable release. To keep building from source, pull and rerun
`make gui install`. This target accepts `BIN_DIR` and keeps the previous
managed binary for rollback.

The left sidebar shows the current conversation and up to 200 recent project
conversations. Search by title, session ID or message preview. In a narrow
window, open **Conversations** to see the same list. Text drafts stay with
their conversation while the window is open. Selecting a conversation preserves
the list order and filter. The trash button asks for confirmation before permanently
deleting its local message history, saved summaries, plans and image attachments.
If file cleanup fails, the conversation stays in the list so you can retry.
Deleting the displayed conversation opens a new draft. Use **Model** and
**Effort** below the editor to change the settings for this conversation. In a
wide window, Details opens beside the conversation after the first message. In
a narrow window, open it from the navigation rail.

To continue `my-work` from the desktop example above, close the window and run
`roomkit-code /path/to/project --session my-work` in a terminal. Use the same
workspace and `--state-dir` if you supplied one. Each interface runs the engine
in its own process and opens the saved conversation directly. The desktop workspace uses Rust 1.99 or newer.

## Updates

Managed installations check for stable releases in the background. Use `/update`
to review and install an update, then restart the app. `/update rollback` restores
the previous binary. `--no-update-check` disables background checks. The macOS
application tells you about a new version too: download the new disk image and
replace the application.

```sh
roomkit-code --version
roomkit-code --update-check
roomkit-code --self-update
```

Source builds and unrelated binaries are never overwritten by the updater.

## Build from source

On Debian and Ubuntu, install `libasound2-dev`, `libclang-dev` and `pkg-config` before building. `make` downloads [Slang](https://shader-slang.org), which compiles Uzu's Vulkan shaders, into `~/.cache/roomkit-code`. To run `cargo` directly on Linux, first run `export $(bash scripts/install-slang.sh)`.

Install [Rust with rustup](https://rustup.rs/). The repository selects its pinned
toolchain. The terminal build requires Rust 1.98, or Rust 1.94.1 on Intel Macs. On Apple Silicon, install Xcode 27 or later and its Metal compiler with `xcodebuild -downloadComponent MetalToolchain` before building.

```sh
git clone https://github.com/roomkit-live/roomkit-code.git
cd roomkit-code
make build
./target/release/roomkit-code /path/to/project
```

RoomKit dependencies are public and pinned to immutable Git revisions. Cargo
fetches their sources directly; no sibling checkout or GitHub token is required.

For local installation, run `make install` for the terminal or `make gui install`
for both interfaces. See [CONTRIBUTING.md](CONTRIBUTING.md)
for the checks and [RELEASING.md](RELEASING.md) for tags and GitHub releases.

## Data and permissions

Conversation history, configuration and credentials are stored locally. Provider
requests can include your messages, images and file contents read by tools. Shell
commands and enabled hooks run with your user permissions; review the project
and proposed actions before granting access. MCP servers have their own access
and data policies. See [SECURITY.md](SECURITY.md) for reporting vulnerabilities.

## Built with RoomKit

| Component | Responsibility |
| --- | --- |
| [roomkit-rs](https://github.com/roomkit-live/roomkit-rs) | Conversation engine, agents and providers |
| [roomkit-tui](https://github.com/roomkit-live/roomkit-tui) | Terminal interface |
| [roomkit-gui](https://github.com/roomkit-live/roomkit-gui) | Native desktop conversation view |
| [roomkit-tools](https://github.com/roomkit-live/roomkit-tools) | File, code, process and other tools |
| [roomkit-auth](https://github.com/roomkit-live/roomkit-auth) | Sign-in and credential management |

Licensed under the [MIT license](LICENSE).
