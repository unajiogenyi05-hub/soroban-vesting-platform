# Vesting Contract

Linear token vesting with cliff support. Locks tokens for a beneficiary and
releases them linearly over a configurable schedule.

## Roles

| Role | Description |
|------|-------------|
| **admin** | Creates schedules, revokes unvested tokens, pauses/unpauses, corrects a beneficiary address before the cliff (`update_beneficiary`). Set at deploy time via constructor. |
| **beneficiary** | Claims vested tokens on their own schedule. |

## Functions

### Constructor

#### `__constructor(env, admin: Address)`

Called automatically at deploy time. Sets `admin`, clears the paused flag,
and initialises the schedule counter to 0. There is no separate `initialize`
step.

Authorization: none (constructor).

---

### `create_schedule(env, params: CreateScheduleParams) -> u64`

Creates a new vesting schedule. Transfers `params.total_amount` tokens from
`params.from` into the contract.

Parameters are validated by the private `validate_schedule_params()` helper,
shared with `batch_create_schedule`, before any tokens move.

**`CreateScheduleParams` fields:**

| Field | Type | Description |
|-------|------|-------------|
| `from` | `Address` | Account that holds the tokens to be deposited. |
| `beneficiary` | `Address` | Account that may claim vested tokens. |
| `token_address` | `Address` | SEP-0041 token contract address. |
| `total_amount` | `i128` | Total tokens locked. Must be > 0. |
| `start_time` | `u64` | Vesting start timestamp (ledger seconds). |
| `cliff_duration` | `u64` | Seconds before any tokens vest. May be 0. |
| `total_duration` | `u64` | Total vesting period in seconds. Must be > 0; must be ≥ `cliff_duration`. |

Returns the new schedule ID (u64, increments from 1).

Authorization: admin.

**Panics (error codes):**
- `VestingError::AmountMustBePositive` (1) — `total_amount ≤ 0`
- `VestingError::DurationMustBePositive` (2) — `total_duration == 0`
- `VestingError::CliffExceedsDuration` (3) — `cliff_duration > total_duration`
- `VestingError::StartPlusCliffOverflow` (4) — `start_time + cliff_duration` overflows `u64`
- `VestingError::StartPlusDurationOverflow` (5) — `start_time + total_duration` overflows `u64`
- `VestingError::ContractIsPaused` (9) — contract is paused

**Events:** `("created",)` → `(id: u64, beneficiary: Address, total_amount: i128, token_address: Address)`

---

### `claim(env, schedule_id: u64) -> i128`

Claims all vested-but-unclaimed tokens for a schedule. Transfers tokens from
the contract to the beneficiary. Marks the schedule `Completed` when
`claimed_amount >= total_amount`.

Returns the amount transferred.

Authorization: beneficiary of the schedule.

**Panics (error codes):**
- `VestingError::ScheduleNotFound` (6) — schedule ID does not exist
- `VestingError::ScheduleNotActive` (7) — schedule is Revoked or Completed
- `VestingError::NothingToClaim` (8) — vested amount equals already-claimed amount
- `VestingError::ContractIsPaused` (9) — contract is paused

**Events:** `("claimed",)` → `(schedule_id: u64, beneficiary: Address, amount: i128, claimed_amount: i128, total_amount: i128)`

---

### `revoke(env, schedule_id: u64, recipient: Address) -> i128`

Revokes an active schedule. State is updated before token transfers
(checks-effects-interactions pattern):

1. Computes vested and unvested amounts at the current timestamp.
2. Marks schedule `Revoked` and updates `claimed_amount`.
3. Transfers any vested-but-unclaimed tokens to the beneficiary.
4. Returns unvested tokens to `recipient` (typically the treasury).

Returns the unvested amount returned to `recipient`.

Authorization: admin.

**Panics (error codes):**
- `VestingError::ScheduleNotFound` (6) — schedule ID does not exist
- `VestingError::ScheduleNotActive` (7) — schedule is already Revoked or Completed

**Events:** `("revoked",)` → `(schedule_id: u64, token_address: Address, unvested: i128)`

---

### `cancel_schedule(env, schedule_id: u64, recipient: Address) -> i128`

Cancels an active vesting schedule that has **not yet started**
(`now < start_time`). The full `total_amount` is returned to `recipient`
and the schedule status is set to `Cancelled`.

For schedules that have already started, use `revoke` instead.

State is updated before token transfer (checks-effects-interactions pattern):

1. Validates the schedule is `Active` and `now < start_time`.
2. Sets status to `Cancelled` and writes to persistent storage.
3. Transfers `total_amount` from the contract to `recipient`.
4. Emits the `("cancelld",)` event.

