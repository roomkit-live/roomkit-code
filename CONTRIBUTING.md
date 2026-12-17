# Contributing

Use the toolchain pinned in `rust-toolchain.toml`. The terminal requires Rust 1.98, or Rust 1.94 on Intel Macs.
On Linux, `make` installs the pinned Slang compiler for Uzu's Vulkan shaders. Before running `cargo` directly, run `export $(bash scripts/install-slang.sh)`.
Apple Silicon builds require Xcode 27 or later with the Metal compiler. Install it with `xcodebuild -downloadComponent MetalToolchain`. Run `make check`, `make msrv` and `make audit` before delivery,
and on Linux with Docker `make redis-check`: the executor pool and session group
scenarios, which CI runs on Linux after `make check`. After changing the Docker
executor example, run `make docker-check` on Linux; CI runs it on x86-64 and
ARM64 for such changes and when a release is published.
Install cargo-deny with `cargo install cargo-deny --locked` for the audit gate.
CI runs on Linux and macOS; tests must not require a real model or credentials.
For native image paste on Linux, `make clipboard-check` additionally uses Xvfb
and xclip on a dedicated display; it never touches the desktop clipboard.

Run `cargo test --workspace --lib` from the repository root for the library
tests. Cargo reads `.cargo/config.toml` there and defaults to four test threads,
including for `make test` and `make msrv`. This keeps simultaneous SQLite
connections, sockets and subprocess pipes within a limit of 256 open files
per process. If you see `Too many open files`, check `ulimit -n` and any
`RUST_TEST_THREADS` override. For a higher-concurrency run on a machine with
a larger limit, use `cargo test --workspace --lib -- --test-threads=16`.

Run `make gui-audit` for the standalone desktop lockfile. Its policy in
`desktop/deny.toml` checks advisories, sources, licenses and duplicate versions.
Desktop-only exceptions identify the pinned dependencies and their holders.

For the optional desktop edition, run `make gui-check` on Linux with Xvfb,
the XKB X11 and Xcursor runtimes (`libxkbcommon-x11-0` and `libxcursor1` on
Ubuntu), xdotool, ImageMagick, gdbus, dbus-run-session and Python GObject bindings for AT-SPI. The check
opens a real Rune window, answers two permission requests, verifies the files,
and resumes that conversation in a terminal on the same store.

