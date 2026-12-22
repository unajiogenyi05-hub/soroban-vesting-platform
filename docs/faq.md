# Frequently Asked Questions

Answers to common integration and usage questions for the Soroban Vesting
Platform.  All answers are grounded in the contract source code — see the
referenced files for the authoritative implementation.

---

## Table of Contents

1. [How does the cliff + linear schedule work?](#1-how-does-the-cliff--linear-schedule-work)
2. [What happens to rounding dust (integer division in vested\_amount)?](#2-what-happens-to-rounding-dust-integer-division-in-vested_amount)
3. [Can the admin revoke a schedule while the contract is paused?](#3-can-the-admin-revoke-a-schedule-while-the-contract-is-paused)
4. [Why is revoke() not pause-gated?](#4-why-is-revoke-not-pause-gated)
5. [Why is execute() permissionless in the multisig?](#5-why-is-execute-permissionless-in-the-multisig)
6. [How do I use the multisig as the vesting admin?](#6-how-do-i-use-the-multisig-as-the-vesting-admin)
7. [What is the difference between Completed, Revoked, and Cancelled status?](#7-what-is-the-difference-between-completed-revoked-and-cancelled-status)
8. [What does extend\_ttl() do and when should I call it?](#8-what-does-extend_ttl-do-and-when-should-i-call-it)
9. [How do I restore an archived contract entry?](#9-how-do-i-restore-an-archived-contract-entry)
10. [Is this safe to use on mainnet?](#10-is-this-safe-to-use-on-mainnet)
11. [What does get\_claimable() return for Completed or Revoked schedules?](#11-what-does-get_claimable-return-for-completed-or-revoked-schedules)
12. [How do owner-set changes (add/remove/threshold) work in the multisig?](#12-how-do-owner-set-changes-addremovethreshold-work-in-the-multisig)
13. [Can I use any SEP-0041 token, or only the token in this repo?](#13-can-i-use-any-sep-0041-token-or-only-the-token-in-this-repo)
14. [Can the beneficiary transfer their schedule to another address?](#14-can-the-beneficiary-transfer-their-schedule-to-another-address)
15. [Is there a maximum number of schedules per beneficiary?](#15-is-there-a-maximum-number-of-schedules-per-beneficiary)
16. [How do I run the backend locally without a deployed contract?](#16-how-do-i-run-the-backend-locally-without-a-deployed-contract)
17. [Is there a way to test without deploying to Testnet?](#17-is-there-a-way-to-test-without-deploying-to-testnet)
18. [Why does claim() fail with "nothing to claim"?](#18-why-does-claim-fail-with-nothing-to-claim)
19. [When should I cancel a schedule instead of revoking it?](#19-when-should-i-cancel-a-schedule-instead-of-revoking-it)

---

## 1. How does the cliff + linear schedule work?

A vesting schedule has three time parameters:

| Parameter | Meaning |
|-----------|---------|
| `start_time` | Unix timestamp when the schedule begins |
| `cliff_duration` | Seconds after `start_time` before any tokens become claimable |
| `total_duration` | Total seconds over which tokens vest linearly (from `start_time`) |

Before `start_time + cliff_duration`, `get_claimable()` always returns `0`.
Once the cliff has elapsed, vesting is computed linearly from `start_time`
(not from the cliff end), so the beneficiary can immediately claim the portion
that vested during the cliff period:

```
vested_amount = elapsed * total_amount / total_duration
```

where `elapsed = now - start_time`, clamped to `[0, total_duration]`.

**Example:** `total_amount = 12 000`, `cliff_duration = 3 months`,
`total_duration = 12 months`.  At the cliff end, `elapsed = 3 months`, so
`3/12 * 12 000 = 3 000` tokens are immediately claimable.

Source: `vested_amount()` in `contracts/vesting/src/lib.rs`.

---

## 2. What happens to rounding dust (integer division in vested\_amount)?

The formula uses integer (floor) division:

```rust
i128::from(elapsed).saturating_mul(schedule.total_amount)
    / i128::from(schedule.total_duration)
```

Any fractional remainder is truncated and stays locked in the vesting contract.
This "dust" accumulates over time and is released only when
`elapsed >= total_duration`, at which point the branch
`return schedule.total_amount` returns the full amount regardless of prior
rounding losses.

**Practical consequence:** With `total_amount = 1` and `total_duration = 100`,
`get_claimable()` returns `0` for every timestamp before the end, and `1`
exactly at `elapsed >= 100`.  This is correct: `vested_amount()` returns
`schedule.total_amount` directly when `elapsed >= total_duration`, so the full
amount is paid out regardless of prior rounding losses.

No tokens are permanently lost.  The total amount is always conserved:

```
vested + unvested + dust == total_amount
```

where `dust` is the accumulated rounding error that will be released at the end.

Source: `vested_amount()` comment in `contracts/vesting/src/lib.rs`.

---

## 3. Can the admin revoke a schedule while the contract is paused?

Yes.  `revoke()` is deliberately **not** blocked by the pause flag.

When a contract is paused, `create_schedule()` and `claim()` are gated, but
`revoke()` remains fully available.  This means the admin can still recover
unvested tokens and pay out already-vested tokens to the beneficiary during
an emergency freeze.

Without this, a paused contract would permanently lock all deposited tokens
with no recovery path.

Source: `revoke()` implementation and the **Pause semantics** section in
`README.md`; `contracts/vesting/src/lib.rs`.

---

## 4. Why is revoke() not pause-gated?

The design rationale is safety-first: a paused contract must never become a
**permanent fund lock**.

`pause()` is an emergency brake intended to halt new value flows while an
incident is investigated.  However, an admin must still be able to:

1. **Return unvested tokens** to the treasury so locked capital is not stuck.
2. **Pay out already-vested tokens** to beneficiaries who have earned them,
   avoiding liability.

If `revoke()` were pause-gated, those two operations would be blocked.  The
only way to unblock them would be to unpause, which defeats the purpose of
the emergency freeze.

The same logic applies to `transfer_admin()`: blocking admin hand-off could
leave the contract with no way to unpause it at all.

Source: **Pause semantics** table in `README.md`.

---

## 5. Why is execute() permissionless in the multisig?

`execute()` can be called by anyone once the confirmation threshold is met —
it is not restricted to owners.

The rationale: owners expressed their consent by placing on-chain
confirmations.  The consent is already recorded in contract storage.
Requiring an additional auth check on `execute()` would not improve security —
any owner could call it — but it would break the common automation pattern
where an off-chain bot polls for executable proposals and triggers them.

This is a deliberate design choice: the threshold represents the collective
decision; the trigger is a formality.

Source: `execute()` doc comment in `contracts/multisig/src/lib.rs` and the
**Multisig as vesting admin** section in `README.md`.

---

## 6. How do I use the multisig as the vesting admin?

1. **Deploy multisig** with your owner list and threshold.
2. **Deploy vesting** with the multisig contract address as `admin`:
   ```bash
   stellar contract deploy \
     --wasm target/wasm32v1-none/release/vesting.wasm \
     --source my-key --network testnet \
     -- --admin "$MULTISIG_CONTRACT_ID"
   ```
3. To call any admin-only vesting function (e.g. `create_schedule`, `pause`,
   `revoke`), an owner **submits** a proposal with
   `ProposalAction::Call(CallData { target: vesting_id, function: ..., args: ... })`.
4. Other owners **confirm** until the threshold is met.
5. Anyone calls `execute()`.  The multisig contract address invokes the vesting
   function, satisfying `admin.require_auth()` inside the vesting contract.

An end-to-end test for this flow is in `test_multisig_create_schedule` inside
`contracts/vesting/src/lib.rs`.

---

## 7. What is the difference between Completed, Revoked, and Cancelled status?

A schedule can end in three ways depending on how it was closed out:

| Status | How reached | Tokens |
|--------|-------------|--------|
| `Completed` | Beneficiary claimed the full `total_amount` | All tokens transferred to beneficiary |
| `Revoked` | Admin called `revoke()` after vesting started | Vested-but-unclaimed tokens go to beneficiary; unvested tokens go to the `recipient` address passed to `revoke()` |
| `Cancelled` | Admin called `cancel_schedule()` before `start_time` | Full `total_amount` refunded to the `recipient` address; no tokens have vested since the schedule never started |

In all three cases `get_claimable()` returns `0`:

- **Completed:** `claimed_amount == total_amount`, so `vested - claimed = 0`.
- **Revoked:** `revoke()` sets `claimed_amount = vested_amount` before
  transferring tokens, so `vested - claimed = 0` for the current timestamp.
- **Cancelled:** no vesting ever occurred; `total_amount` was refunded in full.

None of these schedules can be claimed, revoked, or cancelled again — `claim()`,
`revoke()`, and `cancel_schedule()` all check `schedule.status == Active` and
panic with `VestingError::ScheduleNotActive` (code 7) if the schedule is not
active.

Source: `ScheduleStatus` enum and `claim()` / `revoke()` / `cancel_schedule()`
in `contracts/vesting/src/lib.rs`.

---

## 8. What does extend\_ttl() do and when should I call it?

Soroban smart contract storage entries expire after a configurable number of
ledgers (the TTL — time-to-live).  If a contract instance or a persistent
entry is not accessed within its TTL it is **archived**: it still exists on
the ledger but cannot be read until it is explicitly restored.

State-changing entry points (`create_schedule`, `claim`, `revoke`, `confirm`,
`execute`, etc.) automatically call `bump_instance()` and extend the TTL of
any persistent entries they touch, keeping them alive for up to
`INSTANCE_BUMP_LEDGERS = 3 110 400` ledgers (~180 days).

Read-only getters (`get_schedule`, `get_claimable`, `get_proposal`, etc.)
do **not** extend the TTL because they carry no write footprint.

`extend_ttl()` is a **permissionless** keep-alive:

```bash
stellar contract invoke --id "$VESTING_ID" -- extend_ttl
```

Call it from an off-chain keep-alive bot (cron job, monitoring script) when
the contract is in a long idle period — for example, a schedule that will not
be claimed for months.  A good heuristic is to call it when the remaining
TTL drops below `INSTANCE_BUMP_THRESHOLD = 518 400` ledgers (~30 days).

Source: `extend_ttl()` and TTL constant definitions in all three contract
source files; see also `docs/ttl.md` for the full TTL strategy.

---

## 9. How do I restore an archived contract entry?

If an entry's TTL reaches zero it is archived.  The entry still exists on the
ledger as a ledger entry with an `Archived` state but cannot be read by the
contract until restored.

To restore it, submit a Soroban restore transaction using `stellar-cli`:

```bash
# Restore the vesting contract instance
stellar contract restore \
  --id "$VESTING_ID" \
  --source my-key --network testnet

# Restore a specific persistent entry (e.g. Schedule #5)
# You will need the XDR key for the entry — derive it off-chain from
# DataKey::Schedule(5) using the Stellar SDK.
```

After restoration the entry has a fresh TTL equal to the network minimum.
Call `extend_ttl()` immediately afterwards to bump it back to the full
~180-day window.

For full details on what gets archived, how to calculate keys, and how to
tune TTL constants for production, see [`docs/ttl.md`](ttl.md).

---

## 10. Is this safe to use on mainnet?

**No.  Not recommended.**

The contracts are unaudited.  Known limitations:

- No professional security audit has been performed.
- The platform is a reference implementation for learning and prototyping.
- The backend API returns documented stubs for mutating operations unless
  contract IDs and a signing key are configured.
- The frontend has no Freighter / wallet integration.

If you intend to deploy with real value, you should:

1. Commission a professional Soroban smart-contract audit.
2. Review the trust model in [`docs/security-model.md`](security-model.md).
3. Review the disclosure policy in [`SECURITY.md`](../SECURITY.md).
4. Tune TTL constants for your expected usage patterns (see `docs/ttl.md`).

The Testnet deployment (contract IDs in `deployments.json` and the README) is
for demonstration only and carries no real value.

---

## 11. What does get\_claimable() return for Completed or Revoked schedules?

`get_claimable()` returns `0` for both statuses.

The implementation does not branch on `schedule.status`; it computes:

```rust
(vested_amount(&schedule, now) - schedule.claimed_amount).max(0)
```

- **Completed:** `claimed_amount == total_amount` and
  `vested_amount >= total_amount`, so the difference is `<= 0`, clamped to `0`.
- **Revoked:** `revoke()` sets `claimed_amount = vested_amount` before
  transferring tokens, so `vested_amount - claimed_amount == 0`.

Both paths are tested in `test_get_claimable_on_completed_returns_zero` and
`test_get_claimable_on_revoked_returns_zero` in `contracts/vesting/src/lib.rs`.

---

## 12. How do owner-set changes (add/remove/threshold) work in the multisig?

There are **no public entry points** for `add_owner`, `remove_owner`, or
`update_threshold`.  Every change to the owner set or threshold must go
through the full proposal lifecycle:

1. Submit a proposal with `ProposalAction::AddOwner(addr)`,
   `ProposalAction::RemoveOwner(addr)`, or `ProposalAction::UpdateThreshold(n)`.
2. Reach the threshold with owner confirmations.
3. Call `execute()`.

`execute()` handles these variants internally without a cross-contract call
(Soroban does not allow a contract to invoke itself).

**Confirmation invalidation on owner removal:** When an owner is removed,
any pending proposals they had previously confirmed are updated — their
`Confirm` key is deleted and `confirmation_count` is decremented by 1.  This
ensures that threshold accounting stays accurate after a removal.

Constraints enforced at execution time:

- `RemoveOwner` panics with `"cannot remove: would breach threshold"` if
  `owner_count <= threshold` after removal.
- `UpdateThreshold` panics with `"invalid threshold"` if the new value is `0`
  or greater than the current owner count.
- `AddOwner` panics with `"already an owner"` for a duplicate address.

Source: `internal_add_owner()`, `internal_remove_owner()`,
`internal_update_threshold()` in `contracts/multisig/src/lib.rs`.

---

## 13. Can I use any SEP-0041 token, or only the token in this repo?

Any token contract that implements the SEP-0041 token interface works, not
just `contracts/token` from this repository.

The vesting contract never assumes a specific token address.  Each schedule
stores its own `token: Address`, and every transfer goes through
`soroban_sdk::token::Client` — the SDK client for the SEP-0041 interface
(`transfer`, `balance`, …).  Concretely you can lock:

- the reference token contract in `contracts/token/`;
- a **Stellar Asset Contract (SAC)** wrapping a classic issued asset — SACs
  expose the SEP-0041 interface, so the wrapped asset works without any
  adapter;
- any third-party Soroban token that implements SEP-0041.

Because the token address is a per-schedule field, different schedules can
lock different tokens in the same vesting contract, and
`batch_create_schedule` may mix tokens within one batch.

Integration notes:

- Amounts are expressed in the token's **smallest units**; the vesting
  contract performs no decimal conversion, so read `decimals` from the token
  contract off-chain when displaying values.
- The `from` address in `CreateScheduleParams` must hold (and authorize the
  transfer of) the deposited `total_amount` in that token.

Source: `create_schedule_internal()` in `contracts/vesting/src/lib.rs`
(`token::Client::new(env, &params.token_address)`), and the `token_address`
field documented in `contracts/vesting/README.md`.

---

## 14. Can the beneficiary transfer their schedule to another address?

Yes. There are two entry points depending on who needs to act:

### `transfer_beneficiary(schedule_id, new_beneficiary)` — beneficiary-initiated

- The **current** beneficiary must authorize the call.
- The schedule must be `Active` and the contract must not be paused.
- Works at any point while the schedule is active — before or after the cliff.
- All vesting parameters and `claimed_amount` are preserved; the new beneficiary
  inherits exactly where the schedule left off.
- Both `BeneficiarySchedules` index entries are updated atomically — the ID
  disappears from the old beneficiary's list and appears in the new one.
- Emits `("benXfer",)` with `(schedule_id, old_beneficiary, new_beneficiary)`.

After the transfer only the new beneficiary can `claim()`; the old address has
no further rights over the schedule.

### `update_beneficiary(schedule_id, new_beneficiary)` — admin-initiated correction

- Requires **admin** authorization.
- The schedule must be `Active`.
- Only allowed **before the cliff end**: `now < start_time + cliff_duration`.
  This covers the lost-wallet case where a beneficiary loses wallet access
  before any tokens have vested; before the cliff the vested and claimed amounts
  are both 0, so there is no outstanding balance to reconcile.
- All vesting parameters and `claimed_amount` are preserved.
- Both `BeneficiarySchedules` index entries updated atomically.
- Emits `("benXfer",)` with `(schedule_id, old_beneficiary, new_beneficiary)`.

### After the cliff has passed

Once `now >= start_time + cliff_duration`, `update_beneficiary` is no longer
available. The options are:

1. Have the beneficiary call `transfer_beneficiary` themselves (if they still
   control the wallet).
2. Admin calls `revoke()` to close the schedule (paying out any vested tokens to
   the current beneficiary) then `create_schedule()` with the corrected address
   for the remaining unvested amount.

Source: `transfer_beneficiary()` and `update_beneficiary()` in
`contracts/vesting/src/lib.rs`.

---

## 15. Is there a maximum number of schedules per beneficiary?

**No contract-level cap exists.**  Schedules per beneficiary are tracked in a
`Vec<u64>` under `DataKey::BeneficiarySchedules(beneficiary)`, which grows
with every `create_schedule` (and `batch_create_schedule`) for that address,
and the global schedule counter is a `u64`.

The practical limits are Soroban resource limits, not the contract:

- each creation writes two persistent entries (the `Schedule` record and the
  beneficiary's index vector) plus the instance counter, so ledger write
  fees and the instruction budget bound how many schedules one transaction
  can create — `batch_create_schedule` is atomic, so an oversized batch
  fails whole;
- read-side costs grow linearly with the list:
  `get_claimed_by_beneficiary()` walks every schedule ID in the beneficiary's
  vector and loads each schedule, so a beneficiary with thousands of
  schedules should aggregate off-chain instead of hammering that getter.

For very large populations, prefer many beneficiaries with few schedules
each over one beneficiary with an enormous index.

Source: `DataKey::BeneficiarySchedules`,
`get_beneficiary_schedules()`, and `get_claimed_by_beneficiary()` in
`contracts/vesting/src/lib.rs`.

---

## 16. How do I run the backend locally without a deployed contract?

The backend boots without any Stellar connection and serves documented stub
responses until you wire it to a deployment:

```bash
cd backend
npm install
npm start        # listens on PORT (default 3001)
```

Behavior without contract IDs:

- Routes that need an on-chain target require a `contractId` — either the
  `VESTING_CONTRACT_ID` env var or a per-request `contractId` in the body /
  query string.  Without one they return HTTP 400
  (`contractId is required`).
- Mutating routes never submit transactions in the stub mode.
  `POST /api/vesting/schedule` validates the request (required fields,
  positive `totalAmount`, `cliffDuration <= totalDuration`) and answers
  `202` with the echoed schedule payload and the note *"Schedule creation
  queued. Sign and submit the transaction."*
- Reads return stubbed shapes: `GET /api/vesting/claimable/:id` answers with
  `claimableAmount: 0` and a note pointing at `VESTING_CONTRACT_ID`, and
  `GET /api/vesting/schedule/:id` returns the documented stub object the
  frontend is built against.

So the API contract can be developed and smoke-tested end-to-end with zero
on-chain state.  For live data, set `VESTING_CONTRACT_ID`,
`TOKEN_CONTRACT_ID`, `MULTISIG_CONTRACT_ID` and `SOURCE_SECRET_KEY` in
`.env` (see `.env.example` and the README's *Backend API — live data note*).
`scripts/create-schedule-example.js` shows a ready-made `POST` against
`http://localhost:3001`.

Source: `backend/src/routes/vesting.js` (stub responses and the
`contractIdMiddleware`) and `backend/src/services/stellar.js`.

---

## 17. Is there a way to test without deploying to Testnet?

Yes — three levels, none of which needs a public network:

1. **Rust unit tests (`cargo test --all`)** run the contracts inside a
   simulated Soroban `Env`: contracts are registered in-process, token
   contracts are deployed as mock stellar assets, authorization is mocked,
   and ledger timestamps are advanced directly to time-travel cliffs and
   vesting milestones.  This is where the behavioral coverage lives — cliff
   blocking, linear amounts, revoke/pause semantics, TTL bumps, multisig
   flows, event payloads.
2. **Backend tests (`cd backend && npm test`)** run the Express routes
   offline under Jest — request validation and stub shapes are verified with
   no RPC endpoint involved.
3. **Local network for near-production checks**: build the WASM
   (`stellar contract build` / `make build-optimized`) and, if you want
   end-to-end submission without the public Testnet, run a local
   `soroban-rpc` + Core quickstart container and point
   `STELLAR_RPC_URL`/`STELLAR_NETWORK` at it.

The Testnet deployment path in `docs/testnet-demo.md` and `make
deploy-testnet` is for demonstration only; it is not a prerequisite for
contributing.

Source: `#[cfg(test)] mod tests` in `contracts/*/src/lib.rs`,
`backend/src/routes/*.test.js`, `CONTRIBUTING.md` (local test commands), and
`.env.example` (`STELLAR_RPC_URL`).

---

## 18. Why does claim() fail with "nothing to claim"?

`claim()` panics with the typed error `VestingError::NothingToClaim`
(code 8) whenever the claimable amount is not strictly positive:

```rust
let claimable = vested_amount(&schedule, now) - schedule.claimed_amount;
if claimable <= 0 {
    panic_with_error!(&env, VestingError::NothingToClaim);
}
```

In practice you hit it in two situations:

1. **Before the cliff end** (`now < start_time + cliff_duration`): the
   vested amount is 0, so there is nothing to claim yet.  With
   `cliff_duration = 0` this reduces to calling before `start_time` or
   before any time has elapsed.
2. **Between vesting steps**: the beneficiary already claimed everything
   vested so far (`claimed_amount == vested_amount`) and no additional
   tokens have vested since.  `claim()` is not incremental — it always
   sweeps *all* currently vested-but-unclaimed tokens.

A fully claimed schedule is a different error: when the final claim sets
`claimed_amount == total_amount`, the status becomes `Completed`, and any
further `claim()` fails earlier with `ScheduleNotActive` (code 7) instead.

Before calling `claim()`, poll the read-only getter `get_claimable(schedule_id)`
(or `get_claimable_at(schedule_id, timestamp)` for projections) — it returns
the same difference clamped to `0` instead of panicking, which is the safe
way for dashboards and bots to decide whether a claim is worth submitting.

Source: `claim()` and `get_claimable()` in `contracts/vesting/src/lib.rs`;
error table in `contracts/vesting/README.md`.

---

## 19. When should I cancel a schedule instead of revoking it?

Use `cancel_schedule` when the schedule has not yet started; use `revoke` for
in-progress schedules.

| | `cancel_schedule` | `revoke` |
|---|---|---|
| **Timing guard** | Only before `start_time` (`now < start_time`) | Any time while the schedule is `Active` |
| **Tokens returned to `recipient`** | Full `total_amount` | Unvested portion only |
| **Tokens paid to beneficiary** | Nothing (no tokens have vested) | Any vested-but-unclaimed amount |
| **Resulting status** | `Cancelled` | `Revoked` |
| **Auth** | Admin | Admin |
| **Pause-gated** | No | No |

**Guards (from `contracts/vesting/src/lib.rs`):**

- `cancel_schedule` panics with `VestingError::ScheduleNotStarted` (code 11)
  if `now >= start_time` — use `revoke` instead for started schedules.
- `revoke` has no timing restriction beyond the schedule being `Active`.

**When to use each:**

- Schedule created with wrong parameters and not yet started → `cancel_schedule`
  (full refund, no beneficiary payment needed since nothing has vested).
- Contributor leaves after vesting has begun → `revoke` (vested tokens have
  already been earned and are paid to the beneficiary; unvested tokens return
  to the treasury).
- Schedule has started but is still inside the cliff window (tokens not yet
  vested) → use `revoke`; `cancel_schedule` is no longer available after
  `start_time`, even during the cliff period.

Source: `cancel_schedule()` and `revoke()` in `contracts/vesting/src/lib.rs`.
