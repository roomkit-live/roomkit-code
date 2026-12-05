#!/usr/bin/env bash
# Import a project's committed history into the worker's private checkout,
# then start the pool worker and its Redis.
set -euo pipefail

repository=$(git -C "${WORKER_REPO:-.}" rev-parse --show-toplevel)
git -C "$repository" rev-parse --verify 'HEAD^{commit}' >/dev/null
cd "$(dirname "$0")/.."
docker compose build seed worker
git -C "$repository" bundle create --quiet - HEAD | docker compose run --rm --no-deps -T seed
docker compose up -d redis worker
echo "Coordinator Redis address: redis://$(docker compose port redis 6379)/0"