Returns `total_amount`.

Authorization: admin.

**Panics:**
- `VestingError::ScheduleNotFound` — schedule ID does not exist
- `VestingError::ScheduleNotActive` — schedule is not `Active` (already Revoked, Completed, or Cancelled)
- `VestingError::ScheduleNotStarted` — `now >= start_time` (use `revoke` for in-progress schedules)

**Events:** `("cancelld",)` → `(schedule_id: u64, total_amount: i128)`
### `batch_revoke(env, schedule_ids: Vec<u64>, recipient: Address) -> Vec<i128>`

Revokes multiple schedules for a beneficiary in a single transaction. Admin
auth is required once and covers the whole batch. Each schedule in
`schedule_ids` is revoked using the same logic as `revoke`: vested-but-unclaimed
tokens go to the beneficiary and the unvested portion goes to `recipient`.

Schedules that are missing or not `Active` are skipped (their unvested amount is
`0`), so a partial batch still revokes the eligible schedules rather than
failing entirely.

Returns a `Vec<i128>` of unvested amounts, one per input ID, in the same order.

Authorization: admin.

**Events:** `("revoked",)` → `(schedule_id: u64, unvested: i128)` for each
schedule that was actually revoked.

---

### `pause(env)`

Blocks `create_schedule` and `claim`. Does not affect `revoke` or
`transfer_admin`.

Authorization: admin.

**Events:** `("paused",)` → `()`

---

### `unpause(env)`

Re-enables `create_schedule` and `claim`.

Authorization: admin.

**Events:** `("unpaused",)` → `()`

---

### `transfer_admin(env, new_admin: Address)`

Transfers the admin role. Requires authorization from both the current admin
and the `new_admin`.  Reads the current admin address before overwriting it so
the event payload contains both the old and new admin addresses.

Authorization: current admin **and** `new_admin`.

**Events:** `("admXfer",)` → `(old_admin: Address, new_admin: Address)`

---

### `transfer_beneficiary(env, schedule_id: u64, new_beneficiary: Address)`

Transfers a vesting schedule from its current beneficiary to `new_beneficiary`.
All vesting parameters and `claimed_amount` are preserved — the new beneficiary
inherits exactly where the schedule left off. After the call, the new
beneficiary appears in `get_beneficiary_schedules` and can call `claim`; the
old beneficiary no longer has the schedule in their index.

The schedule must be `Active`. The contract must not be paused.

Authorization: current beneficiary of the schedule.

**Panics:**
- `VestingError::ScheduleNotFound` (6) — schedule ID does not exist
- `VestingError::ScheduleNotActive` (7) — schedule is Revoked or Completed
- `VestingError::ContractIsPaused` (9) — contract is paused

**Events:** `("benXfer",)` → `(schedule_id: u64, old_beneficiary: Address, new_beneficiary: Address)`

---

### `update_beneficiary(env, schedule_id: u64, new_beneficiary: Address)`

Cliff-gated variant of `transfer_beneficiary`. Changes the beneficiary of a
schedule, but only before the cliff timestamp (`start_time + cliff_duration`)
has been reached. Once the cliff has passed the beneficiary cannot be changed
via this entry point.

The schedule must be `Active`. The contract must not be paused.

Authorization: current beneficiary of the schedule.

**Panics:**
- `VestingError::ScheduleNotFound` (6) — schedule ID does not exist
- `VestingError::ScheduleNotActive` (7) — schedule is Revoked or Completed
- `VestingError::ContractIsPaused` (9) — contract is paused
- `VestingError::CliffAlreadyReached` (12) — `now >= start_time + cliff_duration`

**Events:** `("benXfer",)` → `(schedule_id: u64, old_beneficiary: Address, new_beneficiary: Address)`

---

### `update_beneficiary(env, schedule_id: u64, new_beneficiary: Address)`

Admin-initiated correction of a schedule's beneficiary address — for example
when a beneficiary loses access to their wallet before any tokens have vested.
Only allowed while the current ledger timestamp is strictly before
`start_time + cliff_duration`: at that point the vested amount and
`claimed_amount` are both 0, so there is never an outstanding claimable amount
to reconcile. After the cliff, use `transfer_beneficiary` (beneficiary-driven)
or `revoke()` + `create_schedule()` instead.

Updates the schedule record and both `BeneficiarySchedules` index entries
atomically. The schedule must be `Active`.

Authorization: admin.

**Panics:**
- `"schedule not found"` — schedule ID does not exist
- `"schedule is not active"` — schedule is Revoked or Completed
- `"cliff already reached"` — called at or after `start_time + cliff_duration`

