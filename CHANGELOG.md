# Changelog

## [0.7.0]

### Conversations and editors

- **Talk and type in the same conversation.** Press **Ctrl+G** in the terminal or desktop to start or end a call. In `/voice settings`, choose GPT-Live or Gemini Live, an API-key connection, a voice and your audio devices. Ask the voice agent to hand a coding task to the current room’s agent. You can hang up while the work continues and review its tool approvals in the conversation. [Voice setup](https://github.com/roomkit-live/roomkit-code/blob/v0.7.0/USER_GUIDE.md#voice-conversations)
- **Use RoomKit Code from your editor.** ACP v1 editors such as Zed can launch `roomkit-code --acp`, supply stdio MCP servers, approve tool calls and cancel a turn. Reopening a saved thread restores its messages and tool calls. [Editor setup](https://github.com/roomkit-live/roomkit-code/blob/v0.7.0/USER_GUIDE.md#acp-editors)

### Models and agents

- Open `/models` to search Hugging Face for GGUFs as you type, browse Mirai checkpoints and download models in the background. Apple Silicon Macs running macOS 26.4 or later can run Mirai models locally with the bundled Uzu provider. Choose a checkpoint marked **Tool calling** for coding tasks. [Local model library](https://github.com/roomkit-live/roomkit-code/blob/v0.7.0/USER_GUIDE.md#local-model-library)
- llama.cpp agents remember sampling and reasoning settings for each GGUF. Enable **Image input** on a vision model to send pasted images or window screenshots. For Hub models, the matching vision projector downloads with the first image. Each connection can use its own `llama-server` executable.
- In the desktop **Agents** editor, search for tools by name and enable them individually. In `/providers`, choose **Add OpenAI API** to connect directly with an API key.

### Desktop control and remote work

- Enable **Computer use** in `/agents` and choose a desktop in `/machines`. An agent can inspect a window, click or type with `computer_act`, bring the window to the foreground and read the result. Vision agents can request a screenshot with a coordinate grid. Ask mode shows the machine, window and action for approval. Plan mode allows approved observations and blocks input. Run `roomkit-code --check-computer "NAME"` to test a saved connection. [Local desktops and Cua Spaces](https://github.com/roomkit-live/roomkit-code/blob/v0.7.0/USER_GUIDE.md#desktop-control-with-cua-driver)
- Start a Linux executor with `make docker-executor` to run delegated work in a separate checkout using Docker Compose.

### Installation and rollback

- The same executable opens the terminal or the native desktop. Linux supports x86-64 and ARM64 with glibc 2.35 or later and the ALSA runtime, with desktop support for X11 and Wayland. macOS supports Intel and Apple Silicon from macOS 12.
- Install `minisign` before using `install.sh`. The installer now verifies the signed checksum by default. Project hook approvals also track changes to the scripts they launch, and private state-file reads reject symlinks.
- **Before upgrading from 0.6.0**, privately back up `connections.json`, `agents.json` and each `projects/<project-hash>/agents.json` in your RoomKit Code state directory, plus any TOML launch configuration you edit. These files can contain credentials. `--rollback` restores only the executable. If you save an OpenAI API or Uzu connection, a custom llama-server path, per-model generation settings, the off reasoning effort or desktop tools, close Code and restore the affected 0.6.0 files before reopening it. [Installation and updates](https://github.com/roomkit-live/roomkit-code/blob/v0.7.0/USER_GUIDE.md#binary-installation-and-updates)

## [0.6.0]

RoomKit Code now ships one executable for the terminal and native desktop on
Linux x86-64/ARM64 and macOS Intel/Apple Silicon. Run `roomkit-code` for the
terminal or `roomkit-code --gui` for the window. Close a session and reopen it
in either interface to continue with the same history, providers and agents.

Managed terminal installations can upgrade with `roomkit-code --self-update`.
For a desktop installation built from the 0.5.0 checkout, use the release
installer once or rebuild with `make gui install`. The previous managed binary
is available with `roomkit-code --rollback`. Rollback switches the executable
and keeps application data, including any changes made with 0.6.0.

- Provider pricing rejects non-finite cache rates in TOML, including `nan` and `inf`.

- The desktop composer completes slash commands, recalls earlier inputs, identifies shell commands and images, and supports the send-now shortcut. Markdown links open or copy, delegated approvals link to their conversation, finished reasoning folds, and session details retain the last measured context after a refusal.

- `make gui install` installs both frontends from source as `roomkit-code`. Run `roomkit-code --gui` to open the window or `roomkit-code` to open the terminal.

- Permanent desktop deletion clears the room's saved summaries, plans and image attachments under its session lease. Compaction and deletion are serialized. Starting a new named session also clears any of these files left under its name by an earlier release.
- A wide desktop window opens session details alongside a started conversation. The welcome screen and narrow windows keep the composer visible by default.
- CI audits the standalone desktop lockfile for advisories, Git sources, licenses and duplicate crate versions. Run the same checks locally with `make gui-audit`. The desktop build omits unused Ogg playback codecs.

- The desktop transcript shows reasoning in smaller italic text and groups consecutive tool calls with their intention and a styled output preview. Expand a group to inspect each call. The working indicator counts elapsed time, including while the model is silent.

- New desktop conversations open with the RoomKit wordmark, application version and a centered composer with mode, agent, model, effort and command controls. The navigation rail switches directly between profile lists, and their Add buttons use a compact style.

- The desktop Agents and Providers menus group saved profiles, mark the active agent and give creation its own button. Catalogues use the full workspace and fit columns to the window, keeping search available while scrolling. Session details show the active model, effort and context usage alongside the conversation or in a full-width pane on smaller windows.

- The desktop history keeps its order, search and scroll position when selecting a conversation. A trash button asks for confirmation before permanently deleting the selected conversation’s local history. The composer offers model and reasoning effort selectors and shows when the agent is working.

- Type `@` in the desktop message editor to choose an open session, an online executor profile or a running task. Click a result or select it with the arrow keys and Enter or Tab. Send the message or task with Ctrl+S or the Send button.

- The desktop window uses the RoomKit application icon. Its timeline offers Back to bottom, reports execution outcomes and shows where messages sent during a turn went. Send now or Ctrl+Enter interrupts the current work and answers the message. Attached views also report background process and shell endings in the originating conversation.

- The desktop edition opens a native window with `--gui`. It shares sessions, commands, tool presentations and permission decisions with the terminal. Build it with `make gui`. The native window uses the RoomKit logo and colors and provides direct navigation to sessions, agents and providers. Searchable menus and forms keep their actions visible while scrolling. The left sidebar lists recent project conversations with search and independent scrolling. Your messages appear in boxes, agent replies flow directly in the transcript, and tool rows show their status and expand to reveal output.

- Built on RoomKit Rust 5a91d0e2 with roomkit-providers bb1cfd6, roomkit-tools 0ae0386 and roomkit-tui a9b0e0d. An MCP server that speaks MCP 2026-07-28 is reached in that revision: the connection asks it `server/discover` first, and reaches any other server through the `initialize` handshake as before. A server that leaves that question unanswered is reached 10 seconds later, within its connection timeout. A local skill whose `allowed_tools` or `requires` holds an unquoted name followed by a colon and a space (`- issue_refund: money`) is refused, where it restricted a tool of that whole name and left `issue_refund` open: quote such a name.

- A conversation can start a background process, and keeps the output of its commands, when the finished processes or the stored outputs of other conversations fill the application's limits (32 processes, 64 outputs): the process that finished first, or the oldest finished output, makes room, whoever started it. Four conversations holding eight finished processes each kept every other one from starting a process until the application restarted, and four holding sixteen outputs each left the others' long outputs unreadable.

- A session message, a follow-up sent to a task or a peer's question handed to an agent while it works no longer fails the turn on an Anthropic connection: the turn reads it as a user's message, as an idle agent does. It was sent as the assistant's own words, last in the request, which the Messages API refuses (`This model does not support assistant message prefill`).

- What another running instance changes of a connection or an agent (an address, a key, its tools) reaches this instance's agents the next time `/providers`, `/agents`, `/model` or `/effort` opens. The menu showed the new values while the agents went on with the ones they were assembled from, until the next launch. An agent that runs a task, or cannot be assembled on the new values, stays as it was until a later opening.

- A conversation compacts for an agent that takes it over from another: the turns the first agent answered were one turn to the second, so nothing compacted and `/compact` found the conversation too short. A summary names another agent's answers as that agent's, where it read them as the user's.

- Skills: a skill is refused for another assistant's invocation field however its frontmatter spells it (after a byte order mark, with a space before the colon, in quotes), where such a skill was loaded without its restriction; a manifest named `skill.md` is read; and more skills than one manifest takes (65,536 characters) are all discovered, the bound applying to what an agent selects.

- Executor pool, after the coordinator restarts: what you write in a task's conversation goes to the worker the task was placed on, where it could go to any worker; and a message sent to a task the previous launch left running is delivered as to a task that ended, where it was answered "waiting for its worker" for ever.

- A session message whose sender can no longer be told that it was not delivered no longer stops the messages after it: the notice is dropped. The inbox tried that notice again every five seconds, across restarts, and delivered nothing else.

- An unattended launch no longer fails when the reader of its `--json` events, or of its progress, falls behind: the launch keeps the lines until they are read. It ended with "The conversation stopped before its turn ended" once the reader's pipe and 256 more events were full.

- A project note longer than a `memory` read shows ends by saying how many characters are left out and that saving the text back would lose them. The read ended on a bare ellipsis, and an agent that read a long note then saved it back cut it there.

- A conversation whose settings cannot be read just then keeps them: a failed read was taken for no settings, and the launch's mode and the agent's own model were kept over what the conversation had. `/resume` and `/new` now say that the history could not be read.

- Once an MCP server reconnects, the other agents that use it take its new connection even when the agent shown could not be assembled again; they kept a closed connection until the next launch.

- Command hooks run for the turns the application opens by itself: after a background process ends, in a delegated task and when its result comes back. Such a turn runs `TurnStart`, the tool hooks of its calls and `TurnEnd`, under the engine's `turn_id`. With a `PreToolUse` hook enabled, every call of such a turn was refused, and no other hook saw it.

- The Herdr integration waits longer between the tries of a report that keeps failing and records it once, where a call that succeeded beside it restarted both each second. A downloaded GGUF is written to disk before it is listed as installed. A second launch that finds the project still being opened by another says so.

- `list_sessions` tells the agent that the session group could not be reached, as `send_message` does, instead of listing no session. The executor inventory still lists its workers after the Redis server's clock stepped back, and a worker whose record does not read is refused a slot rather than failing the claim.

- Deleting an agent no longer changes the agent the project opens with unless it was that one. A launch that brings its connection to a full store is refused instead of saving one that made every later launch fail, an agent or a connection cannot take the engine's own IDs `host` and `system`, `--base-url` or `--model` set to nothing, as by an empty variable, leaves the configuration file's value in place, and a pasted API key or MCP timeout is read without its trailing space or line break.

- A shell command that runs on in the background shows as running under its process ID, where its card read "exit unknown · incomplete output" as a failure. A changed file with a very long path, or several hundred changed files, no longer freeze the sidebar or empty the `/files` panel. In `/processes`, the page after the last one keeps the latest output instead of an empty page, and a long task's conversation in `/tasks` says when its start is not shown.

- `/resume` lists and dates the sessions by their latest message; a session written in again stayed at the date it was created. A message written while the first turn works no longer names the conversation in place of the request it adds to.

- A delegated task that calls `plan_mode_enter` is told that only the person changes its conversation's mode, instead of being answered that the mode is now Plan while nothing changed. Plan storage that cannot be read says which of its version, conversation, agent, count or selection is wrong. A worker launched with `--compact-tools` may call the discovery tools.

- An update downloads over a slow connection: the binary's transfer is bounded by a 30-second pause without data, in the application and in `install.sh`, where it was cut after two or three minutes in all.

- Ctrl+C while RoomKit Code opens or closes, and a SIGINT sent to it, close it as leaving does: the agents' processes are stopped. An unattended launch whose output and error readers left, as with `2>&1 | head`, still closes and keeps its exit status, and a worker goes on when its standard error is gone.

- A message written while the agent works reaches the running turn when the conversation keeps its own model or effort, and on a worker serving several profiles. It previously waited for the turn to end.

- Session messages accepted before a restart stay pending if the group's Redis is unavailable. Local correspondence continues. Relaunching in the original group delivers the pending messages.
- The executor inventory skips malformed binary worker records and still lists healthy workers.
- Managed llama.cpp builds, servers and GPU probes use a filtered environment. Downloads verify cached GGUF blobs against the expected SHA-256 before publishing a snapshot.

- Try `--compact-tools` to keep a task-oriented inventory in the prompt and load specialized native tool schemas on demand through RoomKit Tool Search.

- Find earlier workspace discussions through the memory tool, read the visible messages around a match, and cite the original decision without saving a note first.

- With a configured Google OAuth client, sign in to Gemini from `/providers`, select a quota project, and discover or run its models using renewable credentials. Gemini also accepts an API key.

- Add native Google Gemini and OpenRouter connections to `/providers`, `--provider` and TOML, with API-key authentication and model discovery.

## [0.5.0]

RoomKit Code 0.5.0 adds automatic session titles, project memory, beta remote
executors and session messaging, and a model picker with GGUF downloads for
llama.cpp. It ships signed checksums for Linux x86-64 and ARM64 (glibc 2.35
or later) and for Intel and Apple Silicon Macs (macOS 12 or later). The macOS
binaries use ad-hoc signing and are distributed without notarization.

**Before upgrading from 0.4.0**, close RoomKit Code and back up its state
directory (the directory selected by `--state-dir` if supplied). On first
open, 0.5.0 upgrades existing agent profiles from schema 4 or 5 to schema 6.
Version 0.4.0 cannot open the upgraded profiles. To return to 0.4.0, restore
the previous binary and use the pre-upgrade state backup.

- Interactive conversations get a short title from their active model. The header, session list and recipient picker show it; a manual rename always wins. Group peers can read the shared title at the original address.

- Agents can recall and maintain bounded project memory across sessions and linked Git worktrees, including ordinary personal preferences explicitly saved by the user. Choose the local Markdown store or a compatible MCP server in the launch configuration.

- `/effort` shows the native levels of a loaded llama.cpp template or opens the reasoning budget. A conversation can set its own token limit and restore the agent default.

- Set a per-agent llama.cpp reasoning token budget in `/agents`. Local generation diagnostics show the requested reasoning limit, output budget and finish reason.

- GGUF downloads show live progress while the conversation stays available. Use `/downloads` to cancel, select a finished model or delete an installed quantization after confirmation.

- Explain incomplete llama.cpp generations in the conversation and `/diagnostics` with the finish reason, effective output budget, and reported output tokens.
- Local model switches keep the agent’s llama.cpp context window. Edit it in `/model`. Hugging Face search defaults to text and vision-language GGUFs and offers an all-models search.

- The GGUF picker distinguishes repositories from installable files, reports empty results and lets a failed search be retried from the same form. Confirming a choice shows a pending request until the host responds.

- Local context overflows show the request size, server limit and agent setting to change. A compaction warns when the remaining request is still estimated to fill the local window.

- Run GGUF models through the managed llama.cpp provider. The model picker can search public Hugging Face repositories, download a quantization in the background with a sidebar progress bar, and select cached files offline. The sidebar and footer show the model name and quantization. CodeLALA uses a separate, versioned OVH runtime.

- Releases are signed. Each checksum file is signed with the project's minisign key where the release is built, and the updater installs nothing whose checksum that key did not sign. `install.sh` checks the signature when `minisign` is installed and says when it could not. Versions published before this one are unsigned: the updater of this version does not install them, and an unsigned latest release that is not newer reads as no update rather than as an error. A refused signature says why (another key, an old algorithm, a forged file). The user guide shows how to check a release by hand without trusting `install.sh`, and what a signature does not prove.

- The result of a delegated task that ends while the agent is still telling another task's result now waits its own turn, and the agent reads it as the application's notice of that task. It was handed to the running answer as words of a participant, with the mark of the task's result neutralised as a copy: when two delegated tasks ended close together, the agent read the second one's outcome as something a participant said.

- This release uses RoomKit Rust e6f92c6d, roomkit-providers 708ff3f3, roomkit-tools 171ba55 and roomkit-tui 8f6ba8c. The executor pool and session groups use the Redis turn backend from roomkit-providers (`roomkit-providers-redis`), and sessions use its SQLite store (`roomkit-providers-sqlite`). Both keep their existing configuration and session files. When a delegated task ends early, the requesting agent receives its stop reason.

- Session groups (beta) can authenticate their members: with the same secret of at least 32 bytes in `ROOMKIT_SESSION_GROUP_KEY` on every member, each message between sessions is sealed, and a message the key did not seal is refused. The receiving session answers with a sealed receipt, without which the sender does not count the message as delivered: whoever answers in the broker in a member's place cannot confirm it. A refusal says why on the sender's side (no key, another key, a key on one side only) and is recorded as `session_message_refused` in the refusing session's diagnostics, once per kind. Without the variable a group works as before, open to anyone who can write to its Redis. The guide states what the key does not cover.

- The executor pool's and the session group's fingerprints are computed without the Redis URL's user and password. A fingerprint is shown in executor addresses and kept in rooms, where a digest of the whole URL let its password be guessed. Delegated executor sessions and session addresses recorded before this change are not continued under a URL that holds credentials: start them anew.

- Closing the terminal or sending SIGTERM or SIGHUP to an interactive launch now closes it as leaving does, a signal received while it opens included: the agent's processes are stopped, and SIGTERM prints the exit report. A third signal exits at once. `--prompt` launches and workers close on SIGHUP too, unless they were started with it ignored, as under `nohup`; in `--prompt` the second signal no longer skips the close.

- Command hooks start with the shell tool's filtered environment, not the whole one: an API key exported in your shell stays out of them unless `--inherit-env` names it. A hook's review now covers the project scripts found in its command, which the review panel lists: once one changes, the hook fails until it is reviewed again in `/hooks`. An enabled hook that launches such a script needs one review after this update; the others stay enabled. The review panel shows a command's control characters instead of leaving them out.

- A key given in `ROOMKIT_API_KEY` (or `ANTHROPIC_API_KEY`) is no longer copied into the first connection's profile: the profile records the variable's name and reads it at each launch, so a rotated key is used and the variable must stay set. Connections saved earlier keep their stored key.

- Changing a connection, reloading skills or reconnecting an MCP server now reaches every agent already assembled, not only the one shown: another agent no longer keeps a replaced key until the next launch.

- A failed compaction says why (credential refused, rate limit, context too long…) and records it in the diagnostics. After two failures in a row the next tries are spaced, from one minute up to fifteen, instead of sending a full-size request at every message; `/compact` still tries at once. A saved summary that cannot be read is set aside rather than replaced silently.

- A launch that fails after loading the profiles releases what it opened and records where it stopped. A session whose creation was interrupted is completed by the next launch. A launch whose session group's Redis cannot be reached opens without the group and says so in the conversation, instead of refusing to start.

- Connections and HTTP MCP servers that would send a credential over plain `http://` to a host outside this machine and its local network are refused when saved.

- A conversation no view opened no longer inherits a launch's Yolo mode.

- Executor pool (beta): a task waiting for a slot survives Redis errors for 30 seconds; a worker record that does not read, one that is not JSON included, is left out instead of stopping the pool, and its worker replaces it when it registers again; a worker whose heartbeats fail says so and stops after five minutes; a lost slot cancels the worker's turn; a worker's tool result past 256 KiB is omitted from its report.

- Updates follow a download redirect to github.com only for this repository's releases.

- Errors keep their cause: plan storage names what is wrong with its file or directory, a settings file is named, `--config` errors give the line, Redis errors say whether the host, the credentials or a timeout failed, and a busy history is no longer reported as a missing session.

- The Herdr reporter backs off up to one minute between failed calls and records a failure once, not every second. Panics are recorded in the diagnostic log in `--prompt` launches and workers too.

- Agents can use `list_sessions` and `send_message` to contact a delegated executor session by its `child_room_id`, including after handback. Explicit replies return to the asking agent. A conversation turn preserves the recorded task outcome.

- The parent terminal shows a failed task’s reported stop reason.

- Interactive agents and executor workers now default to 200 tool-call rounds per turn.

- The pool submits each turn directly to the reserved executor instance through
  RoomKit. A task already handed to a worker is never replayed on another.

- Typing `@` opens a filterable recipient list in the composer. Choose a session to message, open a running executor task, or start a task on a selected machine and profile.

- Session correspondence records typed messages before sending and keeps one outcome per remote question. A recipient that restarts in the same group can finish mail it already accepted. Idle inboxes skip previously scanned history.

- A reply from another session appears after the text already being written when it arrived. Reopening the conversation preserves that order.

- Delegated workspace tools honor the coordinator’s project command hooks and report their outcomes there. Waiting tasks share a pool inventory refresh.

- Idle sessions recover addressed messages and replies after a transient storage failure. Pinned test tasks wait for a worker with a Git checkout.

- Messages and replies between sessions appear in italics in the live conversation
  and when reopening its history.

- Agents in the same experimental session group can discover one another with
  `list_sessions` and start an asynchronous exchange with `send_message`.
  An answer reaches the asking agent while it works or resumes it after its turn.

- Named interactive sessions on different machines can exchange messages with
  `--session-group GROUP` through a trusted Redis connection (experimental).
  Each session keeps its own workspace, model, tools and history.

- Open project sessions on one machine can exchange messages (experimental).
  Type `@review message` or choose a recipient with `/message`. The recipient's
  current agent can reply directly, including while it works on another request.

- Two active beta executor tasks can exchange a question and reply when the
  parent enables consultation on both. The parent sees the exchange, including
  the machines and task IDs. Each task keeps its normal tool permissions.

- Beta pool workers report their Git checkout in the inventory. A Rust test
  task can pin a full commit SHA and return the verified revision, platform,
  duration and Cargo result from a disposable checkout.

- The executor guide explains how to coordinate coding and review tasks through
  the parent conversation and test the same Git commit on multiple machines.

- The agent’s built-in guide now identifies the executor pool as an opt-in
  beta and shows how to find the requested model and delegate to its worker profile.

- Configure the executor pool from `/executors` on each machine. Scheduling is
  opt-in per workspace. The open coordinator applies changes when you save.
  Filter the machine list and open a worker to inspect its resources, models
  and profile tools. Workers now advertise their working directory and RoomKit Code
  version in the terminal and in `list_executors`. Use `--executor` to start a worker with its saved group,
  connection, labels, capacity and local agent profiles, or `--local` to edit
  the configuration offline.

- Short Redis interruptions can recover during slot renewal. Linux workers
  account for parent cgroup memory limits when advertising available RAM.

- An experimental executor pool routes remote file tasks by execution OS, labels,
  available memory, load and free slots. Use `--executor-pool GROUP` on the
  owner, `--serve-pool GROUP` on each worker and `/executors` to inspect placement.
  The owner and pool workers can call `list_executors` to read the same live
  machine inventory, including the model each worker advertises. Pool workers
  can run natively on macOS and accept tasks requiring `os=macos`.
  Repeat `--worker-profile ID` to serve several local agents on one worker.
  The inventory shows each exposed profile's model and tools. Target a profile
  with `context.executor.profile`; profiles share the worker's slot limit.
  Each placement shows the machine, profile and model in the parent conversation.
  Pool profiles can opt into `cargo_test` to run a crate's Rust tests and report
  their exit code and output under the parent's command permissions.

- An experimental Linux worker can run a delegated coding task in its own
  workspace over Redis. Start the worker with `--serve-worker GROUP` and
  the interactive owner with `--remote-worker GROUP`.

- Model providers now report how an answer ended in a common vocabulary.
  Anthropic's retry
  with a larger output budget, made once when a reply is cut at its token
  bound before showing anything, is also made when the cut comes from a full
  context window: the engine tells the two alike. And the diagnostics log
  records how a request ended in that vocabulary (`stop`, `tool_calls`,
  `length`, `refusal`), where it recorded Anthropic's own words.

## [0.4.0]

Release for Linux x86-64/ARM64 and macOS Intel/Apple Silicon, built on RoomKit
Rust 0.3.0 with roomkit-providers edc7d5e, roomkit-tools 884d470 (0.2.0 and
three commits) and roomkit-tui abfd525 (0.3.1 and two commits).

Linux requires glibc 2.35 or newer. macOS requires version 12 or newer; binaries
are ad-hoc signed, without Apple Developer ID signing or notarization. No
application data changes: rolling back to 0.3.1, 0.3.0, 0.2.1, 0.2.0 or 0.1.3
from the application keeps conversations and settings readable.

- The OpenAI and Anthropic model providers now come from roomkit-providers:
  RoomKit Rust 0.3.0 holds no model provider of its own any more. Settings,
  sign-in and conversations are unchanged.

- A connection to a model server now trusts the certificates `SSL_CERT_FILE`
  or `SSL_CERT_DIR` name, else the system's, where the application trusted
  only the authorities built into it: a server behind a private authority
  answers once `SSL_CERT_FILE` names that authority's certificate. A server
  whose certificate is not trusted is told as "The provider request failed.
  Retry the request", where it read "Cannot reach the model server": a retry
  does not help, the certificate is to be trusted.

- Proxy variables are followed as before. A SOCKS proxy named in `ALL_PROXY`
  is refused as the connection is set up ("Cannot initialize the OpenAI
  connection"), where the request failed with "Cannot reach the model
  server".

- RoomKit Rust 0.3.0 hands a running turn only the next messages of whoever
  wrote the message it answers. Nothing changes for what you write while an
  agent works: it still reaches the running turn at its next step, a task's
  turn and the turns the application opens (a background job's end, a task's
  result) included, because the terminal now hands the message to the turn
  itself. A background job's end still reaches the turn its agent is running.
  A turn that is interrupted, fails or reaches its round limit before its next
  step does not read an end it was handed, as before.

- `url` moves to 2.5.9, which no longer overflows the stack on a deeply nested
  `blob:` address (RUSTSEC-2026-0592).

## [0.3.1]

Corrective release for Linux x86-64/ARM64 and macOS Intel/Apple Silicon.

Linux requires glibc 2.35 or newer. macOS requires version 12 or newer; binaries
are ad-hoc signed, without Apple Developer ID signing or notarization. No
application data changes: rolling back to 0.3.0, 0.2.1, 0.2.0 or 0.1.3 from the
application keeps conversations and settings readable.

- Signing in with ChatGPT from another computer no longer ends on a key that
  does nothing. Enter sends the pasted return address: the form holds one
  field, and Enter only moved to a next field it does not have (roomkit-tui
  a7da9e2; Ctrl+S sends it as before). The form now says that the browser's
  connection error at `127.0.0.1` is the expected end from another computer,
  and the line beside the field that the whole address is pasted, from
  `http`. An address that is not this attempt's is refused with a line saying
  so, as before; pasting again then replaces the first paste, which the
  masked field kept and joined to the second.

## [0.3.0]

Release for Linux x86-64/ARM64 and macOS Intel/Apple Silicon, built on RoomKit
Rust 0.2.0 with roomkit-tools 0.2.0 and roomkit-tui 0.3.0.

Linux requires glibc 2.35 or newer. macOS requires version 12 or newer; binaries
are ad-hoc signed, without Apple Developer ID signing or notarization. No
application data changes: rolling back to 0.2.1, 0.2.0 or 0.1.3 from the
application keeps conversations and settings readable.

- Follows roomkit-tui c1860af: its 0.3.0 and the notice for a conversation
  left. What you meet differently:
  - Web addresses are links wherever an agent or the application writes
    them: a question and its options, an approval's detail, the notices under
    a card, a form or a panel, a model's reasoning, a tool's arguments and the
    sidebar, also in quotes such as “…” or before `。`. An address a hidden
    control character cuts links as it shows, never to its first part.
  - A question asked while you are in a task's room leaves a notice there,
    `An agent of a conversation you left asks you a question: /resume it to
    answer`, where nothing showed; the card waits in the conversation.
  - On a question card, a long option wraps under its number, your own words
    wrap on up to three rows with the cursor where you type, a single-choice
    answer is the option or your words, never both, and a paste past the
    answer's 4 KiB says so.
  - A provider's refusal the activity row's controls would cut wraps below
    them, and a narrow footer drops whole figures and ends in `…` instead of
    cutting one (`≈ $1` for $133.32).
  - A decision for a turn you did not start, a task's or another channel's, is
    saved at once; a message sent during a turn that fails in a turn of its
    own shows the failure once; the conversation's cost counts its own
    agent's turns, live as after a relaunch; a run that ends takes its
    questions with it, and a blank paste is not sent.
- Follows roomkit-tools 0.2.0, whose tools give the model their text alone
  and the views their data; the hook that did so here is gone. A result's
  nested project instructions are still a `project_instructions` field beside
  its text, and a command hook's `tool_response` still holds the data, the
  text and those rules. What an agent meets differently:
  - A shell `timeout_ms` above the terminal's two minutes is capped and the
    result says so, where the call was refused: the command runs to the
    maximum, then moves to the background. An unattended launch and
    `process_start` still refuse one above their maximum.
  - A finished process makes room at the quota of eight per agent: after
    eight builds moved to the background, the ninth long command was killed
    and `process_start` refused until a `process_stop` with `forget`. A
    start is still refused while the agent's eight jobs all run.
  - A process started or moved to the background says how long it may run;
    a moved command also says that `process_read` reads it from offset 0.
  - Shorter texts: `code_outline` gives one line per symbol, `plan_create`
    the IDs and statuses of the plan it created, `docs_list` and
    `docs_search` no revision.
  - `grep`, `glob` and `patch` return what they found or previewed at a host
    bound, naming it, where they failed.
- A compaction no longer loses the oldest messages it stands for. Its summary
  read the newest lines that fit half the ceiling and said how many older ones
  it left out, and the compaction then removed them all from what the agent
  reads: a constraint the user set early could vanish, for instance after
  `/model` moved a long conversation to a model with a smaller window. Lines
  past one request are now summarized in parts, oldest first, each part
  carrying over the summary of the ones before. Past four parts the longer
  lines are cut shorter to fit them, to 200 bytes at the shortest, and the
  summary says it was cut when any part was.
- A shell command that rewrites a file with as many bytes and sets its
  modification time back is listed as changing it: the file's inode change
  time, which a command cannot set back, now counts beside its size and
  modification time, and `/files` and the sidebar no longer say "No files
  changed" after a real change. A file over 1 MiB, compared by these alone,
  is also listed when only its mode or links change.

## [0.2.1]

Corrective release for Linux x86-64/ARM64 and macOS Intel/Apple Silicon.

Linux requires glibc 2.35 or newer. macOS requires version 12 or newer; binaries
are ad-hoc signed, without Apple Developer ID signing or notarization. No
application data changes: rolling back to 0.2.0 or 0.1.3 from the application
keeps conversations and settings readable.

- Copying with the mouse works on macOS whatever the terminal: a copy also
  writes the Mac's own clipboard, beside OSC 52, which Terminal ignores and
  iTerm2 refuses by default; it read "Copy requested" while nothing was
  copied. Over SSH the terminal alone copies, as before. Follows roomkit-tui
  c1c1586.

## [0.2.0]

Second public binary release for Linux x86-64/ARM64 and macOS Intel/Apple
Silicon, built on RoomKit Rust 0.2.0.

Linux requires glibc 2.35 or newer. macOS requires version 12 or newer; binaries
are ad-hoc signed, without Apple Developer ID signing or notarization. No
application data is migrated: rolling back to 0.1.3 from the application keeps
conversations and settings readable.

- Builds on RoomKit Rust 0.2.0: follows roomkit-rs at its `v0.2.0` tag, with
  roomkit-tools 878feb5 and roomkit-tui 26c67c8, which follow it too.
- Choosing a model, with `/model`, **Change model** or for a new agent, takes
  the context capacity its server reports for it, or clears it when it reports
  none: the agent compacts under that model's window, no longer the one it
  replaces, which a 1M capacity kept on a 128k model let the provider refuse.
  A conversation on another model than its agent's keeps that model's
  capacity.
- A long conversation of short messages no longer loses its oldest ones: a
  turn reads its latest 2,000 rows, and messages past them left what the agent
  reads with no summary standing for them, the tokens never reaching 80 % of
  a large window. The conversation now compacts past 1,600 rows too, and keeps
  whole no more than 600. A compaction's file on disk is also written as the
  conversation then stands: a write started before a newer compaction could
  land after it, and the next launch read the older summary. After a
  relaunch, `/compact` before any turn carries the previous compaction's
  `AGENTS.md` snapshot, and counts the system prompt and the tools in the size
  it tells.
- Herdr no longer reports the application idle, and the agent done, while a
  delegated task runs: it reports working until the task's result is said,
  and notifies once. Running processes label the idle state, as
  `idle · 1 process`, shown where Herdr's agent rows include `state_text`.
  The user guide's new Herdr section, an embedded document of its own,
  gives that layout.
- Follows roomkit-rs cbacf85. A delegated task's result reaches the agent
  that asked with its `[Background task from …]` header again: the engine now
  keeps that header only where the text opens, and the application's
  instruction came first, so the agent read a placeholder in its place. An
  Anthropic request is still retried as before, with a larger budget when
  reasoning spent its output or repaired when the API refuses its replayed
  reasoning, now that the engine tells a request's input as it starts; a turn
  stopped before its end counts that input in its usage.
- A skill may declare `allowed_tools`, the tools it keeps from the agent until
  it is activated, and `requires`, the tools its activation needs; such a
  skill was refused before. Follows roomkit-rs f110fcc.
- A `shell` command can run in the background as one of the agent's
  processes: with `run_in_background` it starts there and returns its
  `process_id` at once, listed in `/processes` and read with `process_read`.
  In the terminal, a command still running at its timeout moves there instead
  of being stopped, so a build whose length nobody can foresee runs to its end
  and the agent is told when it does; an unattended launch still stops it. The
  system prompt says which applies, and steers servers and long jobs to
  `run_in_background` rather than `&`.
- In the terminal, an agent is told when a background job it started ends: a
  process from `process_start`, or what a `shell` command left running
  (`server &`), which now runs on until the application closes instead of
  stopping with its command. The agent reads the end in a turn of its own, or
  in the turn it is running, without polling. A stop is not told.
- Web addresses in code (inline or in a code block) open whole with
  Cmd-click or Ctrl-click, even when wrapped over several lines; only the
  first line opened before.
- A web address in an error below the activity line, such as OpenCode Go's
  console link, opens whole with Cmd-click or Ctrl-click from any of its
  lines, even where `…` cuts it. Copying the error with the mouse no longer
  replaces it with "Copy requested".
- A long paste shows in the input as one block, `[Pasted text #1 · 13 lines]`,
  instead of every line; the message sent carries the pasted text.
- Kimi K2.7 Code answers through OpenCode Go: tool schemas list their
  variants under `anyOf`, which Moonshot accepts behind a `$ref`.
- A provider's refusal shows the provider's own words below the explanation,
  such as OpenCode Go's "hosted outside Europe and the United States, select
  Global" and its console link, where it read only "rejected the request
  format or parameters".
- Stop hook descendants created during process-group cleanup on macOS, while
  keeping the leader PID reserved until signals finish and preserving the
  existing output deadline and permission failures. Bound reaping by the same
  cleanup deadline when a child refuses to stop.

## [0.1.3]

Initial public binary release for Linux x86-64/ARM64 and macOS Intel/Apple Silicon.

- Detect newly created shell files even when filesystem timestamps are coarse
  or an archive preserves old modification times while changing ignore rules.
- Run the instruction-file FIFO rejection test on both Linux and macOS.
- Recognize managed installations through parent directory aliases, including
  macOS temporary paths, when updating or rolling back.
- Finish compaction records before shutdown so resuming immediately does not
  wait for a missing delivery cursor update.

- Explore, plan, edit and test projects with Ask, Plan and Yolo permissions.
- Configure Anthropic, OpenAI-compatible, ChatGPT and OpenCode Go connections.
- Resume local conversations, recall earlier inputs and open provider links
  with the same terminal rendering as conversation links.
- Use file and code tools, shell commands, delegated tasks, MCP, skills and hooks.
- Install checksummed binaries without Rust; review updates and roll back to
  the previous binary from the application.
- Provide a concise illustrated README, a complete embedded user guide and
  a verified four-platform draft release workflow.

Linux requires glibc 2.35 or newer. macOS requires version 12 or newer; binaries
are ad-hoc signed, without Apple Developer ID signing or notarization.

## [0.1.2]

Unpublished release attempt. Native macOS checks exposed a terminal test that
stopped draining output while waiting for shutdown. The tag is retained;
version 0.1.3 fixes the test and includes the initial public release features above.

## [0.1.1]

Unpublished release attempt. Native checks found a macOS-only test compilation
failure and unreliable shell file detection on Linux. The tag is retained;
version 0.1.3 includes the fixes and the initial public release features above.

## Development history

- Provider sign-in links use the conversation's Markdown renderer, with a
  clickable "Open sign-in page" label and the full address available to copy.
  Links in provider field help are clickable too.

- Links in agent replies are native terminal hyperlinks, including Markdown
  labels, bare URLs, wrapped text and tables. Sign-in links are underlined and
  share Codex's OSC 8 wire format.

- The sign-in link supports native terminal browser opening (Cmd-click on macOS
  or Ctrl-click on Linux in compatible terminals), including over SSH.
- Resuming a conversation restores Up/Down recall from its saved messages,
  instead of showing only inputs typed since launch, such as `/resume`.

- Up/Down reliably browse complete input-history entries, including multiline
  messages and commands, and restore the unfinished draft and cursor.

- ChatGPT sign-in shows the browser link and a masked return-URL field
  together, using the same flow locally and on a remote machine. The pasted
  one-use callback completes sign-in without port forwarding.

- A ChatGPT plan usage limit now explains where to check the plan or app
  limit in ChatGPT Settings > Usage, instead of reporting invalid request
  parameters when the Responses stream rejects inference.

- The context gauge follows a compaction (RMK-1648). A compaction made between
  turns, such as `/compact`, sends no request of the agent's: the gauge kept
  the measure of the history before it, until the next turn's first answer,
  and showed it again after a relaunch. It now shows the size the compaction's
  line tells, as an estimate marked `~`, until the agent's next turn ends. The
  estimate is kept with the compaction, so a relaunch shows it too
  (roomkit-tui 03b0588, RMK-1646).

- A conversation keeps its model, its reasoning effort and its mode. `/model`
  and `/effort` changed the agent itself: every conversation of that agent, in
  every project for a global one, answered on the model chosen last anywhere.
  They now change the conversation you are in and nothing else. The agent's
  own model and effort, which a new conversation starts with, are set in its
  form in `/agents`; saving the form with another model also applies it to the
  conversation you save it from. A conversation stored before keeps the model
  of its last answer. A conversation also opens in the mode it was left in,
  Yolo included, unless `--mode` names one; a launch without the terminal
  interface keeps its own mode.

- A conversation keeps its agent. Selecting an agent in one conversation
  changed the agent of every other: back in a conversation, with `/resume` or
  at the next launch, the view showed the agent selected last elsewhere, and
  the next message sent that conversation's history to it and to its provider.
  Each conversation now records the agent selected in it and opens with it; a
  new conversation still opens with the project's last selection. A
  conversation stored before keeps the agent that worked in it last. One whose
  agent was deleted opens without an agent and says so, rather than with
  another.

- A compaction's summary names the files the file tools changed before those
  found only around shell commands, which get a line of their own. A merge or
  a checkout run through the shell put the files of the commits it brought
  before the agent's own, and the bound of 40 named files left the agent's
  out.

- The list of changed files no longer holds a write's staging file. A command
  run in the same step as a `write` or an `edit` saw the `.roomkit-write-…`
  file they stage beside their destination, then no longer, and the sidebar,
  `/files` and a compaction's summary listed it as deleted.

- Models are chosen from the list their connection serves, instead of typing
  their ID: a new connection lists them once saved, as a ChatGPT sign-in does;
  in `/agents`, **+ Add agent** lists the chosen connection's models before
  the form, and an agent's **Change model** lists its own. `/model` lists the
  current agent's models and switches it to another; `/model <model-id>` sets
  one by its ID. **Type a model ID** remains for a model no list shows.

- The agent's tools no longer mislead it. A missing file reads `no such file
  or directory: src/absent.rs` instead of `Tool 'read' failed (ToolIOError)`;
  grep and glob at the project's root skip what `.gitignore` excludes, so
  `target/` no longer makes them fail; `include: *.rs` searches every
  directory below the path; `process_read` waits, up to two minutes, for a
  build to end or print rather than being polled; changing one step of a plan
  sends and reads only that step, and plans and documentation read as lines.

- A tool call that fails is recorded in the diagnostics as the tool's
  `failed` outcome, no longer as `engine_failed`, "Engine execution failed".

- A compaction's summary is no longer cut mid-sentence by its own budget. Its
  request asked for 2,000 output tokens, which a model that reasons spent on
  its reasoning first: one summary was left 701 tokens. The request now takes
  the agent's output budget, as its turns do, and asks for under 800 words. A
  summary that is still cut is kept, says that its end is missing, and the
  status line and the conversation's line say so.

- A compaction's summary no longer loses what a turn did through its tools.
  It reads, for each tool call of the turns it stands for, one line saying
  what the call was and how it ended, never a result, and it carries the
  agent's plans with their progress and the files the conversation changed, as
  the application recorded them.

- A turn is told what its history does not say. After a turn that ended
  without a final answer (an error, an interruption, the limit of tool rounds),
  the agent's next turn reads how it ended and that you read no conclusion,
  with the explanation you were shown for an error of the same run. After a
  restart, an agent's first turn in a resumed conversation reads that the
  processes and output archives of before cannot be reached, and that their
  IDs may be given again.

- `/providers` offers **Connect OpenCode Go**: paste the subscription's API key,
  then choose among the paid models Go serves over Chat Completions. Requests
  carry the session header Go requires and name RoomKit Code as the client.

- A streamed agent that reaches its tool round limit now shows the reason and
  an execution failure, even when it produced only tool calls. Completed actions
  remain available and a new message can continue the conversation.

- The agent's instructions now state what it had to find out by failing: a
  shell command is stopped after 10 seconds unless `timeout_ms` asks for more
  and is POSIX `sh`, not bash; a `grep` `include` glob is relative to its
  `path`, where `*` stops at a directory; the tool calls of one step start
  together. Of several mode changes during a turn, each notice says the last
  one counts.

- A conversation's record of the nested rules an agent was given failed
  silently when it could not be read or saved. `/diagnostics` now notes it as
  `instruction_record_not_read` or `instruction_record_not_kept`, with the
  room, the agent and whether the store or the record's form failed.

- A tool result is handed to the model whole up to a tenth of the agent's
  context capacity, between 5,000 and 16,000 estimated tokens, where the
  engine's 5,000 applied to every agent: a file of 450 lines took four calls to
  read. A full 50 KiB page of `read` or `grep` passes whole from a capacity of
  131,072 tokens; an agent without a known capacity keeps the 5,000-token bound.

- Exploring a directory without `AGENTS.md` rules no longer adds an empty
  instruction snapshot to the tool's result: the model reads a file's text as
  it is, where the added field made it a JSON string, and the result is about
  900 characters shorter. Rules still come with each turn's first exploration
  of their directory, and removed rules are still taken back, in a later turn
  and after a restart too: the conversation keeps, for each agent, the
  directories whose rules it was given. A conversation from an earlier version
  reports each directory once.

- A question card takes the arrows and Enter, as its keys row says; only the
  digits did. Ctrl+A and Ctrl+E move to the start and the end of the line in
  the composer and every text field (roomkit-tui a27b991).

- Recover from Anthropic signature-prefix errors after multiple tool rounds even
  when the API reports internally folded block indices. Reset reasoning once
  while preserving completed work, and record the reported first mismatch path.

- Record Anthropic request budgets, timing, stop reasons, usage, reasoning-error
  paths and recovery decisions in private diagnostics, including failed and
  cancelled requests. Identify the managed binary at startup.

- An agent can ask you questions (`ask_user`): up to four at
  once, with options and your own words, on a card after any approval; it
  reads your answers, or that you closed the card. It needs no approval, Plan
  included; `--prompt` does not offer it, a delegated agent is told to put its
  question in its result, and Herdr shows the session blocked meanwhile
  (roomkit-tui a1a34d6). The tool comes from roomkit-tools, whose checks
  refuse a question too long for the card with what to fix.

- Anthropic output budgets now default to Auto (32K, bounded by model and
  context capacity), with one larger retry per turn for an exhausted response
  before any text or tool call. Fixed limits remain unchanged. Signed tool
  rounds preserve original arguments, and one rejected reasoning block and its
  successors can be removed automatically without repeating executed tools.

- Native provider failures now explain their cause and recovery steps, retain
  available HTTP status codes in diagnostics, and allow retrying the session.
  Responses with reasoning but no answer report the missing answer and
  suggest adjusting output or reasoning settings instead of ending silently.

- Native Anthropic connections are available in `/providers`, `--provider` and
  TOML settings, including streaming, tools, model discovery, usage pricing and
  conversation compaction. Existing connections keep the OpenAI protocol.

- A tool call whose model writes the intent without its leading underscore,
  `roomkit_intent`, runs with that intent shown, instead of being refused as an
  unknown argument and written again (roomkit-rs f5a56a9).

- A watched `--prompt` launch also shows each message the agent follows with
  a call; the answer, which no call follows, stays on standard output alone.
  Notices and refusals reach standard error without control characters, and a
  provider failure is told once (roomkit-tui f79fd41).

- A delegated agent can no longer hand its task on: what it
  handed on came back to it after its own task had ended and never reached the
  conversation. It returns once the kit lets a worker wait for that task.

- A `--prompt` launch watched from a terminal shows where and how it runs
  (workspace, model, provider, mode, session) and a line per tool call as it
  happens; pipes and `--json` are unchanged. Its answer drops the blank lines a
  model opens or closes on, and an exit report on the default storage gives a
  resume command without `--state-dir`.

- A delegated task's result comes back to the agent up to 20,000 characters,
  4,000 before: a long review no longer stops short (RMK-1617).

- A delegated task that ends while the application runs leaves a line in the
  conversation that asked for it: "Task for Review completed in 58 s". It is
  there again after `/resume`, and no agent reads it.

- The logo is RoomKit's four blocks in three violets, as in the RoomKit
  console, in the header and on the welcome screen.

- `/back` leaves a task's room for its conversation; the sidebar and `/tasks`
  offer the same, and the view says how on arriving in the room.

- A delegated agent can ask for an approval (RMK-1535): the card
  comes to the view you are in, named after the agent. Esc refuses that one
  action and `o` opens its room. In Ask, it could only read before.

- A delegated task's room can be opened and written in (RMK-1535): **Open its
  conversation** in `/tasks`, or Alt+Right and Alt+Left to go around the
  conversation and the tasks that run. The agent that delegated keeps working
  meanwhile. A message written while the task runs reaches its agent at its
  next step, Esc stops the task, and once it ended the person can keep talking
  to its agent, the replies staying in its room. A task handed on now gets its
  result back: its worker's room has a transport to receive it.

- What a delegated task consumed is counted (RMK-1536): tokens and cost per
  task in the sidebar and `/tasks`, the conversation's total beside its own
  cost in the footer and sidebar, and each agent's part in the exit report,
  which now totals the conversation with its tasks. `/tasks` also lists the
  tasks of earlier launches, read from their rooms.

- A GLM model gets its reasoning back between the rounds of a turn, in
  `reasoning_content`, on Z.ai's endpoints or under a `glm-*` model name, as
  Z.ai's documentation asks: it reasons more often and takes about half the
  rounds. No other endpoint is sent the field.

- A test rerun after each `write`, `edit` or `patch` is no longer refused as a
  loop: those tools restart the turn's repeat counts.

- A request is smaller. The model reads a tool's text, not its structured
  result beside it (the views keep the data as the call's structured copy), and
  only a shell command, a background process, a delegated task and an MCP tool
  ask it for `_roomkit_intent`: the other calls read from their arguments on the
  activity line (`Read src/main.rs`). With `--json`, a tool call's `text` is now
  what the model read and its `data` the structured result.

- The system prompt says what holds on every turn: about 3,300 to 4,100
  characters fewer per request. The detail of writing a skill moves to the guide's Skills
  document, which an agent given the `docs_*` tools reads when asked to create
  one; MCP guidance comes only with MCP tools, process and archive guidance only
  with those tools; tools are listed by name only when some wait behind the
  discovery tools, their definitions saying the rest.

- The view lists and stops the tasks its agents hand over (RMK-1532 follow-up).
  The sidebar's **Tasks** lists the conversation's tasks that run and the
  latest ended; `/tasks`, a click on a task or the footer's **Tasks** status
  shows each one's agent, state and task, then its conversation as text,
  refreshed each second while it runs, and **Stop task**
  cancels it. Ctrl+D warns that closing stops the delegated tasks that run.
  Before, only the status line said that a task started and ended.

- `delegate_task` describes its `context` as a JSON object. A model passed a
  sentence there and the engine refused the call, read as `1 declined`; on
  roomkit-tui cc79af0 a refused call reads `refused`.

- On roomkit-tools 66202f6: the model reads a shell result's `data` once, not
  also its text rendering; tool descriptions are shorter; a shell stream keeps
  its end, and only a stream cut short keeps an archive.

- An unattended launch leaves what its agent started running as it exits: a
  job a command put in the background, and a `process_start` process; the
  latter are listed as `Left N background processes running:`, even when the
  launch is cut short;
  what they write afterwards is drained, so it never fails them. The shell
  keeps the latest 16 KiB of each stream, instead of its first and last 4 KiB.

- A `--prompt` launch gives the agent no plan or guide tool (`plan_*`,
  `docs_*`), whatever its profile selects, but for the plan tools in Plan mode,
  and its system prompt, permission summary included, says nothing of them nor
  of the mode tools; the web tools stay, for a prompt that asks
  to look something up. The terminal keeps them all;
  there too, an agent reads those paragraphs only when it has one of their
  tools.

- In a `--prompt` launch, a shell command may run up to an hour (`timeout_ms` up
  to 3600000) instead of two minutes, and the system prompt states that maximum;
  the terminal keeps two minutes and the default stays 10 seconds.

- The engine's `read_stored_result`, which pages a long tool outcome the engine
  stored, runs without approval like the other reads: it was refused in every
  mode, Yolo included, for want of a permission rule.

- A request the model refuses as past its window says so, on roomkit-tui
  14f2561. When compaction could not make room, the notice read `Engine
  execution failed`, and the gauge kept an earlier measurement, such as 9.6%
  used, beside the refusal. The notice now names the context limit and suggests
  disconnecting tools, compacting or a new conversation, or a model with more
  capacity, and the sidebar shows `Refused: over capacity` above the last
  measurement until the next turn.

- `/compact` compacts at once instead of at the next message, and is accepted
  while the agent works: it is then queued and runs as the turn ends.
  The status line counts the summary's seconds, a message sent
  meanwhile waits and reads the compacted conversation, and every compaction
  leaves a line in the conversation, shown to the terminal only and kept for a
  resumed conversation: `Conversation compacted · 42 messages summarized · ≈180k →
  ≈40k tokens · 12 s`: the messages that compaction summarized, not the rows of
  tool calls and read instructions between them, which a summary never reads.

- `--reasoning-effort` and `[provider] reasoning_effort` set a new project's first
  agent's reasoning effort, as `--model` sets its model: an unattended run pins it.

- An agent can hand a task to another agent of the project with the engine's
  `delegate_task`; `task_status` and `cancel_task` follow and stop the
  conversation's tasks (RMK-1532). The other
  agent works in the background in a conversation of its own, reading the task
  and its context, not the conversation, under the conversation's mode, refused
  what needs an approval; the first agent then says its result. Each turn lists
  the agents a task can go to, the status line says when a task starts and how
  it ended, and each task sets its agent up from its current settings. A task
  is handed on three levels deep at most; a `--prompt` launch offers none. Its
  tokens are not counted in the conversation's.

- A model request that fails before its answer begins is tried 3 more times, 1, 2
  then 4 seconds apart, when the failure may pass: a lost connection, a timeout,
  a 429, 5xx, 408 or 409 answer. A refused request and an answer that began
  streaming are not retried (RMK-1531).

- `--prompt` sends one message without the terminal interface and exits with the
  turn's outcome; `--json` writes every conversation event as one JSON line.
  Approvals are refused, Plan mode's tools are not offered, SIGINT cuts the
  turn. A turn's round limit stays 50 in the terminal and has
  none unattended; `--max-tool-rounds` and
  `[agent] max_tool_rounds` set it.

- An agent whose model's window is known compacts its conversation by tiers
  instead of reading its latest 50 messages. Under 80 %
  of its ceiling, the window or, when smaller, the input past which the model's
  price rises (272,000 tokens for `gpt-6-astra`), the conversation is read as it
  is. Past it, the agent's model summarizes the oldest messages, the latest kept
  whole within 30 % of the ceiling, and the history stays as it is again up to the
  next tier: one prompt cache loss per compaction instead of one per turn. The
  status line says so; a summary the model does not write compacts nothing and is
  tried again; the summary is kept in the project's state for a resumed
  conversation; `/compact` compacts whatever the tier. An agent without a known
  window keeps its 50 messages.

- A ChatGPT account's requests carry their prompt cache key as the `session-id`
  header too, from which ChatGPT's backend derives its cache affinity, as Codex
  sends it (RMK-1481).

- A turn of an agent whose conversation compacts sends the project's `AGENTS.md`
  snapshot only when it changed since the latest one the agent still reads: the
  engine replays it otherwise, where the earlier turn read it, or the compaction's
  summary carries it, and the request keeps the prompt cache's prefix. An agent
  reading its latest 50 messages sends it every turn, one copy per turn in its
  window then. The mode rule is sent each turn (RMK-1407).

- Follows roomkit-rs 3b885524, roomkit-tui 4eed1d9 and roomkit-tools 5d05c29
  (RMK-1460). Every earlier round of tool calls replays whole, as its turn sent it
  (RMK-1370), and each turn's application instruction replays where the turn read
  it (RMK-1407): a later turn's first request opens with the previous turn's last
  one, until a compaction for an agent with a known window, at every turn past 50
  messages for one without.

- Follows roomkit-rs ee5d724, roomkit-tui cf0840e and roomkit-tools c7be169
  (RMK-1460). A `<think>` tag in the middle of an answer no longer swallows the rest
  of it (RMK-1327); a fenced block's closing tag is read whatever its separator
  (RMK-1320); compacting memories leave the turn its room (RMK-450). A tool's
  outcome past 5,000 estimated tokens reaches the model as a preview, stored whole
  for the engine's `read_stored_result`, which every agent now declares and the
  context breakdown counts (RMK-1228).

- A ChatGPT account's requests carry a prompt cache key, one per agent and
  workspace, so that OpenAI routes them to one prompt cache: in a conversation of
  43 turns, a turn's last request, which extends the one before it, read 13% of
  its input from the cache (RMK-1481).

- The footer and the sidebar show what a turn read from the prompt cache and wrote
  there, and the conversation's cost at its model's list price: `≈ $0.42`, every
  turn of the conversation, earlier sessions included; the exit summary ends with
  it too. The kit's catalogue prices OpenAI's models; `[provider.pricing]` prices
  the configured server's model, per million tokens (roomkit-tui c879190; RMK-1461).

- A ChatGPT account shows its model's API list price too: what the conversation
  would cost per token, though a plan bills it (RMK-1461).

- The exit writes how to reopen the conversation, its usage and its cost before
  closing begins, then the processes it stopped: a close that took long, or that a
  second Ctrl+C cut, printed nothing at all. Each step of the close is recorded in
  the diagnostics, so that one that never ends shows where (RMK-1478).

- Follows roomkit-rs f86cbb1, roomkit-tui 23b1e6a, roomkit-tools 5d9096c and
  roomkit-auth 3bf770c (RMK-1460). A prompt's cache writes, which the kit now
  reports apart from its input, count in the exit summary's input, the turn's
  totals and the context counter (RMK-1457).

- A first turn with no text at all, stopped while its call runs, keeps its measure
  after a resume, where it read `context ?`, and the exit summary counts it: its
  record rides its last row (roomkit-rs 6f94ec6, roomkit-tools 3771f26, roomkit-tui
  7319908).

- The model's reasoning stays out of its requests on Chat Completions, which keeps a
  server's prompt cache from one step of a turn to the next: `roomkit-rs` no longer
  sends it back as `<think>` (RMK-1369).

- The context counter follows a long turn step by step, and keeps its last measure
  after Esc, on the first turn too and after a resume; the turn's totals and the
  exit summary count a stopped turn, `(partial)` when a generation was still running
  (roomkit-rs dcaf505, roomkit-tools 46713bd, roomkit-tui 9388992).

- A click on the model's reasoning opens that block alone, where it opened every
  call below it too (roomkit-tui c6c066e).

- MCP tools past 8,000 tokens of schemas, 10% of the agent's context capacity or,
  with no capacity set, 20 tools wait behind `find_tools` and `list_tools`, so a
  heavy server no longer fills the window before the first message. Native tools
  stay declared, and the context breakdown counts what a request carries.

- The model's reasoning shows as it comes, then folds to one line that F2 or a click
  opens, with the technical history. It is not stored.

- Follows roomkit-rs c30375c, roomkit-tui b489546 and roomkit-tools 23b25be. An agent keeps telling the model of its native tools,
  and a chosen reasoning effort still reaches its tool turns behind a `base_url`,
  as the kit's new defaults would hide the first and drop the second. On OpenAI's
  own endpoint, the kit now sends the effort its catalogue states for a tagged
  model on a turn with tools, whatever `/effort` says.

- A message sent to the running turn stays below what the turn writes without
  it, and its line says `read by the turn` once the turn passed the step that
  reads it (roomkit-tui 64236ec). The agent's preamble now asks it to take up such a
  message in its answer, and names the mark of the application's instructions,
  which a model took for a prompt injection and did not follow, leaving the mode
  and the project's instructions unread. A project's file can no longer close its
  `<instructions>` block and speak as the application from outside it.

- Cut a turn for a message already sent to it: the message's line says
  `Ctrl+S to cut it now` while the turn runs. Ctrl+S on an empty composer cuts the
  turn, and a turn of its own answers, with the mode's and the project's
  instructions, `TurnStart` and `TurnEnd`, and no `UserPromptSubmit`. A message
  written while the model answers now stays below what it had written
  (roomkit-tui 5669b0f).

- A mode changed with `/mode` or Shift+Tab while the agent works reaches its
  running turn, which reads the new instruction at its next step. It kept
  working to the old one while the permissions followed the new one.

- Send a message now: Ctrl+S, or Ctrl+Enter where the terminal reports it,
  interrupts whatever runs and sends the message once nothing runs any more
  (roomkit-tui, roomkit-rs 9830bc4, roomkit-tools 0.1.0-alpha.16). In terminals
  with the kitty keyboard protocol, Shift+Enter inserts a line break, and
  Ctrl+[, Ctrl+M and Ctrl+I no longer stand for Esc, Enter and Tab.

- Write to the agent while it works: Enter sends the message to the running
  turn, which reads it at its next step, or gives it a turn of its own, with
  its own `TurnStart` and `TurnEnd`, when the turn's last answer is already
  complete (roomkit-tui 48054c9).

- Refuse a `timeout_ms` above the maximum, 120000 ms for `shell` and one hour
  for `process_start`, with a message that gives the maximum, instead of
  shortening it. In Ask mode the refusal comes after you approve the call: the
  card shows it denied, hooks get `PostToolUseFailure` with the outcome
  `refused`, and the model can retry with a smaller value (roomkit-tools
  6b59222).

- Change tool results as roomkit-tools 6b59222 does, for the model and for
  hooks, which receive them as `tool_response`: `process_status` returns
  `{"processes": [...]}` instead of a bare list; `shell` and process results
  give their `cwd` relative to the project, `.` for its root, as the process
  monitor now shows it; `docs_list` and `docs_search` offsets count from 1,
  and an offset of 0 or past the last result is refused. `process_status`
  results stored before this version show as raw text.

- Bound a model request's wait between two reads of its answer by the
  connection's timeout, not the whole request; connecting takes at most 5
  seconds (roomkit-rs 93e757c).

- Limit how many tokens one reply may write, per agent: **Max output tokens**
  in `/agents`, or `max_output_tokens` and `--max-output-tokens` for a new
  project's first agent. Without it, requests carry no limit, as before, and
  still no temperature; ChatGPT sign-in connections send none either way. An
  `agents.json` that sets it cannot be read by an earlier version.

- Ask the model again, once, when a round of tool calls is followed by an
  empty answer.

- Fail an MCP tool call after 30 seconds without an answer, the engine's fixed
  bound, as in RoomKit's Python implementation, instead of the tool-call bound.

- Report a tool's outcome to command hooks with four `roomkit.outcome` values:
  `served`, `refused`, `cancelled` or `failed`. `failed` now also covers a
  result a hook withheld and a call nothing served, which were `blocked` and
  `unserved`.

- A `PostToolUse` or `PostToolUseFailure` hook for an outcome RoomKit reports
  late, such as a call cut at the very end of an interruption, may run after
  its turn's `TurnEnd`, with the agent's next turn in that conversation, or
  not at all; `TurnEnd` still waits for the tool hooks already started.

- Name the provider in the footer as the engine reports its usage,
  `OpenAIAIProvider`, instead of `openai`.

- Pass more host variables to shell commands when you ask for them:
  `--inherit-env 'LD_LIBRARY_PATH,NIX_*'`, `ROOMKIT_INHERIT_ENV` or
  `[shell] inherit_env`. A trailing `*` names a prefix, which never passes a
  name that reads as a credential (`KEY`, `TOKEN`, `SECRET`…). `DOCKER_HOST`
  and `KUBECONFIG` join the built-in list.

- Show what a file search left out: `grep`, `list` and `glob` cards now count
  names that are not UTF-8 and lines too long to search, as `grep` already
  counted binary files, with the total in the card's header, and mark a match
  clipped to fit its page.

- Compile one HTTP stack and one SHA-256 implementation: roomkit-rs,
  roomkit-auth and this application move to reqwest 0.13 and sha2 0.11 with
  roomkit-tools, and keep rustls with the ring provider and the webpki roots.
  `make audit` now fails on a crate compiled twice unless `deny.toml` names
  the third-party crate responsible.

- Give shell commands, processes and `!` commands only the variables
  development tools need: the defaults of roomkit-tools (`PATH`, `HOME`, user,
  locale…) plus the SSH agent, desktop session, terminal, editors, proxies,
  certificate bundles and toolchain homes. Other variables, such as API keys
  exported in your shell, no longer reach them. Each command now runs detached
  from the terminal, so one that prompts there fails at once instead of waiting
  for its timeout (roomkit-tools 8d96ec3).

- Name files relative to the project in `read`, `list`, `glob`, `grep` and
  `code_outline` results instead of by their absolute path (roomkit-tools
  8d96ec3). `list`, `glob` and `grep` results stored before this version show
  as raw text.

- Update roomkit-tui to e8c1167: the terminal keeps only a mode it accepts and
  refuses a replacement view whose modes do not fit.

- Let an agent that writes plans ask to enter Plan mode (`plan_mode_enter`) and,
  once its plan is written, ask you to approve it (`plan_mode_exit`): the card
  shows the stored plan, and approving moves the conversation to Ask. The agent
  never moves to Yolo.

- Add `/rename NAME` to name a conversation, also while a response runs: the
  name leads the header and the Herdr pane title, labels the `/resume` list
  and shows in the exit report; the session ID still reopens it
  (roomkit-tui 2ebb703).

- Copy an answer longer than the screen with the mouse: keep the button held
  and turn the wheel, or hold the pointer above or below the conversation, and
  the selection follows while it scrolls; the copy holds the lines no longer
  on screen. Copied text stays highlighted until the next click or key. The
  wheel used to clear the selection, so only what fit on screen could be
  copied.

- Show a tool call as running from its start, and as pending only while a
  decision of its turn is unanswered: every call used to read "pending" until
  it ended, even while it ran.

- Keep only the current and previous versions in a managed installation:
  each update used to add up to 256 MiB that was never removed.

- Drop compatibility with state nobody runs anymore: profile schemas 1–3,
  the first MCP configuration format, and the project-wide lock of binaries
  from before concurrent sessions. Schema 4 profiles still move to schema 5.

- Record internal errors (panics) in the diagnostic log, with their place and
  kind of failure but never their message, and say at exit how many occurred
  and where the log is: the terminal's screen used to hide them.

- State in the system prompt, from the permission rules themselves, which
  tools run without approval in Ask and which Plan permits; the hand-written
  list had omitted the plan and skill tools.

- Add global agents, the default scope in `/agents`: created once and available
  in every project, which opens with the global agent used last. MCP servers and
  skills stay per project. Existing agents stay in their project; changing the
  scope moves an agent. An ID another project uses for its own agent cannot
  become global. Project profiles move to schema 5.

- Keep the welcome screen in a project without an agent: the setup notice now
  shows above its composer instead of switching to the conversation layout
  (roomkit-tui fa0988f).

- Split the sidebar's context gauge into what every request carries: the system
  prompt, per-turn instructions, tool schemas, skills and each MCP server,
  estimated at four characters per token, with the measured remainder as
  messages. Requires roomkit-tui fdae52a.

- List the files this conversation's agents created, modified, deleted or read
  in a sidebar **Files** section and in `/files`. File tools report their own
  changes; shell changes are found by comparing the project before and after
  each command, also when it is cancelled, honoring `.gitignore` and ignoring
  identical rewrites. The list returns with `/resume`.

- Warn before exiting while processes run: Ctrl+D asks for a second press
  instead of detaching at once, and the exit hint states how many processes
  closing will stop, on every screen. The count covers every conversation,
  not only the current view.

- Move to roomkit-tui, formerly roomkit-cli, and its public API: constructors for
  its non-exhaustive types, session accessors and `Rejection` for refused
  commands. Notices now name their conversation. An approval card accepts an
  answer only after half a second on screen, and Shift+Tab no longer changes the
  mode while a card is open. Approval receipts saved by earlier versions no
  longer appear in restored history.

- Print an exit report once the view closes: the command that reopens the
  displayed conversation, its token usage summed over every turn and launch,
  and the background processes that closing stopped. Herdr and the report share
  one resume command builder.

- Add `make build`, `debug`, `clean`, `install` and `uninstall`. Installation
  activates the production binary in the managed layout of `~/.local/bin`.

- Allow multiple local instances on one project with separate conversations.
  Mark occupied sessions in `/resume`, retain ownership through engine shutdown,
  and coordinate draft selection, startup, hook preferences and diagnostic rotation.

- Simplify update messages and handle an empty release catalogue without an error.
  Keep network failures distinct, with HTTP status codes in local diagnostics.
- Release installer locks explicitly so a concurrently starting subprocess cannot
  cause a false "update is running" error.

- Give agents this application's guide through `docs_search`, `docs_read` and
  `docs_list`. The README is embedded, split per `##` section and published
  read-only under `<state-dir>/docs/<revision>/`. The tools run without approval,
  including in Plan mode. Complete schema-3 tool catalogues gain them once;
  profiles are saved in schema 4.
- Add managed Linux/macOS installation, checksummed GitHub releases, optional daily update notices, `/update` with version-specific confirmation, and binary rollback.
- Add native four-platform release checks and a portable installer; Cargo executables are never replaced.

- Discover scoped AGENTS.md and AGENTS.override.md instructions, with global/root
  refresh per turn and progressive nested loading through file exploration and
  patch previews. Preserve system prompts and user messages; deduplicate unchanged
  scopes within each agent turn. Add /instructions to inspect sources and errors.

- Add reviewed global/project command hooks and `/hooks`, with live sidebar
  activity, bounded output inspection and correlated operational diagnostics.
  Cover session start/end, prompt admission, complete agent turns and tool
  outcomes. Hooks may deny or require review even in Yolo; they never bypass
  the application's permissions. Plan execution requires an explicit hook opt-in.
- Isolate hook configuration, subprocess execution and decision parsing in a
  reusable `roomkit-hooks` crate, without engine or terminal dependencies.

- Keep approval receipts with their tool calls when resuming a conversation,
  instead of appending them after the final answer. Restore older receipts
  within their original agent turn.

- Add native persistent plan tools and `/plans`, with a live sidebar showing the
  followed plan, progress and active or blocked steps. Keep plans and selection
  across restarts, isolated by project, conversation and agent.
- Add Plan to Shift+Tab and `/mode`: allow exploration and plan updates while
  blocking project mutations, commands and MCP calls; web research retains
  explicit approval. Mode changes preserve the draft and never execute a plan.
- Upgrade complete default agent catalogues to include the five plan tools;
  preserve custom tool selections. Project profiles now use schema 3.

- Give sent messages the same prompt arrow as the input, with a filled blank
  row above and below the text for a three-row minimum.

- Show submitted messages on the input-colored surface, without the technical
  local author label. Preserve other participants' names; configure this with
  `ui.highlight_own_messages`.

- Require public tool intentions in model-facing schemas by default, configurable
  through `[agent] require_tool_intent` and `--require-tool-intent[=false]` across
  agent reconstruction.
  Tool-owned parameters and missing-intent execution remain unchanged.

- Simplify agent guidance to put routine progress in tool-call intentions and
  reserve messages for findings and conversation.

- Restore formatted tool previews below activity headings while retaining
  consecutive-call replacement and the full history behind F2 or click.

- Ask agents explicitly for a public activity sentence on supported tool calls
  and use it for routine progress. Show the actual tool name when no intention
  is supplied, with full output available in the details view.

- Show public intentions as updating activity lines instead of accumulating
  technical tool cards. Messages separate activity sequences; F2 or a click
  reveals technical details. Preserve approvals, failures and parallel work.
  Enable engine intentions for all assembled agents, including edited profiles.

- Generate both header and welcome symbols from the same RoomKit SVG, using a
  compact seven-column, four-row mark in conversation headers instead of the
  library default. Preserve the four cells while reducing the header's footprint.

- Align engine, CLI and tools dependencies on the consolidated RoomKit main API.
  Raise the minimum Rust version to 1.94 to match the current tools library.

- Simplify welcome to one footer with mode, agent, model, effort and command help.
  Generate the terminal symbol and wordmark from the RoomKit SVG and website font.

- Make human approvals selectable by keyboard or mouse, with readable command
  details and one-time decision receipts retained when the turn settles.
- Remove the technical provider protocol from the sidebar agent/model section.

- Open empty conversations with a centered RoomKit symbol, wordmark and composer.
  Restore the conversation/sidebar on the first exchange, preserve commands and
  image input, and add a configurable blank row below the interface.

- Combine Ask/Yolo and keyboard hints on one line with the sidebar open; remove
  the permanent Shift+Tab label while preserving mode cycling.

- Avoid duplicating agent/model/effort in the footer while the sidebar displays
  them; keep the mode below the composer and restore full status when hidden.

- Show a configurable session sidebar with agent/model, provider connection,
  live context usage, MCP connection/tool status and active processes. F7 toggles
  visibility, F8 navigates actions, and narrow terminals retain the full-width
  conversation. Process details and MCP configuration reuse existing controls.

- Saving an MCP server now connects it and enables tools for the current agent
  automatically. Connected servers can be edited directly and reconnect on save.
  Existing selections and explicit disabling are preserved, with bounded default
  activation, cancellable setup and cleanup for both stdio and HTTP.

- Configure remote MCP Streamable HTTP servers from `/mcp`, with optional bearer
  and header environment references, explicit per-agent selection, Ask approvals,
  cancellable connections and session cleanup. Existing stdio configurations are
  preserved and upgraded when saved.

- Add `/mcp` for private project stdio connections: configure executables and
  environment references, connect/disconnect, inspect and select tools per agent.
- Keep MCP tool names isolated from built-in tools; apply Ask/Yolo permissions
  to every MCP call. Interrupt startup or calls with Esc and join server cleanup
  at application exit. Retain selections without automatically starting servers.


- Explain project skill creation, actual discovery roots and reload/enable/use
  commands to every agent, including before its first skill is available.

- Add per-agent skills with `/skills`: inspect provenance and loading failures,
  enable/disable packages, request their use, and reload local changes.
- Reuse RoomKit's progressive activation, reference reads and session recovery;
  keep skill execution subject to the existing tool permissions.
- Display skill activation and reference results with compact expandable details.

- Paste images with Ctrl+V, remove them with Alt+Backspace, and send them to
  vision-enabled agents. Enable Image input in /agents. Validated PNG attachments
  are private session data outside the workspace and remain available on resume.
- Emit optional OSC 7501 terminal status for Herdr App/Core and other compatible
  terminals, independently of the Herdr TUI adapter.
- Report activity, permission waits, conversation titles and resumable sessions
  to Herdr TUI when its environment is present. Resume the confirmed conversation
  and Ask/Yolo mode with the original workspace, storage and appearance options.
  Keep reports ordered across restarts, tolerate unavailable reporters and release
  the pane after application cleanup. Disable each integration independently with
  `--no-terminal-status` / `--no-herdr` or the corresponding TOML settings.

- Remove finished processes from the live list and hide the footer when none are
  running. Keep command results in conversation history; retained output remains
  accessible explicitly with `/processes ID` or in an already open detail panel.

- Replace the composer arrow with `!` while entering a shell command, displaying
  the prefix only once and restoring the normal prompt outside command mode.

- Execute `!command` or `/shell command` directly from the composer, without a
  model request. Preserve multiline shell input and show stdout/stderr, elapsed
  time and exit status using the existing supervised process manager.
- Interrupt manual commands with Esc, inspect them through F6, and retain bounded
  output in session history for the next agent turn. Retry identities prevent
  duplicate execution across restarts. Explicit commands work in Ask and Yolo,
  including before provider configuration.

- Interrupt active generations and tool calls with Esc while preserving drafts;
  menus and panels close first. Wait for cleanup before allowing the next turn.
- Clear the composer with Ctrl+C and require a second press within two seconds
  to exit, with a visible temporary hint.

- List and manage agent/provider profiles through one menu per profile, with
  explicit deletion confirmation and `list` / `delete <id>` command aliases.
- Keep conversation history when deleting agents, select a remaining agent or
  return to setup, and never reimport an explicitly emptied project on restart.
- Prevent deleting providers referenced by any saved project; serialize profile
  edits and recheck references when deletion is confirmed. Removing a ChatGPT
  provider leaves account sign-out as a separate operation.

- Configure reasoning effort per agent using `/effort` or the agent form, with a
  provider-default option and persistent settings.
- Record private, rotating diagnostic logs from engine errors and tool audit
  hooks; `/diagnostics` shows recent records and the log location, and `--debug`
  adds framework events without logging payloads or credentials.
- Fix Responses completion and tool execution with empty terminal output and
  omitted optional namespaces; align account-based usage with the engine's provider
  identity.

- Add Sign in with ChatGPT through reusable `roomkit-auth`: browser consent,
  separate accounts, automatic credential refresh, account-specific models and
  sign-out. Agents use stateless Responses with namespaced function tools.


- Expand the coding catalogue to 19 tools, adding anonymous Exa search, public
  page fetching, persistent processes and paged ephemeral output archives.
- Apply Ask/Yolo to web requests and process start/input, with explicit action
  details; keep owned reads, stops and archive cleanup available directly.
- Preserve scoped process/output resources across agent and provider changes,
  share file mutation locking across agents, and clean up resources on exit.
- Show sources, process states, stream cursors and archive completeness in tool cards.
- Release project/profile file locks explicitly so concurrent process spawning
  cannot delay reopening a closed session.
- Upgrade legacy complete ten-tool profiles once while preserving custom subsets
  and subsequent selections; retain explicit `patch` in the registered inventory.
- Update tools to support writing files in newly created parent directories and
  retain presentation of historical write results.

- Configure reusable OpenAI-compatible connections with `/providers`, including
  local or environment credentials, timeouts, testing and model discovery.
- Configure project agents with `/agents`: select their provider, model, context
  capacity, instructions and tools; switch interlocutors in one shared history.
- Persist profiles privately and atomically, retain the selected agent across
  launches, and allow first-run setup entirely through the terminal.
- Apply profile changes between turns and preserve existing credentials when
  their masked edit field is left blank.

- Hide unused sessions from `/resume` and reuse app-owned empty drafts across
  launches and repeated `/new` commands, preserving all existing history.
- Keep context tokens and remaining percentage visible while awaiting the next
  measurement, with an explicit `last report` label.
- Show context beside the model when it fits, with a separate row in narrow
  windows to preserve used and remaining percentages.

- Reduce terminal CPU use by avoiding idle redraws and reusing formatted message
  and tool layouts, while preserving streaming, timers and interactive controls.

- Add Rust/Python structural outlines with colored signatures and line ranges,
  available in both permission modes and in the host capability catalogue.
- Display measured context and separate latest-execution token consumption;
  configure server context capacity and model request deadlines explicitly.
- Explain provider failures in the terminal and allow slower model generations
  with a 600-second default request timeout.


- Derive the model's current capability inventory and a filterable `/tools`
  catalogue from the toolsets actually registered by the application.
- Clarify that resumed assistant claims do not override current capabilities,
  and require actual tool results before reporting attempts or failures.

- Add write, edit, diff, structured patch and foreground shell tools, reusing the
  existing RoomKit adapters and a shared mutation workspace.
- Default to Ask for each mutation and shell call, with explicit allow/deny,
  scoped one-time approvals and refusal on timeout or terminal disconnect.
- Add host-confirmed Ask/Yolo modes, Shift+Tab cycling, `/mode`, `--mode` and
  explicit TOML configuration; pending approvals remain explicit across changes.
- Present edits/diffs, patch previews and applied effects, and shell exit/output
  separately from tool-call completion.

- Start a fresh conversation on normal launch; retain explicit `--session NAME`
  behavior and access to existing histories, including `main`.
- Add `/new` and a filterable `/resume` selector scoped to the project, showing
  first-message previews, dates and identifiers without invoking the model.
- Preserve current history on failed or busy switches and deduplicate retried
  `/new` operations, including after restart.
- Adopt the framed four-tile RoomKit terminal logo.

- Hide unnecessary detail links on empty or fully visible filesystem results.

- Add a clickable Back to bottom control and Ctrl+End history navigation.
- Use a filled three-row composer that grows with the draft, with configurable
  height, padding, optional placeholder and prompt marker through explicit TOML.

- Present file listings, reads and search matches with compact summaries,
  paths, source line numbers and colored code, with F2/click details.
- Render model Markdown and configure transcript spacing and preview height
  through the reusable terminal interface.

- Assemble a development agent from RoomKit's engine, tool adapters and TUI.
- Explore a selected project with read-only listing, globbing, search and reads.
- Configure an OpenAI-compatible endpoint and appearance explicitly.
- Persist conversations per project and named session outside the source tree.
- Add reproducible dependency pins, Linux/macOS CI and offline integration checks.
