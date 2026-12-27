# Releasing RoomKit Code

An annotated `vX.Y.Z` tag starts the **Release** workflow. All five native builds
and the dependency audit must pass before it creates a GitHub **draft release**.
Add the notarized macOS disk image to that draft, review it, then publish it. Published stable releases are discovered by
the installer and updater; drafts and prereleases are not.

## Prepare the source

1. Update the package versions in both manifests and lockfiles, including the
   engine dependency in `desktop/Cargo.toml`. The hooks
   crate has its own version and need not change with the application.
2. Add a `## [X.Y.Z]` section to `CHANGELOG.md` with user-facing release notes,
   supported platforms and any migration or rollback limitations.
3. Update the README and user guide when behavior or installation changes.
4. Run `make check`, `make msrv`, `make audit`, `make gui-check` and
   `make gui-audit`, review the changes and push
   the tested commit to `main`. Wait for Linux, macOS and Windows CI to pass before
   tagging. Tests use local fixtures, never model accounts.

The first public binary release uses **v0.1.3**. The existing v0.1.0,
v0.1.1 and v0.1.2 tags predate the native-build fixes and must not be moved or
replaced.

### Native runtime sources

Keep the Uzu 0.7.12 fork pinned while testing persistence of the KV cache across process restarts. The provider uses [sboily/uzu at 9d799be](https://github.com/sboily/uzu/commit/9d799be98a0c778fa9d01c9b64f9e2a7308fa96e), on the fork's `feat/persistent-kv-cache` branch, which follows upstream `main`. Both application manifests replace the Vulkan shader binding's branch dependency with [slang-rs at 2e6d0c2](https://github.com/FloatyMonkey/slang-rs/commit/2e6d0c23aa2eadf79ed5ecd8ac5b5bcd57bc30f0), from the binding's upstream repository. Keep both revisions in the lockfiles and verify they are publicly fetchable before tagging. Revisit the Uzu pin when upstream supports the same checkpoint behavior.

## Build the draft

From the reviewed commit on `main`:

```sh
git tag -a v0.1.3 -m 'RoomKit Code 0.1.3'
git push origin v0.1.3
```

The workflow validates the tag, manifest version, release notes and membership
in `main` before starting builds. Every job checks out the same resolved commit;
the tag is checked again before the draft is created.

| Runner | Binary target | Minimum system |
| --- | --- | --- |
| Ubuntu 22.04 x86-64 | `x86_64-unknown-linux-gnu` | glibc 2.35 |
| Ubuntu 22.04 ARM64 | `aarch64-unknown-linux-gnu` | glibc 2.35 |
| macOS Intel | `x86_64-apple-darwin` | macOS 12 |
| macOS Apple Silicon | `aarch64-apple-darwin` | macOS 12 |
| Windows Server 2025 x86-64 | `x86_64-pc-windows-msvc` | Windows 10 version 1803 |

Each Unix platform runs `make check` and `make msrv`; Windows runs Clippy and the
tests. Each then builds the desktop workspace with `ROOMKIT_RELEASE_BUILD=1`. Its
single executable contains both frontends. The workflow installs each packaged
binary and checks that `--gui` opens a native window. On Linux and macOS it also
opens the terminal without a display. Both workspaces must pass the dependency
audit. macOS builds receive an ad-hoc signature before checksums are calculated.
Only the application of the disk image is signed with the Developer ID and
notarized, in [a step of its own](#sign-the-macos-application); do not describe
the binaries as notarized. The workflow makes the same application from them with an
ad-hoc signature, opens it, and keeps nothing of it.

The Windows job exercises `install.ps1`, then makes `roomkit-code-Windows-Setup.exe`
with Inno Setup (`packaging/windows/installer.iss`), installs it, opens the window from
the launcher and removes it. The binary links the C runtime, so it
needs no Visual C++ redistributable. Neither file has an Authenticode signature.

Assets are named `roomkit-code-vX.Y.Z-<target>`, with `.exe` for Windows, one `.sha256` file per binary
and one `.sha256.minisig` signature per checksum file. The Windows installer has both too.
The draft also includes `install.sh`, `install.ps1`, `LICENSE`, `README.md`, `USER_GUIDE.md` and
`SECURITY.md`. Extra files, missing targets, empty binaries or invalid checksums
prevent draft creation. No local configuration or build directory is uploaded.

## Sign the macOS application

The Developer ID stays on the maintainer's Mac: GitHub holds no Apple secret. Save the
notarization credentials once, under a profile name of your choice:

```sh
xcrun notarytool store-credentials PROFILE
```

When the draft exists, make its disk image. The script needs `gh`, `minisign` and `uv`
or Python 3.11. It downloads the two macOS binaries of the draft, checks their
signatures, joins them in one application, signs and notarizes it, then opens it:

```sh
CODESIGN_IDENTITY='Developer ID Application: …' APPLE_NOTARY_PROFILE=PROFILE \
  bash scripts/release-macos.sh vX.Y.Z
```

It ends with the `gh release upload` command that adds `dist/macos/roomkit-code-macOS.dmg`
to the draft. The README links to this file in the latest release: do not publish
a release without it.

To try the packaging without the Developer ID, run `make gui install BIN_DIR=/some/dir`,
then `bash scripts/package-macos.sh desktop/target/release/roomkit-code`.
`packaging/draw.py` draws the icons and the image's background.

## Publish

Review the workflow results, notes, all five binaries and the Windows installer with their checksum and
signature, and the disk image. Check
installation on Linux, macOS and Windows and confirm that the documented minimum systems
and signing limitations still apply. Publish the draft in GitHub, or explicitly:

```sh
gh release edit v0.1.3 --repo roomkit-live/roomkit-code --draft=false --latest
```

Do not replace published binaries or move a published tag. Ship a new version
for corrections. The updater keeps the previous binary for rollback, but cannot
undo application-data migrations.

## The release key

The draft job validates all five binaries and the Windows installer against their checksums, signs each checksum file with [minisign](https://jedisct1.github.io/minisign/)
and verifies the prehashed signatures against `src/updates/release-key.pub` before it creates
the draft. Without the key's secrets the job fails: a release is not published
unsigned.

Create the key once, on a trusted machine, and keep its secret half out of the
repository:

```sh
minisign -G -p release-key.pub -s release-key.minisign
```

- Put the second line of `release-key.pub` in `src/updates/release-key.pub`, and
  the same line in `install.sh` as `release_key='…'` and in `install.ps1` as
  `$releaseKey = '…'`. A test compares them.
- Store the whole content of `release-key.minisign` as the secret
  `MINISIGN_SECRET_KEY` of the `release` environment (**Settings →
  Environments**), and its password as `MINISIGN_PASSWORD`. Restrict the
  environment's deployments to `v*` tags and require a reviewer: a repository
  secret can be read by any workflow pushed on a branch. The draft job is the
  only one that names the environment, and its signing step the only one that
  reads the secrets.
- Keep an offline copy of the secret key. Replacing the key means shipping a
  release, signed with the previous key, whose updater embeds the new one:
  installed versions accept only the key they were built with, and one that
  skips that release must be installed again with the installer.

## Failures and retries

An unavailable runner, failed check or failed audit leaves the release
unpublished. Fix the underlying issue, then rerun the workflow for the existing
tag using **Run workflow**, or:

```sh
gh workflow run release.yml --repo roomkit-live/roomkit-code --ref v0.1.3 -f tag=v0.1.3
```

Run it from the tag (`--ref`): the `release` environment admits only `v*` tags.

If the workflow itself needs a fix after tagging, merge the workflow fix into
`main` and give that commit an annotated tag such as `v0.5.0-release-ci.1`.
Use that tag for `--ref` and the original version for `-f tag=v0.5.0`.
Only stable version tags trigger the workflow on push. The manual run builds
the original version, runs its checks, and requests approval to sign it.

If a draft already exists, inspect it before proceeding. The workflow refuses
to overwrite an existing release, including a draft; finish publication only
after verifying its contents. For a source correction, use a new version/tag.

Public dependency builds need no GitHub secret. While any dependency remains
private, trusted workflows need `ROOMKIT_DEPS_READ_CI` with read-only access to
it. Fork pull requests never receive that credential and cannot compile private
dependencies. Keep them on `pull_request`; never use `pull_request_target` to
run untrusted source with credentials. Private repositories also require an
available GitHub Actions allowance before native builds can run.

## Configure Google sign-in for distribution

Register RoomKit Code as a **Desktop app** in Google Auth Platform and configure
its audience and consent screen for the users of the release. Authorize the
`openid`, `email` and `https://www.googleapis.com/auth/cloud-platform` scopes.
Set the GitHub Actions repository variable `ROOMKIT_GOOGLE_CLIENT_ID` and
secret `ROOMKIT_GOOGLE_CLIENT_SECRET` before building the distribution binaries.
Google treats installed apps as public clients. The binary contains this
registration and uses PKCE for each browser sign-in.

For a source build or self-hosted distribution, supply both variables together
at build time or in the process environment. Builds without a registration
still support Gemini API keys. The quota project belongs to the signed-in user
and is selected in the application.