**Events:** `("benXfer",)` → `(schedule_id: u64, old_beneficiary: Address, new_beneficiary: Address)`

---

### `get_schedule(env, schedule_id: u64) -> VestingSchedule`

Returns the full schedule struct. Read-only; does not extend TTL.

**Panics:** `VestingError::ScheduleNotFound` (6)

---

### `get_claimable(env, schedule_id: u64) -> i128`

Returns the vested-but-unclaimed amount at the current ledger timestamp.
Returns 0 if nothing is claimable. This includes `Completed` schedules
(all tokens have been claimed) and `Revoked` schedules (revoke has already
settled the vested amount). Callers should check `get_schedule().status`
when they need to distinguish those states from an active, not-yet-vested
schedule. Read-only; does not extend TTL.

**Panics:** `VestingError::ScheduleNotFound` (6)

---

### `get_vesting_progress(env, schedule_id: u64) -> VestingProgress`

Returns a complete progress snapshot in one read-only call:
`schedule_id`, `total_amount`, `vested`, `claimed`, `claimable`,
`unvested`, and `status`.

`claimable` is `vested - claimed`, clamped to zero, and `unvested` is
`total_amount - vested`, clamped to zero. Read-only; does not bump instance
or persistent storage TTL.

**Panics:** `VestingError::ScheduleNotFound` (6)

---

### `get_claimable_at(env, schedule_id: u64, timestamp: u64) -> i128`

Returns the projected claimable amount for a schedule at an arbitrary
`timestamp`. Useful for dashboards that want to show future vesting
projections without waiting for that ledger.

Computes `vested_amount(timestamp) − claimed_amount`, clamped to 0.
Read-only — does **not** bump the instance or persistent TTL.

**Panics:** `"schedule not found"` — schedule ID does not exist

---

### `get_claimable_at(env, schedule_id: u64, timestamp: u64) -> i128`

Returns the vested-but-unclaimed amount at an arbitrary `timestamp` (past,
present, or future). Unlike `get_claimable`, which always uses the current
ledger timestamp, this function lets scheduling tools preview how much a
beneficiary can claim at a specific date.

The result is `vested_amount(schedule, timestamp) - claimed_amount`, clamped
to `0`. It does **not** account for any claims that may occur between now and
`timestamp`; it uses the `claimed_amount` stored at call time.

Read-only; does not extend TTL.

**Panics:** `"schedule not found"` — schedule ID does not exist

---

### `get_unvested_amount(env, schedule_id: u64) -> i128`

Returns the tokens still locked (total minus vested) at the current ledger
timestamp. Returns 0 once the schedule is fully vested, including for
`Completed` schedules. Read-only; does not extend TTL.

Computed as `total_amount - vested_amount(now)`, clamped at 0.

**Panics:** `"schedule not found"`

---

### `get_beneficiary_schedules(env, beneficiary: Address) -> Vec<u64>`

Returns the list of schedule IDs for a beneficiary. Returns an empty vector
if no schedules exist. Read-only; does not extend TTL.

#### Storage considerations

`DataKey::BeneficiarySchedules(beneficiary)` stores a `Vec<u64>` that grows
by one entry for each `create_schedule` call. Revoked and completed schedule
IDs are **never** pruned; they remain in the Vec indefinitely.

For beneficiaries with many schedules the serialized Vec grows proportionally,
raising read and write fees on every access. If a beneficiary accumulates
hundreds of entries (for example via repeated `batch_create_schedule` calls),
callers should filter the returned IDs by status:

```rust
// Example: collect only active schedule IDs
let ids = contract.get_beneficiary_schedules(&beneficiary);
let active: Vec<u64> = ids
    .iter()
    .filter(|id| contract.get_schedule(id).status == ScheduleStatus::Active)
    .collect();
```

There is no on-chain pruning mechanism; cleanup requires a contract upgrade.

---

### `get_claimed_by_beneficiary(env, beneficiary: Address) -> i128`

Returns the sum of `claimed_amount` across all schedules owned by
`beneficiary`. Useful for dashboards that need a single aggregate without
iterating individual schedules off-chain. Returns 0 when the beneficiary has
no schedules. Read-only; does not extend TTL.

---

### `total_claimed_for_beneficiary(env, beneficiary: Address) -> i128`

Returns the sum of `claimed_amount` across every schedule belonging to the
beneficiary, regardless of schedule status (`Active`, `Completed`, or
`Revoked`). Intended for tax and reporting integrations. Returns 0 for a
beneficiary with no schedules. Read-only; does not extend TTL.

