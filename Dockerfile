# syntax=docker/dockerfile:1.19
FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential ca-certificates clang cmake curl git libasound2-dev \
      libclang-dev libssl-dev ninja-build perl pkg-config python3 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 worker \
    && install -d -o worker -g worker /workspace /home/worker/.local/share/roomkit-code

USER worker
ENV HOME=/home/worker PATH=/home/worker/.cargo/bin:$PATH
WORKDIR /workspace
RUN curl --proto '=https' --tlsv1.2 -fsSLo /tmp/rustup-init.sh https://sh.rustup.rs \
    && sh /tmp/rustup-init.sh -y --no-modify-path --default-toolchain none \
    && rm /tmp/rustup-init.sh

# Keep Cargo available for delegated tests, even in projects without a toolchain file.
RUN --mount=type=bind,source=rust-toolchain.toml,target=/workspace/rust-toolchain.toml \
    rustup show active-toolchain \
    && rustup default "$(rustup show active-toolchain | cut -d ' ' -f 1)"

RUN --mount=type=bind,source=.,target=/source,ro \
    --mount=type=cache,target=/tmp/roomkit-target,uid=10001,gid=10001 \
    cd /source \
    && CARGO_TARGET_DIR=/tmp/roomkit-target CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked \
    && install /tmp/roomkit-target/debug/roomkit-code /home/worker/.cargo/bin/roomkit-code

ENTRYPOINT ["roomkit-code"]
