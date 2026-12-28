# RoomKit Code user guide

Use RoomKit Code in a terminal or a native desktop window. Both interfaces run
the same coding engine and use the same local conversation history, provider
connections, agents and project settings. To switch, close the conversation
and reopen it in the other interface.

This version can **explore, plan, edit and test projects**, with Ask/Plan/Yolo permissions.
It supports Google Gemini, OpenRouter, native Anthropic Messages, OpenAI-compatible Chat Completions endpoints and Sign in with
ChatGPT through Responses, with streamed answers, tool details,
activity timing, mouse selection, configurable appearance and SQLite history.
Linux and macOS are the supported platforms. The [installers](#binary-installation-and-updates)
include both interfaces. [Windows](#windows-experimental) support is experimental. Run `roomkit-code` for the terminal or `roomkit-code --gui`
for the desktop. See [Desktop interface](#desktop-interface) for window controls.
To talk to your coding agent from either interface, see [Voice conversations](#voice-conversations).

## Your first conversation

To start without a URL or model, choose **Set up your first agent** on the desktop
welcome screen, or press **Enter** in the terminal. Choose how to connect, select a
model and save your agent. The conversation is then ready for your first question.
If you leave setup after saving a connection, open setup again to continue from
model selection. With multiple saved connections you first choose which one to use.
In **/providers**, choose **Set up Uzu** for Mirai models or **Set up llama.cpp** for GGUF. **Device hardware** shows the processor, memory and detected graphics on the inference host. For hosted models, choose an account, an API key or **Other API or server**. Manage agents in **/agents**.

## Run

Install Rust through rustup. This checkout selects its pinned toolchain.
On Debian and Ubuntu, install `libasound2-dev`, `libclang-dev` and `pkg-config` before building.

```sh
export $(bash scripts/install-slang.sh) # Linux only: compiles the Vulkan shaders
cargo build --locked
export ROOMKIT_BASE_URL=http://localhost:8000/v1
export ROOMKIT_MODEL=your-model
# Set ROOMKIT_API_KEY only if the endpoint needs authentication.
cargo run --locked -- /path/to/project
```

To configure a model interactively, follow [Your first conversation](#your-first-conversation).

For the official OpenAI API, choose **/providers → + Add OpenAI API**, paste
the project API key and press **Ctrl+S**. This connection uses
`https://api.openai.com/v1`. To use a custom server, choose **Other API or server**
and select **OpenAI-compatible**.

For Anthropic, choose **Anthropic** as the provider type in **/providers**,
then select a model in **/agents**. An empty API base uses
`https://api.anthropic.com`; a custom Messages gateway uses its API root without
`/v1`. Existing connections keep the OpenAI-compatible protocol.

```sh
export ANTHROPIC_API_KEY=your-key
cargo run --locked -- /path/to/project --provider anthropic \
  --model claude-sonnet-5-5
```

`--provider` (or `ROOMKIT_PROVIDER`) selects the protocol for the first agent.
The explicit TOML equivalent is `[provider] kind = "anthropic"`.
`ROOMKIT_API_KEY` takes precedence over `ANTHROPIC_API_KEY` when bootstrapping
an Anthropic connection. Saved connections retain their selected authentication.

To connect **Google Gemini** or **OpenRouter** with a key, open **/providers → Other API or server**,
select the provider type and leave the API base URL empty. Choose **Environment
variable** and enter `GEMINI_API_KEY` or `OPENROUTER_API_KEY`, or choose **Stored
API key**. Save the connection and pick a model. Gemini uses the Google AI Studio
key with the Gemini Developer API. OpenRouter uses an OpenRouter key and a
model ID in `author/model` form. To connect Gemini with a Google account, choose
**Sign in with Google** in `/providers`.

With the corresponding key exported, a fresh project can also start from the terminal:

```sh
roomkit-code /path/to/project --provider gemini --model gemini-3.8-flash
roomkit-code /path/to/project --provider openrouter --model openrouter/auto
```

Both commands also accept `ROOMKIT_API_KEY`, which takes precedence during
setup. For Gemini, the next choices are `GOOGLE_API_KEY` and then
`GEMINI_API_KEY`. The native Gemini connection uses
`https://generativelanguage.googleapis.com/v1beta`. OpenRouter defaults to
`https://openrouter.ai/api/v1` and accepts a custom API root.

Coding agents need a model with streaming and function calling. [Local Uzu agents](#local-uzu-chat) can use Mirai models that advertise tool calling.
API requests go to the selected endpoint. File contents returned by tools can
be included in those requests.

Alternatively, copy `roomkit-code.example.toml` to `roomkit-code.local.toml` and
pass `--config roomkit-code.local.toml`. CLI values override environment values,
which override the explicit TOML file. Project configuration and `.env` files
are never loaded automatically as connection settings. Project `AGENTS.md`
instructions are discovered separately as described below. These connection values initialize the project's first agent once. Thereafter,
saved profiles take precedence so an old launch command cannot undo UI edits.
Appearance and permission flags still apply at every launch. A key in
`ROOMKIT_API_KEY` is read at each launch, never copied to disk: keep it set.

```sh
cargo run --locked -- /path/to/project --config roomkit-code.local.toml
cargo run --locked -- /path/to/project --session investigation --theme light
cargo run --locked -- /path/to/project --check-config
```

See [Session names and history](#session-names-and-history) for automatic titles,
**/rename**, **/new** and **/resume**.

`--check-config` validates launch options and the workspace without loading
saved profiles, contacting a provider or creating state. `--help` lists all options. Terminal controls
are provided by `roomkit-tui`: F2 expands tool details, clicking a tool's
disclosure does the same, and dragging text requests clipboard copying through
OSC 52 when supported by the terminal. On macOS, outside SSH, it also writes
the Mac's own clipboard, so copying works in Terminal, which ignores OSC 52,
and in iTerm2, which refuses it by default. `--native-selection` delegates selection
to the terminal and disables application mouse interactions. Ctrl+D detaches;
this local application then closes its owned engine. While processes run, the
first Ctrl+D does not exit: press it again within two seconds. The exit hint
states how many processes closing will stop, also over panels, forms and
approval cards, and after Ctrl+C. Esc
closes the current menu or panel, otherwise it interrupts the active
execution while keeping the draft. Ctrl+C clears the draft and interrupts active
work; a second press within two seconds exits. Typing or pasting disarms exit.
Interruption waits for engine cleanup, preserves completed tool effects and
leaves the conversation ready to continue.

The model's reasoning shows as it comes, when its server sends it apart from the
answer (`reasoning_content`, `reasoning` or `<think>` tags): `∴ Thinking` with its
last lines, then one line, `∴ Thought for 12.0s`, once the model goes on. A click
on that line opens that block alone, and a second closes it; F2 opens it with the
technical history. Nothing stores it, so it does not come back with `/resume`.

While the agent works, Enter sends the message to its running turn, which reads
it at its next step: after its current tool calls, or right after the model's
answer, which the model then follows with a reply to the message. A turn that
ends on its round limit, without an answer or on a failure does not read it;
the message stays in the conversation's history. The message shows "↳ sent to
the running turn" and stays below what the turn writes without it. Once the turn
passes that step, its line says "↳ read by the turn" and what follows goes below
it. This place lasts while the session runs: reopened, the conversation shows
the messages in the order they were stored. Sent once the turn's last answer is
complete, while it is being stored, the message gets a turn of its own instead,
shown as "↳ answered in its own turn", which Esc interrupts like any turn. A message with images,
or written while Esc interrupts the turn, stays in the composer. A message sent
while a turn is being prepared or finished (its `UserPromptSubmit`, `TurnStart`
and `TurnEnd` hooks included) or during a shell command is refused; Up brings
its text back. A shell command (`!`) or another application command that
cannot run while the model is busy is refused until the turn ends.

**Ctrl+S**, or **Ctrl+Enter** where the terminal reports it, sends a message
now: it interrupts whatever runs and sends the message once nothing runs any
more, in a turn of its own. A message whose turn it cuts stays in the
conversation, and that next turn reads it. Esc while it waits keeps the text in
the composer, and only the text as it was when the key was pressed leaves.

A message already sent to the running turn waits for that turn's next step, which
may be far, as during a long build. Its line says so while the turn runs: with an
empty composer, **Ctrl+S** cuts the turn, and a turn of its own answers what the
cut turn was handed, read where it is in the conversation. Esc drops that answer,
as does typing; the cut stands.

Once the view has closed, the terminal prints a short report:

```text
Session: 8275ad8052ba446aa433e9bade3f744d
To continue this session, run:
  roomkit-code /path/to/project --session 8275ad8052ba446aa433e9bade3f744d --mode ask
Token usage: total=245120 input=188331 (+ 1204553 cached) output=56789 · 19 turns
Stopped 1 background process:
  p1 · npm run dev · 4m 12s
```

The command reopens the conversation shown at exit, in its current mode, with
the launch's explicit options such as `--config` and display flags. It names
the storage only when the launch did, with `--state-dir` or
`ROOMKIT_CODE_STATE_DIR`. With
`cargo run`, replace `roomkit-code` by `cargo run --locked --`. An unused draft
has no resume line. Token usage covers every turn of the conversation, across
launches and agents: `input` excludes the cached input shown in parentheses and
`total` is input plus output. A stopped turn counts what its generations
reported. A turn without a complete provider report marks the line `(partial)`,
as does a generation stopped or still running as the view closes. Closing stops every running process of this application,
whether an agent or a `!` command started it. The report lists them, or says
they may still be running when cleanup could not be confirmed.

Type **!command** (for example `!git status`) to run a command directly in the
project directory without invoking the model. `/shell command` is equivalent.
The composer shows a command hint; Enter runs, Alt+Enter adds a line, and `\!`
sends a literal leading exclamation mark to the agent. Explicit commands execute
in both Ask and Yolo; those modes govern commands proposed by the agent.
Plan mode also disables manual `!` and `/shell` commands until you switch modes.

Commands use `/bin/sh -c`, or the `sh` of Git for Windows, without a login shell or PTY, with stdin closed, a
five-minute lifetime and the environment described under the shell tool below. Each starts in the project directory: `cd` affects that
command only. Stdout/stderr, exit status and duration appear in the conversation;
Esc interrupts and waits for cleanup. F6 or **/processes** inspects or stops the
process. Finished commands automatically leave the live list and footer.
The retained conversation contains up to 4 KiB per output stream, with explicit
truncation; use `/processes ID` from the result to page larger output while the
record is retained in the current application. Old completed manual process slots are reclaimed as needed.
The command and bounded result survive resume and enter the next agent request;
no model request is sent automatically. Avoid entering credentials in commands
that should not be saved in conversation history.

Scrolling above the latest activity reveals a **Back to bottom** control.
Click it or press **Ctrl+End** to return without losing the current draft.
The filled input area starts at three rows, centers the draft vertically and
grows with newlines and soft wrapping. `ui.input_min_lines` and `ui.input_padding`
configure its editable height and vertical padding. `ui.input_placeholder` sets
the hint shown while empty, and `ui.input_prompt` sets its small marker; an empty
string hides either. Neither is included in messages sent to the model.
The selected theme supplies its background and text colors; monochrome mode
uses reverse video to keep the area visible.

## Desktop interface

Use **Settings** at the bottom left to open the agent, model, provider, voice, tool and diagnostics pages.
Choose **Settings → Sidebar layout** to select **Fit to window**, **Icons only** or
**Expand on hover**. The hover mode opens over the conversation and the app remembers
your choice for future launches.

Opened from its icon, on macOS or Windows, RoomKit Code first asks for a project:
pick one of the last folders you opened, from either interface, or **Choose a folder…**.
Open it again for a second project: each one has its own window. From a terminal,
`--gui` opens the current or the named folder, and `--choose-project` asks. On macOS,
the application takes the environment of your login shell, so that commands find
the same programs as in a terminal.

The desktop build opens a window with `--gui`. After the first message, the reply
field starts on one line and grows to six as text wraps or you add lines. Longer drafts
scroll inside the field. Press Enter or click the up arrow to send a reply.
Shift+Enter adds a line break.

Click the mode on the welcome screen or below your reply to compare **Ask**
(shield), **Plan** (clipboard) and **Yolo** (lightning bolt). **Current**
marks the active mode. Selecting another mode requests a switch for this
conversation. Press Esc to close the card without switching.

The toolbar shows the agent in lavender and the model in cyan.
Hover over the gauge beside the model to see the reasoning
effort, or click it to change the setting when the model supports it. In a
narrow window, **Conversation settings** groups mode, agent, model and effort.
The AI reminder stays centered and voice controls stay on the right. Click the waveform or press
**Ctrl+G** to start a call. The waveform moves while
you or your voice agent speak and stays still when listening or when the system
requests reduced motion. The chevron to its left opens voice settings.

Scroll up in the desktop chat to load older messages. The window adds up to
64 entries at a time and keeps your place. A stack of tool calls or a spoken
turn counts as one entry. Select **Back to bottom** to follow new output.

Open a conversation from the sidebar to keep it in a tab above the chat.
Use **+** after the last tab to start a conversation. It stays visible as you
scroll through the tabs. Code may reuse an empty conversation.
Click a tab to resume it, or drag tabs to reorder them. Each tab keeps its text
draft and place in the transcript. Only the selected conversation is attached.
Finish the current run, voice call or pending decision before switching.
The **×** closes a tab and leaves the conversation in history. The last tab
stays open. Tabs last for the lifetime of the window.

The left sidebar starts on **Menu**. Select **Files** to browse the project,
including hidden files. Switch between the two with Cmd+Shift+E on macOS or
Ctrl+Shift+E on Linux.
Click a file to preview text, code, PNG or JPEG in a read-only tab. Previews stay
local. Opening a tab does not attach the file to a message or grant the agent
access. The tree shows the same project across conversations. Extra folders
granted through `/access` do not appear there. When Code observes a change,
the tree refreshes and open tabs for the affected paths show **Changed on disk**.
Use **Reload file** to read the latest contents. For changes made outside Code,
use **Refresh file tree** or **Reload file** manually. To see the files an agent
changed or read in this conversation, use [`/files`](#changed-files).

Paste an image into the composer to attach it. Open **Commands** to select a slash
command and edit its arguments. Click a tool call to expand it, **Details** for the
project sidebar, or **Interrupt** beside the activity and timer to stop the
current run. **Stopping…** means the request is pending. Your draft stays in
the editor and completed actions can have lasting effects.

When **Permission request** appears, read the proposed effect and check the
target. **Allow once** covers this request only. For example, saving a file
can leave a lasting change on disk. A later write still follows the current
permission mode. **Deny** skips this action and the agent may need another
way to continue. An unanswered request expires five minutes after creation.

The card can quote the agent's reason in your language. RoomKit provides the
description of the effect separately. Check the full command or arguments,
especially if the reason and the proposed action disagree. A long preview
may be shortened. The exact arguments stay available. During a voice call,
you can review and answer the request on screen without ending the call.

When the agent asks a question, pick one option for **Single choice** or any
combination for **Multiple choice**. You can write your own answer or add a
detail to your selection. **Answer** becomes available after you answer every
question. **Decline** lets the agent continue without your input.

Type `/` and part of a command, then press Tab to complete it. Up and Down
recall earlier inputs at the first or last line. Ctrl+P and Ctrl+N recall whole
entries. Escape closes the current list. In the composer, Escape cancels a
pending send-now or interrupts the active turn. Ctrl+Enter or Ctrl+S sends a
follow-up immediately. Click the duration of a finished reasoning block to read it.
Click a Markdown link to open it or use its context menu to copy the address.
On a delegated permission, **Open conversation** lets you inspect the requesting
agent's work before allowing or denying the action.

For example, start a conversation in the terminal, then close it with Ctrl+D.
Open it in the desktop window with the second command. The earlier messages
and tool results appear in the window.

```sh
roomkit-code /path/to/project --session review
roomkit-code --gui /path/to/project --session review
```

To switch back, close the window and run the first command again. If you
specified a custom `--state-dir`, supply the same directory in both commands.

## Messaging another session (experimental)

Open two terminals with the same project path and state directory. Run one
command in each terminal to open conversations named `api` and `review`.

```sh
roomkit-code /path/to/project --session api
roomkit-code /path/to/project --session review
```

In `api`, type `@review Which commit are you reviewing?` and press Enter.
The message appears in `review`. Its selected agent can reply with
`send_message(reply_to, text)`. Its reply appears in `api`. Sending the
message or receiving the reply costs no model turn in `api`. The recipient uses
its own model, tools and permissions. A busy agent reads the message at its next
model step. An idle agent starts a turn. Only the message and explicit reply
cross between conversation histories. If the agent starts a turn for a message
and finishes with only a local answer, the sender sees a delivery notice.
The local answer stays in the receiving conversation. You can ask explicitly,
for example `@review Read revision.txt and send me its value with send_message.`

Messages exchanged between sessions appear in italics in the timeline. A reply
can arrive while your agent is writing. It can use that reply at its next
model step, so a message already in progress can still say it is waiting.

Type `@` at the start of an empty draft to see the open local and network
sessions. Type part of a name to filter, move with the arrow keys, and press
Tab or Enter to choose its exact address. Type the message in the form and
press Ctrl+S to send. In the desktop window you can also click a recipient
and use **Send** in the form. Esc closes the list and keeps your draft. You can also
type a known address directly, or use `/message` to open the recipient picker.

With an executor pool enabled, the same list offers **Open task** for each
running executor task in this conversation and **Start task** for each online
machine and exposed profile. Opening a task takes you into its conversation.
Write to its agent there and use `/back` to return. Starting a task opens a
separate task form. Ctrl+S hands it to the selected machine and profile. A busy
machine queues the task until it has a free slot. The worker inherits the
parent conversation’s permission mode.

A leading `\@` sends a literal at-sign to your own agent. A closed or
unattended session is unavailable for a new message. With a shared project
database, a reply can still reach the sender's history after its terminal closes.

This proof of concept uses the project's existing RoomKit SQLite history.
The owner remembers how far it has read. Local checks slow from 750 ms to at
most five seconds when idle. An incoming network message wakes its owner
immediately. The owner uses RoomKit's addressed post or active-turn steering. An idle agent's addressed post has a durable receipt. After a transient storage failure the owner retries with the same idempotency key, including after a restart. Steering an active agent has no replay key. An interrupted attempt leaves a delivery notice in the conversation so you can check before sending again. The local experiment requires no executor pool or Redis. For two
delegated tasks running on separate machines, see the executor consultation
workflow under *Developing across executor workspaces*.

### Across machines

On each machine, choose the same trusted Redis connection using
`ROOMKIT_EXECUTOR_REDIS_URL` or the URL saved in `/executors`. Choose a common
session group for the participants. For example, launch one terminal per host:

```sh
# Linux
roomkit-code /work/api --session api --session-group team
# macOS
roomkit-code ~/src/api --session review --session-group team
```

Type `@review Which Git revision is checked out on your machine?` in `api`.
Both terminals use their own project files, SQLite history, model and tool
permissions. Joining a group advertises only the named starting conversation.
Group members can read that conversation’s current display title, including an
automatic one, by opening their recipient picker or listing sessions. A group
key authenticates title queries and replies when configured. The picker uses
the original session ID when a discovered peer has no display title. A rename keeps its
mailbox address. Other conversations opened with `/new` or `/resume` stay local. Use `/message`
to choose an exact live address when several sessions have the same name.

You can also ask your agent, in ordinary chat, “Ask the review session which
commit it has checked out. While it checks, read our local revision.”
Agents in the group discover the other open sessions with `list_sessions`.
In Ask and Plan, an agent needs your approval before it sends a group message or reply. It can message its own delegated tasks directly, and those tasks can reply to their parent directly.
The asking agent calls `send_message(to, text)` and gets a message ID as soon
as the peer accepts it. It can run other tools or finish its turn. When the
peer calls `send_message(reply_to, text)`, the answer returns to the agent that
asked. An active agent receives it in its current turn. An idle agent starts a
turn to continue the task. A delivery notice follows the same route. An answer
alone sends no acknowledgement back. Replies to messages you type with `@review`
appear in your terminal without waking your agent. A reply appears below any
text the local agent had already started writing and above its follow-up,
including when you reopen the conversation.

Agent-initiated messages use the named sessions that joined the same group,
including two terminals on one machine. A session name must be unique, or the
agent can copy the exact live address returned by `list_sessions`.

Keep both terminals open to receive new mail. Each launch gets a fresh address.
A recipient that restarts with the same named session, Redis connection and
`--session-group` can finish mail already accepted at its previous address.
If Redis is unreachable at startup, accepted group mail stays pending while local
mail continues. Relaunch with the original group and connection to resume it.
If that address cannot be verified after joining, the recipient sees an interruption in its
history. This also applies to mail accepted by versions that did not record
its group. A new question always uses a current address.

A message you type is saved before sending. Its history shows **Delivery
unconfirmed** until the peer acknowledges it or returns a reply or delivery
notice. Check the conversation before resending an unconfirmed message.
A remote reply and its automatic no-reply notice share one outcome per
question. If delivery is interrupted, the recipient retries its pending response
with the original answer and message ID. Reopening it in the same group also
resumes these retries.
A broker outage keeps the response pending. If two successful directory checks
at least 30 seconds apart both show that the original mailbox is gone, the
recipient records an interruption and stops retrying that response.
Group names separate discovery on the broker. Anyone with access to
the group's Redis keys can participate, so use a broker restricted to trusted
participants. An executor pool and shared project directory are optional.

To tell the group's members from anyone else who can write to the broker, give
every member the same random secret of at least 32 bytes in
`ROOMKIT_SESSION_GROUP_KEY`, such as the output of `openssl rand -hex 32`. A
session that has it seals each message it sends, refuses any message the key
did not seal, and answers what it accepted with a sealed receipt: its sender
counts the message as delivered only on that receipt. One without the key
refuses sealed messages, so set it on all members or none, and run the same
version on each. Each conversation says as it opens whether its group is sealed
or open. A refusal says why: the sender reads what to fix, and the refusing
session records `session_message_refused` in its diagnostics. The key
is never sent to the broker nor passed to commands. Members still trust each
other: it does not tell one member from another.

Whoever reads the broker can read the messages. In a sealed group, only peers
that answer a fresh discovery challenge with the shared key appear in the list
of sessions. An open group lists the mailboxes advertised on its broker.
A sealed message does not expire: captured
on the broker, it can be given again to its recipient while that session runs,
and is taken if it was not stored the first time. The executor pool on the
same Redis is not covered by the key.

## Session names and history

Each normal launch opens a blank conversation, reusing an unused application
draft when available. Use **/resume** to list earlier nonempty
sessions for this project, filter by their name, first message, date or identifier,
then press Enter to continue one. Escape cancels without switching. **/new**
starts another conversation without leaving the application, or keeps the
current draft if it is already empty. **/new fresh** also opens a new conversation
from an empty draft. These commands
are local navigation and never call the model; wait for an active response to
finish before switching.

After a completed interactive turn with a topic, the active model names the
conversation in the background, in the language of the user’s message. The
title request contains up to 2,048 characters of that message and has no tools
or attachments. Greetings can leave the session untitled until a later turn.
The title leads the header and appears in **/resume** and the **@** picker.
It stays stable as the discussion moves on. **/rename** always takes priority,
including while the model is generating a title. Use **--no-auto-title** or
`ROOMKIT_NO_AUTO_TITLE=true` to disable these extra model requests. Headless
runs and delegated task rooms do not generate titles. If a request fails, Code
records the reason in diagnostics and can try again on the next eligible turn.

**/rename NAME** names the current conversation: one visible line of at most 80
characters. The name leads the header and the Herdr pane title, before the
workspace path, so a narrow terminal cuts the path rather than the name. It
labels the session in `/resume`, which keeps the first message in the
description, and precedes the ID in the exit report. The ID stays its
identity: `/resume ID`, `--session` and the resume command still use it. An
empty conversation cannot be named, since it is reused as the next draft.
Renaming works while a response runs: the header changes in place.

`--session NAME` explicitly opens or creates a named session. Existing sessions,
including the former default `main`, remain available through `/resume` or
`--session main`. The picker hides empty drafts and shows up to 200 recent
nonempty sessions, with timestamps in
UTC; an older known identifier can be opened with `/resume ID`.

Several instances can use the same project with different conversations. The
picker marks conversations open in another instance; those cannot be resumed
until that instance closes. Switching views does not close a conversation's
engine, hooks or background processes, so ownership lasts until application
shutdown. After a crash, the operating system releases ownership automatically.

## Input history

Up/Down recalls your last 100 saved messages from the selected conversation,
including after `/resume` or a restart. Down past the newest entry restores your
unfinished draft. Commands typed during this launch are also recalled; old
commands are not reconstructed because they are not saved as conversation
messages.

A long paste, three lines or more or over 500 characters, shows in the input
as one block such as `[Pasted text #1 · 13 lines]`. The cursor moves over it,
and Backspace or Delete remove it whole. The message sent carries the pasted
text in its place. Up recalls a message sent during this launch with its
blocks; after a restart or `/resume`, it holds the pasted text.

## ACP editors

An Agent Client Protocol v1 editor can launch RoomKit Code over stdio.
For example, add this entry to Zed’s settings and start a new **RoomKit Code**
thread from its agent panel.

```json
{
  "agent_servers": {
    "RoomKit Code": {
      "type": "custom",
      "command": "roomkit-code",
      "args": ["--acp"]
    }
  }
}
```

If your editor cannot find the executable, set `command` to its absolute path.

Until a provider and a model are set up, or when the agent’s account is signed out
or its key is missing, a new thread asks you to sign in. An editor that supports
terminal sign-in, such as Zed, offers **Set up RoomKit Code** and opens the setup
screens in a terminal. They close once an agent is ready. Agents are global unless
you choose otherwise, so the editor’s other projects can use the same one. With any
other editor, run this yourself, then start the thread again:

```sh
roomkit-code --setup
```

The exit status is 0 when new conversations have an agent ready, and 1 otherwise.
When an agent is ready already, the same screens let you change its connection or
model; press **Ctrl+D** to leave them. A key read from an environment variable must
be set for the editor too, not only in your shell. You can also supply the usual
provider launch options in `args`.

Each new editor thread supplies its own
absolute working directory and opens a fresh conversation. Text and resource
links are accepted. The agent uses Code’s local workspace tools, so save edited
files before asking it to read them.

Answers stream into the thread alongside tool calls and their results. Ask mode
sends one-time permission requests to the editor. Cancelling interrupts the
current turn and keeps the conversation available for another message. Closing
a session or disconnecting the editor releases its tools. An editor that keeps
the session ID can reopen it with `session/load` after a restart. Supply the
original project directory and the MCP servers needed for the next turn.
Code replays the saved messages and tool results before accepting the next
prompt. Close an active session before loading it in another client.
You can also reopen it in the terminal with `roomkit-code /path/to/project --session ID`.

The editor can supply stdio MCP servers with each new session. Specify each
executable by absolute path. Its tools are scoped to that conversation, and
its environment values are used only to launch that server. Code’s normal
tool permissions apply to its calls.

## Unattended runs

`--prompt` (`-p`) sends one message without the terminal interface and exits
when the agent's turn ends, for scripts, CI jobs and benchmark harnesses.
Standard input and output may be pipes; `--prompt -` reads the message from
standard input.

```sh
roomkit-code /path/to/project --mode yolo --prompt "Run the tests and fix what fails"
roomkit-code /path/to/project --mode yolo --json -p - < task.md > events.jsonl
```

The turn runs as in the terminal: the same agent, hooks, project instructions,
history and compaction, and the same tools but those below. Standard output
receives the agent's last message; with `--json`, it receives every event of the
conversation instead, one JSON object per line, in the terminal protocol's own
form (`run_started`, `item` for each tool call and its result,
`message_finalized`, `usage_updated`, `run_finished`…). The answer comes without
the blank lines a model may open or close it on. Notices, refusals and the exit report (session, resume command,
usage) go to standard error.

When standard error is a terminal and the events are not asked for, it also
shows the launch as it runs: the workspace, model, provider, mode and session
first, then each message the agent follows with a call, a line as each tool
call starts, and one when it ends refused, failed, cancelled, or after 3
seconds or more. Standard output still receives the agent's last message; a
message no call follows shows there alone. Pipes and logs get none of it. What standard error shows holds no
control character.

```text
roomkit-code · /path/to/project
model: qwen3 · provider: Local · mode: ask (approvals refused) · session: session-39c9…

  Run cargo test
  Run cargo test · failed · 12s
Two tests fail on date parsing; fixing them.
  Write src/lib.rs · refused
```

The exit status is 0 when the turn ended with its
answer, 1 when the message was refused or the turn ended without its answer (its
round limit, an error), and 130 when SIGINT or SIGTERM cut it: the signal
interrupts the turn, which stops the commands still running and records what it
did; what the agent had started in the background runs on, as after any
unattended launch (below). A second signal only says that the launch is closing;
a third exits at once, without waiting for that, and commands the turn started
may then keep running. A message holds at most 64 KiB. For now, a turn that wrote
a message in an earlier round, then was cut by its round limit or a failure
right after a round that only called tools, still exits 0 with that message: the
engine records that end on the round's last call after the terminal protocol
reports the turn finished.

Nobody answers approvals: each one is refused, and the agent reads the refusal.
Ask, the default mode, therefore refuses every change and command; use
`--mode yolo` to let the agent work, in a workspace you can afford to give it.
Plan mode's tools are not offered, since leaving Plan needs a person's
approval. Nor are the plan tools, unless the launch is in Plan mode, nor this
guide's tools (`plan_*`, `docs_*`), whatever the agent selects, so that each
request is smaller. The system prompt says nothing of the tools left out, as for
any agent without them, its permission summary included. The web tools stay,
for a prompt that asks to look something up. The conversation is saved like any
other: `--session NAME` continues it, and `/resume` lists it in the terminal.

A shell command may run up to an hour (`timeout_ms` up to 3600000) instead of
the terminal's two minutes, and the system prompt states that maximum: nobody
waits for its answer, and a long build or test run need not move to a process
the agent polls. A command still stops after 10 seconds unless its call asks for
longer. In the terminal, a command still running at its timeout moves to the
background instead, as one of the agent's processes listed in `/processes`,
whose end the agent is told; in both, `shell` with `run_in_background` starts a
command there at once.

What the agent starts runs on past the launch: a job a command puts in the
background (`server &`) outlives the command, and a process started with
`process_start` outlives roomkit-code, which lists those as `Left N background
processes running:` (jobs a command put in the background are not listed). A
check that follows the launch, such as a benchmark's verifier, can then reach a
server the agent started. What they write after their command returned or the
launch ended goes to a drainer that discards it, so their writes never fail. A
command that times out or is cut still stops what it started. In the terminal,
both run on until the application closes, which stops them.

In the terminal, a turn runs at most 200 rounds of tool calls before it stops
unfinished, and a message continues it. Unattended, nobody can, so a turn runs
until it answers. `--max-tool-rounds N` or `[agent] max_tool_rounds` in the
configuration file sets that bound for both; the flag is kept in the resume
command.

`--model`, `--context-window` and `--reasoning-effort` set up a new project's
first agent: a project that already has agents, its own or global ones, keeps
their saved settings. A benchmark that pins them gives each run a fresh
`--state-dir`.

## Terminal integrations

Web addresses, including those in code, and Markdown link labels in replies
are native terminal links, as are web addresses wherever an agent or the
application writes them: a question and its options, an approval's detail, a
notice, a model's reasoning, a tool's arguments and the sidebar. In iTerm2,
Cmd-click opens them in the Mac's browser,
including over SSH. Wrapped links retain their complete destination. Terminal preferences control opening;
`--native-selection` delegates all mouse handling to the terminal.

Two independent integrations are enabled by default. Neither changes the tools,
permissions or provider configuration selected by the application.

| Integration | Behavior | Disable |
| --- | --- | --- |
| Terminal status | OSC 7501 for Herdr App/Core and compatible terminals | `--no-terminal-status` or `[ui] terminal_status = false` |
| Herdr TUI | Activity, conversation title and session resume through `herdr` | `--no-herdr` or `[integrations] herdr = false` |

Terminal status reports idle, working, permission waits, completion and failure.
Completion/failure stays visible until the next user interaction; exit clears it.
No status is emitted for redirected output or `TERM=dumb`. This integration
does not need Herdr environment variables or execute `hc`.

Herdr's own integration has the next section.

## Herdr

In a Herdr pane, RoomKit Code tells Herdr what it is doing, the title of the
conversation and the command that reopens it. The reporter uses the absolute
`HERDR_BIN_PATH` provided by Herdr and passes only `HERDR_SOCKET_PATH` to that process.
`--no-herdr` or
`[integrations] herdr = false` turns it off.

### What Herdr shows

- **working** while a turn of the displayed conversation runs, and while a
  delegated task runs, in any conversation. The last task's end keeps it
  working for two seconds, until the turn its result starts shows: Herdr
  notifies once, when the agent is done with it.
- **blocked** while an approval or a question waits, a delegated task's
  included: it asks in the view you are in.
- **idle** otherwise, which Herdr shows as done until you look at the pane.

Running processes, in any conversation, keep no agent working, since a
server runs until the application closes. They label the idle and done states
instead: `idle · 1 process`, `done · 2 processes`.

Herdr shows that label where an agent row has `state_text`, which its default
layout omits. On a row of its own, the sidebar's width does not cut it. Add
this to Herdr's configuration, then run `herdr server reload-config`:

```toml
# ~/.config/herdr/config.toml
[ui.sidebar.agents]
rows = [
  ["state_icon", "machine", "workspace", "tab"],
  ["agent"],
  ["state_text"],
]
```

The agent row then reads `roomkit-code`, and below it `working`,
`idle · 1 process` or `blocked`.

### Session resume

Herdr's published resume command uses `roomkit-code` from `PATH`. Install it there
before relying on pane restoration. The command preserves the absolute workspace,
state directory, explicit config file, appearance flags, currently displayed
conversation and host-confirmed Ask/Plan/Yolo mode. Saved profiles supply the provider
and selected agent; bootstrap model options and credentials are not copied into
the command. Session changes update the command only after successful navigation.
Resuming restores history without replaying model requests or tools.

Herdr TUI accepts at most 64 arguments and 8 KiB of argument text, without
apostrophes or control characters. Non-UTF-8 paths or arguments outside these
limits disable resume while retaining status and title reporting. The adapter
clears any previous resume command in that case. App/Core receives terminal
status only; this TUI resume integration does not call the Core API.

### How it reports

The Herdr TUI adapter activates only with `HERDR_ENV=1` and nonempty
`HERDR_BIN_PATH`, `HERDR_SOCKET_PATH` and `HERDR_PANE_ID`. It uses that executable
and socket without a shell. Reports use the stable source/agent `roomkit-code`;
the separate `roomkit-code-title` metadata source is scoped to that agent.
Only the latest observed state is retained, duplicate reports are skipped, and
each command has a 500 ms deadline. Failures retry without blocking the UI;
private diagnostics contain an integration error code, never raw command output.
Exit freezes reporting, completes application cleanup, clears the title and
releases the agent.

Sequence counters and exclusive reporter locks live under
`integrations/herdr` in the default user state directory, independently of
`--state-dir`, so changing project storage cannot roll reports backward in the
same pane. An unavailable/invalid counter or another reporter holding that pane
disables the TUI adapter for that launch and records `sequence_unavailable`.
These files contain counters, not conversation content or resume arguments.

## Local model library

Open **Settings → Models** in the desktop sidebar or enter **/models** in the terminal.
You can browse and install models before configuring an agent.

- **Browse Hugging Face** searches GGUF repositories. Open a repository to compare variants by total download size. **Balanced · Q4_K_M** is a common starting point. Compact versions use less memory and can lose accuracy. Higher-precision versions preserve more of the original weights. Leave room for your apps and conversation history.
- **Browse Mirai** lists chat checkpoints for Uzu, with their download size, compression edition when known, and what each can do. Look for **Can use tools** to work on a project or **Can read screenshots** for image input. Within the same family, smaller editions save memory. Open a checkpoint and choose **Download in background**.
- **Installed · Hugging Face** and **Installed · Mirai** show the models available to each runtime. Select a model to use it with a compatible agent, or confirm its removal from disk.
- **Downloads** shows progress in bytes for both catalogues. On desktop, progress appears at the top of **Session**. Once all transfers finish, click **×** to dismiss the card. Their results remain available in **/downloads**. Close the panel to keep chatting, then open **/downloads** to check progress or cancel. Installing a model leaves your current selection in place.

## Local Uzu chat

Uzu runs chat and coding agents locally on an Apple Silicon Mac with macOS 27
or later, or on Linux with a Vulkan 1.3 driver, where it is experimental. In **/models → Browse Mirai**, choose a checkpoint that **can use tools**
to work with workspace files. Your agent’s tools and the conversation’s permission
mode determine what it can do. Checkpoints for text chat can discuss code
you paste into the conversation. Vision-capable checkpoints also accept images and tool screenshots.

Uzu saves the last completed turn's KV cache in the project's private
`uzu-checkpoints/` directory beside `history.sqlite3`. On restart it can reuse
the matching prefix, including tool history. Deleting a conversation also
deletes its saved cache.

For a run with in-memory caching only, pass `--no-uzu-kv-cache` to either
edition, or set `ROOMKIT_NO_UZU_KV_CACHE=true`. To keep that preference in
your `--config` file:

```toml
[uzu]
persist_kv_cache = false
```

With persistence off, inference skips both reading and writing the saved cache.
Existing checkpoints can be used again when persistence is enabled.

Uzu is included in the terminal and desktop builds for Apple Silicon and Linux.
The macOS desktop starts a local inference process on the first request. Each room
keeps its own transcript, and interrupting a generation leaves other rooms running.
When you continue the same conversation, Uzu can reuse the tokens it already
processed, including with reasoning enabled. Each loaded model keeps one idle
session. Changes to skills and MCP connections take effect on the next turn while
preserving the earlier conversation prefix. Switching rooms can require restoring
a checkpoint. Editing earlier messages or compacting the conversation can require
processing the revised context again.
For a source build on a Mac, install the Metal compiler for Xcode 27 or later with
`xcodebuild -downloadComponent MetalToolchain`. On Linux, install `libclang-dev` and
run `export $(bash scripts/install-slang.sh)`. From the checkout, start either interface.

```sh
cargo run --locked
cargo run --locked --manifest-path desktop/Cargo.toml -- --gui
```

On Linux, Uzu needs a graphics card with a Vulkan 1.3 driver. To check yours,
install `vulkan-tools` and run `vulkaninfo --summary`: `apiVersion` must be 1.3 or
later. Without a suitable card, Uzu uses Mesa's software driver when it is
installed, which is slow. Start with a dense model such as Qwen3.5-0.8B-M. Uzu 0.7.12 adds the Vulkan mixture-of-experts kernels that Qwen4-35B-A3B-M needs, but this support is new. Hardware and model support depend on [Uzu's experimental Vulkan implementation](https://github.com/trymirai/uzu/blob/0.7.12/README.md#development).
The model must fit in the card's memory while it loads, and a larger context capacity needs more: on a 12 GB card, Qwen3.5-9B-M needs about 11 GB at 262,144 tokens and about 9 GB at 131,072. When it does not fit, the error says so; lower the agent's context capacity.

Open **/providers → Set up Uzu** and name the connection. Save, choose an installed Mirai model and create the agent.
Use **/models → Browse Mirai** to install a missing checkpoint first. Uzu
keeps each model in `~/.cache/mirai/models`, in a folder named after its
repository, such as `trymirai--Qwen4-35B-A3B-M`, and reuses the installed
revision. If Mirai publishes a new revision, the model library shows whether
that revision is installed. Models stored by RoomKit Code 0.8.1 and earlier, in
`~/.cache/mirai/models/mirai`, are deleted the first time Uzu starts and must
be installed again.

Profiles created during the text-chat preview keep their existing tool permissions.
To enable file reads for one of these agents, open **/agents**, choose the agent and select **Edit agent**. Add `read` in **Tools** and save. New agents on tool-capable models start with
the usual RoomKit Code tools.

Open **/effort** to set reasoning for this conversation. On checkpoints that
can disable reasoning, RoomKit starts with reasoning off. Choose **Reasoning on**
for a switch-only model or a supported level such as **medium**. To make it
the agent default in the desktop, open **Settings → Agents → your agent → Model → Reasoning effort**
and save. When the model emits reasoning, the conversation shows a live **Thinking**
block that folds when it ends. RoomKit Code allows up to 8,192 output tokens per Uzu generation, shared by reasoning, tool calls and the answer. Set **Output budget (advanced)** in **/agents → Edit agent** to use a different limit.

For a new project, `--provider uzu` selects the provider's default model,
`trymirai/Qwen3.5-0.8B-M`. To run Qwen4, select `trymirai/Qwen4-35B-A3B-M` in **/models → Browse Mirai** and install the checkpoint (about 32 GB). Select it for your Uzu agent, or pass `--model trymirai/Qwen4-35B-A3B-M` at launch.

## Local GGUF models

In **/providers**, choose **Set up llama.cpp** and save the connection. Select a cached model or **Search Hugging Face**. The default search requests GGUF language models tagged `text-generation` or `image-text-to-text` on the Hub. Choose **Search all GGUF models** to include audio, other tasks and untagged models. Type in the search field: the most downloaded matching repositories appear as you type, with their download counts. Use Up and Down to highlight one and Enter to open it, or click it, then choose a GGUF file by quantization and size. A typed `owner/repository` is listed first, as **Open this repository**. **Back to search** in the file list returns to your search with its text. An empty search lists popular GGUF models.

Choosing a file that is not installed starts a background transfer and opens **Model downloads**. The panel shows a progress bar, bytes received and verification. Press **Esc** to keep chatting with the current model. Reopen **/downloads** to check progress, cancel a transfer or choose **Use** when the model is ready. Downloading never switches the conversation's model automatically. When configuring an agent, select the installed file in its model picker to finish setup.

In **/models → Installed · Hugging Face**, select a file to use it or delete it from disk. Deletion asks for confirmation, removes that quantization and keeps weights shared with other snapshots of the repository. Choose another model first if this instance has it selected in a conversation or agent. Cancelling a download releases its partial files and unshared shards. Closing the application or losing the connection keeps partial data for a retry.

For a vision-capable GGUF, enable **Image input** in the agent profile. RoomKit Code reuses a cached vision projector or downloads one from the exact model revision on first use. For weights outside the Hub cache, place the matching projector beside the weights as `mmproj-F16.gguf` or `mmproj.gguf`. Removing a GGUF in **/downloads** keeps companion projectors in the shared Hub cache. The first request containing an image can take longer while the projector downloads and loads. Global agents need an absolute path, a `~/` path or a library model. If llama.cpp reports an unknown pre-tokenizer, select a newer executable for the connection.

For Muse Glimmer 1.5, search for `Muse-Glimmer-1.5` and choose a quantization. The managed runtime uses a llama.cpp build made for its images and tool calls. There is no such build for Intel Macs: set **llama-server executable** to your own.

After an interruption, selecting the same file resumes the transfer when the server supports byte ranges. The application verifies each shard against its SHA-256 before publishing the model in the Hugging Face Hub cache. It checks existing blobs under the same lock as downloads and fetches a replacement if their contents differ. **/model** lists installed models offline. The sidebar and footer show the model name and quantization. The saved profile retains the model repository, revision and filename for Hub selections.

To use a particular build, open **/providers → your local llama.cpp connection → Edit connection** and set **llama-server executable**. Paste an absolute path or a path starting with `~/`. All agents using the connection share this setting. Clear the field to use the launch environment’s `ROOMKIT_LLAMA_BINARY` override or, when it is unset, the managed runtime.

A fresh project can also start with `--provider llamacpp --model /path/to/model.gguf` or a cached quantization with `--provider llamacpp --model owner/repository:Q4_K_M`. Each local server listens on loopback. Local agents default to a 16,384-token context. If a request exceeds the window, the status names the context limit. The notice and **/diagnostics** include the requested and available tokens when both appear in the llama.cpp error message. Set **/model → Agent context capacity** (for example, `128K` or `131072`) to change the llama.cpp window for this agent. Each GGUF it uses inherits that setting, including in existing conversations. Choose a size the model and available memory support, then resend the message. **/compact** reports when its estimate still fills the local window. Choose a model that supports tool calls and a context size that fits the machine.

The default llama.cpp output budget is 4,096 tokens per generation, including reasoning.
Set **Output budget (advanced)** in **/agents** to give the model more room to answer.
Set **Reasoning budget (advanced)** on a llama.cpp agent to limit the tokens
spent thinking within that total. For example, use 2,048 reasoning tokens with an
8,192-token output budget. Enter the numbers as `2048` and `8192`. The limit
applies per generation, including tool rounds, on templates that support reasoning
budgets. Leave the field empty to use the server default, or enter `0` to request
that reasoning be disabled. For a new project the same settings are available as
`--thinking-budget` and `--max-output-tokens`.

### Sampling and thinking for a GGUF

In the desktop app, open **Settings → Agents → your agent → Model → Advanced GGUF settings**. In the terminal, the same fields are in **/agents → your agent → Edit agent**. Use **/model → GGUF generation settings** for the current conversation's model. Settings are saved for that agent and exact GGUF. Switching back to a GGUF restores its values. Leave numeric fields empty and switches on **Model default** to clear overrides.

Qwen4-35B-A3B recommends these two configurations. Enter the values for the mode you want. Changing effort alone keeps the sampling values you entered. [Qwen4 model card](https://huggingface.co/Qwen/Qwen4-35B-A3B#api-usage)

| Setting | Thinking | Non-thinking |
| --- | --- | --- |
| Model reasoning effort | `high` | `off` |
| Temperature | 1.0 | 0.7 |
| Top P | 0.95 | 0.80 |
| Top K | 20 | 20 |
| Min P | 0.0 | 0.0 |
| Presence penalty | 0.0 | 1.5 |
| Repetition penalty | 1.0 | 1.0 |

Qwen4 also accepts `low` and `xhigh`. **Preserve thinking** controls whether its template keeps earlier assistant reasoning supplied in the prompt. An effort explicitly set on the agent or in the conversation overrides the GGUF's effort. Use `/effort off` to turn thinking off for the current conversation on a model with a thinking switch. Other templates and llama.cpp builds may support different controls.

For a new project, use `[provider.llama_generation]` in the TOML passed to `--config`. The example configuration lists the field names. Existing agents use their saved settings.

An incomplete local generation leaves an explanation in its conversation.
**/diagnostics** records the requested reasoning limit, total output budget,
reported finish reason, and output usage when available.

CodeLALA v1 and Olala v1 mini use a dedicated OVH llama.cpp build. On first use, Code builds a pinned source revision with Git, CMake and a C++ compiler. Linux builds use CUDA when its toolkit and an NVIDIA device are available. The executable lives under the user's RoomKit Code data directory in `runtimes/ovh-llama.cpp/<revision>/bin/`. Code launches it by absolute path. To supply a compatible build yourself, set **llama-server executable** on the connection.

## Voice conversations

In the terminal and desktop window, you can talk and type in the same
conversation. The voice agent handles small talk and asks the coding agent selected
in **/agents** to answer project questions or work on files. Select a coding
agent there before your first call. It can use a different provider from the
voice agent.

### Start your first call

1. Launch `roomkit-code` in your project or `roomkit-code --gui` for the desktop window.
   Both use the same saved voice profiles and audio devices. From a source checkout,
   `cargo run --locked -- /path/to/project` opens the terminal. For the window, run
   `make gui` followed by `./desktop/target/debug/roomkit-code --gui /path/to/project`.
2. Open **/voice settings → Provider connection** and select a saved **Google Gemini**
   or **OpenAI API** connection. To create one here, choose **+ Add API connection**,
   select the provider type and enter its API key. The official providers supply
   their own API addresses. Save with **Ctrl+S** and select the new connection.
   When switching providers, choose the realtime model and its speaking voice.
3. In **/voice settings**, choose **Microphone** and **Speaker or headphones**,
   or leave each on **System default**. Allow the terminal to use your microphone
   if your operating system asks. Local WebRTC echo cancellation uses the speaker
   output as a reference, so you can interrupt a reply while using speakers.
4. Press **Ctrl+G** to start talking. The same shortcut ends the call and keeps
   your typed draft. You can also enter **/voice** to start and **/voice stop**
   to hang up. On desktop you can click the waveform to start and **End voice**
   to hang up. Closing the window also closes the microphone.

### Choose a voice agent

Open **/voice settings → Voice agents → + Add voice agent**. Choose the saved
provider connection, realtime model and speaking voice, then name the profile
and press **Ctrl+S**. This selects it for your next call. Open an existing
profile to change its settings or choose **Select agent**. Profiles and audio
devices are shared across projects on this machine.

| Voice agent | Connection in **/providers** | Example selection |
| --- | --- | --- |
| Gemini Live | **Google Gemini** with a Gemini Developer API key | **Gemini 4 Live**, **Gemini Live 1** or **Gemini Live Duplex 1** with **Kore** |
| GPT-Live | **OpenAI API**, or an OpenAI-compatible endpoint serving `<API base>/live/sessions` | **GPT-Live 1.1** or **GPT-Live 1.2** with **Brise** |

Both reuse the key stored in the selected connection or the environment variable
named there. If you use ChatGPT or Google sign-in for coding, choose an API key
connection for the voice agent.

### Talk, type and interrupt

Gemini Live Duplex 1 lets you speak while the agent replies. It supplies its own
live captions. Choosing Duplex turns off the separate transcription stream.
The call starts with recent room history. During the call, typed updates stay
in chat and a notice appears on the first unsent update. Speak the update or
restart voice to refresh the history. You can still delegate coding work by voice.

Gemini 4 Live and Gemini Live 1 may return their first words after you pause. To see a preview while
speaking, open **Voice settings** with your Gemini profile selected and turn on
**Live microphone captions**. From the next call, microphone audio also goes
to Gemini Transcribe using the same API key. This stream is billed separately
and defaults to off. The voice agent supplies the transcript saved in the room.

Your provisional words appear in italics in the composer. When the provider
finalizes the utterance, the transcript appears as your message. You can type
while the microphone is open. Voice replies stream into the conversation.
The waveform and **Gemini Live · audio** or **GPT-Live · audio** label identify replies played through
the speaker. When an interruption cuts playback, the transcript is marked
**interrupted**. GPT-Live waits for two letters or digits in your transcript before
cutting local playback. A single character still appears in the conversation.
In the terminal, consecutive speech fragments from one speaker share a bubble.
Nonverbal cues such as *[chuckle]* retain their spelling and do not interrupt playback on their own.
A change of speaker or a cut starts a new block. The stored transcript keeps each original fragment.
After an interruption, you can ask the voice agent to continue.

For example, say “Write a Hello World in Rust.” The coding agent works in
the current room with its usual tools, permissions and approvals. Code,
commands and tool output appear in the transcript. The voice agent can acknowledge
the request and speak a short summary. There is one delegated coding request
at a time. To steer that request while it runs, type a correction in the same
conversation. Hanging up leaves the coding turn and any approval on screen.
Desktop tabs stay locked during a call. Switching conversations from the terminal or changing the selected coding agent closes the microphone.

The terminal exit report lists voice calls separately from coding-agent tokens and
task costs. GPT-Live reports cumulative session seconds. For the official OpenAI
GPT-Live 1 and 1.1 WebSocket endpoints, the estimate uses the active rate of
$0.05 per minute. When provider seconds are unavailable the report labels the
locally measured connection duration. Gemini Live reports input and output tokens
for the conversational session. Additional Gemini Transcribe usage appears in your Google API billing.
Custom endpoint prices and charges without sufficient usage detail are shown as
unavailable. Earlier conversations show their saved fragment counts.

### What is shared and what to check

The voice provider receives microphone audio and recent conversation text.
Opening a call includes up to 16 recent messages, with up to 1,500 characters
of message text each. During the call, typed messages and coding results also
provide context. Finished transcripts are saved in the room history so you
can resume by keyboard. The project's `UserPromptSubmit` hook can decline a
spoken submission before it reaches that history or starts coding work.

If the call cannot start, the notice identifies the selected model and voice
when the realtime service reports an error. For authentication or credit
errors, check the selected connection and its API project's billing. For an
unavailable input or output device, select a connected device or **System
default**. Settings changes apply to the next call. You can keep typing while
you resolve a voice issue.

## Providers and agents

The voice agent reuses these saved API connections. Configure named
voice profiles and audio devices in **/voice settings**.
See [Voice conversations](#voice-conversations).

**/providers** manages connections shared across your projects. Add a name, provider type, API
base URL, timeout and authentication: no key, a stored key, or a named environment
variable. Stored keys live in a private local file (0600), not an OS keychain;
secret fields are masked, never prefilled, never echoed in diagnostics and never
stored in chat history. Leaving a stored-key field blank preserves that key.
Choosing another authentication mode removes the stored key from that profile.
Saving a new connection lists the models it serves, and choosing one opens the
form of an agent using it; **Test connection and list models** lists them again.
The listing is a bounded `GET /models` request (`/v1/models` for Anthropic and `/v1beta/models` for Gemini) with
no redirects; it sends no conversation. Each list of models for a new agent ends
with **Type a model ID**, for a model it does not show. Some compatible servers do not implement
discovery: the connection is saved all the same, and the model's ID is typed in
the agent's form. Subscriptions have their own entries:
[OpenCode Go](#opencode-go) and [Sign in with ChatGPT](#sign-in-with-chatgpt).

**/model** lists the models of the current agent's connection and switches the
agent to the one you choose, in the conversation you are in; `/model <model-id>`
sets one by its ID, listed or not. The agent keeps its other settings, the
context capacity included, and the conversation. Its own model, which a new
conversation starts with, is set in its form in `/agents`.

In **/agents**, **+ Add agent** asks for the connection when there are several,
lists that connection's models, then opens the form of an agent using the one
you choose. An agent's **Change model** lists its connection's models and opens
its form with the one you choose, its other settings unchanged.

**/agents** manages the interlocutors. Each has a stable ID, display name,
provider, model, optional context capacity and output limit, additional instructions, selected
tools and a **Scope**. A **Global** agent, the default, is available in every
project: a new project opens with the global agent used last, ready to write.
A **This project** agent exists only in its project. Changing the scope moves
the agent. A project sees an ID once; an ID another project uses for its own
agent cannot become global, and a new agent's default ID avoids those. A global
agent's provider, model, instructions and tools are shared; its MCP servers and
enabled skills stay each project's choice, because servers are configured per
project. Deleting a global agent removes it from every project; a project that
was using it opens a new conversation with another agent it can use. A new
global agent never inherits the choices a project kept for an earlier one with
the same ID.

On the desktop **Agents** page, click an agent or its pencil to edit it. The check
activates the agent in this conversation, and the trash button opens a deletion
confirmation. RoomKit generates an internal UUID when you create an agent.
Existing agents keep their IDs.
**General** contains the name, scope, description, delegation guidance and instructions. **Model** contains the
connection, model capabilities and token limits. Use **Choose model** to search
the models available on that connection. **Open model library** takes you to
model downloads. If you changed the form, **Save and open model library** saves
your edits first. In **Tools**, search by name,
tool ID or group and check the tools the agent can use. The selection persists
when you change the search or switch tabs. **Save** applies all three tabs.
In the terminal, enter comma-separated tool IDs in **Tools**. An empty selection
creates an agent without tools. Saving an agent also selects it. Selection and configuration
wait for the current execution to finish. The selected agent's
name/model appear in the footer, and only that agent receives the next message.
The conversation remains shared, with stable authorship for previous messages;
selecting a different provider can therefore send existing conversation context
to that provider. This version does not orchestrate simultaneous responders.

Each conversation keeps the agent selected in it. Selecting an agent changes the
conversation you are in, and the agent a new conversation opens with at the next
launch; it never changes another conversation. Resuming one, with `/resume` or at
launch, shows its own agent: its history does not reach an agent, or a provider,
selected elsewhere. `/new` starts with the agent of the conversation you leave.
A conversation stored before its agent was recorded keeps the agent that worked
in it last. If a conversation's agent was deleted or cannot be configured, the
conversation still opens and says why nothing can be sent, until you select an
agent there; no other agent takes its place. Deleting the agent of the
conversation you are in switches that conversation to the agent the confirmation
names.

A conversation also keeps the model and the reasoning effort its agent runs
with. `/model` and `/effort` change them in the conversation you are in and
nowhere else: not in the agent's other conversations, nor in the agent's own
model and effort, which a new conversation starts with and which its form in
`/agents` sets. Saving that form with another model or effort also applies them
to the conversation you save it from; the agent's other conversations keep
theirs. A conversation stored before it kept these settings keeps the model of
its agent's last answer there. If the model a conversation keeps cannot be
configured any more, the conversation says so and sends nothing until you choose
one with `/model`: it never answers on another model. A delegated task runs with
its agent's own model and effort.

Forms use **Tab / Shift+Tab** for fields, **Left / Right** for choices,
**Alt+Enter** for multiline instructions, **Ctrl+U** to clear a field,
**Ctrl+S** to save and **Esc** to cancel. Invalid values retain your draft.
Existing IDs cannot be renamed because they identify authors and references.

Connections and global agents are stored in `connections.json` and
`agents.json` under the user state directory; project agents, a project's MCP
and skill choices for global agents and its selected agent live in
`projects/<workspace-path-hash>/agents.json`. Agents created before global
agents existed stay in their project. Files are versioned, private and
replaced atomically; conflicting connection edits from another process are
refused instead of overwritten. To apply a connection or a global agent changed
by another project, reopen `/agents` and select the agent again. Profile files
are outside the source tree and are never loaded from project instructions or
model output.

### Delegation

An agent can hand a task to another agent of the project, project or global,
with `delegate_task`. Each turn's application instruction lists the agents it
can choose by ID and name. In **/agents**, fill in **Description** with a
short introduction to the agent and **When to delegate** with the tasks it
handles. Both fields are optional and accept multiple lines, up to 512 bytes each. Simon’s description could be
“End-to-end test developer specializing in Playwright” and his delegation
guidance “Write browser tests and investigate flaky E2E runs”. The conversation
agent can then answer “Who handles our browser tests?” directly from the list.
Use **Instructions** for how Simon should do the work. The list shared with
other agents includes only his public profile details.

A task for the conversation agent itself or for no configured agent is
refused. The other agent works in a conversation of its own, in the
background, while the first goes on; when it is done, the first agent says its
result, or that it failed, in a turn of its own. `task_status` lists the
conversation's tasks and `cancel_task` stops one. Each task sets its agent up
from its current connection, skills and MCP servers, so an edit since applies,
whether or not the agent was ever selected. The other agent cannot hand its
task on for now: what it handed on would come back to it after its own task
ended, never reaching the conversation. A `--prompt` launch offers no delegation:
it ends with its turn, before a task could end.

The other agent reads the task and the `context` it was handed, a JSON
object, not the conversation. It works under the conversation's mode: in Ask
what needs an approval asks you, in Yolo it can change files and run commands,
in Plan it plans. Its conversation belongs to the one it was handed the task
in: `/resume` does not list it.

An approval it needs comes to the view you are in, named after the agent. Esc
refuses that one action and the agent goes on; `o` opens its room. It waits
five minutes, like any card, and stopping the task withdraws it.

The status line says when a task starts and how it ended, and its end leaves a
line in the conversation that asked for it. The sidebar's
**Tasks** lists the conversation's tasks that run, then the latest ended,
with how long they ran and what they consumed. In the desktop app, click a task
under **Details → Tasks** to enter its room. The footer opens a single active
task directly. With several tasks, it opens the overview. Each row shows the
assignment and status, including the worker or queue reason when available.
Choose **Back to conversation** at the top of a task room to return.

In the terminal, **/tasks**, a click on a task,
or the footer's **Tasks** status, which F6 opens while no process runs, show
the conversation's tasks, those their agents handed on included: every one
that runs, and the latest ended, those of earlier launches too. Open one to
see its agent, state and the task it was given, then its conversation as
text, refreshed each second while it runs: what its agent said, and each tool
it called with how the call ended or that it still runs. **Stop task** cancels
one that runs: its agent stops, and the agent that handed it over is told it
was cancelled. Closing the application stops the tasks that run, and Ctrl+D
says so first, as for processes.

**Open its conversation** in `/tasks`, or Alt+Right and Alt+Left with an empty
composer, move the view into a task's room and back. From a task's room, `/back`
or **Back to the conversation** in the sidebar or `/tasks` returns directly. Alt+arrows go around the
conversation and the tasks that run; the conversation's agent keeps working
meanwhile. There you follow the agent as it works, and Esc stops its task. What
you write while it works reaches it at its next step, and its result still
goes to the agent that handed the task over. Once its task ended you can keep
talking to it: what you say stays in its room, and the agent that handed the
task over is not told.

What a task consumed is read when it ends, at the price of its agent's own
model: the footer and the sidebar then show the conversation's own cost and
its total with its tasks, `≈ $0.42 · total ≈ $1.30`, and the exit report totals
the conversation before giving each agent's part. The total reads partial when
it lacks something: a task with no price or in another currency, one stopped
before its usage was whole, one a crash left unfinished, or at exit one still
running.

## Experimental Linux executor

A session started with `--remote-worker GROUP` offers one additional delegation
target, `remote-linux`. Its model and workspace tools run in the worker
process. Ask the conversation agent to delegate a task to that ID. Open
the child room with `/tasks next`, use Esc to stop its running task and
`/back` to return. The parent receives the result. Keep both processes running.

**Try it without a model account.** From this branch on Linux, with Python 3
and Docker available, run:

```sh
cargo build --locked
python3 scripts/check-remote-worker.py --interactive
```

The demo starts a private loopback Redis, two temporary workspaces and a local
HTTP server simulating both models. Send `Check the remote workspace`, refuse
the first write with Esc and allow the second once with Ctrl+Y. Then send
`Start the second task`, open its room with `/tasks next`, cancel it with Esc
and return with `/back`. Omit `--interactive` to run the checks automatically,
including Plan mode and a worker disconnect.

**With your own workspaces and models.** Give both processes access to the
same trusted Redis server and choose a group unique to this workspace and
session. For example, on each host set `ROOMKIT_EXECUTOR_REDIS_URL` to
`redis://127.0.0.1:6379` when Redis is local or forwarded there. A group
isolates key names only. Anyone with write access to the broker can act as
a room owner or worker. Across machines use a private authenticated Redis
over TLS or an SSH tunnel. Supply credentials through the environment.

```sh
# On the Linux worker, from its own checkout.
roomkit-code . --serve-worker project-demo

# On the developer's workstation, from the project.
roomkit-code . --remote-worker project-demo
```

Each process uses its own saved model connection. For a fresh workspace
supply `--model` and `--base-url` on that host. The worker takes its selected
profile's model, instructions and selected file tools (list, glob, grep,
read, code outline, diff, edit, write and patch). It can also page a stored tool
result. Each call requires a live permission decision from the owner. The
owner runs its pre-tool hooks. Post-tool hooks currently cover local outcomes.

Use one worker per group. Supply a checkout containing the files it needs.
Edits stay in that checkout. Shell jobs, skills, MCP, automatic checkout and
placement by resource or OS are outside the single-worker mode.

## Experimental executor pool

**The remote executor pool is an opt-in beta.** An executor is a
`roomkit-code` process that runs a delegated agent in its own workspace on
Linux or macOS. The coordinator chooses a worker that meets the task’s
requirements and reserves a slot on that executor instance. If the worker
disappears after it accepts a task, check its workspace before starting the
task again. File changes stay in that worker’s checkout.

When upgrading a pool from the earlier beta, finish active tasks and update
coordinators before workers. Earlier coordinators look for a routing hook
that newer workers no longer advertise.

Open **Settings → Executors** in the desktop sidebar or type `/executors` in the terminal. Choose **Configure this workspace** on each machine. The scheduling settings control work sent from this workspace. The worker settings apply when this machine runs `roomkit-code --executor`.
Use the same workspace and `--state-dir` that its coordinator or worker will use.

1. On the coordinator, turn **Schedule remote tasks** on, choose a group and
   enter the Redis URL. Press Ctrl+S to apply the settings in the open conversation.
   Finish or cancel pending remote tasks before switching pools or turning scheduling off.
   If the new Redis connection fails, the previous settings stay active.
2. On each worker, configure its connections in `/providers` and its models
   and tools in `/agents`. In `/executors configure`, enter the same group
   and Redis connection, a unique worker name, labels such as `role=review`,
   the number of slots and the local profiles to expose. Enter names or IDs in the order you want. The first profile
   is the default. Leave scheduling off for a worker-only workspace.
3. Start `roomkit-code . --executor` in that workspace. After editing a worker
   configuration, restart its process. Look up its active profiles and slots
   in the coordinator's `/executors` panel.

The URL field is masked. A blank entry keeps a saved URL and a single `-`
clears it. `ROOMKIT_EXECUTOR_REDIS_URL` overrides the saved URL. Pool settings
are private to this machine and workspace. To change settings while the broker
is unavailable, open `roomkit-code . --local`. Unattended `--prompt` launches
use local agents. Existing service scripts can use explicit groups and worker
flags as shown below. Explicit `--serve-pool` uses the CLI worker options.

Use one Redis group for the owner and workers that may handle its tasks.
Start these processes in their respective checkouts, with the same trusted
broker configuration as above. Give each worker a unique, stable name.

```sh
# In a macOS terminal, using the native roomkit-code binary.
roomkit-code . --serve-pool project-demo --worker-name laptop --worker-label role=review

# On the Linux workstation.
roomkit-code . --serve-pool project-demo --worker-name workstation --worker-label role=general
roomkit-code . --executor-pool project-demo
```

Open **Executors** to see which machines are online, busy or offline. Filter by machine name, OS or placement label. Select a worker to inspect its capacity, checkout and agent profiles. Offline machines show their last reported capacity.
The worker details include its RoomKit Code version, absolute workspace path, CPU load,
available RAM and profile models. Older workers can omit the workspace and version. Select a profile to see its tools. Ask “Which executor machines are in this
pool?” in the parent or a worker conversation. The agent can use `list_executors`
to read the same live inventory. If that tool is unavailable in the conversation,
ask the user to check `/executors` on the coordinator. The `remote-linux`
delegation target can use both Linux and macOS workers. A native Apple Silicon worker reports
`macos/aarch64`. A Linux container on the same Mac reports Linux and can
declare its physical host with `--worker-host-os macos`. Placement uses the
execution OS. On macOS, the worker samples CPU utilization and load with
`iostat` and estimates available RAM from free and inactive pages in
`vm_stat`. Linux workers cap available RAM at their visible cgroup v2 limit.

For a request such as “Review the changes on macOS with this model”, call
`list_executors` to find an online worker that exposes the requested model
and tools. Use its exact profile ID in `delegate_task`. For example, if the
inventory lists a macOS profile named `reviewer`, delegate with these arguments.

```json
{
  "agent": "remote-linux",
  "task": "Review the changes in this checkout.",
  "context": {"executor": {"os": "macos", "profile": "reviewer"}}
}
```

If several workers expose the same profile ID with different models, use the
execution OS or placement labels from the inventory to narrow the match.

### Give a pooled worker an image

Stage a trusted PNG on the worker before delegating. From a source checkout
on that machine, use the worker’s state directory and workspace and the
**parent** conversation ID. Start the worker at least once first.

```sh
python3 scripts/stage-executor-png.py --state-dir "$STATE" --workspace "$PROJECT" --room main --png screenshot.png
```

Pass the printed reference in the delegation’s `context.executor.attachments`
array. Choose a worker that has the image and a profile with vision. Each task
accepts up to four distinct `worker-png://` references. The size limit per PNG
is 4 MiB and 16 million pixels. Commit-test tasks cannot use staged images.

Redis carries the references. The worker resolves them locally when preparing
the model request. The model provider receives the image. Other tasks under
the same parent can use that reference on this worker until you revoke it.
A missing image is reported as unavailable. Staging never copies chat uploads.
To remove a staged file, repeat the command with `--revoke "$REFERENCE"` in
place of `--png screenshot.png`. This leaves previous model requests intact.

### Follow up with a worker

Every delegation returns a `child_room_id`. From the parent session, pass that
value directly to `send_message`, for example
`{"to":"api::task-1234","text":"Which migration did you review?"}`.
Use `list_sessions` to find the same address later by the assignment text and
status. Two tasks on one executor have separate conversations. No session group
is required for these exchanges.

The parent can continue working while it waits. A running worker receives
the question in its current turn. After handback, the same session answers
in a new conversation turn with its existing history and permissions. Its
`send_message(reply_to, text)` reply reaches the parent. Ordinary chat in the
worker session stays private, and the recorded task outcome stays unchanged.
A queued task can receive a message once its worker starts. Both owner and
worker need a version with session replies for this exchange. For an older
assignment that predates saved placement, the owner needs an explicit worker
target to continue after handback.

An executor uses its own tool-round limit. Set `--max-tool-rounds N` on the
worker or set `[agent] max_tool_rounds` in its configuration. One round can
include multiple tool calls. If the worker reaches the limit, its task fails.

To expose several agents, configure them with `/providers` and `/agents` in
the worker's workspace and state directory. Start one process with their IDs:

```sh
roomkit-code . --serve-pool project-demo --worker-name laptop --worker-slots 1 \
  --worker-profile coder --worker-profile reviewer
```

The first listed profile handles requests without a profile constraint. With
no flags, the worker serves its selected profile. All exposed profiles share
the checkout and slot limit. Each uses its own connection, instructions and
selected workspace tools. Restart the worker to apply profile changes. Unknown or
duplicate profile IDs prevent registration. Inspect the IDs, models and tools
with `/executors` or `list_executors`. For example, ask the owner to have
the `reviewer` profile read a file on macOS. The delegation context is
`{"executor":{"profile":"reviewer","os":"macos"}}`. If no online worker
exposes that profile, the task waits for one.

To run Rust tests on the worker, add `cargo_test` to the coding profile's Tools
field in `/agents`, save it and restart the executor with the same workspace,
state directory and profiles. Put Cargo on the worker service's `PATH`.
The tool runs `cargo test --manifest-path Cargo.toml` in the workspace root or
a crate directory supplied as `cwd`, with a two-minute timeout. The result
includes the exit code, stdout and stderr. Tests and build scripts run with the
worker user's permissions. Plan blocks the call, Ask requests approval in the
parent conversation, and Yolo runs it directly. A reviewer with file-reading
tools can inspect the change after the tests. Each assignment records the
machine, local profile and model in the parent conversation.

Each placement constraint is optional. For example, add `"labels": {"role": "review"}`
or `"min_ram_mib": 512` inside `context.executor` when the task requires it.
The scheduler filters online workers by execution OS, profile,
exact label values, available memory and free slots, then chooses the lowest
load per CPU. A worker accepting general tasks can have labels of its own.
A task waits until a matching slot opens. Other eligible tasks can run in
the meantime. Choose **Task placements** in `/executors` or open
`/executors tasks` to see the reason for waiting and the assigned worker.
The owner holds the queue in memory, so keep its session open. The pool shares
the single-worker file tools and permissions. Each checkout belongs to its
worker. A label describes a worker and does not install software or add tools.

To exercise overlapping tasks locally with two workers and scripted models, run
`python3 scripts/check-executor-pool.py` after `cargo build --locked`.

For peer questions and tests at a shared Git revision, see
[Developing across executor workspaces](#developing-across-executor-workspaces).

## Docker sandbox for an executor

From the RoomKit Code checkout, start a pool worker in a container that sees
a private copy of your project and nothing of the host. This requires Docker
Compose 2.24 or later with BuildKit, Bash, Git, and a tool-capable
OpenAI-compatible model server reachable from the container. For example,
with a server listening on port 8080 of your machine:

```sh
WORKER_REPO=/path/to/your/git/project \
ROOMKIT_BASE_URL=http://host.docker.internal:8080/v1 \
ROOMKIT_MODEL=your-served-model make docker-executor
```

The image carries the published release binary for the version in the
checkout's `Cargo.toml`, verified like `install.sh` does. Set
`ROOMKIT_CODE_VERSION` to use another published release. The worker runs in a
distroless image with no shell, package manager or Git, as the non-root user
65532, on a read-only root filesystem, without Linux capabilities and within
`WORKER_MEMORY` (2 GiB by default). Redis listens on the host's loopback only.

`WORKER_REPO` defaults to the current repository. The helper imports its
committed Git history into a private volume, then starts Redis and the worker.
The first import checks out the project's current commit. Later imports make
new commits available for pinned tests and preserve edits in the worker's
checkout. Uncommitted host files stay on the host, and the worker's edits stay
in its volume. To advance the worker's checkout too, run
`docker compose run --rm --entrypoint git seed -C /workspace/project switch --detach refs/roomkit/incoming`
while the worker is idle.

Start the coordinator using the Redis address printed by the helper:

```sh
ROOMKIT_EXECUTOR_REDIS_URL=redis://127.0.0.1:6379/0 roomkit-code --executor-pool project-demo
```

Open `/executors` to see `linux-worker` with the label `role=linux-test`.
Delegate to that worker to inspect and edit its checkout.

For pinned Rust tests, the worker needs Git and Cargo. Export
`COMPOSE_FILE=docker-compose.yml:docker-compose.tools.yml` before running
`make docker-executor` and every later `docker compose` command: the worker
then runs a Debian image with Git, Rust and a C compiler, still as user 65532,
with a writable root filesystem and 4 GiB by default. rustup installs a
toolchain the project pins. Open
`docker compose run --rm --no-deps worker /workspace/project --local`,
add `cargo_test` to the Code profile in `/agents`, save, and exit.
Run `docker compose restart worker` while idle to publish the updated profile.
The coordinator can then request a Linux test at the printed commit SHA.

Use `docker compose logs worker` to inspect startup and `docker compose down`
to stop the stack. The named volumes retain the checkout and worker settings;
`docker compose down --volumes` removes them. Set `REDIS_PORT` to use a
different host port, `WORKER_GROUP` to change the pool name on both ends, and
`WORKER_NAME` or `WORKER_LABEL` to describe the worker. On a Linux host,
`make docker-check` runs both setups end to end with scripted models.

## Developing across executor workspaces

Use the parent conversation to coordinate the agents on different machines.
Each agent receives its task and the context the parent supplies. Its result
comes back to the parent, which can pass a finding to the next agent. For
example, ask a reviewer on macOS to propose test cases in Plan mode. Once you
choose a case, ask the parent in Ask mode to send the agreed case to the Linux
coding profile. A proposal by itself starts no tests. You can open an active task in
`/tasks` and clarify its instructions yourself.

Two running executor tasks with the same parent can also consult each other
through the coordinator (beta). For example, ask “Have Linux investigate the
failure. While it is working, have the macOS reviewer ask Linux which command
reproduces it.” The parent sets `"consultation": true` inside
`context.executor` on both tasks. It delegates the investigation first, then
passes the returned task ID in the reviewer's task or context. Choose profiles
advertising `ask_peer` and `answer_peer` and enough slots for both tasks to run.

The reviewer calls `ask_peer` with the Linux `task_id` and a `question`. Linux
reads the question at its next model step and calls `answer_peer` with the
supplied `question_id` and its `answer`. The reviewer receives the answer as
its tool result. The parent conversation shows the machines, task IDs,
question and reply as terminal notices. The reviewer can include the answer in
its normal report to the parent agent. Each turn takes part in one open
consultation at a time.
The requester waits up to 60 seconds. A queued or finished peer cannot answer.
For sequential work, the parent can pass a completed task's findings to the
next one.

Consultation is available in Plan mode. A peer reply supplies information.
Any subsequent test or edit goes through the task's usual permission checks.
Delegating new tasks remains the parent's responsibility.

Use the following workflow to compare test results on two machines.

1. **Choose the revision.** Commit the changes you want tested on your feature
   branch and make the commit available on a remote both machines can fetch.
   Copy the full SHA from `git rev-parse HEAD` into the parent conversation.
   A branch can move between two test runs. Uncommitted changes on the
   developer's machine stay there.
2. **Make the commit available on each worker.** Open the worker details in
   `/executors`. A Git workspace reports the repository path, branch, HEAD
   and clean or dirty status. The sample refreshes about every 30 seconds.
   In each worker repository, fetch the feature branch if necessary. For
   example, run `git fetch origin feature/parser-fix`. The worker can stay
   on its current branch with local edits.
3. **Delegate one test per platform.** Select a profile that offers
   `cargo_test` on a worker that supports commit tests. Ask the parent
   “Test commit <full SHA> on Linux and macOS and compare the results.”
   The parent submits each task with `context.executor.test_commit` set to
   the same full SHA, plus `os` and any required profile or labels.
   The worker calls `cargo_test` with that SHA as `commit` and an optional
   workspace-relative crate directory as `cwd`. The parent checks the
   requested SHA before authorizing the call. Plan blocks it, Ask presents
   it for approval, and Yolo runs it directly.
4. **Compare the evidence.** Each call creates a private local clone that
   borrows the worker repository's Git objects, checks out the commit
   detached, verifies HEAD and runs Cargo. The report includes the verified
   SHA, execution OS and architecture, duration in milliseconds and Cargo
   result. The placement identifies the worker, profile and model. A
   missing commit yields an error before Cargo starts. Compare the reports
   for the same SHA and check the exit status of each run.

A commit-test assignment allows Cargo at the pinned SHA, pool inventory and
stored-result reads. The parent can also enable consultation on that assignment. The clone is temporary and each Cargo call starts fresh.
Git preparation uses objects already present on the worker. Projects needing
submodules, Git LFS content or uncommitted inputs should use a separately
prepared checkout. Tests and build scripts run with the worker user's
permissions and can use its installed toolchain and dependency caches.

For file review at a specific revision, prepare a dedicated checkout with
`git worktree add --detach ../review <full-sha>`, start a worker in it with
a unique label and select that label. Ordinary file tools use the worker's
configured workspace.

For a task that writes code, give each concurrent writer its own writable
branch and checkout. From a terminal in the worker's checkout, inspect and
commit its edits, then share that commit through Git before handing the
review to an agent on another machine.

## Tools and persistence

Use **/tools** to browse the capabilities actually registered by the application,
with filtering and their tool descriptions. Selecting an entry only reports its
availability; it never invokes the tool or contacts the model. This catalogue
and the tools the model is given are derived from the same selected toolsets. Resuming keeps conversation history, but older assistant claims about
missing tools do not change the currently registered capabilities.

New agents start with these workspace tools.

| Purpose | Tools |
| --- | --- |
| Explore and understand | `code_outline`, `list`, `glob`, `grep`, `read` |
| Compare and change files | `diff`, `write`, `edit`, `patch` |
| Run commands and tests | `shell`, `run_tests` (executable + arguments, exit status and 15-line output tails) |
| Public web sources | `web_search`, `web_fetch` |
| Persistent commands and stdin | `process_start`, `process_status`, `process_read`, `process_write`, `process_stop` |
| Recover long output | `output_read`, `output_forget` |
| Maintain plans | `plan_create`, `plan_read`, `plan_list`, `plan_update`, `plan_delete` |
| Read this guide | `docs_search`, `docs_read`, `docs_list` |

Choose each participant’s tools in **/agents**. See [File access and conversation
scratchpad](#file-access-and-conversation-scratchpad) for file approvals and optional tools.

`docs_search`, `docs_read` and `docs_list` give agents this guide, for the
installed version. The user guide is embedded in the binary, split into one document
per `##` section and written once per content revision under
`<state-dir>/docs/<revision>/`; earlier revisions stay for other running
versions. Search matches literal terms, all required, and returns one excerpt
per document; a read page holds up to 16 KiB. The guide is read-only reference
data: its tools run without approval, also in Plan mode, and it never grants a
tool or a permission. Only this local guide is served for now; project
documentation is not indexed.

`web_search` uses **Exa's anonymous service**, independently of the model's
provider; no API key or model credential is sent to Exa. Availability and rate
limits belong to that service, with no silent fallback. `web_fetch` retrieves
bounded public HTTP(S) pages as Markdown/text without JavaScript (8 KiB content previews). Private
network destinations are refused by default, including redirects. Search queries
are sent to Exa; keep project secrets and private source out of queries. Retrieved
content is untrusted data. Web-service configuration in the UI is not yet exposed.

Returned pages and scans are bounded by the tools' defaults. A result past a
tenth of the agent's context capacity, between 5,000 and 16,000 estimated tokens
(four characters each), reaches the model as a preview of its first and last
lines; `read_stored_result` pages through the whole or searches it. A full
50 KiB page of `read` or `grep` passes whole from a capacity of 131,072 tokens;
an agent without a known capacity keeps the 5,000-token bound. Hidden files are
included and ignore files are not applied; choose a workspace appropriate to
share with the configured model. Filesystem tools check paths under the configured
root. Shell uses `/bin/sh -c`, or the `sh` of Git for Windows, with your user permissions; its initial
workspace directory is **not a sandbox**. It has closed stdin, bounded
output (the latest 16 KiB per stream in the immediate result, where a command
reports how it ended; a stream cut short keeps its full output in an archive
`output_read` pages through), a default 10-second runtime and a maximum requested runtime of 120 seconds, one hour in a `--prompt` launch.
Each command runs in its own session, without the terminal: a command that
prompts on the terminal fails at once.

Shell commands, persistent processes and `!` commands receive only part of your
environment: `PATH`, `HOME`, the user, shell, locale, time zone and temporary
directory variables, plus those development tools look for: `SSH_AUTH_SOCK`,
the desktop session (`DISPLAY`, `XAUTHORITY`, `WAYLAND_DISPLAY`, D-Bus) and XDG
directories, `TERM`, `COLORTERM`, the editors, the proxies (whose URL may embed
a password), the certificate bundles (`SSL_CERT_FILE`, `SSL_CERT_DIR`,
`NODE_EXTRA_CA_CERTS`, `REQUESTS_CA_BUNDLE`), `DOCKER_HOST`, `KUBECONFIG`, and
`CARGO_HOME`, `RUSTUP_HOME`, `JAVA_HOME`, `ANDROID_HOME`, `NVM_DIR`,
`VIRTUAL_ENV`, `GOPATH`. Every other variable, such as an API key exported in
your shell, stays out of commands (`src/command_env.rs`).

Add the variables your environment needs, for example those direnv, a Nix shell
or conda export: `--inherit-env 'LD_LIBRARY_PATH,NIX_*'`, `ROOMKIT_INHERIT_ENV`
(handy in an `.envrc`), or `inherit_env` under `[shell]` in the `--config`
file. The flag replaces the variable, which replaces the file; a resume command
repeats only the flag, so a resumed session reads the variable anew. A name
ending in `*` passes every variable with that prefix that is set when RoomKit
Code starts, except names that read as credentials (containing `KEY`, `TOKEN`,
`SECRET`, `PASSWORD`, `PASSWD` or `CREDENTIAL`, such as `ROOMKIT_API_KEY`); an
exact name passes as written. A lone `*` is refused. Each added variable is
readable by the agent's commands, and so by the model.

Persistent processes use pipes, not a PTY, and survive tool calls and profile
changes while the app runs. They default to a five-minute lifetime (up to one
hour), with eight retained jobs per session/agent and 32 total. Read stdout and
stderr with independent byte cursors (4 KiB pages per stream); `process_write` sends exact stdin text,
including any supplied newline, and can deliver EOF. Inspect partial
writes before going on. Stop unneeded jobs; `forget` releases a record, and
at a quota a new job replaces the one that finished first, any conversation's at the 32. The application closes remaining
processes on exit, but for an unattended launch (`--prompt`), which leaves them running.

Open **/processes**, press **F6** in the terminal, or click the **Processes**
status. Running commands show their conversation, agent and elapsed time.
Select one to follow stdout and stderr, browse 4 KiB pages or stop its group.
On desktop, copy the command or either displayed output page.
**Finished** lists retained results and their outcomes. Select a command there
or open `/processes ID` to read its output or remove it from history.

The monitor shows accessible conversations and works while the model is busy.
Esc returns to your draft. The running count disappears when the last job ends.
Open output refreshes once per second. Process records last for this app instance.

Shell and process tools share private temporary output archives, capped at 8 MiB
per stream, 64 MiB and 64 archives overall (16 per session and agent; past a limit the oldest
finished one makes room), with 4 KiB read pages. `output_read` pages an owned archive using byte
cursors; `output_forget` releases it. Check completeness and omitted bytes: these
are bounded copies, not a guarantee of lossless capture. Process and archive IDs
are scoped to the originating session and agent, survive reconfiguration, and
**do not survive restarting the app**, even when present in saved history. A
later run gives the same IDs again, so an agent's first turn in a resumed
conversation is told that the application restarted and that the processes and
archives of before cannot be reached; an agent without those tools is told
nothing.

**Ask is the default.** Each `write`, `edit`, applied `patch`, `move`,
`copy`, `make_directory`, `trash`, `shell`, `run_tests`,
`process_start`, `process_write`, `web_search` and `web_fetch` call waits for an
explicit decision. The panel shows exact arguments and the kind of action;
use PgUp/PgDn for longer details, **Ctrl+Y** to allow once or **Ctrl+N** to refuse.
Read tools, `diff`, patch previews, process status/output, the engine's stored
results (`read_stored_result`), plan and guide tools, skill activation, stopping
owned jobs and releasing owned archives do not need approval. Requests expire
after five minutes; disconnecting refuses pending actions. Actions too large to show in full
(64 KiB of approval detail) are refused and must be split.

Approval requests use a filled decision card. Use Up/Down and Enter or click
**Allow once** / **Deny**; Ctrl+Y and Ctrl+N remain available. PageUp/PageDown
and the mouse wheel scroll the exact details, and Esc interrupts the run. The
composer draft is preserved while the card is open. Commands show the command
itself and its remaining parameters. A new card accepts an answer only after it
has been on screen for half a second, so keys typed for the composer never answer
it. A terminal too small to show the card asks to be enlarged.

A confirmed decision adds a compact history receipt naming the person, agent
and action. It is saved when the turn settles and returns with `/resume`.
Timeouts, disconnections and automatic Yolo actions never claim that a person
approved or denied something. Approval remains distinct from tool success.

An agent may ask you questions with `ask_user` when a decision is yours: up
to four at once, each with up to four options, and always a last row for your
own words. The card shows after any approval. **↑/↓** or a digit picks,
**Space** toggles on a question taking several answers, **Enter** confirms and
goes to the next question, then sends; **Tab** and **Shift+Tab** move between
questions, **Esc** closes them unanswered and **Ctrl+C** interrupts the run. As
on an approval, keys count once the card has been on screen for half a second.
The agent reads one line per question (`Database: Postgres`); closed
unanswered, it is told to go on with its best judgement. Asking needs no
approval, in Plan too. A launch nobody watches (`--prompt`) offers no such
tool, and a delegated agent puts its question in its task's result instead.
Herdr shows the session as blocked while a question waits.

Press **Shift+Tab** in the composer to cycle **Ask → Plan → Yolo → Ask**,
including while an agent is working. While an approval card is open, Shift+Tab
does not change the mode: decide first. The status line shows the host-confirmed
mode. `/mode ask`, `/mode plan` and `/mode yolo` select directly; `/mode` offers
choices. Changing modes preserves the draft and never starts a model turn. An
agent that is working reads the new mode's instruction at its next step.
Actions already dispatched are not revoked. Yolo permits subsequent selected
tool calls without asking; tool path, revision, timeout and size checks still
apply.

Each conversation keeps its mode: it opens in the mode it was left in, Yolo
included, at the next launch as when you come back to it with `/resume`. A new
conversation starts in the launch's mode: Ask, unless `--mode plan`,
`--mode yolo` or `[permissions] mode = "plan"` (or `"yolo"`) in an explicitly
loaded TOML file selects another. `--mode` on the command line also opens an
existing conversation in that mode, which it then keeps. A launch without the
terminal interface uses its own mode and leaves the conversation's as it was.
Project files never implicitly select a mode.

## Execution order and stale tool results

The agent can request independent tools in one response. Simple shell inspections
such as `cat README.md`, `ls -la` and `sed -n '1,40p' src/lib.rs` can run alongside
other reads. Commands with redirects, pipelines, substitutions or unrecognized
options run in order. Approvals still apply to each call.

Within one group of calls, file mutations, other shell commands, desktop actions
and mode changes wait for preceding calls and finish before later ones start.
Background jobs may continue running. A refusal or failure does not cancel the
rest of the group. A streaming model can start queries of the built-in guide
as soon as it finishes specifying them.

When calls overlap, **Tools** in the sidebar shows the number currently running.
Afterward it shows the peak count and elapsed time of the last parallel group,
from the first tool starting to the last finishing. Select it to open diagnostics.

In the terminal, an agent is told when a job it started in the background
ends (a process, or `server &` in `shell`), in a turn of its own or the one it
is running. A stopped job sends no notification. In an interactive session,
`process_read` waits at most five seconds per call. The job keeps running and
the agent can continue other work. Unattended runs can wait up to 120 seconds
per read.

When the agent has no other work while a job runs, it can call
`process_status` with `wait_for_exit=true`. A `process_id` selects one job.
Omitting it waits for the first of the agent’s current jobs in this conversation
to finish. A new message or the 120-second limit also returns control to the
agent. The result includes the latest state. A running job continues and its
output is still available. Ordinary status checks return immediately.

The agent can check the same job again as it runs. After three consecutive
groups with identical calls, outcomes and results, the agent receives a reminder.
After eight unchanged groups it must finish the turn. New instructions, a
different group, a changed result or a process wait lasting at least a second
reset the count. Tools marked as changing state keep a separate safeguard
against repeating the same change three times in a row.

When a file tool reports a change, the next model request marks affected
observations from this turn as stale. Scoped project instructions stay visible.
Previews and refused changes keep the observations intact. Shell commands and
external edits can also change files, so read the files again when in doubt.

## Desktop control with Cua Driver

Conversations on one host queue desktop calls by selected machine after
approval. Calls on different machines can proceed independently. After a
successful desktop action the model must refresh earlier window observations
from that turn before relying on them.

In **/agents → Edit agent → Tools → Computer use**, select
`computer_list_windows` and `computer_inspect_window` to observe a desktop. The first
returns visible window titles, application names and window IDs. The second
takes a window ID from the same desktop and returns its accessibility tree.
With **Image input** enabled on a vision-capable model, the agent can also set
`include_screenshot` to `true` to receive a PNG of that window. The result gives the window capture dimensions and valid pixel range on each axis. To aim at small controls, also set `coordinate_grid` to `true`. Read the x label below the control and the y label to its right, then pass those values to `computer_act`. A partial accessibility tree can contain just the window title. In that case, locate the control in the image. Ask and Plan
request approval for each observation.

To operate a window, also enable **Operate a desktop window** (`computer_act`).
List or inspect the window on the selected machine first. Ask mode shows the
machine, window and exact action for approval. Plan mode blocks input. Yolo
uses the selected machine directly. Switching machines clears observed handles.

When the inspection tool is also enabled, `computer_act` can return the resulting window in
the same call. Set `observe` to `tree` for accessible controls or `screenshot` to include
pixels with a vision model. Omitting `observe` returns just the action receipt. If the
follow-up read fails, the receipt is still available.

Desktop input defaults to background delivery. For a Chromium or Electron text field, set
`delivery_mode` to `foreground` on each `computer_act` call. This lets the driver activate
the selected window and verify its focus. For example, to select the address bar on Linux, send
`{"window_id":"12:34","delivery_mode":"foreground","action":{"type":"press_key","key":"l","modifiers":["ctrl"]}}`
with the window ID from the current desktop. Then send a foreground `type_text` with the URL
and a foreground `press_key` with `key: "Return"`. Inspect the resulting page to confirm navigation.
A button or link may respond to a background accessibility click even when an entry needs focus.
Repeated identical calls can trigger the agent's repetition guard. Inspect what changed before retrying.
Switching the delivery mode is a distinct call. For frame changes, omit the mode and use
`computer_inspect_window` to read the resulting position and size in desktop units.

For a calculator, ask “Use the desktop tools to enter 7 × 6 in the calculator
and verify the result.” The agent can send single keys or shortcuts, insert
literal text, click a named accessibility row, click, double-click, right-click
or drag at window-local pixel coordinates, scroll up to 50 lines along one axis,
bring a window to the front, and move or resize it. It can request the normal
close shortcut of an application. Use the center of a visible button in the latest screenshot, measured from the top left. The driver converts that point to desktop coordinates and may report both in its receipt. Inspect again after a resize. An unverified input can still have taken effect. Read the display before repeating it. If the result is unexpected, verify the earlier inputs and the chosen operation. On XCalc with a US keyboard layout, you can enter a plus with `press_key` using key `=` and modifier `shift`, then evaluate with `=`.
On a Cua Space, a human can watch the full desktop live using
`cua sb view <space> --view-only`, including when the agent uses a text model.
The shell runs in the agent's workspace. Desktop input goes to the selected machine through the computer tools. A remote Space needs network access to load public websites.

Open **/machines** in the terminal or desktop app to connect a desktop. A local
Cua Driver installation appears as **This computer**. Detection looks for the
executable without starting it or reading windows. **Connect a Cua Space**
accepts a name such as `local:ubuntu` for a Linux Cua desktop with the driver
installed. **Add a custom Cua launcher** accepts an executable and its argument
list for other setups. Choose **Only this conversation** or **Save to Machines**.
Saved connections are private settings on the host.

With the desktop tools enabled, you can also ask the agent to observe a window
before choosing a machine. If one desktop is available, its name appears in the
first approval. With several, choose the machine first, then review the full action in its approval card. Under **Other**,
enter a saved machine name or `space:local:ubuntu` for a one-off connection.
The selection applies to that agent in that conversation for the current launch.
Ask and Plan show the selected desktop again on each observation. Yolo asks
for approval on first automatic selection and then allows observations and input on that machine. Change or clear
the selection in **/machines**. A delegated task uses the desktop selected for its own agent in the parent conversation. Shell commands and file tools use the agent's
workspace.

Select **Test connection** on a machine to make a real window-list request.
You can also test a saved connection by name from the command line.

```sh
roomkit-code --check-computer "Ubuntu demo"
roomkit-code /path/to/project --check-computer
```

Unattended launches use the local driver or the explicit `[computer]` launcher
in the TOML file passed to `--config`. This also supports existing interactive
launchers. For example, a Docker guest with user `cua` can use the following
configuration after substituting the container name.

```toml
[computer]
command = "docker"
args = ["exec", "-i", "-u", "cua", "my-space", "/opt/cua/desktop/desktop-env.sh", "cua-driver", "mcp", "--direct"]
```

Run `roomkit-code --check-computer --config desktop.toml` to test that launcher,
or `roomkit-code --check-computer` to test the local default. The check reports
whether the driver answered and keeps the window titles private.

## Compact tool discovery (experimental)

When a provider declares a tool limit and the selected catalogue exceeds it,
Code automatically uses tool discovery. This also applies without
`--compact-tools`. It counts built-in tools, including `read_stored_result`,
alongside the profile and MCP tools. A custom endpoint can have a different
limit from its provider's own service.

For an experimental smaller first request, launch `roomkit-code --compact-tools`.
The model receives a short inventory pairing purposes with the exact names of
the tools selected for its profile. Common file operations, shell, memory,
guide search and available session or executor communication tools are ready
immediately. For example, the model can search the installed guide with
`docs_search`, then look up `docs_read` with RoomKit's `find_tools` when it
needs to read a complete section.
Small profiles keep all their schemas when discovery would cost more. The flag
also applies to a worker launched with it. Tool selection and permissions still
apply to each call.

## Plans and progress

Switch to **Plan** and ask the agent to prepare a plan. This mode allows project
exploration, skill reading, patch previews, reading existing process output and
stored results, the five plan tools and this guide's three documentation tools. Web research still requires approval. File mutations,
arbitrary commands, process start/input/stop, archive cleanup and all MCP calls
are blocked by the host, regardless of model instructions. MCP tools cannot yet
be classified reliably as read-only. Already running jobs continue; you can
still stop them explicitly from `/processes`.

The sidebar follows the first plan automatically. It shows its title, completed
step count, and up to three active or blocked steps; otherwise it shows the next
pending step. Click the section or use **/plans** to inspect all steps and the
objective. With several plans, open one and choose **Follow in sidebar**. The
panel and sidebar update when a tool changes the saved record, including while
the agent works. Each step has a colored status and a description preview of up
to three lines; the detail panel retains its full text. Statuses represent the agent's report, not proof
that tests ran. Cancelled steps are counted separately from completed steps.

Switch back to Ask or Yolo and explicitly request implementation when ready.
The same plan remains available, and the agent is instructed to update it as
work progresses. Changing modes, viewing a plan or selecting one to follow
never executes its steps. Plans are useful in Ask/Yolo too; Plan mode is an
execution restriction, not a separate kind of document.

An agent that can write plans can also ask for these switches itself. Before
substantial or ambiguous work, `plan_mode_enter` asks you to move the
conversation to Plan, with its reason; in Yolo it moves without asking, like
any selected tool. Once a plan is ready, `plan_mode_exit` shows you the stored
plan, its title, objective and steps, not the agent's summary of it; with
several plans the agent must name one. Approving moves the conversation to
**Ask**, where the agent implements that plan and each change still asks for
approval; a plan changed while you were deciding is not approved. Refusing
keeps Plan. The agent never moves to Yolo, and never leaves Plan unless you
approve.

Plans and sidebar selection survive `/resume` and application restarts. They are
scoped to the project, conversation and agent; another agent or conversation
has its own plans. Records live in the project's private application state under
`plans/`, outside the workspace and Git. The backend uses atomic replacement,
private permissions and revision checks under the conversation's exclusive storage
lease. Updates and deletes require the current revision; no-op updates retain it.
On an interrupted call with an unknown outcome, read/list before retrying.
Limits are 64 retained plans per conversation/agent, 64 steps per plan and 64 KiB
per plan (5 MiB per scope file). Reaching a limit fails explicitly; nothing is
silently evicted. Finishing a plan does not delete it. Removing the followed plan
clears selection rather than choosing a different plan automatically.

Tool cards show paths, line numbers, entry/match counts and a short preview;
F2 or clicking their disclosure reveals more detail. The product decodes the
known tools' JSON envelopes only for presentation, using their Rust output
types. Failed, unsupported or truncated envelopes fall back to literal/JSON
display; presentation never changes the host's confirmed execution state.
Changes use green/red excerpts and diffs; patch previews are labeled separately
from applied changes. Shell cards show exit status, timeouts, stdout and stderr.
Web cards show source titles, URLs and excerpts; process cards show lifecycle,
exit status, output cursors and archive completeness without raw byte arrays.
A completed shell tool does not imply a successful command.

Agents hand tasks to each other through the engine's delegation
([Delegation](#delegation)). Inter-agent messaging, a Python execution
interpreter and plugin discovery are not selected.
Model messages use the CLI's Markdown renderer, including colored code blocks.
Set `ui.markdown`, `ui.message_gap` and `ui.tool_preview_lines` in explicit TOML
configuration to control formatting and density. Message source and stored
tool results remain unchanged.

Your submitted messages use the input background without an author heading;
other participants keep their names. Set `ui.highlight_own_messages = false`
to show author headings for all messages instead.

History lives in the platform's per-user application data directory, under
`projects/<workspace-path-hash>/history.sqlite3`. `--state-dir` or
`ROOMKIT_CODE_STATE_DIR` overrides that location. Supply a directory for the
state root and its project storage. Symbolic links at those locations are refused.
The canonical workspace path
determines the project identity: symlink aliases share history, moving a project
starts a separate history. SQLite is shared by local instances; each open
conversation has an exclusive process lock. Short locks protect initialization
and shared configuration/log writes. Files are created with private permissions
on Linux and macOS.

The engine owns persistence and bounded context restoration. The terminal
adapter displays up to 500 stored events; the current provider uses the engine's
bounded message/tool history, not the entire on-screen conversation. Model
changes apply to future turns. An agent whose model's window is known compacts
its conversation ([Compaction](#compaction)). A remote-engine transport is not
implemented in this version.

`code_outline` uses Tree-sitter to locate Rust, Python, TypeScript and TSX definitions, signatures and
line ranges before a targeted `read`. It does not resolve types or index an
entire project. Outline cards show source ranges, syntax warnings and pagination;
expansion reveals more symbols only when that result contains them.

## File access and conversation scratchpad

Open **Details → File access** or type **/access** in the desktop or terminal.
The native file tools start in the project directory. Choose **Add a folder**
to share an existing directory separate from the project, RoomKit’s private storage and other granted folders. The default gives the current conversation read
access. Select **Read and write** to allow changes, or **All conversations in
this project** to remember the grant across sessions. The agent uses the
absolute path for these additional directories.

**Enable conversation scratchpad** gives this conversation a private working
directory under `/tmp/roomkit-code`, or `roomkit-code` in your temporary folder on Windows. You can resume with its files after restarting
RoomKit. The operating system may clear temporary files, in which case RoomKit
recreates the folder empty. Empty scratchpads from older versions switch to the temporary location when
activated or next used. Scratchpads that already contain files keep their original location. Open it in
your file manager, disable access while keeping its contents, or choose
**Empty scratchpad…** to clear it after confirmation. Deleting the conversation
also deletes its scratchpad. Revoking access to a folder you added keeps its
files. **Restrict this conversation to the project** pauses every additional
grant, including project-wide grants and the scratchpad, until you restore them.

These controls apply to read, list, glob, grep, diff, code_outline, write, edit,
patch, copy, move, make_directory and trash independently of Ask, Plan and Yolo.
Shell commands, test runners, processes and MCP servers have their own
execution permissions.

When approval is required for a local `edit`, `write` or applied `patch`, Code
first calculates a diff without changing any files. The card reserves room
for the exact arguments. A long preview may be shortened or omitted.
After approval, edits and replacements check the original revision. Creating
a file still requires a free path. Patches recheck the source text. If a file
changed in the meantime, inspect it again before approving a new proposal.
Remote worker requests show the arguments without a local diff.

All native file changes share a mutation lock. External editors run independently.
Agents are instructed to read files first and pass the content revision to
`write` and `edit`. A write creates missing parent directories. A patch needs
existing parents and takes structured JSON operations (add, update, delete or
move). It runs as a preview unless the agent sets `dry_run: false`. A multi-file
patch can partially apply. Check its list of committed effects.

Choose each participant’s tools in **/agents**. The **File changes** group
also offers four optional tools. Existing profiles keep their selections.

| Optional tool | What it does |
| --- | --- |
| `copy` | Copy a file or directory to a new path. A read-only source grant is sufficient. |
| `move` | Move or rename a file or directory. Both paths require write access. |
| `make_directory` | Create a directory and its missing parents. An existing directory stays unchanged. |
| `trash` | Send a file or an entire directory to the system trash. If the trash is unavailable the call fails. |

Both `copy` and `move` need the complete destination path, including the new
name. They refuse an existing destination. Disable these four tools in any
profile that uses them before opening that profile with an older version.

## Changed files

The sidebar's **Files** section lists the files this conversation's agents
created, modified or deleted, newest first, followed by how many files they only
read. Click it or use **/files** for the list, which counts what a very long one
leaves out. On desktop, choose a project file here or in **Details → Files** to
open it in a read-only tab. Use **View full report** for the complete list,
including deletions, directories and paths outside the project. If there are
no files to open, the full report appears directly.

Native file tools report their own changes. A move records the old path as
deleted and the destination as created. Folder operations show the folder
with a trailing slash. For a `shell` command, the application compares
the project's files before and after it, honoring `.gitignore`, `.ignore` and
global excludes even outside a Git repository; such changes are marked
`· shell`. Files up to 1 MiB rewritten with identical content are not changes
once their content is known; each comparison reads at most 64 MiB of new
content, so a large project learns it over several commands. A command editing
an ignore rule does not list the files it hides or reveals. Anything that
changes while a command runs is credited to it, including a background process,
an editor or another instance; between commands, background processes are not
followed. A cancelled or timed-out command is still compared, and quitting waits
up to ten seconds for those comparisons. A file created and then deleted leaves
the list. The file tools stage each write in a `.roomkit-write-…` file beside
its destination, then rename it: a comparison never lists that file.

A project with more than 50,000 visible files is not compared: the section then
says shell changes are not tracked. Changing ignore rules also requires a
complete inventory of existing paths, bounded at 50,000 entries including
ignored files and directories. If that inventory is unavailable, that command's
shell changes are not tracked; ordinary comparisons still work. The latest
500 changed and 500 read files are
kept, and `/files` says when older ones were dropped. The list is stored with
the conversation and returns with `/resume`; if a stored list cannot be read, it
is left untouched and the section shows only what happened since.

## Context, consumption and request failures

Context shares the model footer when it fits, and uses a separate row in narrow
windows. It shows the last completed generation's measured context: input tokens
(including cached input) plus output tokens. Set the agent's **Context capacity** in `/agents` to the actual server capacity to see used and remaining
percentages. Without capacity the token count remains visible; without reported
counts the context stays unknown unless an earlier measurement is available.
While awaiting a new report, that earlier context remains visible with the
explicit `last report` label. This is the last measured exchange, not a
prediction including an unsent message or new tool definitions.

The sidebar's **Context** section splits that measurement. A stacked bar and
its legend show what every request of the selected agent carries before its
messages: the **System prompt** (application and agent instructions), the **Instructions** each turn reads (the mode rule and the project's
`AGENTS.md`), the native **Tools** schemas, the **Skills** manifest and tools,
and one **MCP** part per server with its instructions and tool schemas; beyond
sixteen parts, the smallest servers are summed into one. **Messages** is what
remains of the measurement, including the instructions of skills activated in
the conversation. The parts are estimates, at four characters per token, marked
`≈`; when they exceed the measurement the section says so. A server whose
schemas fill the window shows up at once. While an agent's MCP tools wait behind
`find_tools`, their server parts count only its instructions, **Tools** counts
the two discovery tools, and the schemas of the tools it finds fall in
**Messages**. With `--compact-tools` the same accounting applies to deferred
native tools. **Tools** counts their initially declared schemas.

The separate **turn** counter totals all reported input/output tokens across
that execution's model calls. Cached input is counted once. Missing measurements
or a failed generation mark totals partial. These are neither session-wide
billing totals nor dollar costs. Resume restores applicable measurements; a
new execution clears its turn totals. Changing the model or conversation clears
the previous-context fallback too.

The connection's **Timeout** in `/providers` bounds how long a model request
waits for the endpoint between two reads of its answer: an
answer that keeps streaming is never cut. Connecting is bounded at 5 seconds.
The initial TOML/CLI timeout, context and output-limit flags
remain available when bootstrapping a new project. The application defaults to 600 seconds;
the library's own default is unchanged. Chat Completions requests send no
temperature, so the endpoint's default applies. OpenAI-compatible connections
send no output limit by default; each model has its own. Set the agent's **Output budget (advanced)** in `/agents` to cap how many
tokens one reply may write; it is sent as `max_tokens`, or as
`max_completion_tokens` to the OpenAI models that take it, and zero is refused.
Leaving the field empty uses the connection’s output policy. Uzu defaults to 8,192 output tokens per generation and Gemini to 1,024. OpenRouter leaves the output limit to the routed model. Anthropic starts with 32,000 tokens for
reasoning and the answer together, bounded by known model limits and estimated
remaining context. If it exhausts that budget before producing text or a tool
call, Auto can double it once per turn, up to 64,000 tokens. Later rounds retain
the larger budget. A numeric limit, including an existing 8192 setting, stays
fixed; explicit compaction budgets also remain fixed. Its prompt caching,
usage, model prices and context compaction use the Anthropic provider.
Anthropic tool rounds preserve their signed thinking and original tool inputs.
A confirmed signature-prefix mismatch resets the turn's reasoning before one
retry, preserving text, tool calls and results. Anthropic may report internally
folded tool-turn indices, so this recovery does not guess a local block from the
error path. For a cryptographically invalid signature with a localizable path,
recovery removes that block and subsequent reasoning. Only one recovery is
allowed per turn, before the rejected request emits visible output; removed
blocks stay out of later requests. Other providers keep their existing
model-specific reasoning replay policy.
Recoveries appear in `/diagnostics` without raw reasoning or signatures. The usage
of an exhausted attempt is retained there even if the retry fails before any
tool ran; in that failure case the engine does not publish the usage to the UI.
ChatGPT sign-in connections send no limit, whatever the setting. Failures
explain timeout, access, rate limit, server and protocol errors without echoing
raw provider responses or keys. Native Anthropic failures distinguish credit, quota,
overload, model access, context capacity and rejected output or reasoning settings.
A response containing only reasoning, with no answer or tool call, reports that
no visible answer was returned. Retry, or adjust the agent’s output limit and
reasoning effort as the message suggests.
A request that fails before its answer begins
is tried 3 more times, 1, 2 then 4 seconds apart, before the turn fails, when the
failure may pass: a lost connection, a timeout, a rate limit (429), a server
error (5xx), 408 or 409. A timeout waits the full **Timeout** again on each try.
A refused request (an invalid key, a malformed request) is not retried, nor an
answer that has begun streaming. The screen does not show these retries.
Existing completed tool actions remain in the project and conversation.
The agent's next turn is told that its previous one ended without a final
answer and how: on an error, interrupted, at the limit of tool rounds, cut at
the output limit. After an error, within the same run of the application, it
also reads the explanation you were shown, never the provider's own text.

A request the model refuses as past its window, when compaction cannot make
room, says so: the notice names the context limit and what frees room
(disconnecting tools, compacting the conversation or starting a new one, or a
model with more capacity). The sidebar shows `Refused: over capacity` above the
last measurement, and the footer `context refused`, until the next turn: that
request was never measured. The **Context** breakdown still shows what each
request carries, so a server whose schemas fill the window stands out.

### Compaction

An agent whose model's window is known compacts its conversation by tiers, so
that its requests stay within the window and the provider's prompt cache keeps
them. The window is the agent's **Context capacity** in `/agents`, or the window
the engine's catalogue lists for its model; when the catalogue says the model's
price rises past a number of input tokens (272,000 for `gpt-6-astra`), that
number is the ceiling instead. A capacity is its model's: choosing a model from
its connection's list, with `/model`, **Change model** or for a new agent, takes
the capacity its server reports, and clears it when the server reports none, the
catalogue then deciding. A conversation on another model than its agent's keeps
that model's capacity; back on the agent's own model, it runs with the agent's.

While a request stays under 80 % of the ceiling, the conversation is read as it
is, every earlier round of tool calls whole. The request is estimated at four
characters per token, or taken as the provider measured the agent's latest one
plus what came since, when that says more. Past it, the agent's own model writes a summary of the oldest messages,
carrying over the previous summary, and the latest messages are kept whole within
30 % of the ceiling, whole turns only. The summary, followed by the project's
`AGENTS.md` snapshot, then opens every request, and the history grows again from
there, unchanged, up to the next tier: one cache loss per compaction. A turn
reads the conversation's latest 2,000 rows, tool calls included, so the rows tier
it too: past 1,600 rows since the summary it compacts whatever its tokens, and
keeps whole no more than 600, before the oldest messages could leave what the
agent reads with no summary standing for them. While the
summary is written, the status line says `Compacting the conversation… 4 s`; then
a line stays in the conversation, for instance `Conversation compacted · 42
messages summarized · ≈180k → ≈40k tokens · 12 s`. It is shown to you only, never
to the agent, and comes back in its place when the conversation is resumed. The
summary is kept in the project's state, so a resumed conversation reads the same
one. A compaction made between turns sends no request of the agent's, so nothing
measures what it left: the context gauge then shows the size the line tells, as
an estimate marked `~`, live and after a relaunch, until the agent's next turn
ends.

**/compact** compacts at once whatever the tier, keeping only the latest turns
whole, four messages at least.
Sent while the agent works, it is queued and runs as soon as the turn ends; a
message you send while the summary is written waits for it, then the agent reads
the compacted conversation. A compaction only happens between turns: a turn whose
tool calls pass the window falls back on the engine's own compaction.

The summary reads the messages and, for each tool call of the turns it stands
for, one line saying what the call was and how it ended, such as
`tool: Run cargo test → exit_code=0`; never a call's result. Each of its
requests reads half the ceiling at most, a little more under a ceiling below
16k tokens: lines past it are summarized in parts, oldest first, each part
carrying over the summary of the ones before, so that every message reaches
the summary. Past four parts, such as after `/model` moved a long
conversation to a much smaller window, the longer lines are cut shorter to
fit them, to 200 bytes at the shortest; lines that still do not fit take
more parts. Beside what the model wrote, the
summary carries what the application recorded when it was written: the agent's
plans in the conversation, with their progress, and the files the conversation
changed, 40 named at most: those its file tools changed first, then, on a line
of their own, those found only around shell commands, such as the files of the
commits a merge brings. The summary's request states no output budget of its
own: it takes the
agent's, as its turns do, so a model that reasons has room for its reasoning and
for the summary, which it is asked to keep under 800 words. A summary cut at
that budget, or longer than about 3,000 tokens, is kept without its end: it says
so to the agent, and the status line and the conversation's line say so to you.
A summary the model does not write compacts nothing:
the status line says so and the next turn tries again. The summary's request is
not counted in the turn's tokens or the conversation's cost.

An agent without a known window reads its latest 50 messages instead, as before,
and each of its turns carries the project's `AGENTS.md` snapshot: a request past
the model's window is compacted by the engine, which keeps only the turn's input
whole. Since the engine replays each turn's instruction, its requests then hold
one copy of the snapshot per turn in that window; set the agent's **Context
capacity** to avoid it.

## Boundaries

| Repository | Responsibility |
| --- | --- |
| [roomkit-code](https://github.com/roomkit-live/roomkit-code) | Development instructions, selected tools, workspace, configuration, lifecycle |
| [roomkit-tui](https://github.com/roomkit-live/roomkit-tui) | Generic terminal interface, client protocol, local engine adapter |
| [roomkit-rs](https://github.com/roomkit-live/roomkit-rs) | Conversation engine, agents, providers, MCP client, policies, persistence |
| [roomkit-tools](https://github.com/roomkit-live/roomkit-tools) | Independently reusable tools and their RoomKit adapters |
| [roomkit-auth](https://github.com/roomkit-live/roomkit-auth) | OAuth, account identity, credential storage and renewal |

`src/agent/` selects capabilities and builds each agent's system prompt from
`src/agent/coding-agent.txt`, measuring what every request carries.
`src/permissions/` decides, from one table, what each tool may do in each mode,
and owns the hook that awaits actual approval.
`src/timeouts.rs` derives the host's deadlines from the limits they cover.
`src/application.rs` assembles and closes the engine.
`src/config.rs` and `src/storage.rs` own application settings and project state.
`src/processes.rs` owns scoped process monitoring and human controls.
`src/delegation/` serves the engine's delegation, records the tasks it runs
and owns `/tasks`.
`src/files.rs` records the files each conversation's agents change or read.
`src/plans/` supplies durable storage through `roomkit-tools-plans::PlanBackend`
and projects those records into generic CLI panels and sidebar entries. The
CRUD schemas and tool implementations remain in `roomkit-tools`.
`src/accounts.rs` owns account menus and browser launching; `src/profiles/` links
accounts, providers and agents without exposing credentials to the UI.
`src/profiles/mcp/` owns MCP configuration and exposure: it names each selected
tool `mcp__<server>__<tool>`, serves only the selected ones, and closes the
servers; the engine's `roomkit-mcp` crate owns protocol calls and each stdio
server's process group.
`src/sessions/` routes application commands and owns the project session catalogue.
It keeps each conversation's agent as the active agent of the room's RoomKit
conversation state, which the engine stores in the room's metadata: an
orchestration strategy installed on a room reads and writes the same record.
The conversation's mode, and the model and effort each agent runs with there,
are the application's own record, in the room's private state.
The TUI receives only its generic client connection, preserving the boundary
needed for a future remote host.

## OpenCode Go

Open `/providers`, choose **Connect OpenCode Go**, and paste the API key from
your [OpenCode console](https://opencode.ai/console). The connection calls
`https://opencode.ai/inference/go/openai/v1` and nowhere else. Once saved, it
lists the paid models Go serves over Chat Completions; choose one to create an
agent. **+ Add agent** and **Change model** in `/agents`, and `/model`, list them
too. Free models answer only OpenCode's own client, and the
models Go serves over the Responses, Anthropic or Gemini APIs are not offered yet.

Every request carries the agent's cache key, the same for that agent in this
workspace, in the `x-opencode-session` header Go requires, and names RoomKit Code
as its client. The key
is stored like any other connection's key, in a private local file (0600);
editing the connection with an empty key field keeps it.

Some models, such as DeepSeek's, are hosted outside Europe and the United States.
By default OpenCode refuses them with an HTTP 400, which RoomKit Code reports as
a rejected request: select **Global** in the console's privacy settings to use
them. Usage counts against your Go plan's limits.

## Sign in with Google

Open `/providers` and choose **Sign in with Google** → **Connect a Google
account**. Open the browser link and grant access. On the same machine, the
callback completes automatically. If the browser runs on a different computer,
paste its complete return URL into the private field and press Enter.

Choose **Choose a model** and enter the ID of your Google Cloud quota project.
Enable the Generative Language API on that project and grant the account
`serviceusage.services.use` (included in the Service Usage Consumer role).
The first form defaults to `GOOGLE_CLOUD_QUOTA_PROJECT` when set. Once saved,
the connection remembers the project. Select a model to create your agent.

Gemini API usage counts toward the selected Cloud project's quota. Credentials
are saved in the private local `auth/google/accounts.json` file. The connection
stores the project ID and account reference. Reauthorize or sign out in the
Google account menu. This sign-in requires a registered OAuth client. If the
distribution has no bundled registration, set `ROOMKIT_GOOGLE_CLIENT_ID` and
`ROOMKIT_GOOGLE_CLIENT_SECRET` for your own client, or add a Gemini API key
in `/providers`. See the [release guide](RELEASING.md).

## Sign in with ChatGPT

Open `/providers`, choose **Sign in with ChatGPT**, then **Connect a ChatGPT
account**. The same screen shows a link to open in your browser and a masked
field for the return URL. This works with a browser on the same computer or
another one, including when RoomKit Code runs over SSH. In a compatible terminal,
Cmd-click the link on macOS or Ctrl-click on Linux to open your local browser.
The complete URL remains available to copy.

A browser on the computer that runs RoomKit Code completes sign-in by itself.
On another computer, the browser ends on a connection error at `127.0.0.1`
after consent: this is expected. Copy the whole address from its address bar, starting with
`http` and not only what follows the `?`, paste it into the field and press
Enter. Esc cancels the attempt; it expires after ten minutes. No port
forwarding or copying of access tokens is needed.
Choose a model offered by the connected account, save the agent, and use
`/agents` to switch interlocutors.

Each account has its own registration and credentials. Several agents can use
one account, or different accounts and providers. `/providers` also offers
reauthorization and sign-out. Existing OpenAI-compatible connections continue
to use their configured endpoint and API key.

Authentication is implemented by `roomkit-auth`; RoomKit Code owns the menus
and account-to-agent association. ChatGPT credentials are resolved before each
model request and used only with the public OpenAI Responses API. The model
catalogue comes from the selected account, not a hard-coded list. Eligibility,
limits and model availability depend on the account and its granted scopes.

Tokens stay in `auth/accounts.json` under the configured application state
directory, separate from project profiles. These files are **unencrypted**, with
owner-only permissions and atomic writes. They must not be committed or shared.
Provider profiles contain only an opaque account reference. If remote revocation
cannot be confirmed, sign-out clears local tokens and reports that distinction.
Sign-in by a one-time code typed in the browser is not implemented: the
sign-in OpenAI documents for this kind of application returns to an address on
`127.0.0.1`.

### Reasoning effort and diagnostics

For a managed llama.cpp model, `/effort` shows the levels reported by its active
chat template. If the template has no native effort levels, the command opens
the reasoning budget directly. Before the model is loaded, choose **Reasoning
budget** immediately or **Load model to discover native levels** to inspect it.
Opening the menu alone does not load or switch models.

Use `/effort 512` to limit reasoning to 512 tokens per generation in this
conversation. Enter `0` to request no reasoning. Use `/effort budget` and clear
the field to inherit the agent’s setting again. A budget must be smaller than
the agent’s total output budget. On a model with native effort levels, its
numeric budget and its selected level can both apply. `/effort default` clears
both conversation overrides on llama.cpp.

Use `/effort` to select the reasoning effort the active agent runs with in the
conversation you are in, which keeps it; **Reasoning effort** in `/agents` sets
the agent's own, which a new conversation starts with. It applies to subsequent
requests, including tool rounds. `default` uses the effort in the GGUF generation
settings when one is configured, and otherwise uses the provider default. Choose
a level supported by the model. On OpenAI's own endpoint, some models take
the effort RoomKit's catalogue states on a turn with tools, whatever this setting
says. Changing effort keeps the current session. For a new project,
`--reasoning-effort` or `[provider] reasoning_effort` sets the first agent's
effort, as `--model` sets its model; an unattended run uses it to pin the effort.

`/diagnostics` shows recent operational records and the exact log location.
The overview includes the latest recorded turn for the current agent.
`turn_timing` reports total time and time spent waiting for model responses,
including streaming and retries. Both `turn_timing` and `tool_round_timing`
measure native and MCP tools after approval. Overlapping tools count once
toward execution time. Time spent solely in `process_read` or `process_status`
calls that requested a wait appears separately. Some tools can start while the model is still
streaming, so these durations can overlap. The timing records omit arguments
and results.

Each project's private state directory contains `diagnostics.jsonl` and, after rotation,
`diagnostics.previous.jsonl` (at most 1 MiB each). Records include an instance ID;
concurrent writers coordinate append and rotation. Startup records identify the
version, target and managed binary digest. Anthropic requests record start and end,
turn/request identifiers, effective output budget, effort, content-block counts,
duration, stop reason and numeric usage. Failed requests also record the HTTP
status, reasoning-error category, numeric block path, first reported mismatch path
when available, and exact recovery decision (for example `unsupported_error`, `target_not_thinking`, `already_repaired` or
`response_started`). Raw and combined-role target positions help diagnose API
validation differences; prefix-mismatch recovery resets reasoning without using
these positions. A successful recovery records whether it reset the turn's
reasoning or removed a suffix. Dropping an active stream records cancellation. These records do not require `--debug`.
The panel shows the current
instance's recent activity. Errors and tool outcomes are
recorded automatically using RoomKit's `ON_ERROR`, `ON_TOOL_CALL` and framework
events. Run `roomkit-code --debug` for additional lifecycle and delivery records.
Records include timestamps, room/event/channel identifiers, known tool names,
outcomes, safe error classifications and HTTP status codes when present. They
never include prompts, tool arguments/results, credentials, encrypted reasoning
or raw provider error bodies.
The panel shows recent records for the current launch; files also cover previous
launches. File write failures are shown in the panel and do not stop the agent.
An internal error (a panic) is recorded with where it happened and its kind of
failure, never its message, which can quote your text; the session goes on, and
the exit report says how many occurred and where the log is.
These operational logs are intended for troubleshooting, not as a tamper-proof
audit trail. Raw dependency `tracing` output is not enabled by `--debug`.

Context token counts become available after a response reports usage. A percentage
also requires the agent's effective **Context capacity**, configurable in `/agents`.

### Listing and removing profiles

`/agents` (or `/agents list`) lists this project's agents and marks the active
one. Select a profile to select, edit or delete it. `/providers` (or
`/providers list`) lists shared connections with their management actions.
You can also open a deletion confirmation directly with `/agents delete <id>`
or `/providers delete <id>`. Cancel is selected first.

Deleting an agent removes its configuration while keeping conversations. Deleting
the active agent selects the first remaining profile, or returns to setup if none
remain. An explicitly empty project is not repopulated from launch options.
To delete a provider, first change the connection of every coding or voice
agent that uses it, or delete those profiles. References are checked again
at confirmation, under a shared profile edit lock. Stored API keys are removed
with their provider. For ChatGPT and Google accounts, delete the connection in
the provider menu and revoke account access with **Sign out** in the account menu.

### Sending images

In `/agents`, edit the agent and enable **Image input** only when its model
supports vision. Press **Ctrl+V** (**Alt+V** on Windows) with a screenshot/image in the
desktop clipboard. Attachment labels appear above the input; **Alt+Backspace** removes
the last image and **Ctrl+C** clears the draft. Add a prompt or send an image
alone with Enter. Text in the clipboard continues to paste as text.

Up to four PNG images of 4 MiB and 16 million pixels each can accompany a message.
RoomKit Code validates the image before sending it, and stores it outside the
workspace in the private project state directory. `/resume` can reuse those
attachments; the model receives the newest four images within its conversation
history. Older images retain text mentions. Missing image files produce an
unavailable-image marker. This applies to Gemini, vision-capable OpenRouter models, native Anthropic Messages,
OpenAI-compatible Chat Completions, ChatGPT Responses, and local llama.cpp models with a vision projector.

Image paste requires the native clipboard of the machine running the terminal
(X11, a supported Wayland data-control compositor, macOS or Windows). A remote SSH
process cannot read your local desktop clipboard through terminal text paste.
Images are sent only when the message is submitted. Slash commands and `!`
commands cannot be submitted with images attached.

## Skills

Agents receive this application's skill conventions even before any skill is
enabled. When asked to create a project skill, their default destination is
`.agents/skills/<name>/SKILL.md`. Creating the file does not automatically load
or enable it: run `/skills reload`, then enable it for the selected agent.
The model receives the actual discovery roots from the same catalogue as the UI.

Use **/skills** to inspect the catalogue, source paths and loading errors for the
selected agent. Skills start **disabled**. Open one, inspect its instructions,
then choose **Enable for this agent**. The choice persists with that agent's
project profile. In the desktop catalogue, click a skill name to inspect its
instructions or use its switch to change availability for the current agent.
**Reload skills** rescans the directories in the open catalogue and keeps your
filter. Other agents keep their own selection.

RoomKit's native `SkillRegistry` advertises only enabled names/descriptions to
the model. The model loads instructions with `activate_skill`, then supplementary
text with `read_skill_reference`. **Use in this conversation**, or
`/skills use project-review Review the public API`, sends an explicit request to
the current agent through the normal cancellable message path. Enabling a skill
alone does not start a model request.

Install each package as `<root>/<name>/SKILL.md`. `/skills locations` shows the
actual roots. Discovery scans their direct child directories, in this order;
the last source wins for duplicate names:

1. `<state-dir>/skills` — personal packages shared by this application's projects.
2. `<workspace>/.agents/skills` — portable project packages.
3. `<workspace>/.roomkit/skills` — application-specific project packages.

The state directory is selected with `--state-dir`; by default it is
`$XDG_DATA_HOME/roomkit-code` (or `~/.local/share/roomkit-code`) on Linux,
`~/Library/Application Support/roomkit-code` on macOS and
`%LOCALAPPDATA%\roomkit-code` on Windows. No other assistant's
configuration or ancestor directory is imported automatically. An enabled skill is bound to its discovery source. If a higher-priority source takes over the name, review and enable it again in `/skills`. Older selections saved by name alone also require this one-time review.

For example, `.agents/skills/project-review/SKILL.md`:

```markdown
---
name: project-review
description: Review project structure and public APIs
---
Inspect the entry points and public interfaces before suggesting changes.
Use read_skill_reference for the bundled references/checklist.md if present.
Present findings with file paths and concise explanations.
```

### Writing a skill

A portable `SKILL.md` starts with YAML frontmatter delimited by `---` on its own
lines. Set `name` to the directory name (lowercase letters and digits separated
by hyphens, at most 64 characters) and `description` to what the skill does and
when to use it (at most 1024 characters), then write Markdown instructions.
`license` and `compatibility` are optional.

Two optional fields tie a skill to tools, each a list of tool names:

- `allowed_tools` names the tools the skill gates. The agent does not see
  them until it activates the skill. `*` and `?` match any characters or one
  character, as in `allowed_tools: [write, web_*]`.
- `requires` names the tools the skill needs. Activating the skill is
  refused, with the missing names, while the agent lacks one of them.

Put supplementary text directly in `references/<filename>`:
`read_skill_reference` takes the skill name and that plain filename. Not
supported here: nested references, the hyphenated `allowed-tools` of other
assistants (kept as plain metadata, it grants and gates nothing), other
assistants' invocation fields (`disable-model-invocation`, `user-invocable`,
`context`, `agent`) and `agents/openai.yaml` sidecars. Adapting an existing
skill must not silently drop its restrictions. Bundled scripts are not run
automatically: an agent runs them only with an available tool and the host's
permission, from the skill package directory.

A plain `skills/` directory at the workspace root and other assistants'
directories such as `~/.claude/skills` are not scanned; never guess another
installation directory, suggest moving a project skill to another assistant's
configuration, or edit the application's profile store to bypass this
selection. Creating a file does not prove a skill was discovered, enabled or
activated, each is a separate step. `/skills` lists skills and loading errors,
`/skills locations` the roots, `/skills reload` rereads them, `/skills enable
<name>` enables one for the selected agent and `/skills use <name> <task>` asks
for its use in the conversation. Enabling a skill grants no extra tools and does
not change Ask, Plan or Yolo. Without `activate_skill`, no skill is available to
the agent yet: that says nothing of what the application can manage.

Use `/skills reload` after installing or editing packages. Discovery keeps valid
packages available when another fails, reports conflicts, and refuses directory
links escaping their root. A broken higher-priority package does not silently
fall back to another source. Removing or disabling a package removes it from
future model requests; earlier conversation text is retained.

Supported format: a UTF-8 manifest, required `name` and `description`, optional
`license` and `compatibility`, followed by Markdown instructions. Names must be
kebab-case and match the directory. Manifests and each reference are bounded to
256 KiB. References are plain filenames directly under `references/`. The
loader does not execute bundled scripts; an agent can use separately enabled
execution tools subject to Ask/Plan/Yolo, with relative paths based on the package
directory. Enabling a skill never grants additional tools or permissions.

Foreign tool-gating and invocation-policy fields, and `agents/openai.yaml`
sidecars, are reported as unsupported rather than silently ignored. Full
Codex/Maki/OpenCode plugin compatibility, automatic installation, nested
references, skill-specific tool grants and MCP-hosted skills are not included.

Active instructions are scoped to the conversation and agent, with up to four
active skills retained by the engine. They are recovered from retained tool
history when resuming; a fresh activation returns the instructions if no record
is available. Reload/restart uses the current installed content, not a historical
snapshot of the package.


## MCP servers

Interrupting a pending call sends a cancellation notification when the
transport supports it. The server may already have performed the action.
RoomKit checks declared output schemas and preserves long text results for
paging with `read_stored_result` within the room’s storage limits.

Use **/mcp** to configure local **stdio** or remote **Streamable HTTP** servers.
Connections are independent of model providers. Each local stdio server runs
with your user permissions in this project's workspace; it is not restricted by the built-in filesystem tools'
workspace boundary.

1. Choose **Add a stdio server** and paste the launch command or the JSON configuration from
   the server's setup guide. For example, `python3 "/path with spaces/server.py"` passes the path as one argument.
   RoomKit runs the executable directly. The generated tool namespace stays stable when you rename the server.
2. **Advanced settings** lets you edit the executable and individual arguments, set a timeout
   and give the server its environment variables, one field each. Enter a value to save it
   privately for this project, or `${MY_SERVICE_KEY}` to read that variable of the environment
   RoomKit starts with. Enter `-` to remove a variable, and use **Add environment variables**
   for new ones, one `NAME=value` per line. Values that may be secret are masked. Leave a masked
   field empty to keep its value. Keep secrets out of command arguments.
3. **Save** connects the server, discovers its tools and enables them for the
   current agent. Editing a connected server reconnects it automatically; opening
   or cancelling its form keeps the existing connection running. Existing tool
   selections, including fully disabled servers, are preserved.
4. Use **Choose tools for this agent** when you want to adjust the defaults.
   In the desktop list, each tool has its own switch. Changing a switch keeps
   the same page, scroll position and filter.
   Tools appear as `mcp__<server>__<tool>` and cannot collide with built-in tools.
   On first connection the current agent gets all compatible tools discovered from that server.
   Each server can publish up to 512 tools. Large catalogues use tool search and paginated selection.

A JSON configuration can be the server alone or the block other MCP clients use:

```json
{
  "mcpServers": {
    "music": {
      "command": "uvx",
      "args": ["music-mcp"],
      "env": {
        "MUSIC_CLIENT_ID": "<your client id>",
        "MUSIC_CLIENT_SECRET": "${MY_MUSIC_SECRET}",
        "MUSIC_REDIRECT_URI": "http://127.0.0.1:8080/callback"
      }
    }
  }
}
```

RoomKit fills in the name, command and variables. A complete configuration connects when you save it.
When it leaves examples such as `<your client id>` or `YOUR_API_KEY`, saving opens the advanced
settings with those fields to fill in, and nothing starts before you save again. An example among
the arguments, such as `/path/to/folder`, is pointed out there. Replace it, or save again to keep it.

A `url` with its `headers` configures an HTTP server, from either form. Paste one server at a time.
`cwd`, `envFile` and the older SSE transport are refused, and approval settings written for other
clients are ignored. Pasting into **Edit connection** keeps the values you entered, unless the
configuration gives others, and opens the advanced settings so that you can check them before the
server receives them.

Connection and discovery remain interruptible with **Esc**. An unavailable
server leaves its configuration saved for correction or retry with **Connect**;
its tools are unavailable until connected. Invalid form values or missing
credential variables leave the form and the existing connection intact.

For a remote server choose **Add an HTTP server** (or `/mcp add-http`):

- **Endpoint URL**: the full MCP endpoint, for example
  `https://mcp.example.com/mcp`. JSON replies and SSE response streams are supported.
- Choose **OAuth 2.0** to sign in through your default browser. RoomKit discovers the
  authorization service and requests a desktop client registration when the client ID is empty.
  For a pre-registered client, enter its ID, optional secret environment variable and registered
  loopback port (`http://127.0.0.1:PORT/callback`). Leave scopes empty to request the service’s initial access. Some services initially grant read access and omit writing tools from their catalogue. The connected server’s **OAuth permissions** section shows the granted scopes and other scope hints when available. To request more access, use **Edit connection**, enter the scopes you want to keep and add, then save and authorize in your browser. In **Choose tools for this agent**, enable the newly listed tools you want to use.
  The browser must be on the machine running RoomKit. Grant and refresh tokens are saved privately for this
  project. Disconnecting keeps the grant for your next connection. Choose **Forget sign-in** on the disconnected server to switch accounts.
- Choose **Bearer token** to send a token from a host environment variable, or **Basic**
  for a username and a password read from a host environment variable.
- Choose **No authentication** for a public endpoint. Choose **API key** to specify the HTTP header and the name of its environment variable.
  **Advanced settings** also accepts additional headers, saved or read from `${HOST_VARIABLE}`, and a connection timeout.
- **Save and connect** discovers and enables tools for the current agent. Before subsequent tool calls,
  RoomKit checks the OAuth grant and reconnects the transport if the access token has rotated.
  A failed tool call is never automatically replayed.

In **Ask**, every MCP call requires approval, including tools advertised as
read-only. **Plan** blocks MCP calls. **Yolo** executes selected tools without asking. Server instructions
are framed as external content by the engine and grant no permission. Tool
results use the CLI's generic expandable presentation. An MCP call that gets no
answer within 30 seconds fails: the engine's fixed bound, as in RoomKit's Python
implementation. **Esc** requests MCP
cancellation of a running call; the server must honor the protocol cancellation. This
cannot undo effects already performed. **Disconnect** stops and waits for the
owned stdio process group, including subprocesses on Linux and macOS. For HTTP,
it closes local streams and attempts to delete the negotiated session; it does
not stop the remote service.

The server panel shows connection state, process ID, selected tools, the
configured command or endpoint and where each variable comes from, never its value; use **Refresh status** after an unexpected server exit.
Configuration, with the values you saved, lives in the project's private state directory, in `mcp.json`;
selections live in `agents.json`. It is not loaded from a repository-provided MCP
file. Select a different agent with **/agents** to configure its own subset.
Disabling tools leaves the shared connection open. Before deleting a server,
disconnect it and remove its selections from every agent.

By default an agent's native tools are declared to the model. Its selected MCP tools
are too, unless they would cost more than 8,000 tokens of schemas, more than 10%
of its **Context capacity** or, with no capacity set, count more than 20 tools.
Past that, they wait behind `find_tools` and `list_tools`: the model searches,
and the last twelve tools it found or called stay declared for its next turns. A
tool it found but never called is searched again after the agent is rebuilt, as
when a server connects. A search needs no approval; the tool it finds follows the
same rules as any MCP tool.

RoomKit reconnects saved servers in parallel when the project opens and restores each agent’s
tool selection before the first turn. **Disconnect** keeps a server off across restarts until
you choose **Connect** again. An unavailable server shows its error in **MCP servers** and
the remaining servers can still be used. OAuth reuses saved credentials. If consent is needed,
choose **Connect** to sign in. For older configurations RoomKit restores servers with selected
tools and the project memory server. A reconnect preserves manually disabled tools and ignores
new tools until you select them. To expand an older selection, choose **Enable all current tools
for this agent**. Closing the application releases its connections.

This version includes stdio and Streamable HTTP tool discovery and calls.
Legacy HTTP+SSE transport, prompts/resources browsing,
subscription-based catalogue refresh and
MCP-hosted skills are not yet exposed. Non-text tool content follows the current
engine adapter's text/placeholder behavior.

## Session sidebar

On wide terminals, a right sidebar displays the selected agent/model and provider
connection, context occupancy split by what fills it, the followed plan, the
files this conversation changed, configured MCP servers and running processes.
It uses the reusable sidebar protocol from roomkit-tui; this application supplies
its plan, file, MCP and process sections. Provider credentials and
endpoint settings are never included in the sidebar. Agent/model/effort appear
only in the sidebar while it is open; the mode and shortcuts share one line below
the composer when space permits. Shift+Tab still changes the mode without a
permanent shortcut label. Hiding the sidebar restores the complete footer.

F7 hides/shows it; F8 focuses its actions. Up/Down or Tab chooses an action,
Enter opens the existing detail/configuration view, and Escape returns to the
composer. Click an MCP server to inspect its tools, or a process to inspect its
output and stop it through the existing controls. Process exits remove entries
automatically. Scrolling over the sidebar leaves conversation history in place.

Configure `[ui] sidebar = false` or `sidebar_width = 34` in the explicit local
TOML file. Below 112 columns (or when fewer than 72 columns would remain for the
conversation), the sidebar hides and usage returns to the footer. Forms, menus
that require focus, and approval views retain their normal interactions.
No background refresh redraws an unchanged screen. MCP liveness is checked
every two seconds while servers are configured; process changes use the existing
lifecycle observer. Plans refresh from committed storage changes, without polling. Clicking configuration during a running turn remains subject
to the host's existing busy-state rules.

## Welcome screen

New empty conversations open with a centered RoomKit wordmark and composer.
One compact footer shows the mode, agent, model, effort and command shortcut.
It omits the technical provider protocol, project path and session identifier;
menus and command input replace it with contextual keyboard help.
Typing `/` still opens commands; multiline input, image attachments and Ask/Plan/Yolo
keep their normal behavior. The first exchange displays the conversation and
sidebar. `/new` restores welcome; `/resume` opens the selected history. Forms,
approvals and errors remain visible in their usual views.

The interface leaves one blank line at the bottom by default. Customize the
explicit TOML configuration with `[ui] welcome = false`, `welcome_width = 88`,
`bottom_margin = 1`, `welcome_logo = [...]` and `welcome_wordmark = [...]`.
`--no-logo` hides both welcome graphics and the compact header mark. Custom
application names fall back to plain lettering unless a wordmark is supplied.
Small windows use the regular conversation layout without discarding input.

The default mark is RoomKit's four blocks in three violets, the one the RoomKit
console draws: two columns of two rows in the header, larger on the welcome
screen. A custom `logo` is drawn as plain text in the theme's colors.
The welcome wordmark is generated from the website's Space Grotesk 600 font, in
Unicode quadrant blocks, with no image protocol or runtime font dependency. To
regenerate it during development, install Pillow in a local Python environment,
then run:

```sh
python scripts/generate-branding.py --font /path/to/space-grotesk-600-latin.woff2
cargo fmt --all
```

The generated Rust strings live in `src/branding.rs`; Python is not required to
build or run the application.

Tool activity is shown as a short public sentence in the conversation's language,
with a formatted preview of the current call below it. Consecutive calls replace
both the heading and preview, using the existing `ui.tool_preview_lines` limit;
an agent message starts a new sequence. F2 or a click opens the technical history,
and F2 returns to the conversation view. Approvals and unsuccessful outcomes remain
visible. Set `[ui] tool_activity = false` to keep individual tool cards instead.
RoomKit requests the explanation in the same model response as the tool call.
Only the tool's own arguments reach the tool. The model is asked to say what
it wants to do and why, in your language, for tools that may ask for approval
in Ask mode, MCP tools and delegated tasks. Other calls can use a label based
on their arguments, such as `Read src/main.rs`. When there is no explanation,
the permission review still shows the requested action. Optional explanations
may be omitted to keep the full request within the 64 KiB limit.

RoomKit Code requires `_roomkit_intent` in those tools' schemas by default.
Set `[agent] require_tool_intent = false` in the explicit TOML configuration to
make it optional. `--require-tool-intent` and `--require-tool-intent=false` override
the file setting. The option applies to all agents in that application
instance, including after profile changes. It does not change tool-owned parameters
of the same name. Providers may ignore schema requirements: a missing intention
still uses the tool name, without blocking execution or triggering a retry.

## Command hooks

For a delegated executor tool, the coordinator runs its project hooks in the coordinator workspace. The hook payload names the delegated room and the engine turn. To observe remote outcomes, update both the coordinator and the worker.

`/hooks` discovers global definitions in `<state-dir>/hooks.json` and project
ones in `.roomkit/hooks.json`. Both sources are additive, global first. No command
runs until you inspect it and choose **Enable this hook** in `/hooks`. Approval is
stored privately for this project and exact definition. Use **Reload configuration**
after editing; new or changed definitions need review again. The panel shows the
full command with control characters escaped. A command an older version may have
displayed incompletely requires review again. The panel also lists the project
scripts it found in the command (`./check.sh`, `sh tools/run.sh`). A change to a
listed script's contents or symlink target requires a new review. Nothing else the command runs is
pinned, such as what `make` or those scripts run in turn.
Existing `.claude` and `.codex` configurations are not imported automatically.

For example, put this in `.roomkit/hooks.json`:

```json
{
  "hooks": {
    "PreToolUse": [{
      "matcher": "^(write|edit|patch)$",
      "hooks": [{
        "type": "command",
        "command": "python3 .roomkit/hooks/review.py",
        "timeout": 10,
        "statusMessage": "Check proposed changes"
      }]
    }]
  }
}
```

Then create `.roomkit/hooks/review.py`:

```python
import json
import sys

request = json.load(sys.stdin)
print(json.dumps({
    "hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "ask",
        "permissionDecisionReason": "Review this proposed change."
    }
}))
```

The hook requests human review even in Yolo. `deny` refuses the action; `allow`
continues the application's normal policy, including any approval it requires.
Hooks cannot override Plan restrictions. A `UserPromptSubmit` hook can instead
return `{"decision":"block","reason":"Explain what is missing"}`. Exit code 2
also blocks these two events, using stderr as the reason. Other nonzero exits,
timeouts, malformed output and unsupported decisions fail closed before input or
a tool. Successful stdout must be empty or supported JSON; use stderr for logs.
Observation failures are reported but do not undo an action that already happened.

| Event | Application behavior |
| --- | --- |
| `SessionStart` | First authorized attachment to a session in this application execution; `source` is `startup`, `new` or `resume`. |
| `SessionEnd` | Application shutdown, for each session opened in this execution; `reason` is `shutdown`. |
| `UserPromptSubmit` | Validated text/image prompt before entering engine history; `prompt` contains text, never image bytes or attachment references. |
| `TurnStart` | One accepted logical agent turn, before the first model request. |
| `TurnEnd` | After delivery, cancellation cleanup and the turn's tool hooks; `roomkit.outcome` is `completed`, `failed`, `cancelled` or `blocked`. |
| `PreToolUse` | Before an eligible agent tool, including MCP, and before the application's approval. Hard Plan restrictions take precedence. |
| `PostToolUse` | A successful tool outcome, observed asynchronously; `roomkit.outcome` is `served` and the tool result remains unchanged. |
| `PostToolUseFailure` | A refused, failed, blocked, unhandled or cancelled tool; `roomkit.outcome` is `refused`, `cancelled` or `failed`, which also covers a result a hook withheld and a call nothing served. |

RoomKit reports tool outcomes in the background, sometimes after the turn's last
answer. `TurnEnd` waits for the `PostToolUse` or `PostToolUseFailure` hook of each
call of its turn. If an outcome has not come five seconds after the turn ended, or
as the application closes, `TurnEnd` runs without it: that call's hook may then run
later, or not at all.

A message written while the agent works passes `UserPromptSubmit`. Sent to the
running turn, it starts no turn: it has no `TurnStart` or `TurnEnd`, and the
running turn's hooks cover the calls it leads to. Given a turn of its own, that
turn runs `TurnStart`, its tool hooks and `TurnEnd` as any turn. A turn that Ctrl+S
starts to answer such a message runs them too, under its own `turn_id`, with no
`UserPromptSubmit`: no new words came with it.

A turn the application opens by itself, as when a background process ends, an
agent is handed a task or a task's result comes back, runs `TurnStart`, the tool
hooks of each of its calls and `TurnEnd` as well, under the engine's `turn_id`,
with no `UserPromptSubmit`. Its `roomkit.outcome` is `completed`, `failed` or
`cancelled`. A turn the engine reports no end of ends `cancelled`: a stopped
task's as the task ends, any other when the agent's next such turn starts in
that conversation, or as the application closes. A delegated task's turn names its
own room as `session_id`. A task a remote worker runs has the tool hooks only:
its turn starts and ends on the worker.

A session remains open when switching views or agents; those actions do not fire
`SessionEnd`. Returning to a session in the same execution does not fire another
`SessionStart`. Reopening it after application restart opens a new execution.
Enabling a hook never replays old events, including an already-fired session start.
Abrupt process termination cannot guarantee cleanup hooks. `TurnStart`/`TurnEnd`
are RoomKit extensions, not aliases for Claude/Codex `Stop` continuation.
Manual `!` commands are user actions and do not fire agent-turn or tool hooks.

Each command receives one JSON object on stdin, including `hook_event_name`,
`session_id`, `cwd`, `permission_mode` and a `roomkit` object with `version: 1`,
`execution_id`, `agent_id`, `origin` and, where applicable, `turn_id` and `hook_id`.
Tool events additionally carry `tool_name`, `tool_use_id`, `tool_input`, and after
execution `tool_response`. Matchers are case-sensitive regexes over canonical tool
names (`shell`, not `Bash`), or session source/end reason. Empty or `*` matches all.
Prompt and turn events accept only empty/`*` matchers. No payload translation for
another application's tool schemas is implied.

Handlers within an event run sequentially; a refusal stops a blocking chain.
Independent tool outcomes may be observed concurrently. Configuration is fixed for
a turn, and changing enabled hooks is refused while it runs. In Plan mode, commands
are skipped unless their definition explicitly includes
`"roomkit": {"run_in_plan": true}`. That option allows the script itself to run with
your user permissions; it is not a read-only sandbox. Commands run at the project
root, also exposed as `ROOMKIT_PROJECT_DIR`, with the environment of the shell
tool described above: an API key exported in your shell stays out of them unless
`--inherit-env` names it.

The reusable `crates/roomkit-hooks` component bounds stdin to 1 MiB, each output
stream to 32 KiB and each command to 1–30 seconds (default 10). Each source allows
at most 60 seconds of handlers per event. Timeout, cancellation and normal exit
clean up the command's Unix process group, including remaining background members.

The sidebar shows activity and the latest result; `/hooks` shows bounded recent
output for explicit inspection. Private diagnostic logs store correlated identifiers,
status and duration, not commands, prompts, tool arguments/results or script output.
The last 100 executions are retained in memory; raw output is not restored on resume.

This first version deliberately rejects unsupported events/fields: `Stop`
continuation, `PermissionRequest` auto-approval, input rewriting, context injection,
asynchronous command mode, HTTP/MCP handlers and prompt/agent handlers come later.

## Project memory

Ask “How does project memory work?” to have an agent read this topic with `docs_read`. For example, say “Remember that Windows load tests run on the blue runner.” In a later session ask “Where do we run Windows load tests?” To remove the fact, say “Forget the note about the Windows runner.”

An agent with the `memory` tool receives a short index of note IDs and titles. It can search all note titles and bodies by words, read one note, save a new fact, or forget a note. Search still reaches notes omitted from the index. A save to an existing ID or a deletion needs the current revision returned by a search or read. If two sessions edit a note, the second writer must reread it. Use `/agents` to enable or remove the tool for a profile. An agent without it gets no index.

You can explicitly ask the agent to save an ordinary personal preference, even when it is unrelated to the project. For example, say “I like tea. Remember that.” A new session in the same project can then answer “Which drink do I like?” The agent saves preferences only on request and confirms after the save succeeds. It can also propose notes about stable conventions or decisions and wait for consent. Keep credentials and sensitive personal data out of shared notes. Ask prompts before a save or deletion. Plan permits search and read. Yolo applies the selected write directly. Notes are reference material. Repository instructions still come from AGENTS.md.

Markdown is the default. On Linux, state lives in `$XDG_DATA_HOME/roomkit-code` or `~/.local/share/roomkit-code`. On macOS it lives in `~/Library/Application Support/roomkit-code`, and on Windows in `%LOCALAPPDATA%\roomkit-code`. You can also select `--state-dir`. Under that directory, `projects/<project-hash>/memory/MEMORY.md` lists the notes and `<note-id>.md` holds each body. For a checkout with a local `.git` directory, the hash identifies that directory. A linked worktree shares those notes when its Git registration points back to the checkout. An unverified Git pointer or a home-directory repository above the workspace leaves memory scoped to the workspace. Separate clones and remote executors have their own scope. Outside Git the canonical workspace path identifies the project. Deleting a session leaves project notes available to other sessions.

Storage is capped at 256 KiB per project including the index, 256 notes and 32 KiB of body per note. A full store refuses additional writes and keeps existing notes. Shorten or forget a note to free space. At each generation the index and memory results share at most 1/32 of the known context window, capped at 1,024 estimated tokens (512 for a 16,384-token window). An unknown window uses 256. Tool results take priority over the index. A long result may appear as an excerpt. A note read in part ends by saying how many characters it leaves out: a save replaces the note with the text it is given, so a note longer than a read shows cannot be edited by reading it and saving it back.

To find an earlier discussion, ask “What did we decide about publishing the guide, and why?” The agent can use `memory` with `{"action":"history","query":"publishing guide"}` even if nobody saved a note. Results cite messages as `session#message`. With `{"action":"read","reference":"docs-review#12"}` the agent reads an excerpt of that message and up to two visible messages on either side in order. It can follow the first or last citation to continue. A search with no exact hits may return a labeled partial match. The search examines up to 512 ranked candidates per query. If a broad query misses the discussion, retry with a distinctive topic word.

Conversation lookup reads the current workspace's local RoomKit database, including sessions created by earlier versions. It covers other active top-level sessions in the same organization that both the terminal and the calling agent can read. Results contain visible message text. Audit events, blocked messages and private task rooms stay out of the results. A linked worktree has its own conversation database. Remote workers do not expose this lookup. Searches and passages run in Plan mode, share the existing memory budget, and do not create notes.

### Use a different memory backend

Configure a trusted server with `/mcp`. Pass an explicit TOML file with `--config`:

```toml
[memory]
backend = "mcp"
server = "notes"
```

Connect that server in `/mcp`. The same `memory` tool, permission checks and recall budget apply. The configured server handles the note index and note operations. Conversation searches and passages are processed locally. If disconnected, an explicit note lookup reports the connection to restore. Return to the default with `backend = "markdown"` and remove `server`. Switching backends selects the other store and leaves existing notes in place.

A compatible MCP server exposes a tool named `memory`. Code supplies `scope` (opaque project ID), `max_bytes` (262144) and `input` (the action arguments). The scope includes a private identifier from the local state directory so equal paths on different installations stay distinct. The authenticated server must isolate scopes, enforce the quota and check revisions atomically. Return one MCP text content item containing JSON of the form `{"notes":[{"id":"ci","title":"Windows runner","revision":"r1"}]}`, with `text` on a read only. Search may return an empty array. A mutation returns the affected note's metadata. The host validates the result and reserves this endpoint for the memory tool. Connect only servers you trust with your project notes.

## Project instructions: AGENTS.md

RoomKit Code automatically supplies global and project instructions to the
selected agent. Create `AGENTS.md` at the workspace root for shared conventions,
and place another in a subdirectory for rules scoped to that directory and its
descendants. More specific rules take precedence on conflicts; direct user
requests and application permissions remain authoritative.

Discovery order is:

1. `<state-dir>/AGENTS.override.md`, or `<state-dir>/AGENTS.md`.
2. `<workspace>/AGENTS.override.md`, or `<workspace>/AGENTS.md`.
3. The corresponding files along an explored path, from parent to child.

A nonempty `AGENTS.override.md` replaces `AGENTS.md` in the same directory;
an empty override falls back to `AGENTS.md`. The explicitly selected workspace
is the boundary, even when it is inside a larger Git repository. Ancestors above
that boundary, sibling directories and other assistants' configuration directories
are not searched. Names are case-sensitive; `CLAUDE.md`, `AGENTS.local.md` and
remote includes are not aliases in this version.

Global and root files are read before each agent turn, including after resume
or switching agents. They enter an application instruction after the user's
message, preserving the system prompt and the user's original text and images.
The engine keeps each turn's instruction as the agent's own row and replays it in
the agent's later turns where it was read, so that a request extends the one
before it and a provider's prompt cache keeps it. A turn of an agent whose
conversation compacts therefore carries the mode rule each time, but the files'
snapshot only when it changed since the latest one the agent still reads, which a
compaction's summary carries; a newer snapshot supersedes the earlier ones. An
agent reading its latest 50 messages carries the snapshot every turn (see
[Compaction](#compaction)). The host does not
rewrite earlier conversation rows. Nested rules are loaded
progressively alongside `read`, `code_outline`, `list`, `grep`, `glob` and `diff`.
Only the supplied target paths' ancestor chains are inspected, not every search
match or every directory under the project. A `patch` dry-run also loads scopes
for every source and destination, including both sides of moves.

Exploration results carry a `project_instructions` field beside the tool's text
when a rule or a loading error applies along the explored path. Directories
without rules add nothing, and the tool's text reaches the model as it is.
Unchanged scope snapshots are deduplicated within a turn, separately for each
session and agent; each new turn carries them again. Changed rules are reported
on the next exploration, and so are removed ones, in a later turn too: the agent
is told once that the rules it was given no longer apply. The conversation keeps,
for each agent, the directories whose rules it was given, so a conversation
resumed after a restart takes back the rules removed meanwhile and adds nothing
elsewhere. A conversation from before that record may hold rules removed since:
each directory's first exploration reports once, even when it finds none, over
all its later launches. So does a conversation whose record cannot be read, which
`/diagnostics` notes as `instruction_record_not_read`; a record that cannot be
saved is noted as `instruction_record_not_kept` and saved again with the next
change or turn. Both name the room, the agent and whether the store or the
record's form failed, never the error's text. The agent is instructed to read existing
files, inspect the nearest existing parent before creating files, and preview
patches before applying them. These are model instructions, not an enforced
proof of compliance: an arbitrary shell command, running process or remote MCP
tool can affect paths the application cannot infer. The agent must inspect those
scopes first. No file instruction grants tools, changes Ask/Plan/Yolo or executes
a hook automatically.

Use **/instructions** to inspect global/root sources, precedence and loading
errors, or **/instructions src/api/file.rs** for one file or directory. Paths
are workspace-relative; spaces are accepted without shell quoting. The panel
reads current files and does not modify a running turn. No reload command or
restart is needed; edits to global/root instructions take effect on the next
turn, while nested edits are picked up on the next exploration of their scope.

Files must be regular UTF-8 files, at most 16 KiB each, with a 32 KiB budget per
loaded chain (including source metadata). Oversized or unreadable files produce
diagnostics instead of silently truncated rules. A failed override does not
silently fall back. Symlinks below the configured roots are not followed, nor
are `..`, absolute target paths, or paths deeper than 32 components. Content is
sent to the configured model, and nested snapshots are retained with tool results
in the session history; keep credentials out of instruction files.


## Binary installation and updates

Starting with 0.6.0, releases include both frontends in one executable per platform
for Linux x86-64/ARM64 (glibc 2.35 or newer)
and macOS Intel/Apple Silicon (macOS 12 or newer), and from 0.14.0 for
[Windows](#windows-experimental) x86-64. Rust and Cargo are not needed
to use them. The terminal works without a display. Start the [desktop interface](#desktop-interface)
with `roomkit-code --gui`. Starting with 0.12.0, the window uses Metal on macOS.
On Linux, it requires a graphical session and a Vulkan driver. If you use Linux
without Vulkan, run `roomkit-code` in the terminal.

To upgrade a source-built 0.5.0 desktop installation,
run the release installer once or rebuild with `make gui install`. Subsequent
managed updates keep both interfaces.
The release workflow validates each native platform before publishing all five
binaries together. The macOS disk image, from 0.14.0, holds an application signed with an Apple
Developer ID and notarized. The macOS binaries that `install.sh` downloads have an
ad-hoc signature. Distribution builds do not contain local profiles,
provider credentials, conversations or private planning files.

For public downloads, follow the [README installation instructions](README.md#install).

### macOS application

`roomkit-code-macOS.dmg` holds one application for Intel and Apple Silicon. Drag it to
the Applications folder. It does not replace itself: when the version number in
**Details** announces a new version, download the new disk image, quit RoomKit Code and
drag the application again. Your profiles and conversations are elsewhere and stay.
To go back, do the same with the disk image of an earlier release.

The application contains the terminal interface as well. To start it by name, link
it in a directory of your `PATH`:

```sh
ln -s "/Applications/RoomKit Code.app/Contents/MacOS/roomkit-code" ~/.local/bin/roomkit-code
```

`install.sh` gives you a separate command with its own updates and rollback. Both use
the same profiles and conversations.

### Command installer

For private preview releases, use GitHub CLI with repository **Contents: read** access. Download the installer from the release before running it:

```sh
gh auth login
gh release download --repo roomkit-live/roomkit-code --pattern install.sh --dir /tmp/roomkit-code-install
sh /tmp/roomkit-code-install/install.sh
```

For a public release, the installer can also download anonymously with curl.
A specific stable version can be selected with `sh install.sh 0.1.3`. The
installer uses `sha256sum` on Linux or `shasum` on macOS, verifies the binary's
SHA-256 and version, and installs in `~/.local/bin`. Override this with
`ROOMKIT_CODE_BIN_DIR=/your/bin`. It never invokes sudo or edits shell profiles;
add the displayed directory to PATH if necessary. An existing unrelated binary
is not overwritten. Each checksum file is signed with the project's minisign key
(`src/updates/release-key.pub`). The installer requires `minisign` to verify the signature. On a machine without it,
`sh install.sh --allow-unsigned` explicitly selects checksum-only installation.
On Windows, `install.ps1` does the same with `-Version 0.14.0` and `-AllowUnsigned`,
and downloads public releases only.
The built-in updater always verifies the signature.

The installer comes from the release it installs and is not signed: who could
replace a binary could replace it too. To trust only the key, download the
binary with its `.sha256` and `.sha256.minisig` files from the release, and
check them before running anything:

```sh
minisign -H -Vm roomkit-code-vX.Y.Z-TARGET.sha256 -P RWSxO7fsDP+u4csK1pHZ2lwcpWCmOmBhgT0Wu5OlCxx6aEwsEe1FDtlK
sha256sum -c roomkit-code-vX.Y.Z-TARGET.sha256
```

A signature proves where a release comes from, not that it is the latest: it
does not expire, and a withdrawn release cannot be revoked. The updater refuses
a release older than the installed one, but an older signed release that is
still newer, served as the latest, would be offered.

Start `roomkit-code /path/to/project`. Configure a provider with `/providers`
and an agent with `/agents`. The terminal welcome screen shows the running version.
In the desktop app, click the version number at the bottom of **Details** to open `/update`.
Managed distribution installations check GitHub at most once per day in the
background, with a local cache; failures do not prevent conversations. No project,
conversation or provider information is sent. `/update` checks immediately and
presents the exact version, platform and destination before confirmation.
Installation never restarts or interrupts a conversation. Exit and relaunch to
use the new binary. `/update rollback` reviews and restores the previous binary.

Equivalent terminal commands:

```sh
roomkit-code --version
roomkit-code --update-check
roomkit-code --self-update
roomkit-code --rollback
```

Use `--yes` to confirm an explicit self-update/rollback without a prompt.
Disable automatic checks with `--no-update-check`, `ROOMKIT_NO_UPDATE_CHECK=true`,
or `[updates] check = false` in an explicitly selected TOML config. Manual
`/update` remains available. Private downloads reuse `gh auth token` locally, or
use `ROOMKIT_UPDATE_TOKEN` with Contents: read. Tokens are not saved by the
updater, sent to providers, or forwarded to the redirected asset host. The
shell installer requires `gh` for private downloads; it accepts the same token.

The managed entry point is a symlink to `.roomkit-code/current/roomkit-code`
inside the chosen bin directory. On Windows it is a hard link to the current
version's file, so the directory must be on a volume that supports them, such as
NTFS. Version directories are immutable; activation
replaces the link and holds an installation lock. The previous pointer
allows rollback. Each update removes every version other than the current and
previous ones, so the installation holds two binaries at most; a process still running an
older one keeps its open binary until it exits. Do not edit managed files
manually. Cargo/source builds and package-manager binaries
are never self-modified; `/update` explains how to install a managed release.
Rollback restores the binary only: it preserves application state and cannot undo
an incompatible data migration in a future release. Back up state before such a
migration as directed by that release's notes.

For the release process, see [RELEASING.md](RELEASING.md).

## Windows (experimental)

The terminal and the desktop window run on Windows 10 and 11. Releases include them
from 0.14.0: follow the [README installation instructions](README.md#install).
Code needs [Git for Windows](https://gitforwindows.org) to run commands.

`roomkit-code-Windows-Setup.exe` puts the program in
`%LOCALAPPDATA%\Programs\roomkit-code`, a shortcut in the Start menu and, if you keep
the option, the folder in your `PATH`. `install.ps1` installs the same program in the same
folder, without the shortcut, or in the folder that `ROOMKIT_CODE_BIN_DIR` names.

`/update`, `/update rollback` and the matching options work as they do on Linux
and macOS. You can update while sessions are open: each one keeps its version
until you leave it. Neither the installer nor the binary has an Authenticode
signature, so Windows SmartScreen asks before it opens the installer. To check it first,
install `minisign` with `winget install --id jedisct1.minisign`, download the `.sha256` and
`.sha256.minisig` files beside it in the release, then compare the two sums:

```powershell
minisign -H -Vm roomkit-code-Windows-Setup.exe.sha256 -P RWSxO7fsDP+u4csK1pHZ2lwcpWCmOmBhgT0Wu5OlCxx6aEwsEe1FDtlK
Get-Content roomkit-code-Windows-Setup.exe.sha256
(Get-FileHash roomkit-code-Windows-Setup.exe).Hash
```

To remove the program, close its sessions and use **Settings → Apps** in Windows. After
`install.ps1`, delete its folder and its entry in your `PATH`. Your
profiles and conversations are elsewhere and stay.

To build it from source instead, install Git, then:

- [Rust with rustup](https://rustup.rs).
- The **Desktop development with C++** workload of the Visual Studio Build Tools,
  with its CMake tools.

```powershell
git clone https://github.com/roomkit-live/roomkit-code.git
cd roomkit-code
cargo build --release --locked --manifest-path desktop/Cargo.toml
.\desktop\target\release\roomkit-code.exe C:\path\to\project
```

Add `--gui` to open the [desktop window](#desktop-interface). It draws with
DirectX 12, or with the processor when the graphics card does not support it.

For the terminal interface, use Windows Terminal. A pasted text keeps its line breaks and is not sent until
you press Enter. To attach an image from the clipboard, press Alt+V: Windows
Terminal keeps Ctrl+V for its own paste, which ignores images. For a copied file,
Ctrl+V sends the path. When the agent has **Image input**, the path of a PNG file
attaches the image.

The agent's commands, your `!` commands and command hooks run in the `sh` of Git
for Windows, not in cmd or PowerShell. They take paths with `/`, such as
`C:/Users/you/project`. To run something in PowerShell, call it by name:
`powershell -Command "Get-ChildItem"`. Code finds Git in `PATH`, in the folders
of its installer and in Scoop's.

What differs from Linux and macOS:

- Profiles and conversations live in `%LOCALAPPDATA%\roomkit-code`, which other
  users of the computer cannot read. A folder you choose with `--state-dir` gets
  the access rights of the folder above it: pick a private one. ChatGPT and Google
  sign-ins are kept in Windows Credential Manager. Windows does not open it to a
  session over SSH: use a connection with an API key there.
- Downloaded GGUF models run on the managed llama.cpp builds for Windows. Without
  developer mode, Windows does not let Code create symbolic links, so the Hugging
  Face cache holds hard links instead. They take no extra space.
- Closing the console window ends the session the way Ctrl+D does, but Windows
  gives it only a few seconds.

Uzu and the llama.cpp build for Muse Glimmer 1.5 are not available on Windows.