Exported without the usual `get_` prefix because Soroban caps contract
function names at 32 characters (`get_total_claimed_for_beneficiary` is 33).

---

### `get_admin(env) -> Address`

Returns the current admin address. Read-only; does not extend TTL.

**Panics:** `"not initialized"` (storage key missing — contract not deployed correctly)

---

### `is_admin(env, address: Address) -> bool`

Returns `true` if `address` is the current admin, `false` otherwise.
Read-only; does not extend TTL.

**Panics:** `"not initialized"` — contract was never constructed (should not occur in practice)

---

### `is_paused(env) -> bool`

Returns `true` if the contract is paused. Read-only; does not extend TTL.

---

### `is_admin(env, address: Address) -> bool`

Returns `true` if `address` is the current admin, `false` otherwise.
Read-only; does not extend TTL.

**Panics:** `"not initialized"` — contract was never initialized.

---

### `schedule_count(env) -> u64`

Returns the total number of schedules created (the last assigned ID).
Read-only; does not extend TTL.

---

### `get_active_schedule_count(env) -> u64`

Returns the number of schedules whose status is `Active` (excludes Revoked,
Completed, and Cancelled schedules).

Useful for dashboards that display "X active schedules" without loading every
schedule client-side.

**Complexity:** O(n) over all schedules ever created. For deployments with large
numbers of historical schedules prefer off-chain indexing or
`get_schedules_paginated` instead.

**Write footprint:** none — does not extend any TTL.

Authorization: none.

---

### `get_schedules_paginated(env, offset: u64, limit: u64) -> Vec<VestingSchedule>`

Returns a page of schedules ordered by ID ascending. `offset` is the number of
schedules to skip (0-based); `limit` is the maximum number to return. Only
schedules that exist in storage are included, so gaps are skipped.

Use this instead of loading every schedule when you only need a page — it has
no write footprint and does not extend any TTL, so it is safe to call
repeatedly for large deployments.

**Panics:** none.

Read-only; does not extend TTL.

---

### `get_unvested_amount(env, schedule_id: u64) -> i128`

Returns `total_amount - vested_amount(now)`, clamped to `0`.  Represents the
amount that would be returned to the recipient if `revoke()` were called at
this instant.  Returns `0` once the schedule is fully vested.
Read-only; does not extend TTL.

**Panics:** `VestingError::ScheduleNotFound` (6) — schedule ID does not exist

---

### `is_fully_vested(env, schedule_id: u64) -> bool`

Returns `true` once `elapsed >= total_duration`, `false` otherwise. Matches
the `is_paused()` naming pattern for boolean state queries, so clients do not
need to fetch the full schedule and compare timestamps themselves.
Read-only; does not extend TTL.

**Panics:** `VestingError::ScheduleNotFound` (6) — schedule ID does not exist

---

### `schedule_exists(env, schedule_id: u64) -> bool`

Returns `true` if a schedule with the given ID exists in storage, `false`
otherwise.  Lets callers safely probe for schedule existence without catching a
panic, which is particularly useful when iterating over a range of IDs.
Read-only; does not extend TTL.

---

### `extend_ttl(env)`

Permissionless. Extends the contract instance TTL to `INSTANCE_BUMP_LEDGERS`
(≈ 180 days). Call from an off-chain keep-alive bot to prevent instance
archival.

Authorization: none.

---

## Storage Keys and TTL Behaviour

### Instance storage (archived → contract unusable)

| Key | Symbol | Type | Bumped on |
|-----|--------|------|-----------|
| `ADMIN` | `"ADMIN"` | `Address` | Every state-changing call |
| `PAUSED` | `"PAUSED"` | `bool` | Every state-changing call |
| `SCHED_ID` | `"SCHED_ID"` | `u64` | Every state-changing call |

Every public entry point that writes state calls `bump_instance()`.  
Pure getters do **not** bump instance TTL.

### Persistent storage (archived → entry unavailable, restorable)

| Key | Type | Bumped on |
|-----|------|-----------|
| `Schedule(id: u64)` | `VestingSchedule` | `create_schedule`, `claim`, `revoke`, `transfer_beneficiary`, `update_beneficiary` |
| `BeneficiarySchedules(addr: Address)` | `Vec<u64>` | `create_schedule`, `transfer_beneficiary`, `update_beneficiary` |

### TTL constants

| Constant | Value | Approx. |
|----------|-------|---------|
| `INSTANCE_BUMP_LEDGERS` | 3 110 400 | ~180 days |
| `INSTANCE_BUMP_THRESHOLD` | 518 400 | ~30 days |
| `PERSISTENT_BUMP_LEDGERS` | 3 110 400 | ~180 days |
| `PERSISTENT_BUMP_THRESHOLD` | 518 400 | ~30 days |

