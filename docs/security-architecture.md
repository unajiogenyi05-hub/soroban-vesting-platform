# Security Architecture

> **Status:** This document describes the _current_ unaudited implementation.
> No formal verification has been performed. Do not deploy with real value
> without a professional security audit.

This document details the per-function authorization model, trust boundaries
between contracts, and the threat model for the Soroban Vesting Platform.
For the vulnerability disclosure policy see [SECURITY.md](../SECURITY.md).
For the high-level component diagram see [docs/architecture.md](architecture.md).

---

## 1. Trust boundaries

The platform defines four caller roles:

| Role | Description |
|------|-------------|
| **admin** | The `Address` stored in vesting instance storage under `ADMIN`. Set at deploy time. Can create/revoke schedules and pause/unpause. |
| **multisig-as-admin** | The multisig contract address when it has been set as the vesting admin. All `admin` checks are satisfied by the multisig contract address itself; individual owners confirm proposals off-chain. |
| **beneficiary** | The `Address` recorded in a `VestingSchedule`. May only call `claim()` on their own schedule. |
| **owner (multisig)** | Addresses in the multisig `OWNERS` list. May submit, confirm, revoke confirmations, and cancel proposals. |
| **anyone** | No role check. `execute()` on multisig and `extend_ttl()` on all contracts are permissionless. |

Contracts never call each other except at explicit cross-contract boundaries:
`create_schedule` / `claim` / `revoke` → token contract (`transfer`),
and multisig `execute(ProposalAction::Call)` → any target contract.

---

## 2. Per-function authorization table

### Vesting contract

| Function | Auth required | Mechanism | Pause-gated |
|----------|--------------|-----------|-------------|
| `__constructor` | none | constructor | — |
| `create_schedule` | admin | `require_admin()` → `admin.require_auth()` | ✓ yes |
| `batch_create_schedule` | admin | `require_admin()` | ✓ yes |
| `claim` | beneficiary | `schedule.beneficiary.require_auth()` | ✓ yes |
| `revoke` | admin | `require_admin()` | ✗ no |
| `pause` | admin | `require_admin()` | — |
| `unpause` | admin | `require_admin()` | — |
| `transfer_admin` | admin + new_admin | `require_admin()` + `new_admin.require_auth()` | ✗ no |
| `extend_ttl` | none | permissionless | — |
| `get_schedule` | none | read-only | — |
| `get_claimable` | none | read-only | — |
| `get_beneficiary_schedules` | none | read-only | — |
| `get_admin` | none | read-only | — |
| `is_paused` | none | read-only | — |
| `schedule_count` | none | read-only | — |

`require_admin()` loads `ADMIN` from instance storage and calls
`admin.require_auth()`. The host verifies the transaction signature or the
calling contract address.

`revoke` and `transfer_admin` are intentionally not pause-gated: the admin
must be able to recover unvested funds and transfer control even during an
emergency freeze.

### Token contract

| Function | Auth required | Mechanism | Pause-gated |
|----------|--------------|-----------|-------------|
| `__constructor` | none | constructor | — |
| `mint` | admin | `require_admin()` | ✓ yes |
| `burn` | from | `from.require_auth()` | ✓ yes |
| `transfer` | from | `from.require_auth()` | ✓ yes |
| `transfer_from` | spender | `spender.require_auth()` | ✓ yes |
| `approve` | owner | `owner.require_auth()` | ✓ yes |
| `pause` / `unpause` | admin | `require_admin()` | — |
| `transfer_admin` | admin + new_admin | both `require_auth()` | ✗ no |
| `extend_ttl` | none | permissionless | — |
| All getters | none | read-only | — |

### Multisig contract

| Function | Auth required | Mechanism | Notes |
|----------|--------------|-----------|-------|
| `__constructor` | none | constructor | — |
| `submit` | proposer | `proposer.require_auth()` + `require_owner()` | proposer must be owner |
| `confirm` | owner | `owner.require_auth()` + `require_owner()` | — |
| `revoke_confirmation` | owner | `owner.require_auth()` + `require_owner()` | — |
| `execute` | none | permissionless | threshold check only |
| `cancel` | proposer | `caller.require_auth()` + proposer check | — |
| `extend_ttl` | none | permissionless | — |
| All getters | none | read-only | — |

