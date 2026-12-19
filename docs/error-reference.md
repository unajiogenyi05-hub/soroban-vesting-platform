# Error Reference

All typed errors the vesting contract can return are listed below. Soroban
encodes them as `Error(Contract, #<code>)` so clients can match on the numeric
code without parsing strings.

Errors from the token and multisig contracts are documented in their own
READMEs.

## Vesting contract errors

| Code | Variant | Triggered by |
|------|---------|--------------|
| 1 | `AmountMustBePositive` | `create_schedule`, `batch_create_schedule` — `total_amount ≤ 0` |
| 2 | `DurationMustBePositive` | `create_schedule`, `batch_create_schedule` — `total_duration == 0` |
| 3 | `CliffExceedsDuration` | `create_schedule`, `batch_create_schedule` — `cliff_duration > total_duration` |
| 4 | `StartPlusCliffOverflow` | `create_schedule`, `batch_create_schedule` — `start_time + cliff_duration` overflows `u64` |
| 5 | `StartPlusDurationOverflow` | `create_schedule`, `batch_create_schedule` — `start_time + total_duration` overflows `u64` |
| 6 | `ScheduleNotFound` | Any function that loads a schedule by ID — ID does not exist |
| 7 | `ScheduleNotActive` | `claim`, `revoke`, `transfer_beneficiary`, `update_beneficiary`, `cancel_schedule` — schedule status is not `Active` |
| 8 | `NothingToClaim` | `claim` — vested amount equals already-claimed amount |
| 9 | `ContractIsPaused` | `create_schedule`, `batch_create_schedule`, `claim` — contract is paused |
| 10 | `BatchEmpty` | `batch_create_schedule` — empty `params` vector |
| 11 | `ScheduleNotStarted` | `cancel_schedule` — `now >= start_time` (schedule has already started; use `revoke` instead) |
| 12 | `CliffAlreadyReached` | `update_beneficiary` — cliff timestamp (`start_time + cliff_duration`) has already been passed |

## Matching errors in client code

Soroban SDK clients receive a `ScError` value. To branch on a specific code:

```javascript
// stellar-sdk (JavaScript)
import { xdr } from '@stellar/stellar-sdk';

try {
  await tx.simulate();
} catch (e) {
  if (e.message.includes('Error(Contract, #7)')) {
    // ScheduleNotActive — schedule is Revoked or Completed
  }
}
```

```rust
// soroban-sdk (Rust test)
let err = client
    .try_claim(&schedule_id)
    .unwrap_err()
    .unwrap();
assert_eq!(err, soroban_sdk::Error::from_contract_error(7));
```
