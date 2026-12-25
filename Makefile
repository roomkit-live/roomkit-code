.PHONY: check fmt fmt-check clippy test doc package-check terminal-check msrv audit
.PHONY: build debug gui gui-debug clean install uninstall

.DEFAULT_GOAL := check

# Managed installation directory, shared with the release installer.
BIN_DIR ?= $(HOME)/.local/bin
TARGET_DIR := $(or $(CARGO_TARGET_DIR),target)

# Slang compiles Uzu's Vulkan shaders on Linux. Unless the environment names
# one, every target that compiles first installs the pinned version.
ifeq ($(shell uname -s),Linux)
ifeq ($(SLANG_DIR)$(SLANG_LIB_DIR)$(VULKAN_SDK),)
export SLANG_DIR := $(shell bash scripts/install-slang.sh --dir)
gui-debug gui redis-check clippy test doc terminal-check msrv clipboard-check build debug: | slang
endif
export LD_LIBRARY_PATH := $(or $(SLANG_LIB_DIR),$(or $(SLANG_DIR),$(VULKAN_SDK))/lib)$(if $(LD_LIBRARY_PATH),:$(LD_LIBRARY_PATH))
endif

.PHONY: slang
slang:
	@bash scripts/install-slang.sh > /dev/null

# Distinct output directory: building either edition keeps the other binary usable.
gui-debug:
	cargo build --locked --manifest-path desktop/Cargo.toml --target-dir desktop/target

check: fmt-check clippy test doc package-check terminal-check distribution-check release-check

.PHONY: docker-executor
docker-executor:
	bash scripts/start-docker-executor.sh

# The Docker executor end to end, on the release its images carry: the
# distroless sandbox, then the worker with git and Rust.
.PHONY: docker-check
docker-check:
	python3 scripts/check-docker-executor.py

# The executor pool and session groups on a loopback Redis, which each
# scenario starts in Docker: CI runs them on Linux after `make check`.
.PHONY: redis-check
redis-check:
	cargo build --locked
	python3 scripts/check-remote-worker.py
	python3 scripts/check-executor-pool.py
	python3 scripts/check-executor-media.py
	python3 scripts/check-pool-handover.py
	python3 scripts/check-session-network.py
	python3 scripts/check-session-key.py
	python3 scripts/check-session-titles.py --network

fmt:
	cargo fmt --all

fmt-check:
	cargo fmt --all --check

clippy:
	cargo clippy --locked --workspace --all-targets -- -D warnings

test:
	cargo test --locked --workspace

doc:
	RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps

package-check:
	python3 -B -m unittest discover -s scripts -p 'test_git_pins.py'
	python3 -B scripts/check-package.py

terminal-check:
	python3 -B -m unittest discover -s scripts -p 'test_fixture_*.py'
	PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s scripts -p 'test_pty_checks.py'
	cargo build --locked
	python3 scripts/check-terminal.py
	python3 scripts/check-session-titles.py
	python3 scripts/check-multi-session.py
	python3 scripts/check-permissions.py
	python3 scripts/check-questions.py
	python3 scripts/check-steering.py
	python3 scripts/check-thinking.py
	python3 scripts/check-plans.py
	python3 scripts/check-profiles.py
	python3 scripts/check-processes.py
	python3 scripts/check-shell.py
	python3 scripts/check-herdr.py
	python3 scripts/check-skills.py
	python3 scripts/check-mcp.py
	python3 scripts/check-hooks.py
	python3 scripts/check-instructions.py
	python3 scripts/check-compaction.py
	python3 scripts/check-docs.py
	python3 scripts/check-exit.py
	python3 scripts/check-headless.py
	python3 scripts/check-acp-load.py
	python3 scripts/check-setup.py
	python3 scripts/check-files.py
	python3 scripts/check-context.py
	python3 scripts/check-usage.py
	python3 scripts/check-selection.py

# Uzu requires Rust 1.98; builds for Intel Macs omit it.
INTEL_MSRV = 1.94.1
MSRV = $(if $(filter Darwin-x86_64,$(shell uname -s)-$(shell uname -m)),$(INTEL_MSRV),1.98.0)
msrv:
	rustup run --install $(MSRV) cargo test --locked --workspace

# From an Apple Silicon Mac: only a release runs on an Intel one.
.PHONY: msrv-intel
msrv-intel:
	rustup toolchain install $(INTEL_MSRV) --profile minimal --target x86_64-apple-darwin --no-self-update
	rustup run $(INTEL_MSRV) cargo check --locked --workspace --all-targets --target x86_64-apple-darwin

# Audit each shipped target separately. A union graph would also count
# Uzu's Linux GPU dependencies in the macOS builds. Windows ships the terminal alone.
AUDIT_TARGETS := aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu
audit:
	@set -e; for target in $(AUDIT_TARGETS) x86_64-pc-windows-msvc; do \
		cargo deny $(DENY_FLAGS) --target "$$target" --locked check; \
	done

# Optional Linux integration; owns a private display, never the user's clipboard.
.PHONY: clipboard-check
clipboard-check:
	cargo build --locked
	python3 scripts/check-clipboard.py

.PHONY: distribution-check
distribution-check: build
	python3 scripts/check-distribution.py

.PHONY: release-check
release-check:
	PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s scripts -p 'test_release.py'

# Production binary: release profile, with the distribution marker so that a
# managed installation keeps update checks and rollback.
build:
	ROOMKIT_RELEASE_BUILD=1 cargo build --locked --release

# Development binary in target/debug, without the distribution marker.
debug:
	cargo build --locked

clean:
	cargo clean

# A combined invocation builds and activates the desktop release just once,
# including when make schedules its goals in parallel.
ifeq ($(sort $(filter gui install,$(MAKECMDGOALS))),gui install)
gui:
	ROOMKIT_RELEASE_BUILD=1 cargo build --locked --release --manifest-path desktop/Cargo.toml --target-dir desktop/target

install: gui
	"desktop/target/release/roomkit-code" --install-dir "$(BIN_DIR)"
else
gui: gui-debug

install: build
	"$(TARGET_DIR)/release/roomkit-code" --install-dir "$(BIN_DIR)"
endif

# Remove only a managed installation; application data and settings are kept.
uninstall:
	@entry="$(BIN_DIR)/roomkit-code"; \
	if [ "$$(readlink "$$entry" 2>/dev/null)" = ".roomkit-code/current/roomkit-code" ]; then \
		sh scripts/remove-desktop-icon.sh "$(BIN_DIR)" && \
		rm -f "$$entry" && rm -rf "$(BIN_DIR)/.roomkit-code" && \
		echo "Removed RoomKit Code from $(BIN_DIR); application data is kept."; \
	elif [ -e "$$entry" ] || [ -L "$$entry" ]; then \
		echo "$$entry is not a managed installation; left unchanged." >&2; exit 1; \
	else \
		echo "No RoomKit Code installation in $(BIN_DIR)."; \
	fi

# Native Linux rendering, accessibility and keyboard/mouse input on a private display.
.PHONY: gui-check gui-audit
gui-audit:
	@set -e; for target in $(AUDIT_TARGETS); do \
		cargo deny $(DENY_FLAGS) --target "$$target" --locked --manifest-path desktop/Cargo.toml --config desktop/deny.toml check; \
	done

gui-check: gui-debug
	env -u WAYLAND_DISPLAY -u AT_SPI_BUS_ADDRESS GSETTINGS_BACKEND=memory xvfb-run -a -s '-noreset -screen 0 1280x900x24' dbus-run-session -- sh -ec '\
	  gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus --method org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled "<true>"; \
	  exec /usr/bin/python3 scripts/check-desktop.py'
