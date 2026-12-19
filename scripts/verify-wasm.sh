#!/usr/bin/env bash
# =============================================================================
# verify-wasm.sh — Supply-chain check: local WASM hash vs on-chain WASM hash
#
# For each contract listed in deployments.json this script:
#   1. (optionally) builds the contract WASM with `stellar contract build`
#   2. computes the SHA-256 hash of the local
#      target/wasm32v1-none/release/<contract>.wasm file
#   3. queries the hash of the WASM that the deployed contract actually runs,
#      via `stellar contract info hash --id <CONTRACT_ID>`
#   4. compares the two hashes
#
# The script exits 0 when every contract matches, and exits 1 with a clear
# message as soon as any hash differs or cannot be determined.  Run it before
# deploying (or after a dependency bump) to confirm that the bytecode you are
# about to ship is the bytecode that is already verified locally.
#
# Usage:
#   ./scripts/verify-wasm.sh                          # build, then verify all
#                                                     # contracts on testnet
#   ./scripts/verify-wasm.sh --skip-build             # verify prebuilt WASM
#   ./scripts/verify-wasm.sh --network mainnet        # verify mainnet IDs
#   ./scripts/verify-wasm.sh --contracts token       # verify a subset
#   ./scripts/verify-wasm.sh --contracts "token vesting"
#
# Contract IDs are read from deployments.json using the
# "<contract>_<network>" keys written by scripts/deploy.sh
# (for example "token_testnet" and "vesting_testnet").
#
# Prerequisites:
#   - stellar-cli installed (https://install.stellar.org)
#   - jq (optional; a grep fallback is used when it is missing)
#
# Notes:
#   - A Soroban WASM hash IS the SHA-256 of the module bytes, so the hash
#     printed by `sha256sum <file>.wasm` and the on-chain wasm hash are
#     directly comparable (case is normalized before comparing).
#   - After any change that rebuilds the WASM differently (Rust toolchain,
#     dependency bump such as a soroban-sdk upgrade, source edit), the hashes
#     will legitimately differ until the new WASM is deployed.
# =============================================================================

set -euo pipefail

NETWORK="testnet"
CONTRACTS="token vesting"
SKIP_BUILD=0

while [ $# -gt 0 ]; do
  case "$1" in
    --network)
      NETWORK="${2:?--network requires a value (testnet|mainnet)}"
      shift 2
      ;;
    --contracts)
      CONTRACTS="${2:?--contracts requires a space-separated list}"
      shift 2
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    -h|--help)
      sed -n '2,40p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "✗ Unknown option: $1 (see --help)" >&2
      exit 1
      ;;
  esac
done

DEPLOYMENTS="deployments.json"
WASM_DIR="target/wasm32v1-none/release"

fail() {
  echo "✗ $*" >&2
  exit 1
}

command -v stellar >/dev/null 2>&1 || fail "stellar-cli not found; install it from https://install.stellar.org"
[ -f "$DEPLOYMENTS" ] || fail "$DEPLOYMENTS not found; deploy first with scripts/deploy.sh"

deployment_id() {
  local contract="$1" key="${1}_${NETWORK}"
  if command -v jq >/dev/null 2>&1; then
    jq -r --arg k "$key" '.[$k] // empty' "$DEPLOYMENTS"
  else
    # Fallback for machines without jq: pull the "key": "value" pair.
    grep -o "\"$key\"[[:space:]]*:[[:space:]]*\"[^\"]*\"" "$DEPLOYMENTS" \
      | head -1 | sed 's/.*"\([^"]*\)"$/\1/'
  fi
}

local_wasm_hash() {
  local wasm="$WASM_DIR/$1.wasm"
  [ -f "$wasm" ] || fail "local WASM not found at $wasm; run 'stellar contract build' first (or drop --skip-build)"
  sha256sum "$wasm" | awk '{print $1}'
}

onchain_wasm_hash() {
  local contract_id="$1" out
  # Current CLI: dedicated subcommand that prints just the hash.
  if out=$(stellar contract info hash --id "$contract_id" --network "$NETWORK" 2>&1); then
    printf '%s\n' "$out" | grep -Eo '[0-9a-fA-F]{64}' | head -1
    return 0
  fi
  # Older CLI: `stellar contract info` prints a report containing the hash.
  out=$(stellar contract info --id "$contract_id" --network "$NETWORK" 2>&1) \
    || fail "could not read contract info for $contract_id on $NETWORK: $out"
  printf '%s\n' "$out" | grep -Eo '[0-9a-fA-F]{64}' | head -1
}

if [ "$SKIP_BUILD" -eq 0 ]; then
  echo "▶ Building contracts (pass --skip-build to verify existing WASM files)…"
  stellar contract build
fi

MISMATCH=0
for contract in $CONTRACTS; do
  echo "▶ Verifying ${contract} on ${NETWORK}…"

  contract_id=$(deployment_id "$contract")
  [ -n "$contract_id" ] || fail "no '${contract}_${NETWORK}' entry in $DEPLOYMENTS; nothing to verify"

  local_hash=$(local_wasm_hash "$contract")
  chain_hash=$(onchain_wasm_hash "$contract_id")
  [ -n "$chain_hash" ] || fail "could not determine on-chain WASM hash for $contract_id"

  # Normalize case before comparing.
  local_hash=$(printf '%s' "$local_hash" | tr 'A-F' 'a-f')
  chain_hash=$(printf '%s' "$chain_hash" | tr 'A-F' 'a-f')

  echo "  Contract ID   : $contract_id"
  echo "  Local WASM    : $local_hash"
  echo "  On-chain WASM : $chain_hash"

  if [ "$local_hash" = "$chain_hash" ]; then
    echo "  ✓ Match"
  else
    echo "  ✗ MISMATCH: the deployed $contract contract is NOT running this build." >&2
    echo "    Rebuild deterministically, review the diff, then redeploy and update $DEPLOYMENTS." >&2
    MISMATCH=$((MISMATCH + 1))
  fi
  echo ""
done

if [ "$MISMATCH" -ne 0 ]; then
  fail "$MISMATCH contract(s) have a WASM hash that differs from the local build"
fi

echo "✓ All checked contracts match their locally built WASM."
