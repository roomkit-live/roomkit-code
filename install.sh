#!/bin/sh
# Install a published, signed release; no Rust, sudo or shell-profile edits.
set -eu
repo=roomkit-live/roomkit-code
# The public half of the key that signs each release's checksum file: the
# line of src/updates/release-key.pub, which the updater embeds.
release_key='RWSxO7fsDP+u4csK1pHZ2lwcpWCmOmBhgT0Wu5OlCxx6aEwsEe1FDtlK'
fail() { printf '%s\n' "$*" >&2; exit 1; }
case "$(uname -s)" in Linux) os=unknown-linux-gnu ;; Darwin) os=apple-darwin ;; *) fail 'Supported platforms: Linux and macOS' ;; esac
case "$(uname -m)" in x86_64|amd64) arch=x86_64 ;; aarch64|arm64) arch=aarch64 ;; *) fail 'Unsupported CPU architecture' ;; esac
use_gh=false
if command -v gh >/dev/null 2>&1; then
    if [ -n "${ROOMKIT_UPDATE_TOKEN:-}" ]; then GH_TOKEN=$ROOMKIT_UPDATE_TOKEN; export GH_TOKEN; fi
    if GH_HOST=github.com gh auth status --hostname github.com >/dev/null 2>&1; then use_gh=true; fi
fi
allow_unsigned=false
version=
for arg do
    case "$arg" in
        --allow-unsigned) allow_unsigned=true ;;
        *) [ -z "$version" ] && [ -n "$arg" ] || fail 'Usage: install.sh [--allow-unsigned] [vX.Y.Z]'
           version=$arg ;;
    esac
done
verify=true
if ! command -v minisign >/dev/null 2>&1; then
    "$allow_unsigned" || fail 'Install minisign to verify the release, or explicitly pass --allow-unsigned for checksum-only installation'
    verify=false
fi
if [ -z "$version" ]; then
    if "$use_gh"; then
        version=$(GH_HOST=github.com gh api "repos/$repo/releases/latest" --jq .tag_name)
    else
        command -v curl >/dev/null 2>&1 || fail 'Install curl or GitHub CLI (gh) first'
        release_url=$(curl --proto '=https' -fsS --connect-timeout 5 --max-time 15 -o /dev/null -w '%{redirect_url}' "https://github.com/$repo/releases/latest")
        case "$release_url" in
            "https://github.com/$repo/releases/tag/"*) version=${release_url#"https://github.com/$repo/releases/tag/"} ;;
            *) fail 'Cannot determine the latest stable release' ;;
        esac
    fi
fi
version=${version#v}
case "$version" in ''|*[!0123456789.]*) fail 'Expected a stable version such as v1.2.3' ;; esac
printf '%s\n' "$version" | LC_ALL=C grep -Eq '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$' || fail 'No stable release found. For private releases, run gh auth login with repository read access.'
asset="roomkit-code-v$version-$arch-$os"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT HUP INT TERM
signature="$asset.sha256.minisig"
if "$use_gh"; then
    set -- --pattern "$asset" --pattern "$asset.sha256"
    if "$verify"; then set -- "$@" --pattern "$signature"; fi
    GH_HOST=github.com gh release download "v$version" --repo "$repo" "$@" --dir "$work"
else
    set -- "$asset" "$asset.sha256"
    if "$verify"; then set -- "$@" "$signature"; fi
    for name do
        curl --proto '=https' --proto-redir '=https' -fsSL --connect-timeout 5 --speed-limit 1024 --speed-time 30 --max-filesize 268435456 "https://github.com/$repo/releases/download/v$version/$name" -o "$work/$name" || fail 'Release download failed. Private repository: use gh auth login first.'
    done
fi
if "$verify"; then
    minisign -V -H -q -P "$release_key" -m "$work/$asset.sha256" -x "$work/$signature" >/dev/null 2>&1 || fail 'Release signature verification failed; nothing installed'
else
    printf 'minisign is not installed: the release signature was not checked, only the checksum published beside the binary. Install minisign to check it.\n' >&2
fi
read -r expected filename < "$work/$asset.sha256"
[ "$filename" = "$asset" ] || fail 'Checksum filename mismatch'
[ "${#expected}" = 64 ] || fail 'Invalid checksum'
case "$expected" in *[!0-9a-f]*) fail 'Invalid checksum' ;; esac
if command -v sha256sum >/dev/null 2>&1; then actual=$(sha256sum "$work/$asset" | cut -d ' ' -f 1)
elif command -v shasum >/dev/null 2>&1; then actual=$(shasum -a 256 "$work/$asset" | cut -d ' ' -f 1)
else fail 'Install sha256sum or shasum first'; fi
[ "$actual" = "$expected" ] || fail 'Checksum verification failed; nothing installed'
chmod 755 "$work/$asset"
[ "$("$work/$asset" --version)" = "roomkit-code $version" ] || fail 'Release binary version mismatch'
destination=${ROOMKIT_CODE_BIN_DIR:-"$HOME/.local/bin"}
"$work/$asset" --install-dir "$destination"
case ":$PATH:" in *":$destination:"*) ;; *) printf 'Add %s to your PATH.\n' "$destination" ;; esac
printf 'Run roomkit-code in your project. Updates: /update or roomkit-code --self-update.\n'
