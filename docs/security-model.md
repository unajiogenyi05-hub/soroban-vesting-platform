# Security Model

This document is the single canonical security reference for the Soroban
Vesting Platform. It covers the per-function authorization model, trust
hierarchy, pause semantics, checks-effects-interactions (CEI) compliance,
integer overflow guards, known limitations, and attack surface summary.

For the vulnerability disclosure policy see [SECURITY.md](../SECURITY.md).
For the high-level component diagram see [docs/architecture.md](architecture.md).

> **Unaudited.** This codebase has not been formally audited. Do not deploy
> with real value on mainnet without a professional security audit.

---

## 1. Trust Hierarchy

There are four distinct principals in this system, ordered from most to least
privileged:

| Principal | Description |
|-----------|-------------|
| **Admin** | A Stellar address (or the multisig contract address) that can create schedules, revoke, pause/unpause, and transfer its own role. Set once at deploy time via constructor — there is no separate `initialize` call, eliminating initialization front-running. |
| **Multisig owners** | A set of N addresses whose collective threshold-of-M confirmations are required before any multisig `ProposalAction` executes. When the multisig contract is the vesting admin, no single key can perform admin operations unilaterally. |
| **Beneficiary** | The recipient of a vesting schedule. Can only call `claim` or `transfer_beneficiary` on their own schedule. Has no admin rights. |
| **Anyone** | Permissionless callers. Can call read-only view functions and the `extend_ttl` keep-alive entry points. Can also trigger `execute()` on the multisig once the threshold is already met (the consent is expressed by owner confirmations, not by the executor). |

The backend API layer is trust-neutral: it constructs unsigned XDR for
client-side signing and **never holds private keys**. It cannot move tokens
unilaterally.

Contracts never call each other except at explicit cross-contract boundaries:
`create_schedule` / `claim` / `revoke` → token contract (`transfer`),
and multisig `execute(ProposalAction::Call)` → any target contract.

---

## 2. Per-Function Authorization Table

### 2.1 Vesting Contract (`contracts/vesting/src/lib.rs`)

| Function | Required Authorization | Pause-gated | Notes |
|----------|------------------------|:-----------:|-------|
| `__constructor(admin)` | — (deploy-time only) | — | Runs atomically with deployment; no separate init step |
| `create_schedule(params)` | `admin.require_auth()` | ✓ yes | Pulls tokens from `params.from` via `token::transfer` |
| `batch_create_schedule(params)` | `admin.require_auth()` | ✓ yes | Atomic all-or-nothing; any validation failure rolls back all schedules |
| `claim(schedule_id)` | `schedule.beneficiary.require_auth()` | ✓ yes | Only the beneficiary of that specific schedule may claim |
| `revoke(schedule_id, recipient)` | `admin.require_auth()` | ✗ no | Admin must recover funds even during a freeze; vested-but-unclaimed tokens auto-paid to beneficiary |
| `batch_revoke(schedule_ids, recipient)` | `admin.require_auth()` | ✗ no | Single admin auth covers whole batch; skips missing or non-Active schedules silently |
| `cancel_schedule(schedule_id, recipient)` | `admin.require_auth()` | ✗ no | Only pre-start schedules (`now < start_time`); refunds full `total_amount` to recipient |
| `pause()` | `admin.require_auth()` | — | Sets paused flag; blocks `create_schedule`, `batch_create_schedule`, and `claim` |
| `unpause()` | `admin.require_auth()` | — | Clears paused flag; restores schedule creation and claims |
| `transfer_admin(new_admin)` | `admin.require_auth()` + `new_admin.require_auth()` | ✗ no | Both parties must sign; prevents handing the role to an unwilling recipient |
| `transfer_beneficiary(schedule_id, new_beneficiary)` | `schedule.beneficiary.require_auth()` | ✓ yes | Beneficiary-initiated reassignment; preserves all vesting params and `claimed_amount`; updates both index entries atomically |
| `update_beneficiary(schedule_id, new_beneficiary)` | `admin.require_auth()` | ✗ no | Admin-initiated correction; only allowed before the cliff end (`now < start_time + cliff_duration`) |
| `extend_ttl()` | none (permissionless) | — | Keep-alive only; no state change |
| `get_schedule(id)` | none | — | Read-only |
| `get_claimable(id)` | none | — | Read-only |
| `get_claimable_at(id, timestamp)` | none | — | Read-only; projects claimable at an arbitrary timestamp |
| `get_vesting_progress(id)` | none | — | Read-only; returns vested, claimed, claimable, unvested, status in one call |
| `get_unvested_amount(id)` | none | — | Read-only |
| `get_beneficiary_schedules(beneficiary)` | none | — | Read-only |
| `get_claimed_by_beneficiary(beneficiary)` | none | — | Read-only; O(n) over beneficiary's schedule list |
| `total_claimable_for_beneficiary(beneficiary)` | none | — | Read-only; sums claimable across all Active schedules |
| `get_schedules_paginated(offset, limit)` | none | — | Read-only; O(n) scan; silently skips archived entries |
| `get_active_schedule_count()` | none | — | Read-only; O(n) over all schedules ever created |
| `time_until_fully_vested(id)` | none | — | Read-only; returns seconds remaining until full vest, or 0 |
| `is_fully_vested(id)` | none | — | Read-only |
| `is_claimable(id)` | none | — | Read-only |
| `schedule_exists(id)` | none | — | Read-only; never panics |
| `schedule_count()` | none | — | Read-only; total ever created (includes Revoked/Completed) |
| `get_admin()` | none | — | Read-only |
| `is_admin(address)` | none | — | Read-only |
| `is_paused()` | none | — | Read-only |

