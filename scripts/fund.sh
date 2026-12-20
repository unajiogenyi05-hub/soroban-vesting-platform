#!/usr/bin/env bash
# fund.sh — Fund one or more accounts on Stellar testnet via Friendbot
# Usage: ./scripts/fund.sh <public-key> [<public-key> ...]

set -euo pipefail

if [ -f ".env" ]; then
  set -o allexport && source .env && set +o allexport
fi

if [ "$#" -eq 0 ]; then
  if [ -z "${SOURCE_ACCOUNT:-}" ]; then
    echo "Usage: fund.sh <public-key> [<public-key> ...]  or set SOURCE_ACCOUNT in .env"
    exit 1
  fi
  set -- "$SOURCE_ACCOUNT"
fi

for addr in "$@"; do
  echo "▶ Funding ${addr} on testnet…"
  curl -s "https://friendbot.stellar.org/?addr=${addr}" | \
    python3 -c "import sys,json; d=json.load(sys.stdin); print('✓ tx:', d.get('hash','ok'))" \
    2>/dev/null || echo "✓ Request sent"
done
