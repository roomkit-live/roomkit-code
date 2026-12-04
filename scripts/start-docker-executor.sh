#!/usr/bin/env bash
# Seed a private Linux checkout from local Git objects, then start the pool worker.
set -euo pipefail

repository=$(git -C "${WORKER_REPO:-.}" rev-parse --show-toplevel)
git -C "$repository" rev-parse --verify 'HEAD^{commit}' >/dev/null
cd "$(dirname "$0")/.."
docker compose build worker
git -C "$repository" bundle create - HEAD |
    docker compose run --rm --no-deps -T --entrypoint sh worker -eu -c '
        stage=$(mktemp -d /workspace/.import.XXXXXXXX)
        cleanup() { rm -rf "$stage"; }
        trap cleanup EXIT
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
        echo "Linux checkout: $(git -C "$work" rev-parse HEAD)"
        echo "Commit available for pinned tests: $(git -C "$work" rev-parse refs/roomkit/incoming)"
    '
docker compose up -d redis worker
echo "Coordinator Redis address: redis://$(docker compose port redis 6379)/0"