Values equal `max_entry_ttl` (protocol 29, stellar-core soroban-settings).
See [docs/ttl.md](../../docs/ttl.md).

---

## Events

See [docs/events.md](../../docs/events.md) for every event across all three
contracts, plus how to filter them with Soroban RPC `getEvents`.

| Topic | Data | Emitted by |
|-------|------|-----------|
| `("created",)` | `(id, beneficiary, total_amount, token_address)` | `create_schedule` |
| `("claimed",)` | `(schedule_id, beneficiary, amount, claimed_amount, total_amount)` | `claim` |
| `("revoked",)` | `(schedule_id, unvested)` | `revoke` |
| `("cancelld",)` | `(schedule_id, total_amount)` | `cancel_schedule` |
| `("paused",)` | `()` | `pause` |
| `("unpaused",)` | `()` | `unpause` |
| `("admXfer",)` | `(old_admin, new_admin)` | `transfer_admin` |
| `("benXfer",)` | `(schedule_id, old_beneficiary, new_beneficiary)` | `transfer_beneficiary` |

---

## Error Codes

The contract uses a `#[contracterror]` enum (`VestingError`) so callers receive
a stable `u32` code instead of matching on string messages. All `panic_with_error!`
calls map to one of the codes below.

| Code | Variant | Triggered by |
|------|---------|--------------|
| 1 | `AmountMustBePositive` | `create_schedule` / `batch_create_schedule` — `total_amount ≤ 0` |
| 2 | `DurationMustBePositive` | `create_schedule` / `batch_create_schedule` — `total_duration == 0` |
| 3 | `CliffExceedsDuration` | `create_schedule` / `batch_create_schedule` — `cliff_duration > total_duration` |
| 4 | `StartPlusCliffOverflow` | `create_schedule` / `batch_create_schedule` — `start_time + cliff_duration` overflows `u64` |
| 5 | `StartPlusDurationOverflow` | `create_schedule` / `batch_create_schedule` — `start_time + total_duration` overflows `u64` |
| 6 | `ScheduleNotFound` | Any function that loads a schedule by ID — ID does not exist |
| 7 | `ScheduleNotActive` | `claim`, `revoke`, `transfer_beneficiary`, `update_beneficiary`, `cancel_schedule` — schedule status is not `Active` |
| 8 | `NothingToClaim` | `claim` — vested amount equals already-claimed amount |
| 9 | `ContractIsPaused` | `create_schedule`, `batch_create_schedule`, `claim` — contract is paused |
| 10 | `BatchEmpty` | `batch_create_schedule` — empty `params` vector |
| 11 | `ScheduleNotStarted` | `cancel_schedule` — `now >= start_time` (schedule has already started; use `revoke` instead) |
| 12 | `CliffAlreadyReached` | `update_beneficiary` — cliff timestamp (`start_time + cliff_duration`) has already been passed |

---

## Vesting Formula

```
vested(now):
  if now < start_time + cliff_duration  →  0
  elif elapsed >= total_duration         →  total_amount
  else                                   →  elapsed * total_amount / total_duration
```

where `elapsed = now - start_time`.  
`saturating_mul` is used to prevent i128 overflow for large amounts × elapsed.

### Rounding

The vesting formula uses integer division:

```
vested = elapsed * total_amount / total_duration
```

Integer division truncates toward zero (floor division for positive values), so
the result is always rounded down.  The rounding error per call is at most
`total_duration - 1` tokens — the remainder dropped by the division.

**Worked example:**
- `total_amount = 100`, `total_duration = 3`, `elapsed = 1`
- `100 / 3 = 33` (1 token lost to rounding)

**Implication:** the last claim may receive slightly more than intermediate
claims, because the final claim picks up any tokens left over from the
truncation of earlier claims.  Over the full schedule the beneficiary still
receives at most `total_amount` in total.

---

## Rounding behavior

`vested_amount` uses integer (floor) division:

```
elapsed * total_amount / total_duration
```

Integer division truncates toward zero, so the result is always rounded
**down** to the nearest whole token unit (stroop / base unit).

### Consequences

1. **Dust accumulates until schedule completion.** At any intermediate
   timestamp the calculated vested amount may be slightly less than the
   exact pro-rata share. The "missing" fraction of a token — the *dust* —
   is not lost; it accumulates in the contract and becomes claimable only
   when `elapsed >= total_duration`, at which point `vested_amount` returns
   `total_amount` exactly.

