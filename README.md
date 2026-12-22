# Soroban Vesting Platform

A reference implementation, unaudited, token vesting platform deployed on
Testnet, built on the [Stellar](https://stellar.org) network using
[Soroban](https://soroban.stellar.org) smart contracts.

[![CI](https://github.com/unajiogenyi05-hub/soroban-vesting-platform/actions/workflows/ci.yml/badge.svg)](https://github.com/unajiogenyi05-hub/soroban-vesting-platform/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**Deployed on Testnet**

| Contract | ID |
|----------|----|
| Token | [`CBFVQMSOIMRWLZGKY4MMBASEJLKBLGBIYWT76MH47M5B2ODRDT264KKH`](https://stellar.expert/explorer/testnet/contract/CBFVQMSOIMRWLZGKY4MMBASEJLKBLGBIYWT76MH47M5B2ODRDT264KKH) |
| Vesting | [`CDBSJEAWCMVWQQDVPY6I7Y4TAHWXFLGE2MEYG2UIOC2A6SQMJ5V3NMJF`](https://stellar.expert/explorer/testnet/contract/CDBSJEAWCMVWQQDVPY6I7Y4TAHWXFLGE2MEYG2UIOC2A6SQMJ5V3NMJF) |

Testnet only, no real value. See [Deploy to Testnet](#deploy-to-testnet) and
[`deployments.json`](deployments.json).

---

## What this platform does

The Soroban Vesting Platform lets a DAO, startup, or protocol treasury lock
tokens for contributors, investors, or team members and release them on a
customisable linear schedule with an optional cliff period. An N-of-M multisig
contract governs admin operations so no single key can create or revoke
schedules unilaterally.

**Example — DAO team vesting:**

> A DAO mints 4,000,000 governance tokens for five core contributors.
> The treasury (controlled by a 3-of-5 multisig) calls `create_schedule` for
> each contributor with a 1-year cliff and a 4-year total duration. No tokens
> are claimable for the first year. After the cliff, each contributor can call
> `claim` at any time to receive their pro-rata share of vested tokens. If a
> contributor leaves before the end of their schedule the multisig calls
> `revoke`, which returns unvested tokens to the treasury.

---

## Architecture

```
┌───────────────────────────────────────────────────────┐
│                   Browser / CLI                        │
│   (frontend SPA or stellar-cli invoke commands)        │
└────────────────────┬──────────────────────────────────┘
                     │ HTTP
┌────────────────────▼──────────────────────────────────┐
│              Node.js REST API (backend/)               │
│  /vesting  /token  /multisig  /health                  │
│  stellar.js — wraps @stellar/stellar-sdk Soroban RPC   │
└──┬─────────────────┬──────────────────┬───────────────┘
   │ Soroban RPC     │ Soroban RPC      │ Soroban RPC
┌──▼──────────┐  ┌───▼──────────┐  ┌───▼──────────────┐
│   Token     │  │   Vesting    │  │    Multisig      │
│  Contract   │  │  Contract    │  │    Contract      │
│(SEP-0041)   │  │(linear+cliff)│  │   (N-of-M)       │
└─────────────┘  └──────────────┘  └──────────────────┘
        │               │
        └───────────────┘
           transfer_from
     (vesting pulls tokens on create_schedule)
```

### Contract responsibilities

| Contract | Role |
|----------|------|
| **Token** | SEP-0041 fungible token. Admin mints; beneficiaries receive via vesting. |
| **Vesting** | Holds locked tokens. Tracks schedules, computes linearly vested amount, transfers claimable balance to beneficiary on demand. |
| **Multisig** | N-of-M governance. Admin operations on Token + Vesting should be submitted as multisig proposals to prevent unilateral action. |

---

## Repository layout

```
soroban-vesting-platform/
├── contracts/
│   ├── token/         # SEP-0041 token (mint, burn, transfer, approve, pause)
│   ├── vesting/       # Linear vesting with cliff, claim, revoke, pause
│   └── multisig/      # N-of-M governance (submit, confirm, execute)
├── backend/
│   ├── src/
│   │   ├── index.js          # Express app entry point
│   │   ├── routes/           # /vesting /token /multisig /health
│   │   └── services/stellar.js  # Soroban RPC helper
│   └── package.json
├── frontend/
│   ├── index.html
│   ├── js/app.js
│   └── css/styles.css
├── scripts/
│   ├── deploy.sh       # Deploy a single contract
│   ├── fund.sh         # Fund one or more accounts via Friendbot
│   ├── invoke.sh       # Invoke a contract function
│   └── demo-testnet.sh # End-to-end testnet lifecycle demo
├── docs/
│   ├── api.md            # REST endpoint reference
│   ├── architecture.md
│   ├── events.md         # Every contract event: topics, data, emitter
│   ├── faq.md            # Common integration questions answered
│   ├── testnet-demo.md   # Manual walkthrough
│   └── upgrade-path.md   # Migrating to a new contract version
├── .github/workflows/ci.yml
├── .env.example
├── Cargo.toml            # Workspace root
├── Makefile
├── CHANGELOG.md
├── SECURITY.md
└── CONTRIBUTING.md
```

---

## Prerequisites

| Tool | Install |
|------|---------|
| Rust stable + wasm32v1-none | `rustup target add wasm32v1-none` |
| stellar-cli | `curl -fsSL https://github.com/stellar/stellar-cli/raw/main/install.sh \| sh` (or `cargo binstall -y stellar-cli`) |
| Node.js ≥ 18 | [nodejs.org](https://nodejs.org) |
| jq (for demo scripts) | `apt install jq` / `brew install jq` |

---

## Quick start

```bash
# 1. Clone
git clone https://github.com/unajiogenyi05-hub/soroban-vesting-platform
cd soroban-vesting-platform

# 2. Build contracts (outputs to target/wasm32v1-none/release/)
stellar contract build

# 3. Run tests
cargo test --all

# 4. Deploy to testnet — follow "Deploy to Testnet" below,
#    or run the end-to-end demo:
chmod +x scripts/demo-testnet.sh
./scripts/demo-testnet.sh

# 5. Start backend API
cd backend && npm install && npm start
```

> **Note:** `make deploy-testnet` is a convenience wrapper around `scripts/deploy.sh`.
> Constructor arguments must be passed after `--` (e.g. `-- --admin "$ADMIN"`).
> See [Deploy to Testnet](#deploy-to-testnet) for the full commands with all
> required constructor arguments, or run `scripts/demo-testnet.sh` for an
> end-to-end demo.

---

## Deploy to Testnet

Works in a fresh GitHub Codespace. Constructor arguments are passed at deploy
time (there is no separate `initialize` call).

```bash
# Setup (once)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"
rustup target add wasm32v1-none
curl -fsSL https://github.com/stellar/stellar-cli/raw/main/install.sh | sh
stellar --version

# Build
stellar contract build

# Create and fund a Testnet account (secret key stays in your Stellar CLI config — never commit it)
stellar keys generate my-admin --network testnet --fund
export ADMIN=$(stellar keys address my-admin)

# Deploy token
export TOKEN_ID=$(stellar contract deploy \
  --wasm target/wasm32v1-none/release/token.wasm \
  --source my-admin --network testnet \
  -- --admin "$ADMIN" --name '"My Token"' --symbol '"MTK"' --decimals 7 --initial_supply 0)

# Deploy vesting
export VESTING_ID=$(stellar contract deploy \
  --wasm target/wasm32v1-none/release/vesting.wasm \
  --source my-admin --network testnet \
  -- --admin "$ADMIN")
```

Optional multisig (single owner, threshold 1, for testing):

```bash
stellar contract deploy \
  --wasm target/wasm32v1-none/release/multisig.wasm \
  --source my-admin --network testnet \
  -- --owners "[\"$ADMIN\"]" --threshold 1
```

> **Admin migration note:** `transfer_admin` requires both the current admin and the new admin to sign. A contract address cannot co-sign a top-level transaction, so setting a contract as the vesting admin must be done at deploy time via `--admin`. See [docs/integration-guide.md](docs/integration-guide.md) for details.

### Current Testnet deployment

| Contract | ID | Explorer |
|----------|----|----------|
| Token | `CBFVQMSOIMRWLZGKY4MMBASEJLKBLGBIYWT76MH47M5B2ODRDT264KKH` | [Stellar Expert](https://stellar.expert/explorer/testnet/contract/CBFVQMSOIMRWLZGKY4MMBASEJLKBLGBIYWT76MH47M5B2ODRDT264KKH) |
| Vesting | `CDBSJEAWCMVWQQDVPY6I7Y4TAHWXFLGE2MEYG2UIOC2A6SQMJ5V3NMJF` | [Stellar Expert](https://stellar.expert/explorer/testnet/contract/CDBSJEAWCMVWQQDVPY6I7Y4TAHWXFLGE2MEYG2UIOC2A6SQMJ5V3NMJF) |

The same IDs are recorded in [`deployments.json`](deployments.json). These are
Testnet-only contracts with no real value.

---

## Testnet demo

See [docs/testnet-demo.md](docs/testnet-demo.md) for a step-by-step guide
that walks through:

1. Generating and funding accounts via Friendbot
2. Deploying both contracts
3. Minting tokens and creating a vesting schedule
4. Claiming vested tokens as the beneficiary

---

## DAO integration guide

See [docs/integration-guide.md](docs/integration-guide.md) for the
step-by-step DAO and treasury integration design, including:

1. Deploying with a multisig as vesting admin
2. Choosing an N-of-M owner threshold
3. Creating schedules through governance proposals
4. Polling `get_claimable` and maintaining contract TTL
5. Revoking schedules through admin governance
6. Migrating vesting admin authority safely

---

## Events

See [docs/events.md](docs/events.md) for every event the contracts publish,
with topic tuples, data types, the emitting function and a `getEvents` RPC
filter example for indexers.

---

## FAQ

See [docs/faq.md](docs/faq.md) for answers to common integration questions,
including:

- How the cliff + linear schedule works and what the rounding behaviour is
- Why `revoke()` is not blocked by pause
- Why `execute()` in the multisig is permissionless
- How to use the multisig as the vesting admin
- What `extend_ttl()` does and when to call it
- How to restore an archived contract entry
- Whether this is safe to use on mainnet

---

## Vesting schedule lifecycle

```
create_schedule(params)
       │
       ▼
   [cliff period]
   nothing claimable
       │
       ▼  cliff expires
   [linear vesting]
   get_claimable() > 0   ──── claim() ──►  tokens transferred
       │
       ▼  total_duration reached
   [completed]
       │
       └── (or) revoke() called by admin
               │
               ▼
           unvested tokens returned to recipient
```

---

## Vesting Math

### Formula

The contract computes how many tokens have vested at any point in time with:

```
vested(now) =
  0                               if now < start_time + cliff_duration
  total_amount                    if elapsed >= total_duration
  elapsed * total_amount / total_duration   otherwise
```

where `elapsed = now - start_time`. The division is **integer (floor) division**,
so the result is always rounded down to the nearest whole token unit (stroop).

### Worked example

Schedule: `total_amount = 10`, `total_duration = 3 s`, no cliff.

| elapsed (s) | Exact pro-rata | `vested_amount` (integer) | Dust held |
|-------------|---------------|--------------------------|-----------|
| 0 | 0.00 | 0 | 0 |
| 1 | 3.33 | 3 | 0.33 |
| 2 | 6.66 | 6 | 0.66 |
| 3 | 10.00 | 10 *(returns `total_amount`)* | 0 |

Claims at t=1 and t=2 each return 3 tokens. The final claim at t=3 returns
4 tokens — the extra token is the accumulated rounding dust from the two
earlier claims. No tokens are permanently stuck: `claim()` marks the schedule
`Completed` when `claimed_amount >= total_amount`, draining any remainder.

### Behavioral implication

- **Dust accumulates in the contract** until `elapsed >= total_duration`, at
  which point `vested_amount` returns `total_amount` exactly.
- **The last `claim()` call is always larger than or equal to previous calls**
  when rounding dust has accumulated, because it receives whatever tokens
  remain rather than another floor-divided slice.
- Poll `get_claimable()` before calling `claim()` to know the exact amount
  transferable at the current ledger timestamp — do not rely on a fixed
  per-second growth rate.

See [contracts/vesting/README.md](contracts/vesting/README.md#rounding-behavior)
for a fuller worked example with a 99-token / 100-second schedule.

---

## Contract API reference

### Token

| Function | Auth | Description |
|----------|------|-------------|
| `__constructor(admin, name, symbol, decimals, initial_supply)` | — | Called once at deploy time; sets metadata and mints initial supply |
| `mint(to, amount)` | admin | Mint new tokens |
| `burn(from, amount)` | from | Burn own tokens — no allowance is required or consumed (unlike `transfer_from`) |
| `transfer(from, to, amount)` | from | Transfer |
| `transfer_from(spender, from, to, amount)` | spender | Transfer via allowance |
| `approve(owner, spender, amount)` | owner | Set allowance |
| `pause()` / `unpause()` | admin | Emergency freeze |
| `transfer_admin(new_admin)` | admin + new_admin | Transfer admin role |
| `extend_ttl()` | anyone | Permissionless instance keep-alive |
| `name()` / `symbol()` / `decimals()` | — | Read-only metadata (no write footprint) |
| `total_supply()` / `balance(account)` / `allowance(owner, spender)` | — | Read-only queries (no write footprint) |
| `is_paused()` / `admin()` | — | Read-only state queries (no write footprint) |

### Vesting

| Function | Auth | Description |
|----------|------|-------------|
| `__constructor(admin)` | — | Called once at deploy time; sets admin |
| `create_schedule(params)` | admin | Lock tokens, create a vesting schedule |
| `batch_create_schedule(params)` | admin | Create multiple schedules atomically in one transaction; any validation failure rolls back all; panics with `BatchEmpty` if the list is empty; pause-gated |
| `claim(schedule_id)` | beneficiary | Claim all vested-but-unclaimed tokens for a schedule |
| `revoke(schedule_id, recipient)` | admin | Return unvested tokens to recipient; pays any vested-but-unclaimed amount to beneficiary first; not pause-gated |
| `pause()` / `unpause()` | admin | Emergency freeze / unfreeze |
| `transfer_admin(new_admin)` | admin + new_admin | Transfer admin role; both current and new admin must authorise; not pause-gated |
| `transfer_beneficiary(schedule_id, new_beneficiary)` | beneficiary | Reassign an Active schedule to a new address; preserves `claimed_amount`; pause-gated |
| `extend_ttl()` | anyone | Permissionless instance keep-alive |
| `get_schedule(id)` | — | Read-only: full schedule struct |
| `get_claimable(id)` | — | Read-only: claimable amount at the current ledger time |
| `get_claimable_at(schedule_id, timestamp)` | — | Read-only: projected claimable at an arbitrary timestamp; useful for dashboards showing future vesting; no TTL bump |
| `get_beneficiary_schedules(beneficiary)` | — | Read-only: schedule IDs for an address |
| `get_claimed_by_beneficiary(beneficiary)` | — | Read-only: total claimed across all schedules for a beneficiary; returns 0 for addresses with no schedules; no TTL bump |
| `get_unvested_amount(schedule_id)` | — | Read-only: `total_amount − vested_amount(now)`, clamped to 0; returns 0 once fully vested; no TTL bump |
| `time_until_fully_vested(id)` | — | Read-only: seconds remaining until schedule fully vests; 0 if already complete; no TTL bump |
| `schedule_exists(schedule_id)` | — | Read-only: true if the schedule ID exists, false otherwise; safe to probe without catching a panic; no TTL bump |
| `schedule_count()` / `get_admin()` / `is_paused()` | — | Read-only state queries |

### Multisig

| Function | Auth | Description |
|----------|------|-------------|
| `__constructor(owners, threshold)` | — | Called once at deploy time; sets owner list and threshold |
| `submit(proposer, action, description)` | proposer (owner) | Create proposal with a `ProposalAction` |
| `confirm(owner, proposal_id)` | owner | Add confirmation |
| `revoke_confirmation(owner, proposal_id)` | owner | Remove confirmation |
| `execute(proposal_id)` | anyone | Execute if threshold met (permissionless) |
| `cancel(caller, proposal_id)` | proposer | Cancel proposal |
| `extend_ttl()` | anyone | Permissionless instance keep-alive |
| `get_proposal(id)` / `get_owners()` / `get_threshold()` | — | Read-only queries |
| `proposal_count()` / `has_confirmed(id, owner)` / `get_confirmations(id)` / `is_owner(address)` | — | Read-only queries |

`ProposalAction` variants:

| Variant | Effect |
|---------|--------|
| `Call(CallData)` | Dispatch `target.function(args)` via cross-contract call |
| `AddOwner(address)` | Add a new owner (handled internally, no external call) |
| `RemoveOwner(address)` | Remove an owner; clears their confirmations on pending proposals |
| `UpdateThreshold(u32)` | Change the required confirmation count |

There are no public `add_owner`, `remove_owner`, or `update_threshold` entry points.
Every change to the owner set or threshold must go through a fully-confirmed proposal.

---

## Multisig as vesting admin

The contracts support a flow where the multisig contract acts as the vesting
admin. An owner submits a proposal with a `ProposalAction::Call` targeting the
vesting contract (e.g. `create_schedule`, `pause`, `revoke`), other owners
confirm it to the threshold, and anyone calls `execute()`. The multisig contract
address is set as the vesting admin, so `admin.require_auth()` inside vesting is
satisfied when the call originates from the multisig.

Owner-set changes (add/remove owner, update threshold) also go through proposals
(`ProposalAction::AddOwner`, `RemoveOwner`, `UpdateThreshold`) — there are no
public entry points for these operations. This means no single key can alter the
owner set unilaterally.

`execute()` is permissionless: once the threshold is met, any caller can trigger
it. The owners expressed consent through their on-chain confirmations; the final
trigger needs no additional gate.

Unit tests in `contracts/vesting/src/lib.rs` cover:
- `test_multisig_admin_flow` — submit → confirm-to-threshold → execute pause()
- `test_multisig_below_threshold_panics` — execution below threshold panics
- `test_multisig_create_schedule` — end-to-end: multisig calls create_schedule
  with a real token, asserts token balances and beneficiary can claim

---

## Pause semantics

Each contract has a boolean pause flag set by the admin via `pause()` /
`unpause()`.  The flag is intentionally not a blanket lock — some functions
must remain available even during an emergency freeze.

### Vesting contract

| Function | Pause-gated? | Rationale |
|----------|:------------:|-----------|
| `create_schedule` | ✓ yes | No new funds should be locked while paused |
| `batch_create_schedule` | ✓ yes | Same rationale as `create_schedule`; no new funds locked while paused |
| `claim` | ✓ yes | Outbound transfers halted during an incident |
| `transfer_beneficiary` | ✓ yes | Beneficiary reassignment halted during a freeze to prevent ownership race conditions |
| `revoke` | **✗ no** | The admin must be able to recover unvested funds and pay out already-vested tokens even while the contract is paused, so that a paused contract is never a permanent fund lock |
| `transfer_admin` | **✗ no** | Admin hand-off must always be possible; blocking it could leave the contract stuck with no way to unpause |

### Token contract

| Function | Pause-gated? | Rationale |
|----------|:------------:|-----------|
| `mint` | ✓ yes | No new supply should be created during an incident |
| `burn` | ✓ yes | Consistent with mint pause |
| `transfer` / `transfer_from` | ✓ yes | All outbound token movement halted |
| `approve` | ✓ yes | No new spending allowances while paused |
| `transfer_admin` | **✗ no** | Same reason as vesting — admin transfer must always work |

The multisig contract has no pause mechanism; it acts as the vesting admin and
can call `pause()` / `unpause()` on the vesting contract through normal proposal
flow.

---

## Storage TTL constants

All three contracts share the same TTL strategy.  Instance storage (which holds
admin, owners, pause flag, and counters) is extended on every public call.
Persistent entries (schedules, balances, proposals) are extended on every write.

| Constant | Value | Approx. |
|----------|-------|---------|
| `INSTANCE_BUMP_LEDGERS` / `PERSISTENT_BUMP_LEDGERS` | 3 110 400 | ~180 days |
| `INSTANCE_BUMP_THRESHOLD` / `PERSISTENT_BUMP_THRESHOLD` | 518 400 | ~30 days |

See [docs/ttl.md](docs/ttl.md) for full details on what expires, the restore
procedure, and how to tune the constants for a production deployment.

For automated keep-alive (shell script, Node.js, cron, and GitHub Actions
workflow) see [docs/offchain-keepalive.md](docs/offchain-keepalive.md).

---

## Releases

Push a semantic-version tag to build every contract and publish a GitHub
Release:

```bash
git tag v0.2.0
git push origin v0.2.0
```

The release workflow runs the formatting, clippy, and test gates, builds with
`stellar contract build`, verifies that exactly three WASM artifacts exist, and
attaches `token.wasm`, `vesting.wasm`, `multisig.wasm`, and `sha256sums.txt` to
the release. Downloaders can verify a build with:

```bash
sha256sum -c sha256sums.txt
```

## Development

```bash
# Format
cargo fmt --all

# Lint
cargo clippy --all --target wasm32v1-none -- -D warnings

# Test contracts
cargo test --all

# Build WASM
stellar contract build
```

## TypeScript type definitions

The `types/` directory contains `.d.ts` files for TypeScript consumers of the
backend API. Import them directly — no build step is required.

| File | Covers |
|------|--------|
| [`types/vesting.d.ts`](types/vesting.d.ts) | `VestingSchedule`, `ScheduleStatus`, `CreateScheduleParams`, `ClaimableAmount`, `BeneficiarySchedules` |
| [`types/token.d.ts`](types/token.d.ts) | `TokenInfo`, `TokenBalance`, `TokenAllowance`, `MintParams`, `TransferParams`, `ApproveParams` |
| [`types/multisig.d.ts`](types/multisig.d.ts) | `Proposal`, `ProposalStatus`, `ProposalAction`, `CallData`, `SubmitProposalParams`, `ConfirmParams` |

All three files export a shared `ApiResponse<T>` generic matching the
`{ success, data, error? }` envelope every backend route returns.

```ts
import type { ApiResponse, VestingSchedule } from './types/vesting';

const res: ApiResponse<VestingSchedule> = await fetch('/api/vesting/schedule/1')
  .then(r => r.json());

if (res.success) {
  console.log(res.data.beneficiary, res.data.totalAmount);
}
```

---

## Backend API

### Postman Collection

A ready-to-import Postman collection covering all 28 endpoints is at
[`docs/postman-collection.json`](docs/postman-collection.json)
(Postman Collection v2.1 format).

**Import steps:**

1. Open Postman and click **Import** (top-left).
2. Select **File** and choose `docs/postman-collection.json`.
3. The collection appears as **Soroban Vesting Platform API** with four
   folders: Health, Vesting, Token, and Multisig.
4. The collection variable `baseUrl` defaults to `http://localhost:3001`.
   To point at a different host, open the collection, go to **Variables**,
   and update `baseUrl`.

Each request includes an example request body and an example response so
you can explore the API shape before the backend is running.

### Live data note

The complete endpoint request/response shapes, status codes, and curl examples
are documented in [docs/api.md](docs/api.md).

The backend routes are pre-wired. For live on-chain data, set these in `.env`
after deploying the contracts (Testnet IDs are listed in
[Deploy to Testnet](#deploy-to-testnet) above):

```
VESTING_CONTRACT_ID=<deployed vesting contract ID>
TOKEN_CONTRACT_ID=<deployed token contract ID>
MULTISIG_CONTRACT_ID=<deployed multisig contract ID>
SOURCE_SECRET_KEY=<Stellar secret key for transaction signing>
STELLAR_RPC_URL=<optional custom Soroban RPC endpoint>
```

`STELLAR_RPC_URL` is optional: the backend falls back to
`https://soroban-testnet.stellar.org` when it is unset (see
`.env.example`).

Without these values the API returns documented stub responses so the frontend
can be developed independently of a live deployment.

### Backend configuration reference

Every variable defined in [`.env.example`](.env.example) is listed below along with its type, runtime default, and effect across `backend/src/index.js`, `backend/src/logger.js`, `backend/src/routes/*`, and `backend/src/services/stellar.js`.

| Variable | Type | Default | Effect |
|---|---|---|---|
| `STELLAR_NETWORK` | string (`testnet` \| `mainnet` \| `futurenet`) | `"testnet"` | Selects the Soroban network passphrase in `backend/src/services/stellar.js` (`Networks.PUBLIC` when `"mainnet"`, otherwise `Networks.TESTNET`) and sets the `network` field returned by `GET /api/health`. |
| `STELLAR_RPC_URL` | string (URL) | `"https://soroban-testnet.stellar.org"` | Configures the Soroban JSON-RPC endpoint used by `backend/src/services/stellar.js` (`getServer()`); automatically permits unencrypted HTTP when set to an `http://` URL. |
| `STELLAR_NETWORK_PASSPHRASE` | string | `"Test SDF Network ; September 2015"` | Declared in `.env.example` for CLI/deployment tooling context; note that `backend/src/services/stellar.js` derives `NETWORK_PASSPHRASE` at runtime from `STELLAR_NETWORK`. |
| `ADMIN_SECRET_KEY` | string (Stellar `S…` key) | `""` (`your_secret_key_here` in `.env.example`) | Admin signing key used by deployment scripts (`make deploy-testnet`); not read by the Express API server. |
| `ADMIN_PUBLIC_KEY` | string (Stellar `G…` address) | `""` (`your_public_key_here` in `.env.example`) | Admin public key used by deployment scripts (`make deploy-testnet`); not read by the Express API server. |
| `TOKEN_CONTRACT_ID` | string (Soroban `C…` ID) | `""` | Enables live Soroban token contract queries in `backend/src/routes/token.js` and sets `contracts.token` in `GET /api/health/ready`; falls back to documented stub responses when unset. |
| `VESTING_CONTRACT_ID` | string (Soroban `C…` ID) | `""` | Enables live Soroban vesting contract queries in `backend/src/routes/vesting.js` and sets `contracts.vesting` in `GET /api/health/ready`; falls back to documented stub responses when unset. |
| `MULTISIG_CONTRACT_ID` | string (Soroban `C…` ID) | `""` | Enables live Soroban multisig contract queries in `backend/src/routes/multisig.js` and sets `contracts.multisig` in `GET /api/health/ready`; falls back to documented stub responses when unset. |
| `SOURCE_SECRET_KEY` | string (Stellar `S…` key) | `""` | Signing/simulation source key read by `backend/src/routes/token.js` and `backend/src/routes/vesting.js` when simulating live contract reads; routes return stub data when omitted. |
| `PORT` | number \| string | `3001` | HTTP port bound by the Express server in `backend/src/index.js`. |
| `CORS_ORIGIN` | string | `"*"` in runtime (`http://localhost:3000` in `.env.example`) | Configures the allowed `origin` passed to `cors()` in `backend/src/index.js` for browser requests. |
| `LOG_LEVEL` | string (`error` \| `warn` \| `info` \| `debug`) | `"info"` | Sets the minimum severity threshold on the Winston console logger in `backend/src/logger.js`. |

Full endpoint reference — request bodies, query params, response shapes, and
error codes for every route — is in [docs/api.md](docs/api.md).

---

## Status and limitations

| Item | Status |
|------|--------|
| Smart contracts | Unaudited. Do not deploy with real value without a professional audit. |
| Backend API | Returns documented stubs for all mutating operations until contract IDs and a signing setup are configured. Does not hold private keys. |
| Frontend | Calls the backend API. No wallet (Freighter) integration. |
| proptest | Not used. Property-based tests are manual parameterised tables. |
| Testnet deployment | Token and vesting contracts are deployed on Testnet (see [Deploy to Testnet](#deploy-to-testnet)). Multisig is not deployed. Run the steps above or `scripts/demo-testnet.sh` to deploy your own. |
| Multisig execute | `execute()` dispatches the proposal action. `ProposalAction::Call` makes a real cross-contract call via `env.invoke_contract`. Owner management actions (`AddOwner`, `RemoveOwner`, `UpdateThreshold`) are handled internally — no public entry points exist for them. |
| Mainnet | Not recommended. No audit, no mainnet deployment. See [docs/mainnet-checklist.md](docs/mainnet-checklist.md) for the full list of conditions required before a mainnet deployment is appropriate. |

---

## Security

See [SECURITY.md](SECURITY.md) for the vulnerability disclosure policy and
security architecture notes.

For a detailed per-function authorization model, trust hierarchy, CEI
compliance summary, and attack surface analysis see
[docs/security-model.md](docs/security-model.md).

For the contract upgrade and state migration guide see
[docs/upgrade-path.md](docs/upgrade-path.md).

---

## Glossary

- **Cliff period** — An initial waiting window (`cliff_duration` after
  `start_time`) during which zero tokens unlock or can be claimed. Once the
  cliff expires, the proportion accrued since `start_time` unlocks immediately
  and the remainder vests linearly over `total_duration`.
- **Linear vesting** — A continuous release schedule where tokens unlock in
  proportion to elapsed time (`elapsed * total_amount / total_duration`, using
  integer floor division) from `start_time` until `start_time + total_duration`.
  Any fractional rounding remainder ("dust") stays locked until
  `total_duration` elapses, when 100% of `total_amount` unlocks.
- **Vesting schedule** — An on-chain record locking `total_amount` of a
  SEP-0041 token for a beneficiary under fixed `start_time`, `cliff_duration`,
  and `total_duration` parameters. Each schedule tracks a `ScheduleStatus`:
  `Active` (in progress), `Completed` (fully claimed), `Revoked` (terminated
  early by the admin after `start_time`, paying vested-unclaimed tokens to the
  beneficiary and returning unvested tokens), or `Cancelled` (aborted by the
  admin before `start_time` with a full refund).
- **Multisig threshold (N-of-M)** — The minimum number of owner confirmations
  (`N`, `threshold`) out of the total registered multisig owners (`M`,
  `owners`) required before a governance proposal can be executed via
  `execute()`. Configuring an N-of-M multisig as the vesting or token admin
  prevents any single key from creating schedules, minting tokens, or revoking
  grants unilaterally.
- **Unvested / vested / claimable** — At any ledger timestamp, **vested** is
  the cumulative token amount unlocked so far (including amounts already
  withdrawn), **claimable** is the unlocked balance not yet withdrawn
  (`vested - claimed_amount`) that the beneficiary can collect via `claim()`,
  and **unvested** is the still-locked remainder (`total_amount - vested`)
  returned to the admin-specified recipient on `revoke()`.
- **TTL (time-to-live)** — In Soroban, the number of ledgers (~5 seconds each)
  a contract instance or persistent storage entry remains live before being
  archived into cold state. These contracts bump TTL to ~180 days (`3,110,400`
  ledgers) whenever remaining life drops below ~30 days (`518,400` ledgers) and
  expose a permissionless `extend_ttl()` keep-alive entry point (see
  [docs/ttl.md](docs/ttl.md)).
- **CEI pattern (Checks-Effects-Interactions)** — A smart-contract safety
  ordering that validates preconditions and authorization first (*checks*),
  persists updated storage state second (*effects*), and performs external
  token transfers last (*interactions*). Applying CEI in `claim()`, `revoke()`,
  and `cancel_schedule()` prevents inconsistent state across cross-contract
  calls (see [docs/security-model.md](docs/security-model.md)).

---

## License

MIT
