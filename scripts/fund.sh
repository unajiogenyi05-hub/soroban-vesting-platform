#!/usr/bin/env bash
# fund.sh — Fund one or more accounts on Stellar testnet via Friendbot
# Usage: ./scripts/fund.sh <public-key> [public-key ...]
#        ./scripts/fund.sh            (funds SOURCE_ACCOUNT from .env)

set -euo pipefail

if [ -f ".env" ]; then
  set -o allexport && source .env && set +o allexport
fi

if [ "$#" -gt 0 ]; then
  ACCOUNTS=("$@")
else
  SOURCE="${SOURCE_ACCOUNT:-}"
  if [ -z "$SOURCE" ]; then
    echo "Usage: fund.sh <public-key> [public-key ...]  or set SOURCE_ACCOUNT in .env"
    exit 1
  fi
  ACCOUNTS=("$SOURCE")
fi

FUNDED=0
for ACCOUNT in "${ACCOUNTS[@]}"; do
  if [ -z "$ACCOUNT" ]; then
    continue
  fi
  echo "▶ Funding ${ACCOUNT} on testnet…"
  curl -s "https://friendbot.stellar.org/?addr=${ACCOUNT}" | \
    python3 -c "import sys,json; d=json.load(sys.stdin); print('✓ tx:', d.get('hash','ok'))" \
    2>/dev/null || echo "✓ Request sent"
  FUNDED=$((FUNDED + 1))
done

echo "Funded ${FUNDED} account(s) on testnet."