2. **Small totals amplify the effect.** The maximum dust at any point is
   `total_duration - 1` base units. For a schedule with `total_amount = 1`
   and `total_duration = 100`, the vested amount is `0` for the first 99
   seconds and jumps to `1` only at `elapsed == 100`.

3. **This is intentional.** The contract never over-pays; every token
   locked at creation is eventually paid out in full.

### Worked example

Schedule: `total_amount = 99`, `total_duration = 100 s`, no cliff.

| elapsed (s) | exact pro-rata | `vested_amount` (integer) | dust |
|-------------|---------------|--------------------------|------|
| 0 | 0.00 | 0 | 0 |
| 1 | 0.99 | 0 | 0 |
| 50 | 49.50 | 49 | 0.5 |
| 99 | 98.01 | 98 | 0.99 |
| 100 | 99.00 | 99 *(returns `total_amount`)* | 0 |

At `elapsed = 50` the beneficiary can claim `49` tokens, not `49.5`.
The remaining `0.5` (truncated to `0` in integer arithmetic) is held in
the contract until the schedule completes.

### Integrator notes

- Poll `get_claimable` to obtain the exact claimable amount at the current
  ledger timestamp before calling `claim`.
- Do not assume `get_claimable` grows by exactly `total_amount / total_duration`
  per second; some seconds it may grow by 0.
- The final claim (at or after `start_time + total_duration`) always returns
  whatever remains in the schedule, guaranteeing no token is permanently stuck.

---

## Rounding behavior

`vested_amount` uses integer (floor) division:

```
elapsed * total_amount / total_duration
```

Integer division truncates toward zero, so the result is always rounded
**down** to the nearest whole token unit (stroop / base unit).

### Consequences

1. **Dust accumulates until schedule completion.** At any intermediate
   timestamp the calculated vested amount may be slightly less than the
   exact pro-rata share. The "missing" fraction of a token — the *dust* —
   is not lost; it accumulates in the contract and becomes claimable only
   when `elapsed >= total_duration`, at which point `vested_amount` returns
   `total_amount` exactly.

2. **Small totals amplify the effect.** The maximum dust at any point is
   `total_duration - 1` base units. For a schedule with `total_amount = 1`
   and `total_duration = 100`, the vested amount is `0` for the first 99
   seconds and jumps to `1` only at `elapsed == 100`.

3. **This is intentional.** The contract never over-pays; every token
   locked at creation is eventually paid out in full.

### Worked example

Schedule: `total_amount = 99`, `total_duration = 100 s`, no cliff.

| elapsed (s) | exact pro-rata | `vested_amount` (integer) | dust |
|-------------|---------------|--------------------------|------|
| 0 | 0.00 | 0 | 0 |
| 1 | 0.99 | 0 | 0 |
| 50 | 49.50 | 49 | 0.5 |
| 99 | 98.01 | 98 | 0.99 |
| 100 | 99.00 | 99 *(returns `total_amount`)* | 0 |

At `elapsed = 50` the beneficiary can claim `49` tokens, not `49.5`.
The remaining `0.5` (truncated to `0` in integer arithmetic) is held in
the contract until the schedule completes.

### Integrator notes

- Poll `get_claimable` to obtain the exact claimable amount at the current
  ledger timestamp before calling `claim`.
- Do not assume `get_claimable` grows by exactly `total_amount / total_duration`
  per second; some seconds it may grow by 0.
- The final claim (at or after `start_time + total_duration`) always returns
  whatever remains in the schedule, guaranteeing no token is permanently stuck.

---

## Rounding behavior

`vested_amount` uses integer (floor) division:

```
elapsed * total_amount / total_duration
```

Integer division truncates toward zero, so the result is always rounded
**down** to the nearest whole token unit (stroop / base unit).

### Consequences

1. **Dust accumulates until schedule completion.** At any intermediate
   timestamp the calculated vested amount may be slightly less than the
   exact pro-rata share. The "missing" fraction of a token — the *dust* —
   is not lost; it accumulates in the contract and becomes claimable only
   when `elapsed >= total_duration`, at which point `vested_amount` returns
   `total_amount` exactly.

2. **Small totals amplify the effect.** The maximum dust at any point is
   `total_duration - 1` base units. For a schedule with `total_amount = 1`
   and `total_duration = 100`, the vested amount is `0` for the first 99
   seconds and jumps to `1` only at `elapsed == 100`.

3. **This is intentional.** The contract never over-pays; every token
   locked at creation is eventually paid out in full.

### Worked example

Schedule: `total_amount = 99`, `total_duration = 100 s`, no cliff.