`clippy.toml` limits a function to 100 lines and a cognitive complexity of 15.
The functions past them when the limits were set carry an `#[expect]`: split one
rather than add to the list. Names shared across modules (tool names, the
terminal's channel) belong in `src/names.rs`, which depends on nothing.

Keep generic engine, tools and UI behavior in their owning repositories.
Application-specific choices belong here. Dependencies use immutable Git
revisions and a committed lockfile. All consumers must use the same engine URL
and revision to avoid duplicate, incompatible RoomKit types. A checkout must
build without sibling directories. Review the matching integration tests when
updating a source pin.

Run `python3 scripts/git_pins.py` to check the two lockfiles against the
workspace, target, development, build and patch tables. To update a repository,
pass its name and the full reviewed commit ID. You can move related repositories
together in one invocation.

```sh
python3 scripts/git_pins.py roomkit-gui="$GUI_SHA" rune="$RUNE_SHA"
make package-check
```

Keep Git dependencies in inline tables with `git` before `rev`. Cargo resolves
the affected lockfiles. A resolution or consistency failure restores the
previous contents. Review the diff and run the tests and audits above before
committing. A GUI update that changes Rune also needs its platform patches
in `desktop/Cargo.toml` to match.

CI runs on pull requests, pushes to `main` and manual dispatch. Use the
manual workflow to test a branch before opening a pull request. The checks
job allows 90 minutes on Linux and 120 on macOS.

`make audit` refuses two versions of one crate. `deny.toml` admits an older
version only through the third-party crate that still holds it, so a RoomKit
crate that brings it fails too. When a RoomKit repository moves a shared
dependency (reqwest, sha2, base64…), align the others rather than widening
that list. HTTP clients take `crate::http_client::builder()`: reqwest is built
without a crypto provider and panics without that configuration.

Public code, documentation and fixtures are in English and contain only generic
examples. Local `docs/`, agent configuration, `*.local.toml`, `.env*`, databases
and build output are ignored. Cargo's package allowlist and `make package-check`
also exclude local planning and credentials. Do not force-add ignored files.

## Adding tools and providers

Implement coding-agent tools in the `roomkit-tools` repository. Its RoomKit
adapter exposes reusable tools such as `RunTests`. Its
`roomkit-tools-coding-agent` crate owns the tools for coding-agent hosts,
including argument validation, definitions and dispatch. RoomKit Code supplies
session routing, permission decisions, profile selection and UI through the
host interfaces. Engine-served tools come from RoomKit.

For a selectable native tool, add its ID, label, group and approval rule to
`STANDARD` or `OPTIONAL` in `src/tool_catalog.rs`, then bind its RoomKit
adapter in `src/agent/tools.rs`. The terminal, desktop, new-profile defaults
and permission checks read that catalog. Keep argument-dependent permissions
in `src/permissions/rules.rs`. The adapter owns the model-facing schema.

An OpenAI-compatible endpoint can use the existing connection type. For a
new protocol, declare its `ProviderKind` and connection defaults in
`src/providers/kind.rs` and construct the SDK client in
`src/profiles/provider.rs`. The provider picker enumerates the CLI variants. Add its runtime variant to `native_call!`
for standard SDK behavior. Keep stable IDs for saved connections and tools.
Retiring an ID that users could save requires migrating those profiles.

## Routing messages between Code sessions

Code owns terminal session names, the recipient picker and the lock identifying
a live listener. RoomKit owns the rooms, event visibility, idempotency and agent
turns. An explicit `RoomId` already identifies a destination.
`InboundRoomRouter` resolves inbound traffic without a room ID. Within a room,
`addressed_to` selects which intelligence channels to ask, and `Discussion`
coordinates agents sharing that room.

The interactive local backend keeps its turns in the owning process. Two kits
can read the same SQLite room while only its owner can steer its running agent.
The test `local_steering_reaches_only_the_kit_that_owns_the_turn` exercises both
kits against the same live turn. Code records correspondence locally with
`commit_event`. The receiving process uses `steer` or an addressed `post`.
For two independent databases, each named participant runs a RoomKit
`TurnExecutor` that advertises one exact mailbox channel in the session group.
Code discovers it through `RedisTurnBackend::executors`. The sender calls
`TurnBackend::control` with an addressed `ChannelCall`. The receiving channel
validates the room, endpoint and return correlation, then acknowledges the
local event commit. Its own interactive kit performs the same post or steer
as above. Only mail already committed locally can use an earlier return
identity from the same room, broker connection and group. Fresh requests still
require a live address. A persisted response and a shared RoomKit idempotency
key keep the answer and automatic notice mutually exclusive. Replies follow
the verified return address. The application defines
the mail envelope and visibility policy. RoomKit owns discovery, liveness and
transport. A direct channel call also works before either agent has a turn.
`RoomOwner` and `TurnHost` route calls associated with an admitted turn, as used
in executor consultation.

For an agent-initiated message, the sender records the asking agent, turn and
question alongside the expected peer before transmitting. A correlated reply or
delivery notice uses that local record to steer the asking agent or start a turn
for it. Terminal-originated messages carry no asking agent. Offline delivery
would need separate persistence and redelivery semantics.

After `cargo build --locked`, run `python3 scripts/check-session-network.py`
with Docker available for a temporary loopback Redis. To exercise a second
machine, add `--ssh HOST --peer-binary /path/to/roomkit-code`. Build the same
revision there first. The test uses independent workspaces and scripted model
endpoints, and removes the test data on exit.

Run `python3 scripts/check-pool-handover.py` with the same options to exercise
two workers. It checks addressing one of two sessions on the same worker,
delivery of an explicit reply after handback, and the original task status.
The owner records session questions in its existing inbox. It steers the exact
delegated turn or posts to the child room on its recorded worker. The worker
uses a turn-host call to reply. The owner verifies the child room and original
message before returning the answer. The test also checks explicit placement, kills the test worker that accepted
an unconstrained task, and verifies that the surviving worker only handles
new work.

## Local inference in the desktop

On Apple Silicon, the desktop starts the same executable as a Uzu inference
worker on the first generation. Agents with the same model and output budget
share its loaded weights. The application owns rooms, tool execution, approvals
and conversation history. It sends each generation over its own anonymous Unix
socket using RoomKit’s request and stream event forms. Dropping the stream
closes that socket and cancels only that generation. The worker exits when its
last provider is released or its parent goes away.

The terminal and headless entry points call the embedded provider directly.
The worker transport tests exercise concurrent rooms and cancellation without
downloading a model.

## Dependency access in CI

Public dependencies need no GitHub token, including on fork pull requests.
For a fork that uses private dependencies, trusted workflows can use the optional
repository Actions secret named
`ROOMKIT_DEPS_READ_CI`. Use a fine-grained GitHub token with **Contents: read** on
those private repositories. No write permission is needed. An organization may
require approval for its use. Add it using the hidden interactive prompt:

```sh
gh secret set ROOMKIT_DEPS_READ_CI --repo roomkit-live/roomkit-code
```

Never place the token in source, shell arguments, logs or an issue. Secrets on
another repository are not inherited. Fork pull requests cannot access this
secret; do not run untrusted PR code in a privileged `pull_request_target` job.

Use conventional commit subjects such as `feat(agent): add a review command`.
Document user-visible behavior under `Unreleased` in `CHANGELOG.md`.

## Documentation and releases

Keep the README focused on installation and first use. The full user guide is
`USER_GUIDE.md`; it is embedded in the binary and served by the documentation
tools, so retain its topic headings when moving content. Local `docs/` is
ignored and is not part of the public repository.

Follow [RELEASING.md](RELEASING.md) for version changes, immutable tags, native
builds and reviewed GitHub draft releases.

## Voice conversations

The [Voice conversations chapter](USER_GUIDE.md#voice-conversations) ships as
`voice-conversations.md`. The coding agent can find it with `docs_search` and
read it with `docs_read`.

The bridge in `src/voice/mod.rs` attaches a call from either interactive frontend to the current room
and coding agent. `audio.rs` receives realtime callbacks and sends microphone
previews to the composer. A final utterance goes through the host's submission
hook and is recorded once. A project request starts a coding turn through the
same host after admission. `transcript.rs` anchors each voice reply to its
question and records playback and interruption for session resume.
Persisted voice profiles live in `src/profiles/voice.rs`. The pinned
`roomkit-tui` and `roomkit-gui` render provisional captions separately from the
editable draft and handle Ctrl+G. The native window also exposes the microphone,
settings and hang-up controls. Both macOS executables embed the microphone usage
description from `src/build/Info.plist`.

`make check` runs simulated calls and exercises the voice shortcut in the
standard terminal. `make gui-check` exercises the native controls on Linux.
These checks use local fixtures and work without a microphone
or API key. Source builds on Debian and Ubuntu need `libasound2-dev`,
`libclang-dev` and `pkg-config`. Run `cargo run --locked` to try echo cancellation on a physical device.
