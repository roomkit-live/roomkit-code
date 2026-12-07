#!/usr/bin/env bash
# Install the pinned Slang compiler, which builds Uzu's Vulkan shaders on Linux.
#
#     export $(bash scripts/install-slang.sh)           # a shell that runs cargo
#     bash scripts/install-slang.sh >> "$GITHUB_ENV"    # a CI job
#
# It downloads once into the user's cache, shared by every checkout, and prints
# the variables a build needs. With --dir it only prints the directory. Slang is
# a build tool: the resulting binary does not link it.
set -euo pipefail

version=2026.22.1
dir="${XDG_CACHE_HOME:-$HOME/.cache}/roomkit-code/slang-$version"
if [[ "${1:-}" == --dir ]]; then
    printf '%s\n' "$dir"
    exit 0
fi

case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) arch=x86_64 sha256=0c0e243ac15b7878237e6854313f45c791408227d5bc634f3ad1ac487edbfaf5 ;;
    Linux-aarch64) arch=aarch64 sha256=fb603ad10e8558874a298b2a701d212ed135f6e6236cf9a7011563f44de7312f ;;
    *) echo "Slang is only needed for Linux builds on x86-64 and ARM64." >&2; exit 1 ;;
esac

if [[ ! -d "$dir" ]]; then
    mkdir -p "$(dirname "$dir")"
    stage=$(mktemp -d "$dir.XXXXXXXX")
    trap 'rm -rf "$stage"' EXIT
    name="slang-$version-linux-$arch-glibc-2.28.tar.gz"
    echo "Downloading $name" >&2
    curl --proto '=https' --proto-redir '=https' -fsSL --retry 3 -o "$stage/$name" \
        "https://github.com/shader-slang/slang/releases/download/v$version/$name"
    echo "$sha256  $stage/$name" | sha256sum --check --strict --quiet >&2
    mkdir "$stage/slang"
    tar -xzf "$stage/$name" -C "$stage/slang"
    # Another build may have installed the same version meanwhile.
    mv -T "$stage/slang" "$dir" 2>/dev/null || [[ -d "$dir" ]]
fi

printf 'SLANG_DIR=%s\n' "$dir"
printf 'LD_LIBRARY_PATH=%s\n' "$dir/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
