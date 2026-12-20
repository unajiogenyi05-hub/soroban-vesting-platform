# Error Reference

Consolidated reference for every panic message and typed error across all three
contracts. Useful for contributors diagnosing on-chain failures and for
integrators mapping error codes to user-facing messages.

Each contract uses `#[contracterror]` for structured errors (returned as a
stable `u32` code) and `panic!` for logic guards that do not warrant a typed
variant. Both are listed below.

---

## Vesting Contract (`contracts/vesting`)

### Typed errors (`VestingError`)

| Code | Variant | Function(s) | Cause |
|------|---------|-------------|-------|
| 1 | `AmountMustBePositive` | `create_schedule`, `batch_create_schedule` | `total_amount` is zero or negative |
| 2 | `DurationMustBePositive` | `create_schedule`, `batch_create_schedule` | `total_duration` is zero |
| 3 | `CliffExceedsDuration` | `create_schedule`, `batch_create_schedule` | `cliff_duration > total_duration` |
| 4 | `StartPlusCliffOverflow` | `create_schedule`, `batch_create_schedule` | `start_time + cliff_duration` would overflow `u64` |
| 5 | `StartPlusDurationOverflow` | `create_schedule`, `batch_create_schedule` | `start_time + total_duration` would overflow `u64` |
| 6 | `ScheduleNotFound` | `claim`, `revoke`, `cancel_schedule`, `get_schedule`, `get_claimable`, `get_claimable_at`, `get_vesting_progress`, `get_claimed_by_beneficiary`, `is_claimable`, `get_unvested_amount`, `time_until_fully_vested`, `is_fully_vested`, `schedule_exists`, `update_beneficiary` | No schedule exists with the given ID |
| 7 | `ScheduleNotActive` | `revoke`, `cancel_schedule`, `transfer_beneficiary`, `update_beneficiary` | Schedule is already `Revoked`, `Completed`, or `Cancelled` |
| 8 | `NothingToClaim` | `claim` | Vested minus claimed is zero or negative |
| 9 | `ContractIsPaused` | `create_schedule`, `batch_create_schedule`, `claim` | Contract is paused |
| 10 | `BatchEmpty` | `batch_create_schedule` | Input `params` vector is empty |
| 11 | `ScheduleNotStarted` | `cancel_schedule` | `now >= start_time`; schedule has already started (use `revoke` instead) |
| 12 | `CliffAlreadyReached` | `update_beneficiary` | `now >= start_time + cliff_duration`; tokens may already be claimable by the current beneficiary |

### String panics

| Panic message | Function | Cause |
|---------------|----------|-------|
| `"schedule is not active"` | `claim` | Schedule status is not `Active` |
| `"not initialized"` | `transfer_admin`, `get_admin`, `is_admin` | `ADMIN` key missing from instance storage (constructor not run) |

---

## Token Contract (`contracts/token`)

### Typed errors (`TokenError`)

| Code | Variant | Function(s) | Cause |
|------|---------|-------------|-------|
| 1 | `DecimalsTooLarge` | `__constructor` | `decimals > 18` |
| 2 | `AmountMustBePositive` | `mint`, `burn`, `transfer`, `transfer_from` | `amount <= 0` |
| 3 | `AmountCannotBeNegative` | `approve` | `amount < 0` |
| 4 | `InsufficientBalance` | `burn`, `transfer`, `transfer_from` | Caller balance is less than the requested amount |
| 5 | `AllowanceExceeded` | `transfer_from` | Spender's allowance for `from` is less than `amount` |
| 6 | `TokenIsPaused` | `mint`, `burn`, `transfer`, `transfer_from`, `approve` | Contract is paused |
| 7 | `BalanceOverflow` | `mint` (via `_mint`) | Per-account balance would overflow `i128` |
| 8 | `TotalSupplyOverflow` | `mint` (via `_mint`) | Total supply would overflow `i128` |
| 9 | `NotInitialized` | `name`, `symbol`, `admin`, `require_admin`, `require_not_paused` | Required storage key is missing (constructor not run) |

### String panics

| Panic message | Function | Cause |
|---------------|----------|-------|
| `"not initialized"` | `transfer_admin` | `ADMIN` key missing from instance storage |

---

## Multisig Contract (`contracts/multisig`)

### String panics

The multisig contract uses only string `panic!` messages (no `#[contracterror]`).

| Panic message | Function | Cause |
|---------------|----------|-------|
| `"need at least one owner"` | `__constructor` | `owners` vector is empty |
| `"invalid threshold"` | `__constructor`, `internal_update_threshold` | `threshold` is 0 or greater than the owner count |
| `"proposal not found"` | `confirm`, `revoke_confirmation`, `execute`, `cancel` | No proposal exists with the given ID |
| `"proposal not pending"` | `confirm`, `revoke_confirmation`, `execute`, `cancel` | Proposal status is `Executed` or `Cancelled` |
| `"already confirmed"` | `confirm` | Caller has already confirmed this proposal |
| `"not confirmed"` | `revoke_confirmation` | Caller has not confirmed this proposal |
| `"not enough confirmations"` | `execute` | `confirmation_count < threshold` |
| `"only proposer can cancel"` | `cancel` | Caller is not the original proposer |
| `"not an owner"` | `submit`, `confirm`, `revoke_confirmation`, `cancel`, `require_owner`, `internal_remove_owner` | Address is not in the current owner set |
| `"already an owner"` | `internal_add_owner` (via `execute`) | Address being added is already an owner |
| `"cannot remove: would breach threshold"` | `internal_remove_owner` (via `execute`) | Owner count would fall to or below `threshold` after removal |
| `"not found"` | `get_proposal`, `is_executable` | Proposal ID does not exist in persistent storage |

---

## Notes

- **`panic_with_error!` vs `panic!`**: `panic_with_error!` encodes the typed
  error code into the WASM trap value, allowing Soroban clients to match the
  `u32` code without parsing strings. Plain `panic!` produces a string message
  that appears in the transaction's diagnostic events.
- **Error code stability**: Typed `#[contracterror]` codes are assigned
  explicitly via `#[repr(u32)]`. They must not be renumbered between contract
  upgrades because on-chain clients may depend on the numeric value.
- **Guards vs typed errors**: Logic guards on internal invariants (e.g.
  `"proposal not pending"`) intentionally remain plain panics rather than typed
  codes — they are caught early in development and are not part of the client
  API surface.