| elapsed (s) | exact pro-rata | `vested_amount` (integer) | dust |
|-------------|---------------|--------------------------|------|
| 0 | 0.00 | 0 | 0 |
| 1 | 0.99 | 0 | 0 |
| 50 | 49.50 | 49 | 0.5 |
| 99 | 98.01 | 98 | 0.99 |
| 100 | 99.00 | 99 *(returns `total_amount`)* | 0 |

At `elapsed = 50` the beneficiary can claim `49` tokens, not `49.5`.
The remaining `0.5` (truncated to `0` in integer arithmetic) is held in
the contract until the schedule completes.

### Integrator notes

- Poll `get_claimable` to obtain the exact claimable amount at the current
  ledger timestamp before calling `claim`.
- Do not assume `get_claimable` grows by exactly `total_amount / total_duration`
  per second; some seconds it may grow by 0.
- The final claim (at or after `start_time + total_duration`) always returns
  whatever remains in the schedule, guaranteeing no token is permanently stuck.

---

## Rounding behavior

`vested_amount` uses integer (floor) division:

```
elapsed * total_amount / total_duration
```

Integer division truncates toward zero, so the result is always rounded
**down** to the nearest whole token unit (stroop / base unit).

### Consequences

1. **Dust accumulates until schedule completion.** At any intermediate
   timestamp the calculated vested amount may be slightly less than the
   exact pro-rata share. The "missing" fraction of a token — the *dust* —
   is not lost; it accumulates in the contract and becomes claimable only
   when `elapsed >= total_duration`, at which point `vested_amount` returns
   `total_amount` exactly.

2. **Small totals amplify the effect.** The maximum dust at any point is
   `total_duration - 1` base units. For a schedule with `total_amount = 1`
   and `total_duration = 100`, the vested amount is `0` for the first 99
   seconds and jumps to `1` only at `elapsed == 100`.

3. **This is intentional.** The contract never over-pays; every token
   locked at creation is eventually paid out in full.

### Worked example

Schedule: `total_amount = 99`, `total_duration = 100 s`, no cliff.

| elapsed (s) | exact pro-rata | `vested_amount` (integer) | dust |
|-------------|---------------|--------------------------|------|
| 0 | 0.00 | 0 | 0 |
| 1 | 0.99 | 0 | 0 |
| 50 | 49.50 | 49 | 0.5 |
| 99 | 98.01 | 98 | 0.99 |
| 100 | 99.00 | 99 *(returns `total_amount`)* | 0 |

At `elapsed = 50` the beneficiary can claim `49` tokens, not `49.5`.
The remaining `0.5` (truncated to `0` in integer arithmetic) is held in
the contract until the schedule completes.

### Integrator notes

- Poll `get_claimable` to obtain the exact claimable amount at the current
  ledger timestamp before calling `claim`.
- Do not assume `get_claimable` grows by exactly `total_amount / total_duration`
  per second; some seconds it may grow by 0.
- The final claim (at or after `start_time + total_duration`) always returns
  whatever remains in the schedule, guaranteeing no token is permanently stuck.

---

## Rounding behavior

`vested_amount` uses integer (floor) division:

```
elapsed * total_amount / total_duration
```

Integer division truncates toward zero, so the result is always rounded
**down** to the nearest whole token unit (stroop / base unit).

### Consequences

1. **Dust accumulates until schedule completion.** At any intermediate
   timestamp the calculated vested amount may be slightly less than the
   exact pro-rata share. The "missing" fraction of a token — the *dust* —
   is not lost; it accumulates in the contract and becomes claimable only
   when `elapsed >= total_duration`, at which point `vested_amount` returns
   `total_amount` exactly.

2. **Small totals amplify the effect.** The maximum dust at any point is
   `total_duration - 1` base units. For a schedule with `total_amount = 1`
   and `total_duration = 100`, the vested amount is `0` for the first 99
   seconds and jumps to `1` only at `elapsed == 100`.

3. **This is intentional.** The contract never over-pays; every token
   locked at creation is eventually paid out in full.

### Worked example

Schedule: `total_amount = 99`, `total_duration = 100 s`, no cliff.

| elapsed (s) | exact pro-rata | `vested_amount` (integer) | dust |
|-------------|---------------|--------------------------|------|
| 0 | 0.00 | 0 | 0 |
| 1 | 0.99 | 0 | 0 |
| 50 | 49.50 | 49 | 0.5 |
| 99 | 98.01 | 98 | 0.99 |
| 100 | 99.00 | 99 *(returns `total_amount`)* | 0 |

At `elapsed = 50` the beneficiary can claim `49` tokens, not `49.5`.
The remaining `0.5` (truncated to `0` in integer arithmetic) is held in
the contract until the schedule completes.

### Integrator notes

