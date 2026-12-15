#!/usr/bin/env bash
# Télécharge les voix Piper et Kokoro françaises dans data/voices.
set -euo pipefail
cd "$(dirname "$0")/.."

PIPER_DIR="data/voices/piper"
KOKORO_DIR="data/voices/kokoro"
PIPER_BASE="https://huggingface.co/rhasspy/piper-voices/resolve/main/fr/fr_FR"
KOKORO_BASE="https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0"

usage() {
  cat <<'EOF'
Usage: ./scripts/download_voices.sh [options]

Options:
  --piper     télécharge seulement les voix Piper (tom et siwis)
  --kokoro    télécharge seulement le modèle Kokoro
  --all       télécharge Piper et Kokoro (par défaut)
  --force     remplace les fichiers déjà présents
  -h, --help  affiche cette aide
EOF
}

if ! command -v curl >/dev/null 2>&1; then
  echo "curl est requis pour télécharger les voix." >&2
  exit 1
fi

FORCE=0
WANT_PIPER=0
WANT_KOKORO=0

for arg in "$@"; do
  case "$arg" in
    --piper) WANT_PIPER=1 ;;
    --kokoro) WANT_KOKORO=1 ;;
    --all)
      WANT_PIPER=1
      WANT_KOKORO=1
      ;;
    --force) FORCE=1 ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "option inconnue: $arg" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [ "$WANT_PIPER" -eq 0 ] && [ "$WANT_KOKORO" -eq 0 ]; then
  WANT_PIPER=1
  WANT_KOKORO=1
fi

fetch() {
  local url="$1"
  local dest="$2"
  if [ -s "$dest" ] && [ "$FORCE" -eq 0 ]; then
    echo "déjà présent: $dest"
    return 0
  fi
  mkdir -p "$(dirname "$dest")"
  local tmp="${dest}.part"
  echo "téléchargement: $dest"
  if ! curl -fL --retry 3 --retry-delay 2 --connect-timeout 15 -o "$tmp" "$url"; then
    rm -f "$tmp"
    echo "échec du téléchargement: $url" >&2
    exit 1
  fi
  mv "$tmp" "$dest"
}

if [ "$WANT_PIPER" -eq 1 ]; then
  for voice in "tom:fr_FR-tom-medium" "siwis:fr_FR-siwis-medium"; do
    name="${voice%%:*}"
    model="${voice#*:}"
    fetch "${PIPER_BASE}/${name}/medium/${model}.onnx" \
      "${PIPER_DIR}/${model}.onnx"
    fetch "${PIPER_BASE}/${name}/medium/${model}.onnx.json" \
      "${PIPER_DIR}/${model}.onnx.json"
  done
fi

if [ "$WANT_KOKORO" -eq 1 ]; then
  fetch "${KOKORO_BASE}/kokoro-v1.0.onnx" "${KOKORO_DIR}/kokoro-v1.0.onnx"
  fetch "${KOKORO_BASE}/voices-v1.0.bin" "${KOKORO_DIR}/voices-v1.0.bin"
fi

echo "voix prêtes dans data/voices, relancer Orbis pour les voir dans les réglages."