`require_admin()` loads `ADMIN` from instance storage and calls
`admin.require_auth()`. The host verifies the transaction signature or the
calling contract address.

`revoke`, `batch_revoke`, `cancel_schedule`, and `transfer_admin` are
intentionally not pause-gated: the admin must be able to recover unvested funds
and transfer control even during an emergency freeze. `update_beneficiary` is
similarly not pause-gated because the correction window closes at cliff end;
blocking it during a pause could make it impossible to fix a lost beneficiary
address in time.

### 2.2 Token Contract (`contracts/token/src/lib.rs`)

| Function | Required Authorization | Pause-gated | Notes |
|----------|------------------------|:-----------:|-------|
| `__constructor(admin, name, symbol, decimals, initial_supply)` | — | — | Mints `initial_supply` to admin at deploy time |
| `mint(to, amount)` | `admin.require_auth()` | ✓ yes | Creates new supply |
| `burn(from, amount)` | `from.require_auth()` | ✓ yes | Destroys caller's own tokens — no allowance check (unlike `transfer_from`) |
| `transfer(from, to, amount)` | `from.require_auth()` | ✓ yes | |
| `transfer_from(spender, from, to, amount)` | `spender.require_auth()` | ✓ yes | Requires prior `approve` from `from` |
| `approve(owner, spender, amount)` | `owner.require_auth()` | ✓ yes | Sets spending allowance; `amount = 0` revokes |
| `pause()` | `admin.require_auth()` | — | |
| `unpause()` | `admin.require_auth()` | — | |
| `transfer_admin(new_admin)` | `admin.require_auth()` + `new_admin.require_auth()` | ✗ no | Same dual-auth pattern as vesting |
| `extend_ttl()` | none (permissionless) | — | Keep-alive only |
| `name()` / `symbol()` / `decimals()` | none | — | Read-only; no write footprint |
| `total_supply()` / `balance(account)` / `allowance(owner, spender)` | none | — | Read-only |
| `is_paused()` / `admin()` | none | — | Read-only |

### 2.3 Multisig Contract (`contracts/multisig/src/lib.rs`)

