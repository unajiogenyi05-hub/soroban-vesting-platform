#!/usr/bin/env bash
# fund.sh — Fund an account on Stellar testnet via Friendbot
# Usage: ./scripts/fund.sh [public-key | key-name | secret]
#
# SOURCE_ACCOUNT in .env may hold:
#   - a G... public key   → used directly
#   - a stellar-cli key name (e.g. "admin") → resolved via `stellar keys address`
#   - an S... secret key  → public key derived via `stellar keys address --hd-path ""`
#     (falls back to ADMIN_PUBLIC_KEY if stellar-cli is not available)

set -euo pipefail

if [ -f ".env" ]; then
  set -o allexport && source .env && set +o allexport
fi

RAW="${1:-${SOURCE_ACCOUNT:-}}"

if [ -z "$RAW" ]; then
  # Last resort: use ADMIN_PUBLIC_KEY from .env
  RAW="${ADMIN_PUBLIC_KEY:-}"
fi

if [ -z "$RAW" ]; then
  echo "Usage: fund.sh <public-key | key-name | secret>"
  echo "  or set SOURCE_ACCOUNT (key name or G... public key) in .env"
  echo "  or set ADMIN_PUBLIC_KEY in .env as a fallback"
  exit 1
fi

# Resolve the value to a G... public key.
resolve_pubkey() {
  local val="$1"
  # Already a public key
  if echo "$val" | grep -qE '^G[A-Z2-7]{55}$'; then
    echo "$val"
    return
  fi
  # Looks like an S... secret — derive public key
  if echo "$val" | grep -qE '^S[A-Z2-7]{55}$'; then
    if command -v stellar &>/dev/null; then
      stellar keys address "$val" 2>/dev/null && return
    fi
    echo "Error: SECRET key provided but stellar-cli is not available to derive public key." >&2
    echo "       Set SOURCE_ACCOUNT to a G... public key instead." >&2
    exit 1
  fi
  # Treat as a stellar-cli key name
  if command -v stellar &>/dev/null; then
    local addr
    addr=$(stellar keys address "$val" 2>/dev/null) && echo "$addr" && return
  fi
  echo "Error: '$val' is not a G... public key and stellar-cli is not available to resolve the key name." >&2
  echo "       Set SOURCE_ACCOUNT to your G... public key in .env." >&2
  exit 1
}

ACCOUNT=$(resolve_pubkey "$RAW")

echo "▶ Funding ${ACCOUNT} on testnet…"
curl -s "https://friendbot.stellar.org/?addr=${ACCOUNT}" | \
  python3 -c "import sys,json; d=json.load(sys.stdin); print('✓ tx:', d.get('hash','ok'))" \
  2>/dev/null || echo "✓ Request sent"
