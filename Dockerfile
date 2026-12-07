# syntax=docker/dockerfile:1.19
# A RoomKit Code executor worker in a Linux sandbox.
#
#     docker build -t roomkit-code-executor:local .
#
# The image carries the published, signed release binary, checked like
# install.sh does: the minisign signature of the checksum file, then the
# checksum, then the version the binary reports. The version defaults to the
# one in Cargo.toml, so this file and the binary come from the same tag; pass
# --build-arg ROOMKIT_CODE_VERSION=X.Y.Z for another published release.
#
# Targets:
#   executor        (default) distroless: the binary, the libraries it links
#                   and nothing else; no shell, package manager or git.
#   executor-tools  the same binary on Debian with git and Rust, for a worker
#                   that runs cargo_test, including at a pinned commit.
#   seed            git alone: imports a bundle read on stdin into the
#                   worker's private checkout (scripts/start-docker-executor.sh).
# Every target runs as the non-root user 65532. docker-compose.yml runs them.

FROM debian:trixie-slim AS release
# Beyond glibc and the GCC runtime, a release binary links ALSA (voice) and, on aarch64, xkbcommon.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl minisign \
        libasound2t64 libxkbcommon0 \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /release
# The updater's public key verifies every release.
COPY Cargo.toml src/updates/release-key.pub ./
ARG ROOMKIT_CODE_VERSION=
ARG TARGETARCH
RUN <<'EOF'
set -eu
version=${ROOMKIT_CODE_VERSION:-$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)}
version=${version#v}
case "$TARGETARCH" in
    amd64) arch=x86_64 ;;
    arm64) arch=aarch64 ;;
    *) echo "No RoomKit Code release for $TARGETARCH" >&2; exit 1 ;;
esac
asset="roomkit-code-v$version-$arch-unknown-linux-gnu"
for name in "$asset" "$asset.sha256" "$asset.sha256.minisig"; do
    curl --proto '=https' --proto-redir '=https' -fsSL --retry 3 -o "$name" \
        "https://github.com/roomkit-live/roomkit-code/releases/download/v$version/$name" || {
        echo "Could not download $name: is RoomKit Code v$version published? Pass --build-arg ROOMKIT_CODE_VERSION=<published version>" >&2
        exit 1
    }
done
minisign -V -H -q -P "$(cat release-key.pub)" -m "$asset.sha256" -x "$asset.sha256.minisig"
sha256sum --check --strict "$asset.sha256"
chmod 755 "$asset"
test "$(./"$asset" --version)" = "roomkit-code $version"
install -D "$asset" /rootfs/usr/local/bin/roomkit-code
# The distroless base has glibc and the GCC runtime; carry every other
# library the binary links, at its canonical multiarch path.
ldd "$asset" > libraries
if grep 'not found' libraries; then exit 1; fi
awk '$2 == "=>" && $3 ~ /^\// { print $1, $3 }' libraries | while read -r name path; do
    case "$name" in
        libc.so.*|libm.so.*|libdl.so.*|libpthread.so.*|librt.so.*|libgcc_s.so.*|libstdc++.so.*) continue ;;
    esac
    real=$(readlink -f "$path")
    install -D -m 644 "$real" "/rootfs$(dirname "$real")/$name"
done
# Mount points owned by the runtime user: a named volume mounted on one
# inherits its ownership.
install -d /owned/state /owned/workspace
EOF

FROM debian:trixie-slim AS git
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates git \
    && rm -rf /var/lib/apt/lists/*

FROM git AS seed
COPY --chmod=755 <<'EOF' /usr/local/bin/roomkit-seed
#!/bin/sh
# Import the Git bundle read on stdin into /workspace/project. The first
# import checks out the bundled commit; later ones only fetch it into
# refs/roomkit/incoming, so the worker's edits survive and the new commit is
# available to pinned tests.
set -eu
stage=$(mktemp -d /workspace/.import.XXXXXXXX)
trap 'rm -rf "$stage"' EXIT
cat > "$stage/source.bundle"
work=/workspace/project
repo=$work
if [ ! -e "$work" ]; then
    repo=$stage/project
    git init -q "$repo"
fi
git -C "$repo" fetch -q --no-tags "$stage/source.bundle" +HEAD:refs/roomkit/incoming
if [ "$repo" != "$work" ]; then
    git -C "$repo" checkout -q --detach refs/roomkit/incoming
    mv -T "$repo" "$work"
fi
echo "Worker checkout: $(git -C "$work" rev-parse HEAD)"
echo "Commit available for pinned tests: $(git -C "$work" rev-parse refs/roomkit/incoming)"
EOF
RUN install -d -o 65532 -g 65532 /workspace
USER 65532:65532
ENV HOME=/tmp
WORKDIR /workspace
ENTRYPOINT ["/usr/local/bin/roomkit-seed"]

FROM rust:1.99.1-slim-trixie AS rust

FROM git AS executor-tools
RUN apt-get update \
    && apt-get install -y --no-install-recommends build-essential pkg-config \
    && rm -rf /var/lib/apt/lists/*
# Owned by the runtime user, so rustup can install the toolchain a project
# pins and Cargo can fill its registry.
COPY --from=rust --chown=65532:65532 /usr/local/rustup /opt/rust/rustup
COPY --from=rust --chown=65532:65532 /usr/local/cargo /opt/rust/cargo
COPY --from=release /rootfs/ /
COPY --from=release --chown=65532:65532 /owned/ /
ENV RUSTUP_HOME=/opt/rust/rustup \
    CARGO_HOME=/opt/rust/cargo \
    PATH=/opt/rust/cargo/bin:$PATH \
    HOME=/tmp \
    ROOMKIT_CODE_STATE_DIR=/state \
    ROOMKIT_NO_UPDATE_CHECK=true
USER 65532:65532
WORKDIR /workspace
ENTRYPOINT ["/usr/local/bin/roomkit-code"]
CMD ["--version"]

FROM gcr.io/distroless/cc-debian13:nonroot AS executor
COPY --from=release /rootfs/ /
COPY --from=release --chown=65532:65532 /owned/ /
# A container is replaced, not updated in place.
ENV HOME=/tmp \
    ROOMKIT_CODE_STATE_DIR=/state \
    ROOMKIT_NO_UPDATE_CHECK=true
USER 65532:65532
WORKDIR /workspace
# A worker command starts with the workspace argument, for example:
#   roomkit-code /workspace/project --serve-pool project-demo --worker-name linux-worker
ENTRYPOINT ["/usr/local/bin/roomkit-code"]
CMD ["--version"]
