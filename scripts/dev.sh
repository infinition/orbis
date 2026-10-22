#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
exec uv run uvicorn orbis.app:app \
  --app-dir backend \
  --host "${ORBIS_HOST:-127.0.0.1}" \
  --port "${ORBIS_PORT:-8765}" \
  --reload \
  --reload-dir backend \
  --reload-dir web
