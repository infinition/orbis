#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

status=0

if grep -RIn --exclude-dir=.git --exclude-dir=.venv --exclude-dir=data \
  --exclude=check_style.sh --exclude=test_locales.py -- '—' .; then
  echo "tiret cadratin trouvé"
  status=1
fi

if grep -RIni --exclude-dir=.git --exclude-dir=.venv --exclude-dir=data \
  --exclude=check_style.sh -- 'co-authored-by' .; then
  echo "ligne de co-signature trouvée"
  status=1
fi

if [ "$status" -eq 0 ]; then
  echo "style ok"
fi

exit "$status"
