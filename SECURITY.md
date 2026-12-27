# Security

## Reporting a vulnerability

Please use [GitHub's private vulnerability reporting](https://github.com/roomkit-live/roomkit-code/security/advisories/new).
If private reporting is unavailable, open an issue asking for a private contact
without including vulnerability details. Do not post credentials, conversation
history, private source code or exploit details in a public issue.

Include the affected version and platform, a minimal reproduction using generic
data, the expected behavior and the impact. The latest stable release is the
supported version; development snapshots may contain changes not yet released.

## Runtime boundaries

Ask, Plan and Yolo control which actions the agent may request and which need
approval. They are not an operating-system sandbox. Shell commands, enabled
hooks and local MCP servers run with the permissions of the account launching
RoomKit Code. Use a separate account or container when you need isolation.

The selected provider receives the context sent to the model, which can include
messages, images and files returned by tools. Conversation state and credentials
are stored locally. Treat the state directory, backups and diagnostic exports
as private. Do not put API keys in prompts or shell commands that are retained
in conversation history.

## Release integrity

Each published binary has a SHA-256 checksum file, signed with the project's
[minisign](https://jedisct1.github.io/minisign/) key where the release is built.
The key's public half is `src/updates/release-key.pub`; its secret half is in no
release. The updater embeds the public key and installs nothing whose checksum
the key did not sign. `install.sh` and `install.ps1` require `minisign` for signature verification. On a machine without it,
`--allow-unsigned`, or `-AllowUnsigned` on Windows, explicitly accepts checksum-only verification, which detects
corruption but cannot authenticate the publisher. The macOS application and its
disk image are signed with an Apple Developer ID and notarized, on the maintainer's Mac
from the signed release binaries. The macOS binaries themselves use ad-hoc code
signing. Windows binaries and the Windows installer have no Authenticode
signature; the installer has a signed checksum like the binaries. Download only from this repository's
GitHub releases.

Updates are activated only after explicit confirmation. A binary rollback does
not undo application-data migrations; follow the release notes before updating.