| Function | Required Authorization | Notes |
|----------|------------------------|-------|
| `__constructor(owners, threshold)` | — | Sets owner list and threshold atomically at deploy time |
| `submit(proposer, action, description)` | `proposer.require_auth()` + must be an owner | Creates a pending proposal; returns its one-based ID |
| `confirm(owner, proposal_id)` | `owner.require_auth()` + must be an owner | Increments `confirmation_count`; each owner may confirm once |
| `revoke_confirmation(owner, proposal_id)` | `owner.require_auth()` + must be an owner | Decrements `confirmation_count`; owner may re-confirm later |
| `execute(proposal_id)` | none (permissionless once threshold met) | Dispatches `ProposalAction`; consent expressed via confirmations |
| `cancel(caller, proposal_id)` | `caller.require_auth()` + must be owner + must be original proposer | Sets status to Cancelled |
| `extend_ttl()` | none (permissionless) | Keep-alive only; no state change |
| `get_proposal(id)` | none | Read-only |
| `get_owners()` | none | Read-only |
| `get_threshold()` | none | Read-only |
| `proposal_count()` | none | Read-only; equals the most-recently assigned proposal ID |
| `has_confirmed(proposal_id, owner)` | none | Read-only |
| `get_confirmations(proposal_id)` | none | Read-only; returns confirmed owners in owner-list order |
| `get_pending_proposals()` | none | Read-only; O(n) scan over all proposals ever submitted |
| `is_owner(address)` | none | Read-only |
| `is_executable(proposal_id)` | none | Read-only; true when Pending and `confirmation_count >= threshold` |
| `get_proposals_paginated(offset, limit)` | none | Read-only; zero-based offset; silently skips archived entries |

`require_owner()` iterates the `OWNERS` Vec in instance storage. If `address`
is not found, it panics with `"not an owner"`. It delegates to `is_owner()` so
both always use the same ownership check.

`execute()` is permissionless once `confirmation_count >= threshold`. The
owners expressed consent through their on-chain confirmations; no additional
gate is needed at execution time.

**Owner-set governance:** There are no public `add_owner`, `remove_owner`, or
`update_threshold` entry points. All changes to the owner set or threshold must
go through a fully-confirmed `ProposalAction::AddOwner`,
`ProposalAction::RemoveOwner`, or `ProposalAction::UpdateThreshold` proposal.
This means no single key can alter the governance structure unilaterally.

---

## 3. Pause Semantics

The vesting and token contracts each have a `pause` flag set by the admin.
The pause is not a blanket lock — functions that must remain available during
an incident are intentionally excluded.

### Vesting contract

| Function | Pause-gated? | Rationale |
|----------|:------------:|-----------|
| `create_schedule` | ✓ yes | No new funds should be locked during an incident |
| `batch_create_schedule` | ✓ yes | Same reason as `create_schedule` |
| `claim` | ✓ yes | Outbound transfers halted during an incident |
| `transfer_beneficiary` | ✓ yes | Beneficiary-initiated; halted during an incident alongside claim |
| `revoke` | ✗ no | Admin must recover unvested funds and pay out already-vested tokens even while paused; a paused contract must never become a permanent fund lock |
| `batch_revoke` | ✗ no | Same rationale as `revoke` |
| `cancel_schedule` | ✗ no | Admin must be able to cancel pre-start schedules and reclaim funds at any time |
| `update_beneficiary` | ✗ no | Correction window is time-limited (before cliff end); blocking it during a pause could make the fix impossible |
| `transfer_admin` | ✗ no | Admin hand-off must always be possible; blocking it could leave the contract permanently stuck with no way to unpause |

### Token contract

| Function | Pause-gated? | Rationale |
|----------|:------------:|-----------|
| `mint` | ✓ yes | No new supply during an incident |
| `burn` | ✓ yes | Consistent with `mint` |
| `transfer` / `transfer_from` | ✓ yes | All token movement halted |
| `approve` | ✓ yes | No new spending allowances while paused |
| `transfer_admin` | ✗ no | Same reason as vesting |

