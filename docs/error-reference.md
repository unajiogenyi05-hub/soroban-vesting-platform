# Error Reference

Every typed error code the Token, Vesting, and Multisig contracts can return.
Errors are defined with `#[contracterror]`, which maps each variant to a stable
`u32` code that Soroban clients can match on without parsing string messages.

The tables below are derived directly from the `panic_with_error!` call sites
in each contract's `src/lib.rs`. Functions not listed for a given code cannot
raise it. Functions that use a plain `panic!` string (not a typed error code)
are noted separately at the end of each section.

---

## Token (`contracts/token/src/lib.rs`)

| Code | Variant | Triggered by | Condition |
|:----:|---------|--------------|-----------|
| 1 | `DecimalsTooLarge` | `__constructor` | `decimals > 18` |
| 2 | `AmountMustBePositive` | `mint`, `burn`, `transfer`, `transfer_from` | `amount <= 0` |
| 3 | `AmountCannotBeNegative` | `approve` | `amount < 0` |
| 4 | `InsufficientBalance` | `burn`, `transfer`, `transfer_from` | Caller balance less than requested amount |
| 5 | `AllowanceExceeded` | `transfer_from` | Spender allowance less than requested amount |
| 6 | `TokenIsPaused` | `mint`, `burn`, `transfer`, `transfer_from`, `approve` | Contract is paused |
| 7 | `BalanceOverflow` | `mint` | Recipient's balance would overflow `i128` |
| 8 | `TotalSupplyOverflow` | `mint` | Total supply would overflow `i128` |
| 9 | `NotInitialized` | `name`, `symbol`, `decimals`, `admin` | Required storage key absent (contract not deployed correctly) |

---

## Vesting (`contracts/vesting/src/lib.rs`)

| Code | Variant | Triggered by | Condition |
|:----:|---------|--------------|-----------|
| 1 | `AmountMustBePositive` | `create_schedule`, `batch_create_schedule` | `params.total_amount <= 0` |
| 2 | `DurationMustBePositive` | `create_schedule`, `batch_create_schedule` | `params.total_duration == 0` |
| 3 | `CliffExceedsDuration` | `create_schedule`, `batch_create_schedule` | `params.cliff_duration > params.total_duration` |
| 4 | `StartPlusCliffOverflow` | `create_schedule`, `batch_create_schedule` | `params.start_time + params.cliff_duration` overflows `u64` |
| 5 | `StartPlusDurationOverflow` | `create_schedule`, `batch_create_schedule` | `params.start_time + params.total_duration` overflows `u64` |
| 6 | `ScheduleNotFound` | `claim`, `revoke`, `cancel_schedule`, `transfer_beneficiary`, `get_schedule`, `get_claimable`, `get_claimable_at`, `get_unvested_amount`, `get_claimed_by_beneficiary`, `is_claimable`, `time_until_fully_vested` | `schedule_id` does not exist in storage |
| 7 | `ScheduleNotActive` | `claim`, `revoke`, `cancel_schedule`, `transfer_beneficiary` | Schedule status is not `Active` (already `Revoked`, `Completed`, or `Cancelled`) |
| 8 | `NothingToClaim` | `claim` | `vested_amount(now) - claimed_amount <= 0` |
| 9 | `ContractIsPaused` | `create_schedule`, `batch_create_schedule`, `claim`, `transfer_beneficiary` | Contract is paused |
| 10 | `BatchEmpty` | `batch_create_schedule` | The `params` vector is empty |
| 11 | `ScheduleNotStarted` | `cancel_schedule` | `now >= start_time` — schedule has already started; use `revoke` instead |

> **Note:** `schedule_exists` returns a `bool` and never panics. It is not
> listed in the `ScheduleNotFound` row because it performs a safe probe
> (`get::<_, VestingSchedule>(...).is_some()`) with no `unwrap_or_else`.

### Untyped panics in the vesting contract

`claim` uses a plain `panic!("schedule is not active")` rather than
`panic_with_error!(VestingError::ScheduleNotActive)` for the schedule-status
check. Clients that need to distinguish this case by error code should treat
it as `ScheduleNotActive` (code 7) in intent; the string message will be
visible in the transaction result.

### Auth-level panics

`pause`, `unpause`, `transfer_admin`, `create_schedule`, `revoke`,
`cancel_schedule`, and `transfer_beneficiary` will produce an auth error (not
a `VestingError`) if the required `require_auth()` call is not satisfied.
These are surfaced by the Soroban host, not by the contract's error enum.

`get_admin` and functions that call it internally (`transfer_admin`) will
`expect("not initialized")` if the `ADMIN` storage key is missing — this
should not occur in practice after a correct deployment.

---

## Multisig (`contracts/multisig/src/lib.rs`)

The multisig contract does not use `#[contracterror]`. All error conditions
are reported via plain `panic!` string messages. The table below maps each
message to its call site.

| Panic message | Triggered by | Condition |
|---------------|--------------|-----------|
| `"need at least one owner"` | `__constructor` | `owners` vector is empty |
| `"invalid threshold"` | `__constructor`, `execute` (UpdateThreshold action) | `threshold == 0` or `threshold > owners.len()` |
| `"proposal not pending"` | `confirm`, `revoke_confirmation`, `execute`, `cancel` | Proposal status is not `Pending` (already `Executed` or `Cancelled`) |
| `"already confirmed"` | `confirm` | `owner` has already confirmed this proposal |
| `"not confirmed"` | `revoke_confirmation` | `owner` has not confirmed this proposal |
| `"not enough confirmations"` | `execute` | `confirmation_count < threshold` |
| `"only proposer can cancel"` | `cancel` | Caller is not the original proposer |
| `"not an owner"` | `submit`, `confirm`, `revoke_confirmation`, `execute` (AddOwner/RemoveOwner via `internal_add_owner` / `internal_remove_owner`) | Address is not in the current owner set |
| `"already an owner"` | `execute` (AddOwner action via `internal_add_owner`) | Address is already an owner |
| `"cannot remove: would breach threshold"` | `execute` (RemoveOwner action via `internal_remove_owner`) | Removing the owner would make `owners.len() < threshold` |

---

## See also

- [docs/events.md](events.md) — event topics and payloads for all three contracts
- Each contract's README for per-function panic tables:
  - [contracts/vesting/README.md](../contracts/vesting/README.md)
  - [contracts/token/README.md](../contracts/token/README.md)
  - [contracts/multisig/README.md](../contracts/multisig/README.md)
