#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "$(uname -s)" != "Darwin" ]; then
  echo "Orbis demande macOS pour la reconnaissance vocale et les voix Apple."
  echo "Le serveur seul ne suffit pas sur Windows ou Linux."
  exit 1
fi

if ! command -v uv >/dev/null 2>&1; then
  echo "uv est requis: https://docs.astral.sh/uv/"
  exit 1
fi

if ! xcode-select -p >/dev/null 2>&1; then
  echo "Les outils de ligne de commande Xcode sont requis."
  echo "Lancer: xcode-select --install"
  exit 1
fi

uv sync

HELPER="$HOME/Library/Application Support/Orbis/bin/OrbisSpeech.app/Contents/MacOS/orbis-speech"
if [ ! -x "$HELPER" ] || [ "$HELPER" -ot native/speech-helper.swift ] || [ "$HELPER" -ot native/Info.plist ]; then
  echo "Compilation du helper de reconnaissance vocale"
  ./native/build.sh
fi

HOST="${ORBIS_HOST:-127.0.0.1}"
PORT="${ORBIS_PORT:-8765}"
if [ "$HOST" = "0.0.0.0" ]; then
  HOST="127.0.0.1"
fi
URL="http://${HOST}:${PORT}"

echo "Orbis: ${URL}"

if [ "${ORBIS_NO_BROWSER:-0}" != "1" ]; then
  (
    for _ in $(seq 1 40); do
      if curl -fsS "http://127.0.0.1:${PORT}/api/health" >/dev/null 2>&1; then
        open "${URL}"
        break
      fi
      sleep 0.5
    done
  ) &
fi

exec ./scripts/run.sh