`require_owner()` iterates the `OWNERS` Vec in instance storage. If `address`
is not found, it panics with `"not an owner"`.

`execute()` is permissionless once `confirmation_count >= threshold`. The
owners expressed consent through their on-chain confirmations.

Owner-set changes (`AddOwner`, `RemoveOwner`, `UpdateThreshold`) are handled
directly inside `execute()` with no public entry points — every change
requires M-of-N agreement.

---

## 3. Re-entrancy protection (CEI pattern)

All three contracts follow the checks-effects-interactions (CEI) pattern for
functions that make external token calls.

### Vesting: `claim()`

1. **Checks** — load schedule, `require_auth`, assert `Active`, compute claimable.
2. **Effects** — update `claimed_amount`, set `Completed` if fully vested, write to storage.
3. **Interactions** — call `token.transfer(contract → beneficiary)`.

### Vesting: `revoke()`

1. **Checks** — load schedule, `require_admin`, assert `Active`, compute vested/unvested.
2. **Effects** — update `claimed_amount`, set `Revoked`, persist schedule.
3. **Interactions** — `token.transfer(contract → beneficiary)` (vested-but-unclaimed), then `token.transfer(contract → recipient)` (unvested).

### Multisig: `execute()`

1. **Checks** — load proposal, assert `Pending`, assert `confirmation_count >= threshold`.
2. **Effects** — set `Executed`, persist proposal.
3. **Interactions** — dispatch `ProposalAction` (cross-contract call or internal owner management).

A re-entrant call on the same proposal in step 3 would see `Executed` and
panic at step 1 (`"proposal not pending"`).

Soroban also disallows a contract from calling itself via `env.invoke_contract`
at the host level, so a `ProposalAction::Call` targeting the multisig contract
itself will trap before re-entering.

---

## 4. Integer overflow guards

| Location | Guard | Protects against |
|----------|-------|-----------------|
| `create_schedule`: `start_time + cliff_duration` | `checked_add` | u64 overflow that would lock funds permanently |
| `create_schedule`: `start_time + total_duration` | `checked_add` | Same; `vested_amount()` would trap on every claim |
| `vested_amount()`: `elapsed * total_amount` | `saturating_mul` (i128) | Overflow on large amounts × elapsed time |
| `token._mint`: per-account balance | `checked_add` | Balance overflow (would silently wrap without check) |
| `token._mint`: total supply | `checked_add` | Supply overflow |

Division by zero in `vested_amount()` is impossible because `total_duration > 0`
is enforced by `create_schedule`.

---

## 5. Known limitations

| Limitation | Detail |
|-----------|--------|
| No formal verification | The contracts have not been verified with Coq, K, or any formal method. |
| Unaudited | No external security audit has been performed. Do not deploy with real value. |
| No upgrade mechanism | Vesting and token contracts have no proxy or migration path. A bug fix requires redeployment and manual fund migration. |
| Floor-division rounding | `vested_amount()` uses integer division: `elapsed * total_amount / total_duration`. Rounding errors accumulate for small `total_amount` values. The final `claim()` after `total_duration` elapses returns `total_amount` exactly (elapsed ≥ total_duration branch), so no funds are permanently lost. |
| Unbounded beneficiary schedule list | `DataKey::BeneficiarySchedules(addr)` is a `Vec<u64>` that grows with every `create_schedule` call and is never pruned. High-volume beneficiaries can accumulate large Vecs, increasing storage fees. See `get_beneficiary_schedules()` in the vesting README. |
| No mainnet deployment | Testnet only. The token and vesting contracts are deployed on Stellar Testnet (see [deployments.json](../deployments.json)); the multisig is not deployed. |
| Multisig self-call disallowed | A `ProposalAction::Call` targeting the multisig contract itself will trap at the Soroban host level. Internal governance actions use dedicated `ProposalAction` variants instead. |