- Poll `get_claimable` to obtain the exact claimable amount at the current
  ledger timestamp before calling `claim`.
- Do not assume `get_claimable` grows by exactly `total_amount / total_duration`
  per second; some seconds it may grow by 0.
- The final claim (at or after `start_time + total_duration`) always returns
  whatever remains in the schedule, guaranteeing no token is permanently stuck.

---

## Data Types

### `VestingSchedule`

| Field | Type |
|-------|------|
| `id` | `u64` |
| `beneficiary` | `Address` |
| `token` | `Address` |
| `total_amount` | `i128` |
| `claimed_amount` | `i128` |
| `start_time` | `u64` |
| `cliff_duration` | `u64` |
| `total_duration` | `u64` |
| `status` | `ScheduleStatus` |

### `ScheduleStatus`

`Active` | `Revoked` | `Completed`

---

## Panic conditions

The tables below list every `panic_with_error!` call in the contract source.
Each row shows the function that raises it, the stable error code (from the
`VestingError` enum), and the condition that triggers it.

### `create_schedule` / `batch_create_schedule`

| Error code | `VestingError` variant | Triggering condition |
|:----------:|------------------------|----------------------|
| 9 | `ContractIsPaused` | Contract is paused (`pause()` was called and `unpause()` was not) |
| 1 | `AmountMustBePositive` | `params.total_amount <= 0` |
| 2 | `DurationMustBePositive` | `params.total_duration == 0` |
| 3 | `CliffExceedsDuration` | `params.cliff_duration > params.total_duration` |
| 4 | `StartPlusCliffOverflow` | `params.start_time + params.cliff_duration` overflows `u64` |
| 5 | `StartPlusDurationOverflow` | `params.start_time + params.total_duration` overflows `u64` |

`batch_create_schedule` additionally raises:

| Error code | `VestingError` variant | Triggering condition |
|:----------:|------------------------|----------------------|
| 10 | `BatchEmpty` | The `params` vector is empty |

### `claim`

| Error code | `VestingError` variant | Triggering condition |
|:----------:|------------------------|----------------------|
| 9 | `ContractIsPaused` | Contract is paused |
| 6 | `ScheduleNotFound` | No schedule exists with the given `schedule_id` |
| 7 | `ScheduleNotActive` | Schedule status is `Revoked` or `Completed` |
| 8 | `NothingToClaim` | `vested_amount(now) - claimed_amount <= 0` |

### `revoke`

| Error code | `VestingError` variant | Triggering condition |
|:----------:|------------------------|----------------------|
| 6 | `ScheduleNotFound` | No schedule exists with the given `schedule_id` |
| 7 | `ScheduleNotActive` | Schedule status is already `Revoked` or `Completed` |

### `transfer_beneficiary`

| Error code | `VestingError` variant | Triggering condition |
|:----------:|------------------------|----------------------|
| 9 | `ContractIsPaused` | Contract is paused |
| 6 | `ScheduleNotFound` | No schedule exists with the given `schedule_id` |
| 7 | `ScheduleNotActive` | Schedule status is `Revoked` or `Completed` |

### `update_beneficiary`

| Error code | `VestingError` variant | Triggering condition |
|:----------:|------------------------|----------------------|
| 6 | `ScheduleNotFound` | No schedule exists with the given `schedule_id` |
| 7 | `ScheduleNotActive` | Schedule status is already `Revoked` or `Completed` |
| 12 | `CliffAlreadyReached` | Current ledger timestamp ≥ `start_time + cliff_duration` |

### `pause` / `unpause` / `transfer_admin`

These functions panic with a Rust `expect` (not `VestingError`) when the
contract has not been initialised (i.e., the `ADMIN` storage key is missing):

| Panic message | Function | Triggering condition |
|---------------|----------|----------------------|
| `"not initialized"` | `transfer_admin`, `get_admin` | `ADMIN` key absent from instance storage |

Admin-only functions (`pause`, `unpause`, `transfer_admin`, `create_schedule`,
`revoke`, `update_beneficiary`) will also panic if the required authorization is
not satisfied (`require_auth` failure), which the Soroban host surfaces as an auth
error rather than a contract-level panic string.

### Read-only getters

| Error code | `VestingError` variant | Function | Triggering condition |
|:----------:|------------------------|----------|----------------------|
| 6 | `ScheduleNotFound` | `get_schedule`, `get_claimable`, `get_unvested_amount`, `get_claimed_by_beneficiary` | `schedule_id` does not exist |

---

## Error Reference

See [docs/error-reference.md](../../docs/error-reference.md) for a consolidated
table of every panic and typed error across all three contracts.
