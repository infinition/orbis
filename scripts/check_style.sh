#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

status=0

check_match() {
  local label="$1"
  shift
  if "$@"; then
    echo "$label"
    status=1
  fi
}

check_match "tiret cadratin trouvé" \
  git grep -n -- '—' -- . \
  ':(exclude)scripts/check_style.sh' \
  ':(exclude)tests/test_locales.py'

check_match "ligne de co-signature trouvée" \
  git grep -ni -- 'co-authored-by' -- . \
  ':(exclude)scripts/check_style.sh'

messages="$(git log --format='%B' --all)"
if printf '%s\n' "$messages" | grep -n '—'; then
  echo "tiret cadratin dans un message de commit"
  status=1
fi
if printf '%s\n' "$messages" | grep -niE '\bclaude\b|co-authored-by'; then
  echo "mention interdite dans un message de commit"
  status=1
fi

if [ "$status" -eq 0 ]; then
  echo "style ok"
fi

exit "$status"