The multisig contract has no pause mechanism. It acts as the vesting admin and
can call `pause()` / `unpause()` on the vesting contract via normal proposal
flow.

---

## 4. Checks-Effects-Interactions (CEI) Compliance

The Soroban execution model is single-threaded within a transaction, which
eliminates classical re-entrancy. However, the contracts still follow the CEI
pattern to produce safe and auditable code.

### 4.1 Vesting `claim()`

1. **Checks** — Schedule exists, is Active, claimable > 0.
2. **Effects** — Increment `claimed_amount`; mark Completed if fully vested; write updated schedule to persistent storage.
3. **Interactions** — Transfer tokens to beneficiary via `token::Client::transfer`.

### 4.2 Vesting `revoke()`

1. **Checks** — Schedule exists, is Active.
2. **Effects** — Record `unclaimed_vested` in `claimed_amount`, set status to Revoked, write + extend TTL on the persistent schedule entry.
3. **Interactions** — Transfer `unclaimed_vested` to beneficiary, then transfer `unvested` to `recipient`.

State is fully committed before any external token transfers. An exception in
a token call would roll back the whole transaction (Soroban atomicity), not
leave the schedule in a partially-mutated state.

### 4.3 Multisig `execute()`

1. **Checks** — Proposal exists, is Pending, `confirmation_count >= threshold`.
2. **Effects** — Mark proposal Executed in persistent storage.
3. **Interactions** — Dispatch `env.invoke_contract` for `ProposalAction::Call`; handle owner-management actions (`AddOwner`, `RemoveOwner`, `UpdateThreshold`) internally without a cross-contract call.

The proposal is marked `Executed` **before** the action is dispatched. A
re-entrant call on the same proposal in step 3 would see `Executed` and panic
at step 1 (`"proposal not pending"`). Soroban also disallows a contract from
calling itself via `env.invoke_contract` at the host level, so a
`ProposalAction::Call` targeting the multisig contract itself will trap before
re-entering.

### 4.4 Integer Overflow Guards

| Location | Guard | Protects against |
|----------|-------|-----------------|
| `create_schedule`: `start_time + cliff_duration` | `checked_add` | u64 overflow that would lock funds permanently (`vested_amount()` would trap on every `claim` or `revoke`) |
| `create_schedule`: `start_time + total_duration` | `checked_add` | Same; without this guard the schedule is unrecoverable |
| `vested_amount()`: `elapsed * total_amount` | `saturating_mul` (i128) | Overflow on large amounts × elapsed time |
| `token._mint`: per-account balance | `checked_add` | Balance overflow (would silently wrap without check) |
| `token._mint`: total supply | `checked_add` | Supply overflow |

Division by zero in `vested_amount()` is impossible because `total_duration > 0`
is enforced at schedule creation.

---

## 5. Known Limitations

| Limitation | Detail |
|------------|--------|
| **No formal verification** | The contracts have not been verified with Coq, K, or any formal method. |
| **No audit** | No external security audit has been performed. Do not deploy with real value without a professional security audit. |
| **No upgrade mechanism** | Vesting and token contracts are immutable once deployed. A bug fix requires redeployment and manual fund migration. There is no proxy or migration path. |
| **Floor-division rounding** | `vested_amount()` uses integer division: `elapsed * total_amount / total_duration`. The result is truncated (floor division). A beneficiary may receive 1 stroop less than the theoretical continuous-time amount when `elapsed` is not an exact multiple of `total_duration`. The surplus is paid out at full-vest (`elapsed >= total_duration` returns `total_amount` exactly) or stays in the contract until revoke. |
| **Unbounded beneficiary schedule list** | `DataKey::BeneficiarySchedules(addr)` is a `Vec<u64>` that grows with every `create_schedule` call and is never pruned. High-volume beneficiaries can accumulate large Vecs, increasing storage fees and the cost of `get_beneficiary_schedules` and `get_claimed_by_beneficiary`. |
| **No mainnet deployment** | Testnet only. The token and vesting contracts are deployed on Stellar Testnet (see [`deployments.json`](../deployments.json)); the multisig is not deployed. The contract IDs in `deployments.json` carry no real value. |
| **Multisig self-call disallowed** | A `ProposalAction::Call` targeting the multisig contract itself will trap at the Soroban host level. Internal governance actions use dedicated `ProposalAction` variants (`AddOwner`, `RemoveOwner`, `UpdateThreshold`) instead. |
| **No proptest in WASM target** | Property-based tests run against the native target only. The Soroban WASM runtime is not tested by proptest. |

---

## 6. Attack Surface Summary

This section maps the attack surface to the categories in [SECURITY.md](../SECURITY.md).

### Smart Contracts (Critical)

| Vector | Mitigation |
|--------|------------|
| Authorization bypass on `create_schedule`, `revoke`, `pause`, `transfer_admin` | `admin.require_auth()` enforced on every call; fails at the Soroban host level if auth is absent |
| Authorization bypass on `claim` | `schedule.beneficiary.require_auth()` enforced; only the exact beneficiary address can claim their schedule |
| Authorization bypass on `transfer_beneficiary` | `schedule.beneficiary.require_auth()` enforced; contract must not be paused |
| Unilateral admin takeover when multisig is admin | No public `add_owner`/`remove_owner`/`update_threshold` entry points; all owner-set changes require a threshold-confirmed proposal |
| Integer overflow in `vested_amount` | `saturating_mul` used for `elapsed × total_amount`; `checked_add` used to reject schedules with overflowing `start_time + cliff_duration` or `start_time + total_duration` |
| Mint overflow creating excess supply | `checked_add` on both per-account balance and total supply in `token::_mint` |
| Initialization front-running | Eliminated by constructor-based deployment; args supplied atomically at deploy time |
| Permanent fund lock via pause | `revoke`, `batch_revoke`, and `cancel_schedule` are intentionally not pause-gated so the admin can always recover funds |
| Permanent fund lock via TTL expiry | `bump_instance` on every public call + `extend_ttl` permissionless keep-alive; persistent entries bumped on every write; bump target is the network `max_entry_ttl` (3 110 400 ledgers ≈ 180 days) |
| Partial batch leaving state inconsistent | `batch_create_schedule` runs inside a single transaction; Soroban atomicity means any validation failure rolls back all state changes |
| Re-entrancy via token callbacks | Soroban is single-threaded within a transaction; additionally, CEI ordering ensures state is committed before token transfers |
| Re-entrancy in multisig `execute()` | Proposal marked Executed before action dispatch; re-entrant call on the same proposal sees `Executed` and panics; Soroban host additionally disallows a contract calling itself |
| `DataKey` storage collision | Enum variants (`Schedule(u64)`, `BeneficiarySchedules(Address)`, `Proposal(u64)`, `Confirm(u64, Address)`, `Balance(Address)`, `Allowance(Address, Address)`) are distinct XDR-encoded keys; no collision is possible |

### Backend (High)

| Vector | Mitigation |
|--------|------------|
| Private key logging | Backend never holds private keys; constructs unsigned XDR for client-side signing only |
| Input injection via Stellar addresses or amounts | Inputs passed to Soroban SDK types (`Address`, `nativeToScVal`) which enforce valid encoding; invalid addresses return HTTP 400 |
| Rate limit bypass | `express-rate-limit` middleware applied globally before route handlers |
| Inconsistent error shape leaking stack traces | Centralised error handler always returns `{ error: string, code: string }`; raw stack is logged server-side only |

### Frontend (Medium)

| Vector | Mitigation |
|--------|------------|
| XSS via API response data | DOM updates use `textContent` not `innerHTML` |
| Sensitive data in localStorage | No private keys or seed phrases are stored client-side |
