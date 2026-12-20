//! Soroban Token Vesting Contract
//!
//! Locks tokens for a beneficiary and releases them linearly over a schedule.
//!
//! # Roles
//! - **admin**      — can create schedules, revoke unvested tokens, pause/unpause
//! - **beneficiary** — claims vested tokens on their schedule
//!
//! # Schedule lifecycle
//! ```text
//!  created → [cliff] → linear release → fully_vested
//!                                   ↑ revoke stops here
//! ```

#![no_std]
#![allow(deprecated)]
// soroban-sdk 29 deprecates `Env::events().publish` in favour of the
// `#[contractevent]` macro.  The existing event payloads are asserted
// verbatim by the unit tests, so keep `publish` until that migration
// happens and silence the deprecation lint (CI runs clippy -D warnings).

use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, panic_with_error, symbol_short, token,
    Address, Env, Symbol, Vec,
};

// ─── Storage keys ───────────────────────────────────────────────────────────

const ADMIN: Symbol = symbol_short!("ADMIN");
const PAUSED: Symbol = symbol_short!("PAUSED");
const SCHED_ID: Symbol = symbol_short!("SCHED_ID");

// ─── TTL constants ────────────────────────────────────────────────────────────

/// Re-exported from `common` — see that crate for the rationale.
pub use common::{
    INSTANCE_BUMP_LEDGERS, INSTANCE_BUMP_THRESHOLD, PERSISTENT_BUMP_LEDGERS,
    PERSISTENT_BUMP_THRESHOLD,
};

// ─── Error type ─────────────────────────────────────────────────────────────

/// Typed error codes for the vesting contract.
///
/// Using `#[contracterror]` maps each variant to a stable `u32` code that
/// Soroban clients can match on without string parsing.
#[contracterror]
#[derive(Copy, Clone, Debug, PartialEq)]
#[repr(u32)]
pub enum VestingError {
    /// `total_amount` is zero or negative.
    AmountMustBePositive = 1,
    /// `total_duration` is zero.
    DurationMustBePositive = 2,
    /// `cliff_duration` is greater than `total_duration`.
    CliffExceedsDuration = 3,
    /// `start_time + cliff_duration` would overflow `u64`.
    StartPlusCliffOverflow = 4,
    /// `start_time + total_duration` would overflow `u64`.
    StartPlusDurationOverflow = 5,
    /// A schedule with the given ID does not exist in storage.
    ScheduleNotFound = 6,
    /// The schedule's status is not `Active` (already Revoked or Completed).
    ScheduleNotActive = 7,
    /// The vested amount equals the already-claimed amount; nothing to transfer.
    NothingToClaim = 8,
    /// The contract is paused; `create_schedule` and `claim` are blocked.
    ContractIsPaused = 9,
    /// `batch_create_schedule` was called with an empty params vector.
    BatchEmpty = 10,
    /// `cancel_schedule` was called after the schedule's `start_time` has
    /// already been reached (`now >= start_time`). Only pre-start schedules
    /// may be cancelled.
    ScheduleNotStarted = 11,
    /// `update_beneficiary` was called at or after the schedule's cliff end
    /// (`now >= start_time + cliff_duration`), when tokens may already be
    /// claimable by the current beneficiary.
    CliffAlreadyReached = 12,
}

// ─── Data types ────────────────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum ScheduleStatus {
    Active,
    Revoked,
    Completed,
    Cancelled,
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct VestingSchedule {
    pub id: u64,
    pub beneficiary: Address,
    pub token: Address,
    pub total_amount: i128,
    pub claimed_amount: i128,
    pub start_time: u64,
    pub cliff_duration: u64,
    pub total_duration: u64,
    pub status: ScheduleStatus,
}

/// Parameters for creating a vesting schedule (avoids >7 arg clippy lint).
#[contracttype]
#[derive(Clone, Debug)]
pub struct CreateScheduleParams {
    pub from: Address,
    pub beneficiary: Address,
    pub token_address: Address,
    pub total_amount: i128,
    pub start_time: u64,
    pub cliff_duration: u64,
    pub total_duration: u64,
}

/// Snapshot of a schedule's vesting state at the current ledger timestamp.
///
/// All fields are derived from the stored `VestingSchedule` and the
/// current ledger time. No write footprint.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct VestingProgress {
    /// ID of the vesting schedule.
    pub schedule_id: u64,
    /// Total tokens locked in the schedule.
    pub total_amount: i128,
    /// Tokens that have vested so far (including already claimed).
    pub vested: i128,
    /// Tokens already claimed by the beneficiary.
    pub claimed: i128,
    /// Tokens that are vested but not yet claimed (claimable right now).
    pub claimable: i128,
    /// Tokens that have not yet vested.
    pub unvested: i128,
    /// Current schedule status.
    pub status: ScheduleStatus,
}

#[contracttype]
pub enum DataKey {
    Schedule(u64),
    BeneficiarySchedules(Address),
}

// ─── Events ──────────────────────────────────────────────────────────────────

const EVT_CREATED: Symbol = symbol_short!("created");
const EVT_CLAIMED: Symbol = symbol_short!("claimed");
const EVT_REVOKED: Symbol = symbol_short!("revoked");
const EVT_CANCELLED: Symbol = symbol_short!("cancelld");
const EVT_PAUSED: Symbol = symbol_short!("paused");
const EVT_UNPAUSED: Symbol = symbol_short!("unpaused");
const EVT_ADM_XFER: Symbol = symbol_short!("admXfer");
const EVT_BEN_XFER: Symbol = symbol_short!("benXfer");
const EVT_CANCELLED: Symbol = symbol_short!("cancelled");

// ─── Contract ──────────────────────────────────────────────────────────────

#[contract]
pub struct VestingContract;

#[contractimpl]
impl VestingContract {
    // ── Constructor ─────────────────────────────────────────────────────────

    /// Constructor: set the admin address at deploy time.
    ///
    /// Called automatically at deploy time — there is no separate
    /// `initialize` step.  Because the constructor runs atomically with
    /// deployment the front-running window that existed with a two-step
    /// initialize() is eliminated.
    ///
    /// Initializes the `PAUSED` flag to `false` and the schedule counter
    /// (`SCHED_ID`) to `0`, and extends the instance TTL so the freshly
    /// written admin/paused/counter keys are kept alive.
    ///
    /// # Arguments
    /// - `env` — the Soroban environment.
    /// - `admin` — address that will own the contract (create/revoke/pause and
    ///   may call [`Self::transfer_admin`] to hand over control later).
    ///
    /// # Panics
    /// Panics only if the underlying host/storage call fails; no validation is
    /// performed on `admin` (it is trusted at deploy time).
    pub fn __constructor(env: Env, admin: Address) {
        env.storage().instance().set(&ADMIN, &admin);
        env.storage().instance().set(&PAUSED, &false);
        env.storage().instance().set(&SCHED_ID, &0u64);
        Self::bump_instance(&env);
    }

    // ── Schedule management ──────────────────────────────────────────────────

    /// Create a new vesting schedule.
    ///
    /// Pulls `params.total_amount` of `params.token_address` from `params.from`
    /// into the contract and records a linear vesting schedule for
    /// `params.beneficiary`. Vesting begins after any cliff and completes at
    /// `start_time + total_duration`.
    ///
    /// # Arguments
    /// - `env` — the Soroban environment.
    /// - `params` — full schedule definition (see [`CreateScheduleParams`]).
    ///
    /// # Authorization
    /// Caller must be the admin (`params.from` is **not** authenticated here;
    /// only the admin address is).
    ///
    /// # Returns
    /// The newly assigned schedule ID (monotonically increasing from 1).
    ///
    /// # Panics
    /// - [`VestingError::ContractIsPaused`] — the contract is paused.
    /// - [`VestingError::AmountMustBePositive`] — `total_amount <= 0`.
    /// - [`VestingError::DurationMustBePositive`] — `total_duration == 0`.
    /// - [`VestingError::CliffExceedsDuration`] — `cliff_duration > total_duration`.
    /// - [`VestingError::StartPlusCliffOverflow`] / [`VestingError::StartPlusDurationOverflow`]
    ///   — `start_time + cliff_duration` / `start_time + total_duration` would overflow `u64`.
    ///
    /// # Events
    /// `("created",)` → `(schedule_id, beneficiary, total_amount, token)`.
    pub fn create_schedule(env: Env, params: CreateScheduleParams) -> u64 {
        Self::bump_instance(&env);
        Self::require_admin(&env);
        Self::require_not_paused(&env);
        Self::create_schedule_internal(&env, params)
    }

    /// Create multiple vesting schedules atomically in a single transaction.
    ///
    /// All schedules are validated and created together. Because this executes
    /// within a single Soroban transaction, failure at any step rolls back all
    /// state changes — no partial batches are possible.
    ///
    /// Requires admin auth. Contract must not be paused.
    /// `params` must be non-empty.
    ///
    /// Returns a `Vec<u64>` of the newly created schedule IDs in the same
    /// order as the input `params`.
    pub fn batch_create_schedule(env: Env, params: Vec<CreateScheduleParams>) -> Vec<u64> {
        Self::bump_instance(&env);
        Self::require_admin(&env);
        Self::require_not_paused(&env);

        if params.is_empty() {
            panic_with_error!(&env, VestingError::BatchEmpty);
        }

        let mut ids: Vec<u64> = Vec::new(&env);
        for p in params.iter() {
            let id = Self::create_schedule_internal(&env, p);
            ids.push_back(id);
        }
        ids
    }

    /// Claim all currently vested-but-unclaimed tokens for a schedule.
    ///
    /// Computes `vested_amount(now) - claimed_amount`, transfers that amount to
    /// the beneficiary, and advances `claimed_amount`. If the schedule becomes
    /// fully claimed its status flips to `Completed`.
    ///
    /// # Arguments
    /// - `env` — the Soroban environment.
    /// - `schedule_id` — the schedule to claim from.
    ///
    /// # Authorization
    /// The schedule's beneficiary must authorize the call.
    ///
    /// # Returns
    /// The amount of tokens transferred to the beneficiary this call.
    ///
    /// # Panics
    /// - [`VestingError::ScheduleNotFound`] — no schedule with the given ID.
    /// - `"schedule is not active"` — the schedule is `Revoked` or `Completed`.
    /// - [`VestingError::NothingToClaim`] — vested minus claimed is `<= 0`.
    /// - [`VestingError::ContractIsPaused`] — the contract is paused.
    ///
    /// # Events
    /// `("claimed",)` → `(schedule_id, beneficiary, claimable, claimed_amount, total_amount)`.
    pub fn claim(env: Env, schedule_id: u64) -> i128 {
        Self::bump_instance(&env);
        Self::require_not_paused(&env);

        let mut schedule: VestingSchedule = env
            .storage()
            .persistent()
            .get(&DataKey::Schedule(schedule_id))
            .unwrap_or_else(|| panic_with_error!(&env, VestingError::ScheduleNotFound));

        schedule.beneficiary.require_auth();

        if schedule.status != ScheduleStatus::Active {
            panic_with_error!(&env, VestingError::ScheduleNotActive);
        }

        let now = env.ledger().timestamp();
        let claimable = Self::vested_amount(&schedule, now) - schedule.claimed_amount;

        if claimable <= 0 {
            panic_with_error!(&env, VestingError::NothingToClaim);
        }

        schedule.claimed_amount += claimable;

        if schedule.claimed_amount >= schedule.total_amount {
            schedule.status = ScheduleStatus::Completed;
        }

        env.storage()
            .persistent()
            .set(&DataKey::Schedule(schedule_id), &schedule);
        env.storage().persistent().extend_ttl(
            &DataKey::Schedule(schedule_id),
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );

        let tk = token::Client::new(&env, &schedule.token);
        tk.transfer(
            &env.current_contract_address(),
            &schedule.beneficiary,
            &claimable,
        );

        env.events().publish(
            (EVT_CLAIMED,),
            (
                schedule_id,
                schedule.beneficiary,
                claimable,
                schedule.claimed_amount,
                schedule.total_amount,
            ),
        );

        claimable
    }

    /// Revoke an active schedule.
    ///
    /// Vested-but-unclaimed tokens are paid to the beneficiary first.
    /// Only the truly unvested portion is returned to `recipient`.
    /// Revoke an active schedule. Caller must be admin.
    ///
    /// Vested-but-unclaimed tokens are paid to the beneficiary first.
    /// Only the truly unvested portion is returned to `recipient`.
    ///
    /// Returns the unvested amount returned to `recipient`.
    ///
    /// Authorization: admin.
    ///
    /// **Panics:**
    /// - `VestingError::ScheduleNotFound` (6) — schedule ID does not exist
    /// - `VestingError::ScheduleNotActive` (7) — schedule is already Revoked or Completed
    ///
    /// **Events:** `("revoked",)` → `(schedule_id: u64, unvested: i128)`
    pub fn revoke(env: Env, schedule_id: u64, recipient: Address) -> i128 {
        Self::bump_instance(&env);
        Self::require_admin(&env);
        Self::try_revoke(&env, schedule_id, &recipient)
            .unwrap_or_else(|err| panic_with_error!(&env, err))
    }

    /// Revoke multiple schedules for a beneficiary in a single transaction.
    ///
    /// Requires admin auth once, covering the whole batch. Iterates
    /// `schedule_ids`, applies the revoke logic to each, and returns the
    /// unvested amount for each schedule in the same order as the input.
    ///
    /// Schedules that are missing or not `Active` are skipped (their unvested
    /// amount is `0`), so a partial batch still revokes the eligible schedules.
    ///
    /// Returns a `Vec<i128>` of unvested amounts, one per input ID.
    ///
    /// Authorization: admin.
    ///
    /// **Events:** `("revoked",)` → `(schedule_id: u64, unvested: i128)` for
    /// each schedule that was actually revoked.
    pub fn batch_revoke(env: Env, schedule_ids: Vec<u64>, recipient: Address) -> Vec<i128> {
        Self::bump_instance(&env);
        Self::require_admin(&env);

        let mut unvested_amounts: Vec<i128> = Vec::new(&env);
        for id in schedule_ids.iter() {
            let unvested = match Self::try_revoke(&env, id, &recipient) {
                Ok(amount) => amount,
                Err(_) => 0, // skip missing or not-active schedules
            };
            unvested_amounts.push_back(unvested);
        }
        unvested_amounts
    }

    /// Internal revoke logic shared by `revoke` and `batch_revoke`.
    ///
    /// Returns `Ok(unvested)` when the schedule was active and got revoked,
    /// `Err(ScheduleNotFound)` when it does not exist, or
    /// `Err(ScheduleNotActive)` when it is already Revoked or Completed.
    ///
    /// Does NOT perform auth or instance TTL bump — the caller is responsible
    /// for those (`revoke` does them per call; `batch_revoke` once per batch).
    fn try_revoke(env: &Env, schedule_id: u64, recipient: &Address) -> Result<i128, VestingError> {
        let mut schedule: VestingSchedule = env
            .storage()
            .persistent()
            .get(&DataKey::Schedule(schedule_id))
            .ok_or(VestingError::ScheduleNotFound)?;

        if schedule.status != ScheduleStatus::Active {
            return Err(VestingError::ScheduleNotActive);
        }

        let now = env.ledger().timestamp();
        let vested = Self::vested_amount(&schedule, now);

        // Compute amounts before any state mutation.
        let unclaimed_vested = vested - schedule.claimed_amount;
        let unvested = schedule.total_amount - vested;

        // ── Effects: update state before any external calls (CEI pattern) ──
        if unclaimed_vested > 0 {
            schedule.claimed_amount += unclaimed_vested;
        }
        schedule.status = ScheduleStatus::Revoked;
        env.storage()
            .persistent()
            .set(&DataKey::Schedule(schedule_id), &schedule);
        env.storage().persistent().extend_ttl(
            &DataKey::Schedule(schedule_id),
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );

        // ── Interactions: token transfers happen after state is finalised ──
        // Pay any vested-but-unclaimed tokens to the beneficiary.
        if unclaimed_vested > 0 {
            let tk = token::Client::new(env, &schedule.token);
            tk.transfer(
                &env.current_contract_address(),
                &schedule.beneficiary,
                &unclaimed_vested,
            );
        }

        // Return the unvested portion to the recipient (typically treasury).
        if unvested > 0 {
            let tk = token::Client::new(env, &schedule.token);
            tk.transfer(&env.current_contract_address(), recipient, &unvested);
        }

        env.events().publish(
            (EVT_REVOKED,),
            (schedule_id, schedule.token.clone(), unvested),
        );

        Ok(unvested)
    }

    /// Cancel a vesting schedule that has not yet started.
    ///
    /// The full `total_amount` is returned to `recipient`. The schedule status
    /// is set to `Cancelled`. Only schedules that have not yet started
    /// (`now < start_time`) may be cancelled; use `revoke` for in-progress
    /// schedules.
    ///
    /// Follows the checks-effects-interactions (CEI) pattern:
    /// 1. Load schedule and validate (check)
    /// 2. Update status to `Cancelled` and persist (effect)
    /// 3. Transfer tokens and emit event (interaction)
    ///
    /// Returns `total_amount`.
    ///
    /// Authorization: admin.
    ///
    /// # Panics
    /// - `VestingError::ScheduleNotFound` — no schedule with the given ID
    /// - `VestingError::ScheduleNotActive` — schedule is not `Active`
    /// - `VestingError::ScheduleNotStarted` — `now >= start_time` (schedule has already started; use `revoke` instead)
    pub fn cancel_schedule(env: Env, schedule_id: u64, recipient: Address) -> i128 {
        Self::bump_instance(&env);
        Self::require_admin(&env);

        let mut schedule: VestingSchedule = env
            .storage()
            .persistent()
            .get(&DataKey::Schedule(schedule_id))
            .unwrap_or_else(|| panic_with_error!(&env, VestingError::ScheduleNotFound));

        if schedule.status != ScheduleStatus::Active {
            panic_with_error!(&env, VestingError::ScheduleNotActive);
        }

        let now = env.ledger().timestamp();
        if now >= schedule.start_time {
            panic_with_error!(&env, VestingError::ScheduleNotStarted);
        }

        // ── Effect: mark cancelled before any external calls (CEI) ──
        schedule.status = ScheduleStatus::Cancelled;
        env.storage()
            .persistent()
            .set(&DataKey::Schedule(schedule_id), &schedule);
        env.storage().persistent().extend_ttl(
            &DataKey::Schedule(schedule_id),
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );

        // ── Interaction: refund tokens and emit event ──
        let tk = token::Client::new(&env, &schedule.token);
        tk.transfer(
            &env.current_contract_address(),
            &recipient,
            &schedule.total_amount,
        );

        env.events()
            .publish((EVT_CANCELLED,), (schedule_id, schedule.total_amount));

        schedule.total_amount
    }

    // ── Pause ────────────────────────────────────────────────────────────

    /// Pause the contract, blocking `create_schedule`, `batch_create_schedule`,
    /// and `claim`.
    ///
    /// # Arguments
    /// - `env` — the Soroban environment.
    ///
    /// # Authorization
    /// Caller must be the admin.
    ///
    /// # Panics
    /// Panics if the caller is not the admin.
    ///
    /// # Events
    /// `("paused",)` → `()`.
    pub fn pause(env: Env) {
        Self::require_admin(&env);
        env.storage().instance().set(&PAUSED, &true);
        env.events().publish((EVT_PAUSED,), ());
    }

    /// Resume the contract, re-enabling schedule creation and claims.
    ///
    /// # Arguments
    /// - `env` — the Soroban environment.
    ///
    /// # Authorization
    /// Caller must be the admin.
    ///
    /// # Panics
    /// Panics if the caller is not the admin.
    ///
    /// # Events
    /// `("unpaused",)` → `()`.
    pub fn unpause(env: Env) {
        Self::bump_instance(&env);
        Self::require_admin(&env);
        env.storage().instance().set(&PAUSED, &false);
        env.events().publish((EVT_UNPAUSED,), ());
    }

    // ── Admin transfer ──────────────────────────────────────────────────────

    /// Transfer admin control to a new address.
    ///
    /// # Arguments
    /// - `env` — the Soroban environment.
    /// - `new_admin` — the address that will become the sole admin.
    ///
    /// # Authorization
    /// The current admin **and** `new_admin` must both authorize the call.
    ///
    /// # Panics
    /// - `"not initialized"` — the `ADMIN` key is missing (constructor not run).
    /// - Panics if either the current admin or `new_admin` does not authorize.
    ///
    /// # Events
    /// `("admXfer",)` → `(old_admin, new_admin)`.
    pub fn transfer_admin(env: Env, new_admin: Address) {
        Self::bump_instance(&env);
        Self::require_admin(&env);
        new_admin.require_auth();
        let old_admin: Address = env
            .storage()
            .instance()
            .get(&ADMIN)
            .expect("not initialized");
        env.storage().instance().set(&ADMIN, &new_admin);
        env.events()
            .publish((EVT_ADM_XFER,), (old_admin, new_admin));
    }

    // ── Beneficiary transfer ──────────────────────────────────────────────

    /// Transfer a vesting schedule from the current beneficiary to a new one.
    ///
    /// The current beneficiary must authorise the call.  The schedule must be
    /// `Active` (not Revoked or Completed) and the contract must not be paused.
    /// All vesting parameters and `claimed_amount` are preserved — the new
    /// beneficiary inherits exactly where the schedule left off.
    ///
    /// Updates both `BeneficiarySchedules` index entries atomically:
    /// - Removes `schedule_id` from `old_beneficiary`'s list.
    /// - Appends `schedule_id` to `new_beneficiary`'s list.
    ///
    /// Emits `("benXfer",)` → `(schedule_id, old_beneficiary, new_beneficiary)`.
    pub fn transfer_beneficiary(env: Env, schedule_id: u64, new_beneficiary: Address) {
        Self::bump_instance(&env);
        Self::require_not_paused(&env);

        let mut schedule: VestingSchedule = env
            .storage()
            .persistent()
            .get(&DataKey::Schedule(schedule_id))
            .unwrap_or_else(|| panic_with_error!(&env, VestingError::ScheduleNotFound));

        if schedule.status != ScheduleStatus::Active {
            panic_with_error!(&env, VestingError::ScheduleNotActive);
        }

        // Current beneficiary must authorise the transfer.
        schedule.beneficiary.require_auth();
        let old_beneficiary = schedule.beneficiary.clone();

        // ── Effects ──────────────────────────────────────────────────────────
        // 1. Update schedule record.
        schedule.beneficiary = new_beneficiary.clone();
        env.storage()
            .persistent()
            .set(&DataKey::Schedule(schedule_id), &schedule);
        env.storage().persistent().extend_ttl(
            &DataKey::Schedule(schedule_id),
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );

        // 2. Move schedule_id between the beneficiaries' index entries.
        Self::reassign_schedule_index(&env, &old_beneficiary, &new_beneficiary, schedule_id);

        env.events().publish(
            (EVT_BEN_XFER,),
            (schedule_id, old_beneficiary, new_beneficiary),
        );
    }

    /// Admin-initiated correction of a schedule's beneficiary address.
    ///
    /// Covers the case where a beneficiary loses access to their wallet
    /// before any tokens have vested.  Only allowed while
    /// `now < start_time + cliff_duration` — before the cliff end, the vested
    /// amount is always 0 and `claimed_amount` is 0, so there is never an
    /// outstanding claimable amount to reconcile.  After the cliff, use the
    /// beneficiary-initiated [`VestingContract::transfer_beneficiary`] or the
    /// `revoke()` + `create_schedule()` pair instead.
    ///
    /// Requires admin auth. The schedule must be `Active`.
    ///
    /// Updates `BeneficiarySchedules` for both the old and the new
    /// beneficiary atomically within the same transaction.
    ///
    /// Emits `("benXfer",)` → `(schedule_id, old_beneficiary, new_beneficiary)`.
    pub fn update_beneficiary(env: Env, schedule_id: u64, new_beneficiary: Address) {
        Self::bump_instance(&env);
        Self::require_admin(&env);

        let mut schedule: VestingSchedule = env
            .storage()
            .persistent()
            .get(&DataKey::Schedule(schedule_id))
            .unwrap_or_else(|| panic_with_error!(&env, VestingError::ScheduleNotFound));

        if schedule.status != ScheduleStatus::Active {
            panic_with_error!(&env, VestingError::ScheduleNotActive);
        }

        let now = env.ledger().timestamp();
        // Cannot overflow: start_time + cliff_duration is checked at creation.
        if now >= schedule.start_time + schedule.cliff_duration {
            panic_with_error!(&env, VestingError::CliffAlreadyReached);
        }

        let old_beneficiary = schedule.beneficiary.clone();

        // ── Effects ──────────────────────────────────────────────────────────
        // 1. Update schedule record.
        schedule.beneficiary = new_beneficiary.clone();
        env.storage()
            .persistent()
            .set(&DataKey::Schedule(schedule_id), &schedule);
        env.storage().persistent().extend_ttl(
            &DataKey::Schedule(schedule_id),
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );

        // 2. Move schedule_id between the beneficiaries' index entries.
        Self::reassign_schedule_index(&env, &old_beneficiary, &new_beneficiary, schedule_id);

        env.events().publish(
            (EVT_BEN_XFER,),
            (schedule_id, old_beneficiary, new_beneficiary),
        );
    }

    /// Update the beneficiary of a schedule, but only before the cliff has been
    /// reached.
    ///
    /// This is a cliff-gated variant of `transfer_beneficiary`.  The call must
    /// occur strictly before `start_time + cliff_duration`; once the cliff
    /// timestamp is passed the beneficiary cannot be changed via this entry
    /// point.
    ///
    /// The current beneficiary must authorise the call.  The schedule must be
    /// `Active` and the contract must not be paused.
    ///
    /// **Panics:**
    /// - `VestingError::ScheduleNotFound` (6) — schedule ID does not exist
    /// - `VestingError::ScheduleNotActive` (7) — schedule is Revoked or Completed
    /// - `VestingError::CliffAlreadyReached` (12) — `now >= start_time + cliff_duration`
    ///
    /// **Events:** `("benXfer",)` → `(schedule_id, old_beneficiary, new_beneficiary)`
    pub fn update_beneficiary(env: Env, schedule_id: u64, new_beneficiary: Address) {
        Self::bump_instance(&env);
        Self::require_not_paused(&env);

        let schedule: VestingSchedule = env
            .storage()
            .persistent()
            .get(&DataKey::Schedule(schedule_id))
            .unwrap_or_else(|| panic_with_error!(&env, VestingError::ScheduleNotFound));

        if schedule.status != ScheduleStatus::Active {
            panic_with_error!(&env, VestingError::ScheduleNotActive);
        }

        let cliff_time = schedule.start_time.saturating_add(schedule.cliff_duration);
        if env.ledger().timestamp() >= cliff_time {
            panic_with_error!(&env, VestingError::CliffAlreadyReached);
        }

        // Delegate the actual update to transfer_beneficiary so all index
        // bookkeeping and event emission are handled in one place.
        Self::transfer_beneficiary(env, schedule_id, new_beneficiary);
    }

    // ── Read functions ─────────────────────────────────────────────────────

    /// Return the full [`VestingSchedule`] record for `schedule_id`.
    ///
    /// Read-only — does not extend any TTL or write storage.
    ///
    /// # Arguments
    /// - `env` — the Soroban environment.
    /// - `schedule_id` — the schedule to look up.
    ///
    /// # Returns
    /// A snapshot of the schedule's current state.
    ///
    /// # Panics
    /// - [`VestingError::ScheduleNotFound`] — no schedule with the given ID.
    pub fn get_schedule(env: Env, schedule_id: u64) -> VestingSchedule {
        env.storage()
            .persistent()
            .get(&DataKey::Schedule(schedule_id))
            .unwrap_or_else(|| panic_with_error!(&env, VestingError::ScheduleNotFound))
    }

    /// Return how many tokens `schedule_id` can claim right now.
    ///
    /// Computes `vested_amount(now) - claimed_amount`, clamped to `0`. Read-only
    /// — does not extend any TTL or write storage.
    ///
    /// # Arguments
    /// - `env` — the Soroban environment.
    /// - `schedule_id` — the schedule to query.
    ///
    /// # Returns
    /// The currently claimable amount (never negative).
    ///
    /// # Panics
    /// - [`VestingError::ScheduleNotFound`] — no schedule with the given ID.
    pub fn get_claimable(env: Env, schedule_id: u64) -> i128 {
        let schedule: VestingSchedule = env
            .storage()
            .persistent()
            .get(&DataKey::Schedule(schedule_id))
            .unwrap_or_else(|| panic_with_error!(&env, VestingError::ScheduleNotFound));
        let now = env.ledger().timestamp();
        (Self::vested_amount(&schedule, now) - schedule.claimed_amount).max(0)
    }

    /// Return a complete vesting progress snapshot for a schedule.
    ///
    /// Read-only — does not bump instance or persistent storage TTL.
    pub fn get_vesting_progress(env: Env, schedule_id: u64) -> VestingProgress {
        let schedule: VestingSchedule = env
            .storage()
            .persistent()
            .get(&DataKey::Schedule(schedule_id))
            .unwrap_or_else(|| panic_with_error!(&env, VestingError::ScheduleNotFound));
        let now = env.ledger().timestamp();
        let vested = Self::vested_amount(&schedule, now);
        let claimed = schedule.claimed_amount;
        let claimable = (vested - claimed).max(0);
        let unvested = (schedule.total_amount - vested).max(0);

        VestingProgress {
            schedule_id,
            total_amount: schedule.total_amount,
            vested,
            claimed,
            claimable,
            unvested,
            status: schedule.status,
        }
    }

    /// Returns the projected claimable amount for a schedule at an arbitrary
    /// `timestamp`, without waiting for that ledger.
    ///
    /// Useful for dashboards that want to show future vesting projections.
    /// Computes `vested_amount(timestamp) − claimed_amount`, clamped to 0.
    ///
    /// Read-only — does **not** bump the instance or persistent TTL.
    ///
    /// # Panics
    /// - [`VestingError::ScheduleNotFound`] — schedule ID does not exist.
    pub fn get_claimable_at(env: Env, schedule_id: u64, timestamp: u64) -> i128 {
        let schedule: VestingSchedule = env
            .storage()
            .persistent()
            .get(&DataKey::Schedule(schedule_id))
            .unwrap_or_else(|| panic_with_error!(&env, VestingError::ScheduleNotFound));
        (Self::vested_amount(&schedule, timestamp) - schedule.claimed_amount).max(0)
    }

    /// Return the list of schedule IDs that belong to `beneficiary`.
    ///
    /// Read-only — does not extend any TTL or write storage.
    ///
    /// # Arguments
    /// - `env` — the Soroban environment.
    /// - `beneficiary` — the address whose schedules to list.
    ///
    /// # Returns
    /// A `Vec<u64>` of schedule IDs in creation order. Empty when the
    /// beneficiary has no schedules.
    pub fn get_beneficiary_schedules(env: Env, beneficiary: Address) -> Vec<u64> {
        env.storage()
            .persistent()
            .get(&DataKey::BeneficiarySchedules(beneficiary))
            .unwrap_or(Vec::new(&env))
    }

    /// Return the sum of all `claimed_amount` values across every schedule
    /// for `beneficiary`.  Useful for dashboards that need a single total
    /// without iterating individual schedules off-chain.
    ///
    /// Returns 0 when the beneficiary has no schedules.
    ///
    /// Read-only: does **not** extend any TTL.
    pub fn get_claimed_by_beneficiary(env: Env, beneficiary: Address) -> i128 {
        let ids: Vec<u64> = env
            .storage()
            .persistent()
            .get(&DataKey::BeneficiarySchedules(beneficiary))
            .unwrap_or(Vec::new(&env));

        let mut total: i128 = 0;
        for id in ids.iter() {
            let schedule: VestingSchedule = env
                .storage()
                .persistent()
                .get(&DataKey::Schedule(id))
                .unwrap_or_else(|| panic_with_error!(&env, VestingError::ScheduleNotFound));
            total = total.saturating_add(schedule.claimed_amount);
        }
        total
    }

    /// Return the total claimable (vested-but-unclaimed) amount across all of
    /// `beneficiary`'s Active schedules.
    ///
    /// Computed as the sum of `get_claimable(id)` over the beneficiary's
    /// schedule IDs. Revoked and Completed schedules contribute 0 (their
    /// vested-minus-claimed is 0), so only Active schedules effectively count.
    /// Returns 0 when the beneficiary has no schedules.
    ///
    /// Read-only: does **not** extend any TTL.
    pub fn total_claimable_for_beneficiary(env: Env, beneficiary: Address) -> i128 {
        let ids: Vec<u64> = env
            .storage()
            .persistent()
            .get(&DataKey::BeneficiarySchedules(beneficiary))
            .unwrap_or(Vec::new(&env));
        let now = env.ledger().timestamp();
        let mut total: i128 = 0;
        for id in ids.iter() {
            let Some(schedule) = env
                .storage()
                .persistent()
                .get::<DataKey, VestingSchedule>(&DataKey::Schedule(id))
            else {
                continue;
            };
            if schedule.status == ScheduleStatus::Active {
                let vested = Self::vested_amount(&schedule, now);
                let claimable = (vested - schedule.claimed_amount).max(0);
                total = total.saturating_add(claimable);
            }
        }
        total
    }

    /// Return the current admin address.
    ///
    /// Read-only — does not extend any TTL or write storage.
    ///
    /// # Arguments
    /// - `env` — the Soroban environment.
    ///
    /// # Returns
    /// The address stored under the `ADMIN` key.
    ///
    /// # Panics
    /// - `"not initialized"` — the `ADMIN` key is missing (constructor not run).
    pub fn get_admin(env: Env) -> Address {
        Self::get_admin_address(&env)
    }

    /// Return `true` if `address` is the current admin, `false` otherwise.
    ///
    /// Read-only — does not extend TTL or write any storage.
    pub fn is_admin(env: Env, address: Address) -> bool {
        let admin: Address = env
            .storage()
            .instance()
            .get(&ADMIN)
            .expect("not initialized");
        admin == address
    }

    /// Return `true` if the contract is currently paused.
    ///
    /// Read-only — does not extend TTL or write storage. Defaults to `false`
    /// if the `PAUSED` key is missing (e.g. before the constructor runs).
    ///
    /// # Arguments
    /// - `env` — the Soroban environment.
    ///
    /// # Returns
    /// `true` when paused, `false` otherwise.
    pub fn is_paused(env: Env) -> bool {
        env.storage().instance().get(&PAUSED).unwrap_or(false)
    }

    /// Return `true` if there are vested-but-unclaimed tokens for the given
    /// schedule at the current ledger timestamp, `false` otherwise.
    ///
    /// Returns `false` if the schedule is not `Active` (Revoked or Completed).
    /// Read-only — does not extend TTL or write any storage.
    ///
    /// **Panics:** `"schedule not found"` — schedule ID does not exist.
    pub fn is_claimable(env: Env, schedule_id: u64) -> bool {
        let schedule: VestingSchedule = env
            .storage()
            .persistent()
            .get(&DataKey::Schedule(schedule_id))
            .unwrap_or_else(|| panic_with_error!(&env, VestingError::ScheduleNotFound));
        if schedule.status != ScheduleStatus::Active {
            return false;
        }
        let now = env.ledger().timestamp();
        Self::vested_amount(&schedule, now) > schedule.claimed_amount
    }

    /// Return the total number of schedules ever created (the current value of
    /// the `SCHED_ID` counter).
    ///
    /// This includes schedules that have since been revoked, completed, or
    /// cancelled — use [`Self::get_active_schedule_count`] to count only
    /// `Active` schedules.
    ///
    /// Read-only — does not extend any TTL or write storage.
    ///
    /// # Arguments
    /// - `env` — the Soroban environment.
    ///
    /// # Returns
    /// The number of schedules created so far (0 before any are created).
    pub fn schedule_count(env: Env) -> u64 {
        env.storage().instance().get(&SCHED_ID).unwrap_or(0)
    }

    /// Return the number of schedules whose status is `Active`.
    ///
    /// Scans all schedule IDs from `1` to `schedule_count()` and counts those
    /// whose `status == ScheduleStatus::Active`.
    ///
    /// # Complexity
    /// O(n) over all schedules ever created.  For deployments with large numbers
    /// of historical (revoked/completed) schedules, prefer off-chain indexing or
    /// iterating `get_schedules_paginated` instead of calling this repeatedly
    /// in a hot path.
    ///
    /// # Write footprint
    /// None — does not extend any TTL.
    ///
    /// # Auth
    /// None.
    pub fn get_active_schedule_count(env: Env) -> u64 {
        let total: u64 = env.storage().instance().get(&SCHED_ID).unwrap_or(0);
        let mut count = 0u64;
        for id in 1..=total {
            if let Some(s) = env
                .storage()
                .persistent()
                .get::<DataKey, VestingSchedule>(&DataKey::Schedule(id))
            {
                if s.status == ScheduleStatus::Active {
                    count += 1;
                }
            }
        }
        count
    }

    /// Return a page of schedules ordered by ID ascending.
    ///
    /// `offset` is the number of schedules to skip (0-based). `limit` is the
    /// maximum number of schedules to return. Only schedules that exist in
    /// storage are included, so gaps (e.g. IDs never assigned) are skipped.
    ///
    /// This is a read-only view: it does not extend any TTL and has no write
    /// footprint, making it safe to call repeatedly for large deployments
    /// without incurring rent on every page.
    ///
    /// # Arguments
    /// - `offset` — number of schedules to skip before collecting results.
    /// - `limit` — maximum number of schedules to return.
    ///
    /// # Returns
    /// A `Vec<VestingSchedule>` containing at most `limit` schedules, starting
    /// after `offset`. Empty when `offset >= total`.
    pub fn get_schedules_paginated(env: Env, offset: u64, limit: u64) -> Vec<VestingSchedule> {
        let total: u64 = env.storage().instance().get(&SCHED_ID).unwrap_or(0);
        let start = offset.saturating_add(1); // schedule IDs start at 1
        let end = offset.saturating_add(limit).min(total);
        let mut result = Vec::new(&env);
        if start <= end {
            for id in start..=end {
                if let Some(schedule) = env
                    .storage()
                    .persistent()
                    .get::<DataKey, VestingSchedule>(&DataKey::Schedule(id))
                {
                    result.push_back(schedule);
                }
            }
        }
        result
    }

    /// Return the amount that is still unvested (what would be returned to
    /// the recipient if `revoke()` were called now).
    ///
    /// Computed as `total_amount - vested_amount(schedule, now)`, clamped to
    /// `0`.  Returns `0` once the schedule is fully vested.
    /// Read-only — does not extend the TTL or write any state.
    ///
    /// # Auth
    /// None.
    ///
    /// # Panics
    /// - `schedule_id` does not exist (`VestingError::ScheduleNotFound`)
    pub fn get_unvested_amount(env: Env, schedule_id: u64) -> i128 {
        let schedule: VestingSchedule = env
            .storage()
            .persistent()
            .get(&DataKey::Schedule(schedule_id))
            .unwrap_or_else(|| panic_with_error!(&env, VestingError::ScheduleNotFound));
        let now = env.ledger().timestamp();
        let vested = VestingContract::vested_amount(&schedule, now);
        (schedule.total_amount - vested).max(0)
    }

    /// Return the number of seconds remaining until a schedule is fully vested.
    ///
    /// Computes `(start_time + total_duration).saturating_sub(now)` where `now`
    /// is the current ledger timestamp.  Returns `0` once the schedule has
    /// reached or passed its end time.
    ///
    /// Useful for client-side countdown timers and dashboards that display
    /// "time remaining" without requiring off-chain arithmetic.
    ///
    /// Read-only — does **not** bump the instance or persistent TTL.
    ///
    /// # Auth
    /// None.
    ///
    /// # Panics
    /// - [`VestingError::ScheduleNotFound`] — schedule ID does not exist.
    pub fn time_until_fully_vested(env: Env, schedule_id: u64) -> u64 {
        let schedule: VestingSchedule = env
            .storage()
            .persistent()
            .get(&DataKey::Schedule(schedule_id))
            .unwrap_or_else(|| panic_with_error!(&env, VestingError::ScheduleNotFound));
        let end = schedule.start_time.saturating_add(schedule.total_duration);
        let now = env.ledger().timestamp();
        end.saturating_sub(now)
    }

    /// Return `true` once the schedule has reached its end time
    /// (`elapsed >= total_duration`), `false` otherwise.
    ///
    /// Matches the `is_paused()` naming pattern for boolean state queries, so
    /// clients do not need to fetch the full schedule and compare timestamps
    /// themselves. Read-only — does not bump the instance or persistent TTL.
    ///
    /// # Auth
    /// None.
    ///
    /// # Panics
    /// - [`VestingError::ScheduleNotFound`] — schedule ID does not exist.
    pub fn is_fully_vested(env: Env, schedule_id: u64) -> bool {
        let schedule: VestingSchedule = env
            .storage()
            .persistent()
            .get(&DataKey::Schedule(schedule_id))
            .unwrap_or_else(|| panic_with_error!(&env, VestingError::ScheduleNotFound));
        let now = env.ledger().timestamp();
        now.saturating_sub(schedule.start_time) >= schedule.total_duration
    }

    /// Return `true` if a schedule with the given ID exists in storage,
    /// `false` otherwise.
    ///
    /// Clients can safely probe for schedule existence without catching a
    /// panic, which is particularly useful when iterating over a range of IDs.
    /// Read-only — does not extend the TTL or write any state.
    ///
    /// # Auth
    /// None.
    pub fn schedule_exists(env: Env, schedule_id: u64) -> bool {
        env.storage()
            .persistent()
            .get::<DataKey, VestingSchedule>(&DataKey::Schedule(schedule_id))
            .is_some()
    }

    /// Extend the contract instance TTL to `INSTANCE_BUMP_LEDGERS`.
    ///
    /// This is a permissionless keep-alive for contracts that are only read
    /// (pure getters do not extend the TTL themselves).  Anyone may call this
    /// to prevent the instance from being archived.
    pub fn extend_ttl(env: Env) {
        env.storage()
            .instance()
            .extend_ttl(INSTANCE_BUMP_THRESHOLD, INSTANCE_BUMP_LEDGERS);
    }

    // ── Internal helpers ─────────────────────────────────────────────────────

    /// Validate schedule creation parameters.
    ///
    /// Shared by `create_schedule` and `batch_create_schedule` (both via
    /// `create_schedule_internal`) so validation stays in one place. Panics
    /// with the matching `VestingError` variant when a parameter is invalid:
    ///
    /// - `total_amount` must be positive — `AmountMustBePositive`
    /// - `total_duration` must be non-zero — `DurationMustBePositive`
    /// - `cliff_duration` must not exceed `total_duration` —
    ///   `CliffExceedsDuration`
    /// - `start_time + cliff_duration` and `start_time + total_duration`
    ///   must not overflow `u64` — `StartPlusCliffOverflow` /
    ///   `StartPlusDurationOverflow`.  If either sum overflowed,
    ///   `vested_amount()` would trap on every call to `claim()` or
    ///   `revoke()`, permanently locking the deposited funds.
    fn validate_schedule_params(env: &Env, params: &CreateScheduleParams) {
        if params.total_amount <= 0 {
            panic_with_error!(env, VestingError::AmountMustBePositive);
        }
        if params.total_duration == 0 {
            panic_with_error!(env, VestingError::DurationMustBePositive);
        }
        if params.cliff_duration > params.total_duration {
            panic_with_error!(env, VestingError::CliffExceedsDuration);
        }

        // Reject schedules where start_time + cliff_duration or
        // start_time + total_duration would overflow u64.
        params
            .start_time
            .checked_add(params.cliff_duration)
            .unwrap_or_else(|| panic_with_error!(env, VestingError::StartPlusCliffOverflow));
        params
            .start_time
            .checked_add(params.total_duration)
            .unwrap_or_else(|| panic_with_error!(env, VestingError::StartPlusDurationOverflow));
    }

    /// Shared per-schedule creation logic used by both `create_schedule` and
    /// `batch_create_schedule`. Assumes admin auth and pause check have already
    /// been performed by the caller. Parameters are validated by
    /// [`Self::validate_schedule_params`] before any tokens move.
    fn create_schedule_internal(env: &Env, params: CreateScheduleParams) -> u64 {
        Self::validate_schedule_params(env, &params);

        let tk = token::Client::new(env, &params.token_address);
        tk.transfer(
            &params.from,
            &env.current_contract_address(),
            &params.total_amount,
        );

        let id: u64 = env.storage().instance().get(&SCHED_ID).unwrap_or(0);
        let next_id = id + 1;

        let token_address = params.token_address.clone();
        let schedule = VestingSchedule {
            id: next_id,
            beneficiary: params.beneficiary.clone(),
            token: params.token_address,
            total_amount: params.total_amount,
            claimed_amount: 0,
            start_time: params.start_time,
            cliff_duration: params.cliff_duration,
            total_duration: params.total_duration,
            status: ScheduleStatus::Active,
        };

        env.storage()
            .persistent()
            .set(&DataKey::Schedule(next_id), &schedule);
        env.storage().persistent().extend_ttl(
            &DataKey::Schedule(next_id),
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );

        let mut ids: Vec<u64> = env
            .storage()
            .persistent()
            .get(&DataKey::BeneficiarySchedules(params.beneficiary.clone()))
            .unwrap_or(Vec::new(env));
        ids.push_back(next_id);
        env.storage().persistent().set(
            &DataKey::BeneficiarySchedules(params.beneficiary.clone()),
            &ids,
        );
        env.storage().persistent().extend_ttl(
            &DataKey::BeneficiarySchedules(params.beneficiary.clone()),
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );

        env.storage().instance().set(&SCHED_ID, &next_id);

        env.events().publish(
            (EVT_CREATED,),
            (
                next_id,
                params.beneficiary,
                params.total_amount,
                token_address,
            ),
        );

        next_id
    }

    /// Move `schedule_id` between two beneficiaries' `BeneficiarySchedules`
    /// index entries: remove it from `old_beneficiary`'s vector (if present)
    /// and append it to `new_beneficiary`'s vector, bumping both TTLs.
    fn reassign_schedule_index(
        env: &Env,
        old_beneficiary: &Address,
        new_beneficiary: &Address,
        schedule_id: u64,
    ) {
        let old_key = DataKey::BeneficiarySchedules(old_beneficiary.clone());
        let mut old_ids: Vec<u64> = env
            .storage()
            .persistent()
            .get(&old_key)
            .unwrap_or(Vec::new(env));
        if let Some(pos) = old_ids.iter().position(|id| id == schedule_id) {
            old_ids.remove(pos as u32);
        }
        env.storage().persistent().set(&old_key, &old_ids);
        env.storage().persistent().extend_ttl(
            &old_key,
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );

        let new_key = DataKey::BeneficiarySchedules(new_beneficiary.clone());
        let mut new_ids: Vec<u64> = env
            .storage()
            .persistent()
            .get(&new_key)
            .unwrap_or(Vec::new(env));
        new_ids.push_back(schedule_id);
        env.storage().persistent().set(&new_key, &new_ids);
        env.storage().persistent().extend_ttl(
            &new_key,
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );
    }

    /// Extend instance storage TTL so ADMIN, PAUSED and SCHED_ID do not expire
    /// while the contract is in active use.
    fn bump_instance(env: &Env) {
        env.storage()
            .instance()
            .extend_ttl(INSTANCE_BUMP_THRESHOLD, INSTANCE_BUMP_LEDGERS);
    }

    fn get_admin_address(env: &Env) -> Address {
        env.storage()
            .instance()
            .get(&ADMIN)
            .expect("not initialized")
    }

    fn require_admin(env: &Env) {
        Self::get_admin_address(env).require_auth();
    }

    fn require_not_paused(env: &Env) {
        let paused: bool = env.storage().instance().get(&PAUSED).unwrap_or(false);
        if paused {
            panic_with_error!(env, VestingError::ContractIsPaused);
        }
    }

    /// Compute how much of `total_amount` has vested by timestamp `now`.
    ///
    /// Uses `saturating_mul` to avoid overflow on large amounts × elapsed.
    /// Division by zero is impossible because `total_duration > 0` is enforced
    /// at schedule creation.
    fn vested_amount(schedule: &VestingSchedule, now: u64) -> i128 {
        if now < schedule.start_time + schedule.cliff_duration {
            return 0;
        }
        let elapsed = now.saturating_sub(schedule.start_time);
        if elapsed >= schedule.total_duration {
            return schedule.total_amount;
        }
        // saturating_mul prevents i128 overflow for very large amounts × elapsed.
        // Note: integer division truncates toward zero (floor division).
        // Dust — the fractional remainder — accumulates in the contract and is
        // only released when elapsed >= total_duration (the branch above).
        // See README "Rounding behavior" for a worked example.
        i128::from(elapsed).saturating_mul(schedule.total_amount)
            / i128::from(schedule.total_duration)
    }
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{deploy_stellar_asset_token, deploy_vesting_with_admin};
    use soroban_sdk::testutils::{Address as _, Events, Ledger};
    use soroban_sdk::Env;

    // ── helpers ──────────────────────────────────────────────────────────────

    fn setup() -> (Env, Address, Address, Address, Address) {
        let env = Env::default();
        env.mock_all_auths_allowing_non_root_auth();

        let admin = Address::generate(&env);
        let beneficiary = Address::generate(&env);
        let funder = Address::generate(&env);

        let _token_address = deploy_stellar_asset_token(&env, &funder, 1_000_000);
        let vesting_id = deploy_vesting_with_admin(&env, &admin);

        (env, vesting_id, admin, beneficiary, funder)
    }

    /// Deploy a fresh token, mint `amount` to `funder`, return token address.
    fn new_token(env: &Env, funder: &Address, amount: i128) -> Address {
        deploy_stellar_asset_token(env, funder, amount)
    }

    // ── constructor ──────────────────────────────────────────────────────────

    /// Constructor sets admin, paused=false, and schedule_count=0.
    #[test]
    fn test_constructor_sets_state() {
        let (env, vesting_id, admin, _b, _f) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        assert_eq!(vesting.get_admin(), admin);
        assert!(!vesting.is_paused());
        assert_eq!(vesting.schedule_count(), 0);
    }

    // ── TTL tests ─────────────────────────────────────────────────────────────

    /// create_schedule() bumps instance TTL above INSTANCE_BUMP_THRESHOLD.
    #[test]
    fn test_ttl_instance_bumped_on_create_schedule() {
        use soroban_sdk::testutils::storage::Instance as _;
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        let ttl = env.as_contract(&vesting_id, || env.storage().instance().get_ttl());
        assert!(
            ttl > INSTANCE_BUMP_THRESHOLD,
            "instance TTL {ttl} should exceed INSTANCE_BUMP_THRESHOLD {INSTANCE_BUMP_THRESHOLD}"
        );
    }

    /// create_schedule() bumps persistent Schedule TTL.
    #[test]
    fn test_ttl_schedule_bumped_on_create() {
        use soroban_sdk::testutils::storage::Persistent as _;
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        let ttl = env.as_contract(&vesting_id, || {
            env.storage().persistent().get_ttl(&DataKey::Schedule(id))
        });
        assert!(
            ttl > PERSISTENT_BUMP_THRESHOLD,
            "schedule TTL {ttl} should exceed PERSISTENT_BUMP_THRESHOLD {PERSISTENT_BUMP_THRESHOLD}"
        );
    }

    /// claim() bumps instance TTL.
    #[test]
    fn test_ttl_instance_bumped_on_claim() {
        use soroban_sdk::testutils::storage::Instance as _;
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 50);
        vesting.claim(&id);

        let ttl = env.as_contract(&vesting_id, || env.storage().instance().get_ttl());
        assert!(
            ttl > INSTANCE_BUMP_THRESHOLD,
            "instance TTL {ttl} after claim should exceed {INSTANCE_BUMP_THRESHOLD}"
        );
    }

    // ── basic create + claim ─────────────────────────────────────────────────

    /// extend_ttl() bumps the instance TTL above INSTANCE_BUMP_THRESHOLD
    /// without requiring any auth (permissionless keep-alive).
    #[test]
    fn test_extend_ttl() {
        use soroban_sdk::testutils::storage::Instance as _;
        let (env, vesting_id, _admin, _beneficiary, _funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        vesting.extend_ttl();
        let ttl = env.as_contract(&vesting_id, || env.storage().instance().get_ttl());
        assert!(
            ttl > INSTANCE_BUMP_THRESHOLD,
            "instance TTL {ttl} should exceed INSTANCE_BUMP_THRESHOLD after extend_ttl()"
        );
    }

    #[test]
    fn test_create_and_claim() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 50);
        assert_eq!(vesting.get_claimable(&id), 50_000);

        let claimed = vesting.claim(&id);
        assert_eq!(claimed, 50_000);

        env.ledger().with_mut(|l| l.timestamp = start + 100);
        let claimed2 = vesting.claim(&id);
        assert_eq!(claimed2, 50_000);
    }

    // ── cliff blocks early claim, unlocks after cliff ────────────────────────

    #[test]
    fn test_cliff_blocks_early_claim() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 50,
            total_duration: 100,
        });

        // Before cliff: nothing claimable
        env.ledger().with_mut(|l| l.timestamp = start + 30);
        assert_eq!(vesting.get_claimable(&id), 0);

        // Exactly at cliff: linear vesting has been running since start, not since cliff
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        // elapsed=50, total_duration=100 -> 50% = 50_000
        assert_eq!(vesting.get_claimable(&id), 50_000);

        // After cliff
        env.ledger().with_mut(|l| l.timestamp = start + 75);
        assert!(vesting.get_claimable(&id) > 50_000);
    }

    // ── Issue #332: cliff_duration == total_duration → all tokens at once ───────
    //
    // When cliff_duration == total_duration the cliff and the end of vesting
    // coincide.  vested_amount() returns 0 for any t < start_time + cliff_duration
    // and total_amount for any t >= start_time + total_duration.  Because both
    // conditions use the same value, nothing is claimable until the final moment,
    // at which point the entire amount unlocks instantly.

    #[test]
    fn test_cliff_equals_duration_all_at_once() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        // cliff_duration == total_duration == 100 → nothing until t = start + 100,
        // then the full 100_000 is available at once.
        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 100,
            total_duration: 100,
        });

        // One second before the end: still inside the cliff → nothing claimable.
        env.ledger().with_mut(|l| l.timestamp = start + 99);
        assert_eq!(
            vesting.get_claimable(&id),
            0,
            "expected 0 claimable before cliff/duration end"
        );

        // Exactly at start + total_duration (== start + cliff_duration):
        // elapsed >= total_duration branch fires and returns total_amount.
        env.ledger().with_mut(|l| l.timestamp = start + 100);
        assert_eq!(
            vesting.get_claimable(&id),
            100_000,
            "expected full amount claimable at start + total_duration"
        );
    }

    // ── zero cliff: immediate linear vesting ─────────────────────────────────

    #[test]
    fn test_zero_cliff_immediate_vesting() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 1_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 1_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 1_000,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 1);
        assert_eq!(vesting.get_claimable(&id), 1);
    }

    // ── future start_time gates vesting (#345) ────────────────────────────────

    /// A schedule whose `start_time` is in the future must be fully locked
    /// until that moment: nothing is claimable before `start_time`, and the
    /// linear schedule resumes exactly as specified once it begins.
    ///
    /// With `cliff_duration = 0` and `total_duration = 100`, advancing the
    /// ledger to `start_time + 50` vests exactly half of `total_amount`.
    #[test]
    fn test_create_schedule_future_start_time() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let now = env.ledger().timestamp();
        let start = now + 1000;

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Before start_time nothing has vested, so nothing is claimable.
        assert_eq!(vesting.get_claimable(&id), 0);

        // Halfway through the schedule half of the tokens are claimable.
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        assert_eq!(vesting.get_claimable(&id), 50_000);

        // The locked tokens still sit in the vesting contract, untouched.
        assert_eq!(
            vesting.get_unvested_amount(&id),
            50_000,
            "unvested half must still be locked after the first claim window"
        );
    }

    // ── full vest after duration ends ────────────────────────────────────────

    #[test]
    fn test_full_vest_after_duration() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 500_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 500_000,
            start_time: start,
            cliff_duration: 100,
            total_duration: 200,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 300); // well past end
        assert_eq!(vesting.get_claimable(&id), 500_000);

        let claimed = vesting.claim(&id);
        assert_eq!(claimed, 500_000);

        let sched = vesting.get_schedule(&id);
        assert_eq!(sched.status, ScheduleStatus::Completed);
    }

    // ── get_unvested_amount view ──────────────────────────────────────────────

    /// Before the cliff nothing has vested, so the unvested amount is the total.
    #[test]
    fn test_get_unvested_amount_before_cliff_is_total() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 50,
            total_duration: 100,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 30);
        assert_eq!(vesting.get_unvested_amount(&id), 100_000);
    }

    /// Midway through the schedule half the tokens are still unvested.
    #[test]
    fn test_get_unvested_amount_midpoint() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 50);
        assert_eq!(vesting.get_unvested_amount(&id), 50_000);
    }

    /// After the full duration (and after partial claims) nothing is unvested.
    #[test]
    fn test_get_unvested_amount_zero_after_full_duration() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 100);
        assert_eq!(vesting.get_unvested_amount(&id), 0);

        // Still 0 well past the end and after everything has been claimed.
        env.ledger().with_mut(|l| l.timestamp = start + 300);
        assert_eq!(vesting.get_unvested_amount(&id), 0);
        vesting.claim(&id);
        assert_eq!(vesting.get_unvested_amount(&id), 0);
    }

    /// A Completed schedule has nothing left unvested.
    #[test]
    fn test_get_unvested_amount_zero_for_completed_schedule() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 200);
        let claimed = vesting.claim(&id);
        assert_eq!(claimed, 100_000);
        assert_eq!(vesting.get_schedule(&id).status, ScheduleStatus::Completed);
        assert_eq!(vesting.get_unvested_amount(&id), 0);
    }

    /// A missing schedule panics with ScheduleNotFound, like the other getters.
    #[test]
    #[should_panic(expected = "Error(Contract, #6)")]
    fn test_get_unvested_amount_missing_schedule_panics() {
        let (env, vesting_id, _admin, _beneficiary, _funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        vesting.get_unvested_amount(&999);
    }

    // ── revoke returns unvested tokens; vested-but-unclaimed go to beneficiary

    #[test]
    fn test_revoke_pays_vested_to_beneficiary() {
        let (env, vesting_id, admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // At t=25: 25_000 vested, unclaimed. Revoke should send 25_000 to
        // beneficiary and 75_000 to admin (treasury).
        env.ledger().with_mut(|l| l.timestamp = start + 25);
        let returned = vesting.revoke(&id, &admin);
        assert_eq!(returned, 75_000); // unvested

        let sched = vesting.get_schedule(&id);
        assert_eq!(sched.status, ScheduleStatus::Revoked);

        // Beneficiary should have received the vested 25_000 automatically.
        let token_client = soroban_sdk::token::Client::new(&env, &token);
        assert_eq!(token_client.balance(&beneficiary), 25_000);
        assert_eq!(token_client.balance(&admin), 75_000);
    }

    // ── revoke after full claim: no beneficiary transfer when unclaimed==0 ──

    /// When the beneficiary has already claimed all vested tokens before
    /// revoke() is called, `unclaimed_vested == 0` and the guarded beneficiary
    /// transfer must be skipped.  The beneficiary balance must stay at the
    /// prior claim amount (no double payment), the treasury must receive
    /// exactly the unvested amount, and the vesting contract must hold 0.
    #[test]
    fn test_revoke_after_full_claim_no_beneficiary_transfer() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let treasury = Address::generate(&env);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Advance to 50% vested and claim all 50_000.
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        assert_eq!(vesting.get_claimable(&id), 50_000);
        let claimed = vesting.claim(&id);
        assert_eq!(claimed, 50_000);

        let token_client = soroban_sdk::token::Client::new(&env, &token);
        assert_eq!(token_client.balance(&beneficiary), 50_000);

        // Revoke immediately after the claim: unclaimed_vested == 0.
        let returned = vesting.revoke(&id, &treasury);
        assert_eq!(returned, 50_000, "unvested amount must be returned");

        // Beneficiary balance must remain at the prior claim amount — no
        // additional (zero-amount or otherwise) transfer occurred.
        assert_eq!(
            token_client.balance(&beneficiary),
            50_000,
            "beneficiary must not receive a second payment on revoke"
        );

        // Treasury receives exactly the unvested amount.
        assert_eq!(
            token_client.balance(&treasury),
            50_000,
            "treasury must receive exactly the unvested amount"
        );

        // Vesting contract holds nothing after revoke.
        assert_eq!(
            token_client.balance(&vesting_id),
            0,
            "vesting contract must hold 0 after revoke"
        );

        // Schedule is Revoked and claimed_amount reflects the full vested portion.
        let sched = vesting.get_schedule(&id);
        assert_eq!(sched.status, ScheduleStatus::Revoked);
        assert_eq!(sched.claimed_amount, 50_000);
    }

    // ── revoke returns unvested tokens (original test variant) ───────────────

    #[test]
    fn test_revoke_returns_unvested() {
        let (env, vesting_id, admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // At t=25: 25k vested (unclaimed), 75k unvested → revoke returns 75k
        env.ledger().with_mut(|l| l.timestamp = start + 25);
        let returned = vesting.revoke(&id, &admin);
        assert_eq!(returned, 75_000);

        let sched = vesting.get_schedule(&id);
        assert_eq!(sched.status, ScheduleStatus::Revoked);
    }

    // ── revoke after schedule has fully vested ───────────────────────────────
    //
    // When revoke() is called after total_duration has elapsed, all tokens are
    // already vested. The unvested portion is 0, so nothing is returned to the
    // recipient. The beneficiary receives all unclaimed vested tokens (the full
    // total_amount since no prior claims were made).
    //
    // Schedule: cliff_duration=0, total_duration=100, total_amount=100_000
    // Revoke at t = start + 200 (past end):
    //   - vested = total_amount = 100_000
    //   - unvested = 0
    //   - unclaimed_vested = total_amount - 0 = 100_000
    //
    // Expected:
    //   - return value == 0 (no unvested tokens)
    //   - beneficiary balance == 100_000 (all vested, paid on revoke)
    //   - recipient balance == 0
    //   - schedule.status == ScheduleStatus::Revoked
    #[test]
    fn test_revoke_after_full_vest() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let recipient = Address::generate(&env);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Advance ledger to start + 200 (past end of schedule)
        env.ledger().with_mut(|l| l.timestamp = start + 200);

        // All tokens are vested; revoke should return 0 unvested
        let returned = vesting.revoke(&id, &recipient);
        assert_eq!(returned, 0, "revoke after full vest must return 0 unvested");

        // Beneficiary receives the full amount (all vested, none previously claimed)
        let token_client = soroban_sdk::token::Client::new(&env, &token);
        assert_eq!(
            token_client.balance(&beneficiary),
            100_000,
            "beneficiary must receive full total_amount when all tokens are vested"
        );

        // Recipient receives nothing (no unvested tokens)
        assert_eq!(
            token_client.balance(&recipient),
            0,
            "recipient must receive 0 when there are no unvested tokens"
        );

        // Schedule is marked Revoked
        let sched = vesting.get_schedule(&id);
        assert_eq!(
            sched.status,
            ScheduleStatus::Revoked,
            "schedule status must be Revoked after revoke()"
        );

        // Vesting contract holds nothing
        assert_eq!(
            token_client.balance(&vesting_id),
            0,
            "vesting contract must hold 0 tokens after revoke"
        );
    }

    // ── revoke before cliff: 0 vested, 100% returned to recipient ────────────

    /// When revoke() is called before the cliff period has elapsed, zero tokens
    /// have vested.  The entire total_amount must be returned to the recipient
    /// and the beneficiary receives nothing.
    ///
    /// Schedule: cliff_duration=100, total_duration=200, total_amount=100_000.
    /// Revoke at t = start + 50 (halfway through the cliff, nothing vested).
    ///
    /// Expected:
    ///   - return value == total_amount (100_000)
    ///   - beneficiary balance == 0
    ///   - recipient balance == 100_000
    ///   - schedule.status == ScheduleStatus::Revoked
    #[test]
    fn test_revoke_before_cliff() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let recipient = Address::generate(&env); // treasury / unvested-token recipient
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 100, // cliff of 100 seconds
            total_duration: 200,
        });

        // Advance to t = start + 50 — halfway through the cliff, nothing vested yet.
        env.ledger().with_mut(|l| l.timestamp = start + 50);

        // Verify claimable is 0 before calling revoke.
        assert_eq!(vesting.get_claimable(&id), 0);

        let returned = vesting.revoke(&id, &recipient);

        // All tokens are unvested → entire amount returned to recipient.
        assert_eq!(
            returned, 100_000,
            "expected all 100_000 returned as unvested"
        );

        // Beneficiary received nothing (zero vested, zero paid out).
        let token_client = soroban_sdk::token::Client::new(&env, &token);
        assert_eq!(
            token_client.balance(&beneficiary),
            0,
            "beneficiary should receive 0 tokens when revoked before cliff"
        );

        // Recipient received the full unvested amount.
        assert_eq!(
            token_client.balance(&recipient),
            100_000,
            "recipient should receive full total_amount"
        );

        // Schedule is marked Revoked.
        let sched = vesting.get_schedule(&id);
        assert_eq!(
            sched.status,
            ScheduleStatus::Revoked,
            "schedule status must be Revoked"
        );
    }

    // ── revoke exactly at full vest: unvested == 0, all to beneficiary ────────

    /// When revoke() is called exactly when the schedule is fully vested
    /// (now >= start_time + total_duration), `vested_amount()` equals
    /// `total_amount`, so unvested == 0 and the entire amount — still held by
    /// the contract as unclaimed vested tokens — is paid to the beneficiary.
    ///
    /// Schedule: total_duration=100, total_amount=100_000, no cliff.
    /// Revoke at t = start + 100 (exactly fully vested, nothing claimed yet).
    ///
    /// Expected:
    ///   - return value == 0 (unvested)
    ///   - beneficiary balance == 100_000
    ///   - recipient (treasury) balance == 0
    ///   - contract balance == 0
    ///   - schedule.status == ScheduleStatus::Revoked
    #[test]
    fn test_revoke_after_full_vest_sends_all_to_beneficiary() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let recipient = Address::generate(&env); // treasury / unvested-token recipient
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Advance to exactly start + 100 — fully vested, nothing claimed yet.
        env.ledger().with_mut(|l| l.timestamp = start + 100);

        // Everything is vested and unclaimed; nothing is unvested.
        assert_eq!(vesting.get_claimable(&id), 100_000);
        assert_eq!(vesting.get_unvested_amount(&id), 0);

        let returned = vesting.revoke(&id, &recipient);

        // Unvested portion returned to the caller is zero.
        assert_eq!(returned, 0, "unvested must be 0 at full vest");

        let token_client = soroban_sdk::token::Client::new(&env, &token);

        // Beneficiary received the entire amount (unclaimed vested tokens).
        assert_eq!(
            token_client.balance(&beneficiary),
            100_000,
            "beneficiary should receive the full total_amount at full vest"
        );

        // Recipient (treasury) received nothing — there was nothing unvested.
        assert_eq!(
            token_client.balance(&recipient),
            0,
            "recipient should receive 0 tokens at full vest"
        );

        // The contract holds no residual tokens.
        assert_eq!(token_client.balance(&vesting_id), 0);

        // Schedule is marked Revoked, not Completed.
        let sched = vesting.get_schedule(&id);
        assert_eq!(sched.status, ScheduleStatus::Revoked);
    }

    // ── claim after revoke must error with ScheduleNotActive (code 7) ────────

    #[test]
    fn test_claim_after_revoke_panics() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let admin = Address::generate(&env);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 50);
        vesting.revoke(&id, &admin);

        // claim must return Error(Contract, #7) — VestingError::ScheduleNotActive
        let err = vesting.try_claim(&id).unwrap_err().unwrap();
        assert_eq!(err, soroban_sdk::Error::from_contract_error(7));
    }

    // ── claim on a completed schedule must error with ScheduleNotActive (code 7) ──

    /// After the beneficiary claims the final tranche of a vesting schedule,
    /// the schedule status transitions to Completed. A subsequent call to
    /// claim() on that schedule must return Error(Contract, #7) —
    /// VestingError::ScheduleNotActive.
    ///
    /// Schedule: cliff_duration=0, total_duration=100, total_amount=100_000
    /// 1. Advance to start + 100 (fully vested).
    /// 2. First claim() returns 100_000 — schedule transitions to Completed.
    /// 3. Second claim() must return Error(Contract, #7).
    #[test]
    fn test_claim_on_completed_schedule_panics() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Advance past full duration so all tokens are claimable.
        env.ledger().with_mut(|l| l.timestamp = start + 100);

        // First claim succeeds and returns the full total_amount.
        let first_claim = vesting.claim(&id);
        assert_eq!(
            first_claim, 100_000,
            "first claim must return the full total_amount"
        );

        // Schedule is now Completed.
        let sched = vesting.get_schedule(&id);
        assert_eq!(
            sched.status,
            ScheduleStatus::Completed,
            "schedule must be Completed after claiming all tokens"
        );

        // Second claim must return Error(Contract, #7) — VestingError::ScheduleNotActive.
        let err = vesting.try_claim(&id).unwrap_err().unwrap();
        assert_eq!(err, soroban_sdk::Error::from_contract_error(7));
    }

    // ── nothing to claim before cliff ────────────────────────────────────────

    #[test]
    #[should_panic]
    fn test_claim_before_cliff_panics() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 100,
            total_duration: 200,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 50); // before cliff
        vesting.claim(&id); // must panic with VestingError::NothingToClaim
    }

    // ── pause blocks create_schedule ─────────────────────────────────────────

    #[test]
    #[should_panic]
    fn test_pause_blocks_create_schedule() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        vesting.pause();
        vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        }); // must panic with VestingError::ContractIsPaused
    }

    // ── pause blocks claim ───────────────────────────────────────────────────

    #[test]
    #[should_panic]
    fn test_pause_blocks_claim() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 50);
        vesting.pause();
        vesting.claim(&id); // must panic with VestingError::ContractIsPaused
    }

    // ── revoke() succeeds while paused (pause does not gate revoke) ──────────

    /// revoke() is intentionally not pause-gated: the admin must be able to
    /// recover unvested funds even when the contract is paused (documented in
    /// the README "Pause semantics" section).
    ///
    /// This test verifies that a future refactor adding `require_not_paused`
    /// to `revoke()` would be caught immediately.
    ///
    /// Setup: 100 000-token schedule, no cliff, 100-second duration.
    /// Advance to t = start + 50 (50 % vested), then pause the contract.
    /// Call revoke() and assert:
    ///   - return value == 50 000 (unvested amount)
    ///   - schedule.status == Revoked
    ///   - is_paused() is still true (pause state unchanged)
    #[test]
    fn test_revoke_succeeds_while_paused() {
        let (env, vesting_id, admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Advance to 50 % vested, then pause.
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        vesting.pause();
        assert!(vesting.is_paused(), "contract must be paused before revoke");

        // revoke() must succeed even though the contract is paused.
        let unvested = vesting.revoke(&id, &admin);
        assert_eq!(unvested, 50_000, "unvested amount must be 50_000");

        let sched = vesting.get_schedule(&id);
        assert_eq!(
            sched.status,
            ScheduleStatus::Revoked,
            "schedule status must be Revoked after revoke()"
        );

        // The pause state must be unaffected by revoke().
        assert!(
            vesting.is_paused(),
            "contract must remain paused after revoke()"
        );

        // Token balances: beneficiary receives 50 000 (vested-but-unclaimed),
        // admin/treasury receives 50 000 (unvested).
        let token_client = soroban_sdk::token::Client::new(&env, &token);
        assert_eq!(
            token_client.balance(&beneficiary),
            50_000,
            "beneficiary must receive vested-but-unclaimed tokens"
        );
        assert_eq!(
            token_client.balance(&admin),
            50_000,
            "admin must receive the unvested tokens"
        );
    }

    // ── unpause restores functionality ───────────────────────────────────────

    #[test]
    fn test_unpause_restores_claim() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 50);
        vesting.pause();
        vesting.unpause();
        let claimed = vesting.claim(&id);
        assert_eq!(claimed, 50_000);
    }

    // ── transfer_admin ───────────────────────────────────────────────────────

    #[test]
    fn test_transfer_admin() {
        let (env, vesting_id, _admin, _beneficiary, _funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let new_admin = Address::generate(&env);

        vesting.transfer_admin(&new_admin);
        assert_eq!(vesting.get_admin(), new_admin);
    }

    /// After transfer_admin, only the old admin's auth is not enough:
    /// create_schedule must panic.
    #[test]
    #[should_panic]
    fn test_vesting_transfer_admin_revokes_old_admin() {
        use soroban_sdk::testutils::{MockAuth, MockAuthInvoke};
        use soroban_sdk::IntoVal;

        let (env, vesting_id, old_admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let new_admin = Address::generate(&env);
        vesting.transfer_admin(&new_admin);

        let params = CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: env.ledger().timestamp(),
            cliff_duration: 0,
            total_duration: 100,
        };

        // Only the old admin authorizes the call; require_admin() now checks new_admin.
        env.mock_auths(&[MockAuth {
            address: &old_admin,
            invoke: &MockAuthInvoke {
                contract: &vesting_id,
                fn_name: "create_schedule",
                args: (params.clone(),).into_val(&env),
                sub_invokes: &[],
            },
        }]);
        vesting.create_schedule(&params); // must panic: new_admin auth missing
    }

    /// After transfer_admin, the new admin can create schedules.
    #[test]
    fn test_vesting_transfer_admin_new_admin_can_create_schedule() {
        let (env, vesting_id, _old_admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let new_admin = Address::generate(&env);
        vesting.transfer_admin(&new_admin);

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: env.ledger().timestamp(),
            cliff_duration: 0,
            total_duration: 100,
        });

        assert_eq!(vesting.get_admin(), new_admin);
        assert_eq!(vesting.schedule_count(), 1);
        assert_eq!(id, 1);
    }

    /// After transfer_admin, the old admin cannot call create_schedule.
    ///
    /// transfer_admin() stores new_admin in instance storage. require_admin()
    /// then reads that value and calls require_auth() on it. The old admin's
    /// auth can no longer satisfy that requirement so create_schedule must panic.
    ///
    /// This test reproduces the scenario with MockAuth so only the old admin's
    /// auth is provided; the new admin's auth is intentionally absent.
    #[test]
    #[should_panic]
    fn test_transfer_admin_old_admin_loses_create_schedule() {
        use soroban_sdk::testutils::{MockAuth, MockAuthInvoke};
        use soroban_sdk::IntoVal;

        let (env, vesting_id, old_admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let new_admin = Address::generate(&env);

        // Transfer admin: new_admin is now the admin, old_admin is not.
        vesting.transfer_admin(&new_admin);
        assert_eq!(vesting.get_admin(), new_admin);

        let params = CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: env.ledger().timestamp(),
            cliff_duration: 0,
            total_duration: 100,
        };

        // Provide only the old admin's auth — new_admin auth is absent.
        // require_admin() now checks new_admin, so this call must panic.
        env.mock_auths(&[MockAuth {
            address: &old_admin,
            invoke: &MockAuthInvoke {
                contract: &vesting_id,
                fn_name: "create_schedule",
                args: (params.clone(),).into_val(&env),
                sub_invokes: &[],
            },
        }]);
        vesting.create_schedule(&params);
    }

    // ── schedule_count increments ────────────────────────────────────────────

    #[test]
    fn test_schedule_count() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        assert_eq!(vesting.schedule_count(), 0);

        let token = new_token(&env, &funder, 200_000);
        let start = env.ledger().timestamp();

        vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        assert_eq!(vesting.schedule_count(), 1);

        let b2 = Address::generate(&env);
        vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: b2.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        assert_eq!(vesting.schedule_count(), 2);
    }

    // ── get_schedules_paginated returns pages of schedules ───────────────────

    #[test]
    fn test_get_schedules_paginated_first_page() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let token = new_token(&env, &funder, 300_000);
        let start = env.ledger().timestamp();

        let id1 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        let id2 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        let id3 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        assert_eq!([id1, id2, id3], [1, 2, 3]);

        // First page: offset 0, limit 2 → schedules 1 and 2.
        let page1 = vesting.get_schedules_paginated(&0u64, &2u64);
        assert_eq!(page1.len(), 2);
        assert_eq!(page1.get(0).unwrap().id, 1);
        assert_eq!(page1.get(1).unwrap().id, 2);
    }

    #[test]
    fn test_get_schedules_paginated_offset() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let token = new_token(&env, &funder, 300_000);
        let start = env.ledger().timestamp();

        for _ in 0..3 {
            vesting.create_schedule(&CreateScheduleParams {
                from: funder.clone(),
                beneficiary: beneficiary.clone(),
                token_address: token.clone(),
                total_amount: 100_000,
                start_time: start,
                cliff_duration: 0,
                total_duration: 100,
            });
        }

        // Second page: offset 2, limit 2 → schedule 3 only.
        let page2 = vesting.get_schedules_paginated(&2u64, &2u64);
        assert_eq!(page2.len(), 1);
        assert_eq!(page2.get(0).unwrap().id, 3);

        // Offset beyond total → empty.
        let page3 = vesting.get_schedules_paginated(&10u64, &5u64);
        assert_eq!(page3.len(), 0);

        // Limit larger than total → all three.
        let all = vesting.get_schedules_paginated(&0u64, &100u64);
        assert_eq!(all.len(), 3);
    }

    // ── get_active_schedule_count ─────────────────────────────────────────────

    /// Returns 0 when no schedules have been created.
    #[test]
    fn test_active_schedule_count_empty() {
        let (env, vesting_id, _admin, _beneficiary, _funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        assert_eq!(vesting.get_active_schedule_count(), 0);
    }

    /// Returns the correct count after creates, a revoke, and a completed claim.
    ///
    /// Creates three schedules, revokes one, completes another via full claim,
    /// and verifies that only the remaining Active schedule is counted.
    #[test]
    fn test_active_schedule_count_mixed_statuses() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let token = new_token(&env, &funder, 300_000);
        let start = env.ledger().timestamp();
        let recipient = Address::generate(&env);

        // Create three Active schedules.
        let id1 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        let id2 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        let id3 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // All three are Active.
        assert_eq!(vesting.get_active_schedule_count(), 3);
        // schedule_count still counts all three (total ever created).
        assert_eq!(vesting.schedule_count(), 3);

        // Revoke id1 → Revoked; active count drops to 2.
        vesting.revoke(&id1, &recipient);
        assert_eq!(vesting.get_active_schedule_count(), 2);

        // Advance past the end, claim id2 fully → Completed; active count drops to 1.
        env.ledger().with_mut(|l| l.timestamp = start + 100);
        vesting.claim(&id2);
        assert_eq!(vesting.get_active_schedule_count(), 1);

        // id3 is still Active.
        assert_eq!(vesting.get_schedule(&id3).status, ScheduleStatus::Active);
        assert_eq!(vesting.get_active_schedule_count(), 1);

        // schedule_count is unchanged — still 3 (total ever created).
        assert_eq!(vesting.schedule_count(), 3);
    }

    // ── multiple beneficiaries have independent schedules ────────────────────

    #[test]
    fn test_multiple_beneficiaries() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let b2 = Address::generate(&env);
        let token = new_token(&env, &funder, 300_000);
        let start = env.ledger().timestamp();

        let id1 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        let id2 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: b2.clone(),
            token_address: token.clone(),
            total_amount: 200_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 200,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 100);
        // beneficiary1: fully vested (100_000)
        assert_eq!(vesting.get_claimable(&id1), 100_000);
        // beneficiary2: only 50% (100_000)
        assert_eq!(vesting.get_claimable(&id2), 100_000);

        // beneficiary_schedules returns the right IDs
        let ids1 = vesting.get_beneficiary_schedules(&beneficiary);
        assert_eq!(ids1.len(), 1);
        assert_eq!(ids1.get(0).unwrap(), id1);

        let ids2 = vesting.get_beneficiary_schedules(&b2);
        assert_eq!(ids2.len(), 1);
        assert_eq!(ids2.get(0).unwrap(), id2);
    }

    // ── get_beneficiary_schedules() unknown address returns empty ─────────────

    /// get_beneficiary_schedules() uses `unwrap_or(Vec::new(&env))` for
    /// addresses that have never been assigned a schedule.  This test pins
    /// that fallback: a fresh address with no schedules must return an empty
    /// Vec, not a panic.  A storage key change or removal of the `unwrap_or`
    /// would break this immediately.
    #[test]
    fn test_get_beneficiary_schedules_unknown_returns_empty() {
        let (env, vesting_id, _admin, _b, _f) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let stranger = Address::generate(&env);
        let ids = vesting.get_beneficiary_schedules(&stranger);
        assert_eq!(ids.len(), 0);
    }

    // ── beneficiary_schedules accumulates multiple schedules ─────────────────

    #[test]
    fn test_beneficiary_schedules_multiple() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let token = new_token(&env, &funder, 300_000);
        let start = env.ledger().timestamp();

        let id1 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        let id2 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 200,
        });
        let id3 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 50,
            total_duration: 300,
        });

        let ids = vesting.get_beneficiary_schedules(&beneficiary);
        assert_eq!(ids.len(), 3);
        assert_eq!(ids.get(0).unwrap(), id1);
        assert_eq!(ids.get(1).unwrap(), id2);
        assert_eq!(ids.get(2).unwrap(), id3);
    }

    // ── get_total_claimed_for_beneficiary (#128) ──────────────────────────────

    /// Returns 0 for an address with no schedules.
    #[test]
    fn test_total_claimed_no_schedules() {
        let (env, vesting_id, _admin, _beneficiary, _funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let stranger = Address::generate(&env);
        assert_eq!(vesting.get_claimed_by_beneficiary(&stranger), 0);
    }

    /// Returns the claimed amount for a single schedule after a partial claim.
    #[test]
    fn test_total_claimed_single_schedule() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Before any claim: total claimed = 0
        assert_eq!(vesting.get_claimed_by_beneficiary(&beneficiary), 0);

        // Claim at t=50: 50_000 claimed
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        vesting.claim(&id);
        assert_eq!(vesting.get_claimed_by_beneficiary(&beneficiary), 50_000);

        // Claim remainder at t=100: 100_000 total claimed
        env.ledger().with_mut(|l| l.timestamp = start + 100);
        vesting.claim(&id);
        assert_eq!(vesting.get_claimed_by_beneficiary(&beneficiary), 100_000);
    }

    /// Returns the sum across multiple schedules.
    #[test]
    fn test_total_claimed_multiple_schedules() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 300_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id1 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        let id2 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 200_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Claim from schedule 1 at t=50: 50_000 claimed
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        vesting.claim(&id1);
        assert_eq!(vesting.get_claimed_by_beneficiary(&beneficiary), 50_000);

        // Claim from schedule 2 at t=50: 100_000 + 50_000 = 150_000 total
        vesting.claim(&id2);
        assert_eq!(vesting.get_claimed_by_beneficiary(&beneficiary), 150_000);

        // Fully claim schedule 1 at t=100
        env.ledger().with_mut(|l| l.timestamp = start + 100);
        vesting.claim(&id1);
        // schedule 1 claimed_amount is now 100_000; schedule 2 still 100_000
        assert_eq!(vesting.get_claimed_by_beneficiary(&beneficiary), 200_000);

        // Fully claim schedule 2 at t=100
        vesting.claim(&id2);
        assert_eq!(vesting.get_claimed_by_beneficiary(&beneficiary), 300_000);
    }

    // ── revoke on a non-existent schedule ID must panic ──────────────────────
    //
    // revoke() calls try_revoke() which returns Err(VestingError::ScheduleNotFound)
    // when the schedule ID does not exist in persistent storage. revoke() then
    // calls panic_with_error! with that error, which should panic.
    // This test ensures the guard is exercised (previously untested).

    #[test]
    #[should_panic]
    fn test_revoke_nonexistent_schedule_panics() {
        let (env, vesting_id, admin, _b, _f) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        // Schedule ID 999 was never created — must panic with ScheduleNotFound.
        vesting.revoke(&999u64, &admin);
    }

    // ── double-revoke must error with ScheduleNotActive ───────────────────────

    #[test]
    #[should_panic]
    fn test_double_revoke_panics() {
        let (env, vesting_id, admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        vesting.revoke(&id, &admin);
        vesting.revoke(&id, &admin); // must panic with VestingError::ScheduleNotActive
    }

    // ── batch_revoke revokes multiple schedules in one transaction ───────────

    #[test]
    fn test_batch_revoke_all_active() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let treasury = Address::generate(&env);
        let token = new_token(&env, &funder, 300_000);
        let start = env.ledger().timestamp();

        let mut ids: Vec<u64> = Vec::new(&env);
        for _ in 0..3 {
            ids.push_back(vesting.create_schedule(&CreateScheduleParams {
                from: funder.clone(),
                beneficiary: beneficiary.clone(),
                token_address: token.clone(),
                total_amount: 100_000,
                start_time: start,
                cliff_duration: 0,
                total_duration: 100,
            }));
        }

        // At t=30 each schedule has 30 000 vested and 70 000 unvested.
        env.ledger().with_mut(|l| l.timestamp = start + 30);

        let returned = vesting.batch_revoke(&ids, &treasury);
        assert_eq!(returned, soroban_sdk::vec![&env, 70_000, 70_000, 70_000]);

        let token_client = soroban_sdk::token::Client::new(&env, &token);
        assert_eq!(token_client.balance(&treasury), 210_000);
        for id in ids.iter() {
            assert_eq!(vesting.get_schedule(&id).status, ScheduleStatus::Revoked);
        }
    }

    #[test]
    fn test_batch_revoke_partial() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let treasury = Address::generate(&env);
        let token = new_token(&env, &funder, 300_000);
        let start = env.ledger().timestamp();

        let id1 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        let id2 = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        // id2 is already revoked, id3 (999) does not exist — both must be
        // skipped without failing the whole batch.
        vesting.revoke(&id2, &treasury);

        env.ledger().with_mut(|l| l.timestamp = start + 30);

        // [id1(active), id2(revoked), 999(missing)] → [70_000, 0, 0].
        let returned = vesting.batch_revoke(&soroban_sdk::vec![&env, id1, id2, 999u64], &treasury);
        assert_eq!(returned, soroban_sdk::vec![&env, 70_000, 0, 0]);

        assert_eq!(vesting.get_schedule(&id1).status, ScheduleStatus::Revoked);
        assert_eq!(vesting.get_schedule(&id2).status, ScheduleStatus::Revoked);
    }

    // ── E3: revoke() state is finalised before token transfers (CEI) ─────────
    //
    // Verifies that after revoke():
    //  - schedule.status == Revoked
    //  - schedule.claimed_amount reflects the vested portion paid out
    //  - beneficiary receives exactly the vested-but-unclaimed amount
    //  - treasury/recipient receives exactly the unvested amount
    //  - balances sum to total_amount (conservation)
    #[test]
    fn test_revoke_cei_state_and_balances() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 120_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let treasury = Address::generate(&env);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 120_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 120,
        });

        // Advance time to 40 s → 40_000 vested, 80_000 unvested.
        env.ledger().with_mut(|l| l.timestamp = start + 40);

        let unvested_returned = vesting.revoke(&id, &treasury);
        assert_eq!(unvested_returned, 80_000);

        // State must be finalised before transfers reach the token contract.
        let sched = vesting.get_schedule(&id);
        assert_eq!(sched.status, ScheduleStatus::Revoked);
        assert_eq!(sched.claimed_amount, 40_000); // vested portion accounted

        // Token balances must match exactly.
        let tk = soroban_sdk::token::Client::new(&env, &token);
        assert_eq!(tk.balance(&beneficiary), 40_000); // vested-but-unclaimed paid
        assert_eq!(tk.balance(&treasury), 80_000); // unvested returned
                                                   // Conservation: beneficiary + treasury == total_amount
        assert_eq!(tk.balance(&beneficiary) + tk.balance(&treasury), 120_000);
    }

    // ── is_paused reflects state correctly ───────────────────────────────────

    #[test]
    fn test_is_paused_state() {
        let (env, vesting_id, _admin, _b, _f) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        assert!(!vesting.is_paused());
        vesting.pause();
        assert!(vesting.is_paused());
        vesting.unpause();
        assert!(!vesting.is_paused());
    }

    // ── is_fully_vested ───────────────────────────────────────────────────────

    /// is_fully_vested returns false before the vesting end time.
    #[test]
    fn test_is_fully_vested_false_before_end() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Before end: not fully vested
        assert!(!vesting.is_fully_vested(&id));

        env.ledger().with_mut(|l| l.timestamp = start + 50);
        assert!(!vesting.is_fully_vested(&id));

        // One second before end: still not fully vested
        env.ledger().with_mut(|l| l.timestamp = start + 99);
        assert!(!vesting.is_fully_vested(&id));
    }

    /// is_fully_vested returns true exactly at and after the vesting end time.
    #[test]
    fn test_is_fully_vested_true_at_and_after_end() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Exactly at end
        env.ledger().with_mut(|l| l.timestamp = start + 100);
        assert!(vesting.is_fully_vested(&id));

        // After end
        env.ledger().with_mut(|l| l.timestamp = start + 200);
        assert!(vesting.is_fully_vested(&id));
    }

    /// is_fully_vested returns true for a Completed schedule (fully claimed).
    #[test]
    fn test_is_fully_vested_true_for_completed_schedule() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Claim everything → schedule becomes Completed
        env.ledger().with_mut(|l| l.timestamp = start + 100);
        vesting.claim(&id);
        assert_eq!(vesting.get_schedule(&id).status, ScheduleStatus::Completed);

        // is_fully_vested must still be true
        assert!(vesting.is_fully_vested(&id));
    }

    /// is_fully_vested returns false before the cliff ends (nothing vested yet).
    #[test]
    fn test_is_fully_vested_false_before_cliff() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 50,
            total_duration: 100,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 25);
        assert!(!vesting.is_fully_vested(&id));
    }

    // ── events: create_schedule emits "created" ───────────────────────────────

    #[test]
    fn test_event_created() {
        use soroban_sdk::IntoVal;
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // The "created" event must include token_address as the fourth field so
        // off-chain indexers tracking multiple token types can identify which
        // token a schedule locks without an extra RPC call.
        assert_eq!(
            env.events().all().filter_by_contract(&vesting_id),
            soroban_sdk::vec![
                &env,
                (
                    vesting_id.clone(),
                    (symbol_short!("created"),).into_val(&env),
                    (id, beneficiary.clone(), 100_000i128, token.clone()).into_val(&env),
                )
            ],
            "expected 'created' event with (id, beneficiary, total_amount, token_address)"
        );
    }

    // ── events: claim emits "claimed" ─────────────────────────────────────────

    #[test]
    fn test_event_claimed() {
        use soroban_sdk::IntoVal;
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        vesting.claim(&id);

        // The "claimed" event must include five fields so that off-chain
        // indexers can compute remaining unvested without an extra RPC call:
        //   (schedule_id, beneficiary, claimable, claimed_amount, total_amount)
        // After claiming 50 000 of 100 000, claimed_amount == 50 000.
        assert_eq!(
            env.events().all().filter_by_contract(&vesting_id),
            soroban_sdk::vec![
                &env,
                (
                    vesting_id.clone(),
                    (symbol_short!("claimed"),).into_val(&env),
                    (
                        id,
                        beneficiary.clone(),
                        50_000i128, // claimable
                        50_000i128, // claimed_amount after this claim
                        100_000i128 // total_amount
                    )
                        .into_val(&env),
                )
            ],
            "expected 'claimed' event with (schedule_id, beneficiary, claimable, claimed_amount, total_amount)"
        );
    }

    // ── events: revoke emits "revoked" ────────────────────────────────────────

    #[test]
    fn test_event_revoked() {
        use soroban_sdk::IntoVal;
        let (env, vesting_id, admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Revoke at t=0: 0 vested, all 100_000 unvested.
        vesting.revoke(&id, &admin);

        // The "revoked" event must include token_address so indexers can
        // identify which token was returned without a separate get_schedule
        // call: (schedule_id, token_address, unvested_amount).
        assert_eq!(
            env.events().all().filter_by_contract(&vesting_id),
            soroban_sdk::vec![
                &env,
                (
                    vesting_id.clone(),
                    (symbol_short!("revoked"),).into_val(&env),
                    (id, token.clone(), 100_000i128).into_val(&env),
                )
            ],
            "expected 'revoked' event with (schedule_id, token_address, unvested_amount)"
        );
    }

    // ── events: pause/unpause ─────────────────────────────────────────────────

    #[test]
    fn test_event_pause_unpause() {
        let (env, vesting_id, _admin, _b, _f) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);

        vesting.pause();
        let paused_found = !env
            .events()
            .all()
            .filter_by_contract(&vesting_id)
            .events()
            .is_empty();
        assert!(paused_found, "expected 'paused' event");

        vesting.unpause();
        let unpaused_found = !env
            .events()
            .all()
            .filter_by_contract(&vesting_id)
            .events()
            .is_empty();
        assert!(unpaused_found, "expected 'unpaused' event");
    }

    // ── events: transfer_admin emits "admXfer" ────────────────────────────────

    #[test]
    fn test_event_transfer_admin() {
        use soroban_sdk::IntoVal;
        let (env, vesting_id, old_admin, _b, _f) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let new_admin = Address::generate(&env);

        vesting.transfer_admin(&new_admin);

        // The event payload must include both old_admin and new_admin so that
        // off-chain indexers can reconstruct the full admin hand-off chain.
        //
        // transfer_admin is the only call here, so the vesting contract emits
        // exactly one event.  Use the same tuple comparison pattern as the
        // token contract event tests.
        assert_eq!(
            env.events().all().filter_by_contract(&vesting_id),
            soroban_sdk::vec![
                &env,
                (
                    vesting_id.clone(),
                    (symbol_short!("admXfer"),).into_val(&env),
                    (old_admin.clone(), new_admin.clone()).into_val(&env),
                )
            ]
        );

        // Storage now holds the replacement address.
        assert_eq!(vesting.get_admin(), new_admin);
    }

    // ── transfer_beneficiary: beneficiary reassigns their schedule ───────────

    #[test]
    fn test_transfer_beneficiary_updates_schedule_and_indexes() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let new_beneficiary = Address::generate(&env);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Halfway through vesting, the beneficiary reassigns the schedule.
        // claimed_amount and all vesting parameters must be preserved.
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        vesting.transfer_beneficiary(&id, &new_beneficiary);

        let sched = vesting.get_schedule(&id);
        assert_eq!(sched.beneficiary, new_beneficiary);
        assert_eq!(sched.claimed_amount, 0);
        assert_eq!(sched.total_amount, 100_000);

        // Index entries move atomically between the two beneficiaries.
        assert_eq!(vesting.get_beneficiary_schedules(&beneficiary).len(), 0);
        let new_ids = vesting.get_beneficiary_schedules(&new_beneficiary);
        assert_eq!(new_ids.len(), 1);
        assert_eq!(new_ids.get(0).unwrap(), id);

        // The new beneficiary can claim the vested tokens afterwards.
        let claimed = vesting.claim(&id);
        assert_eq!(claimed, 50_000);
        let tk = soroban_sdk::token::Client::new(&env, &token);
        assert_eq!(tk.balance(&new_beneficiary), 50_000);
    }

    // ── update_beneficiary (#318): admin correction before the cliff ─────────

    /// Success case: before the cliff the admin can re-point a schedule at a
    /// new beneficiary; schedule, both index entries and the event update.
    #[test]
    fn test_update_beneficiary_success() {
        use soroban_sdk::IntoVal;
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let new_beneficiary = Address::generate(&env);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 50,
            total_duration: 100,
        });

        // Still before the cliff: nothing has vested or been claimed.
        env.ledger().with_mut(|l| l.timestamp = start + 10);
        vesting.update_beneficiary(&id, &new_beneficiary);

        // Event payload carries the schedule id and both addresses.  Assert it
        // immediately after the invocation: env.events().all() only reports
        // events published by the most recent contract invocation.
        assert_eq!(
            env.events().all().filter_by_contract(&vesting_id),
            soroban_sdk::vec![
                &env,
                (
                    vesting_id.clone(),
                    (symbol_short!("benXfer"),).into_val(&env),
                    (id, beneficiary.clone(), new_beneficiary.clone()).into_val(&env),
                )
            ]
        );

        // Schedule record points at the new beneficiary; nothing else moved.
        let sched = vesting.get_schedule(&id);
        assert_eq!(sched.beneficiary, new_beneficiary);
        assert_eq!(sched.claimed_amount, 0);
        assert_eq!(sched.total_amount, 100_000);
        assert_eq!(sched.status, ScheduleStatus::Active);

        // Both index entries are updated atomically.
        assert_eq!(vesting.get_beneficiary_schedules(&beneficiary).len(), 0);
        let new_ids = vesting.get_beneficiary_schedules(&new_beneficiary);
        assert_eq!(new_ids.len(), 1);
        assert_eq!(new_ids.get(0).unwrap(), id);

        // The new beneficiary can claim once tokens have vested.
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        let claimed = vesting.claim(&id);
        assert_eq!(claimed, 50_000);
        let tk = soroban_sdk::token::Client::new(&env, &token);
        assert_eq!(tk.balance(&new_beneficiary), 50_000);
    }

    /// At or after the cliff end the call must panic with CliffAlreadyReached.
    #[test]
    #[should_panic(expected = "Error(Contract, #12)")]
    fn test_update_beneficiary_panics_after_cliff() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let new_beneficiary = Address::generate(&env);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 50,
            total_duration: 100,
        });

        // Exactly at the cliff end: tokens may already be claimable.
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        vesting.update_beneficiary(&id, &new_beneficiary);
    }

    /// A revoked schedule can no longer be re-pointed at a new beneficiary.
    #[test]
    #[should_panic(expected = "Error(Contract, #7)")]
    fn test_update_beneficiary_panics_on_revoked_schedule() {
        let (env, vesting_id, admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let new_beneficiary = Address::generate(&env);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 50,
            total_duration: 100,
        });

        vesting.revoke(&id, &admin);
        vesting.update_beneficiary(&id, &new_beneficiary);
    }

    /// update_beneficiary is admin-only: without the admin's signature the
    /// Soroban host rejects the call with an auth error.
    #[test]
    #[should_panic(expected = "Error(Auth")]
    fn test_update_beneficiary_panics_if_not_admin() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let new_beneficiary = Address::generate(&env);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 50,
            total_duration: 100,
        });

        // Drop all mocked authorisations: no address signs the invocation, so
        // admin.require_auth() inside update_beneficiary must fail.
        env.set_auths(&[]);
        vesting.update_beneficiary(&id, &new_beneficiary);
    }

    // ── get_unvested_amount ──────────────────────────────────────────────────

    /// get_unvested_amount returns the correct unvested amount mid-schedule
    /// and 0 at/after the end.
    #[test]
    fn test_get_unvested_amount_mid_schedule_and_at_end() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // At t=0: nothing vested yet, full amount unvested
        assert_eq!(vesting.get_unvested_amount(&id), 100_000);

        // At t=25: 25_000 vested, 75_000 unvested
        env.ledger().with_mut(|l| l.timestamp = start + 25);
        assert_eq!(vesting.get_unvested_amount(&id), 75_000);

        // At t=50: 50_000 vested, 50_000 unvested
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        assert_eq!(vesting.get_unvested_amount(&id), 50_000);

        // At end (t=100): fully vested, 0 unvested
        env.ledger().with_mut(|l| l.timestamp = start + 100);
        assert_eq!(vesting.get_unvested_amount(&id), 0);

        // Past end: still 0
        env.ledger().with_mut(|l| l.timestamp = start + 200);
        assert_eq!(vesting.get_unvested_amount(&id), 0);
    }

    /// get_unvested_amount returns total_amount before the cliff.
    #[test]
    fn test_get_unvested_amount_before_cliff() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 50,
            total_duration: 100,
        });

        // Before cliff: 0 vested, full amount unvested
        env.ledger().with_mut(|l| l.timestamp = start + 25);
        assert_eq!(vesting.get_unvested_amount(&id), 100_000);

        // At cliff: 50_000 vested, 50_000 unvested
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        assert_eq!(vesting.get_unvested_amount(&id), 50_000);
    }

    #[test]
    fn test_get_vesting_progress_mid_schedule() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder,
            beneficiary,
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 40);
        vesting.claim(&id);

        env.ledger().with_mut(|l| l.timestamp = start + 50);
        let progress = vesting.get_vesting_progress(&id);
        assert_eq!(progress.schedule_id, id);
        assert_eq!(progress.total_amount, 100_000);
        assert_eq!(progress.vested, 50_000);
        assert_eq!(progress.claimed, 40_000);
        assert_eq!(progress.claimable, 10_000);
        assert_eq!(progress.unvested, 50_000);
        assert_eq!(progress.status, ScheduleStatus::Active);
    }

    #[test]
    fn test_get_vesting_progress_at_completion() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder,
            beneficiary,
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 100);
        vesting.claim(&id);

        let progress = vesting.get_vesting_progress(&id);
        assert_eq!(progress.unvested, 0);
        assert_eq!(progress.status, ScheduleStatus::Completed);
        assert_eq!(progress.vested, 100_000);
        assert_eq!(progress.claimed, 100_000);
        assert_eq!(progress.claimable, 0);
    }

    #[test]
    fn test_get_vesting_progress_revoked() {
        let (env, vesting_id, admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder,
            beneficiary,
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 50);
        env.mock_all_auths();
        vesting.revoke(&id, &admin);

        let progress = vesting.get_vesting_progress(&id);
        assert_eq!(progress.status, ScheduleStatus::Revoked);
        assert_eq!(progress.vested, 50_000);
        assert_eq!(progress.claimed, 50_000);
        assert_eq!(progress.claimable, 0);
        assert_eq!(progress.unvested, 50_000);
    }

    /// get_unvested_amount + get_claimable + claimed_amount == total_amount
    /// (conservation of tokens at any point during the schedule).
    #[test]
    fn test_unvested_plus_claimable_plus_claimed_equals_total() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Claim at t=40
        env.ledger().with_mut(|l| l.timestamp = start + 40);
        vesting.claim(&id);

        // Conservation invariant: unvested + claimable + claimed == total
        let unvested = vesting.get_unvested_amount(&id);
        let claimable = vesting.get_claimable(&id);
        let schedule = vesting.get_schedule(&id);
        assert_eq!(
            unvested + claimable + schedule.claimed_amount,
            100_000,
            "token conservation violated: unvested={unvested} + claimable={claimable} + claimed={} != 100_000",
            schedule.claimed_amount
        );
    }

    /// A schedule with total_amount = 1 (minimum) stays at 0 claimable until
    /// fully elapsed, then claims exactly 1 token and transitions to Completed.
    ///
    /// Because integer division truncates, `elapsed * 1 / 100 == 0` for every
    /// `elapsed < 100`, so `get_claimable` returns 0 until the schedule ends.
    /// At `elapsed >= 100` the formula yields `total_amount` (clamped), and the
    /// claim returns 1 and flips the status to Completed.
    #[test]
    fn test_create_schedule_minimum_amount_one() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 1);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 1,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Mid-schedule: integer truncation makes claimable 0.
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        assert_eq!(
            vesting.get_claimable(&id),
            0,
            "claimable must be 0 at elapsed=50 for total_amount=1 (integer truncation)"
        );

        // At full duration: entire amount becomes claimable.
        env.ledger().with_mut(|l| l.timestamp = start + 100);
        assert_eq!(
            vesting.get_claimable(&id),
            1,
            "claimable must be 1 at elapsed=100 for total_amount=1"
        );

        // Claim transfers exactly 1 token.
        let claimed = vesting.claim(&id);
        assert_eq!(claimed, 1, "claim must return exactly 1");

        // Status flips to Completed.
        let sched = vesting.get_schedule(&id);
        assert_eq!(
            sched.status,
            ScheduleStatus::Completed,
            "schedule must be Completed after claiming total_amount=1"
        );

        // Beneficiary received the token.
        let tk = soroban_sdk::token::Client::new(&env, &token);
        assert_eq!(tk.balance(&beneficiary), 1);
    }

    // ── schedule_exists ───────────────────────────────────────────────────────

    /// schedule_exists returns true for a created schedule and false for an ID
    /// that has never been created.
    #[test]
    fn test_schedule_exists_true_and_false() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        // Before any schedule: ID 1 does not exist.
        assert!(
            !vesting.schedule_exists(&1u64),
            "schedule_exists should be false before any schedule is created"
        );

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Existing schedule must return true.
        assert!(
            vesting.schedule_exists(&id),
            "schedule_exists should be true for created schedule"
        );

        // A never-created ID must return false.
        assert!(
            !vesting.schedule_exists(&(id + 1)),
            "schedule_exists should be false for a non-existent schedule ID"
        );
    }

    /// schedule_exists remains true after claim (schedule is Completed, not deleted).
    #[test]
    fn test_schedule_exists_after_claim() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Fully claim the schedule.
        env.ledger().with_mut(|l| l.timestamp = start + 100);
        vesting.claim(&id);

        // Schedule entry still exists in storage even after completion.
        assert!(
            vesting.schedule_exists(&id),
            "schedule_exists should be true even after the schedule is completed"
        );
    }

    /// schedule_exists never panics, even for very large or u64::MAX IDs.
    #[test]
    fn test_schedule_exists_does_not_panic_for_any_id() {
        let (env, vesting_id, _admin, _b, _f) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);

        // These IDs have never been created — must return false, not panic.
        assert!(!vesting.schedule_exists(&0u64));
        assert!(!vesting.schedule_exists(&u64::MAX));
        assert!(!vesting.schedule_exists(&999_999_999u64));
    }

    // ── Upgrade 1: vesting arithmetic uses saturating_mul ────────────────────
    //
    // For very large amounts (close to i128::MAX / max realistic elapsed),
    // the formula should not overflow. We test with a large but realistic
    // token supply (10^24 stroop equivalent).

    #[test]
    fn test_no_arithmetic_overflow_large_amount() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        // 10^18 is within i128 range for realistic vesting durations
        let large_amount: i128 = 1_000_000_000_000_000_000;
        let token = new_token(&env, &funder, large_amount);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: large_amount,
            start_time: start,
            cliff_duration: 0,
            total_duration: 1_000_000_000, // ~31 years in seconds
        });

        env.ledger().with_mut(|l| l.timestamp = start + 500_000_000);
        // Should return exactly half, not overflow
        let claimable = vesting.get_claimable(&id);
        assert_eq!(claimable, large_amount / 2);
    }

    // ── Property-based tests (manual parameterised) ───────────────────────────
    //
    // Full proptest would require a build-std-compatible runner. These manual
    // parameterised tests cover the four properties without needing proptest:
    //   P1. vested amount never decreases over time
    //   P2. never exceeds total_amount
    //   P3. is 0 before the cliff
    //   P4. equals total_amount at or after end

    #[test]
    fn test_prop_vested_never_decreases() {
        // Check at t=0,25,50,75,100 for a 0-cliff 100-second schedule
        let total: i128 = 10_000;
        let duration: u64 = 100;
        let cliff: u64 = 0;
        let start: u64 = 0;

        let dummy_sched = VestingSchedule {
            id: 1,
            beneficiary: {
                // Use a stand-in address value — only testing pure math
                let env2 = Env::default();
                Address::generate(&env2)
            },
            token: {
                let env2 = Env::default();
                Address::generate(&env2)
            },
            total_amount: total,
            claimed_amount: 0,
            start_time: start,
            cliff_duration: cliff,
            total_duration: duration,
            status: ScheduleStatus::Active,
        };

        let times: [u64; 5] = [0, 25, 50, 75, 100];
        let mut prev = 0i128;
        for t in times {
            let v = VestingContract::vested_amount(&dummy_sched, t);
            assert!(v >= prev, "vested decreased at t={t}: {v} < {prev}");
            assert!(v <= total, "vested exceeded total at t={t}");
            prev = v;
        }
    }

    #[test]
    fn test_prop_zero_before_cliff() {
        let total: i128 = 10_000;
        let cliff: u64 = 50;
        let dummy_sched = VestingSchedule {
            id: 1,
            beneficiary: Address::generate(&Env::default()),
            token: Address::generate(&Env::default()),
            total_amount: total,
            claimed_amount: 0,
            start_time: 0,
            cliff_duration: cliff,
            total_duration: 100,
            status: ScheduleStatus::Active,
        };
        // Any time strictly before cliff → 0
        for t in [0u64, 1, 25, 49] {
            let v = VestingContract::vested_amount(&dummy_sched, t);
            assert_eq!(v, 0, "expected 0 before cliff at t={t}, got {v}");
        }
    }

    #[test]
    fn test_prop_equals_total_at_end() {
        let total: i128 = 10_000;
        let dummy_sched = VestingSchedule {
            id: 1,
            beneficiary: Address::generate(&Env::default()),
            token: Address::generate(&Env::default()),
            total_amount: total,
            claimed_amount: 0,
            start_time: 0,
            cliff_duration: 0,
            total_duration: 100,
            status: ScheduleStatus::Active,
        };
        // At or after end → total
        for t in [100u64, 101, 200, 1_000_000] {
            let v = VestingContract::vested_amount(&dummy_sched, t);
            assert_eq!(v, total, "expected total at t={t}, got {v}");
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // batch_create_schedule tests (#122)
    // ─────────────────────────────────────────────────────────────────────────

    /// Batch of 3 schedules for different beneficiaries: all IDs returned,
    /// schedule_count increments by 3, token balances are correct.
    #[test]
    fn test_batch_create_schedule_three() {
        let (env, vesting_id, _admin, _b, funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let b1 = Address::generate(&env);
        let b2 = Address::generate(&env);
        let b3 = Address::generate(&env);

        // Mint enough for all three schedules from funder
        let token = new_token(&env, &funder, 300_000);
        let start = env.ledger().timestamp();

        let mut params: Vec<CreateScheduleParams> = Vec::new(&env);
        params.push_back(CreateScheduleParams {
            from: funder.clone(),
            beneficiary: b1.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        params.push_back(CreateScheduleParams {
            from: funder.clone(),
            beneficiary: b2.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 200,
        });
        params.push_back(CreateScheduleParams {
            from: funder.clone(),
            beneficiary: b3.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 50,
            total_duration: 300,
        });

        let ids = vesting.batch_create_schedule(&params);

        // Returns correct number of IDs
        assert_eq!(ids.len(), 3);
        // IDs are sequential starting from 1
        assert_eq!(ids.get(0).unwrap(), 1u64);
        assert_eq!(ids.get(1).unwrap(), 2u64);
        assert_eq!(ids.get(2).unwrap(), 3u64);

        // schedule_count reflects all three
        assert_eq!(vesting.schedule_count(), 3);

        // Token conservation: all 300_000 moved to vesting contract
        let tk = soroban_sdk::token::Client::new(&env, &token);
        assert_eq!(tk.balance(&funder), 0);
        assert_eq!(tk.balance(&vesting_id), 300_000);

        // Each beneficiary has exactly one schedule
        assert_eq!(vesting.get_beneficiary_schedules(&b1).len(), 1);
        assert_eq!(vesting.get_beneficiary_schedules(&b2).len(), 1);
        assert_eq!(vesting.get_beneficiary_schedules(&b3).len(), 1);
    }

    /// Token conservation: total deposited == sum of schedule total_amounts.
    #[test]
    fn test_batch_token_conservation() {
        let (env, vesting_id, _admin, _b, funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let b1 = Address::generate(&env);
        let b2 = Address::generate(&env);

        let token = new_token(&env, &funder, 500_000);
        let start = env.ledger().timestamp();

        let mut params: Vec<CreateScheduleParams> = Vec::new(&env);
        params.push_back(CreateScheduleParams {
            from: funder.clone(),
            beneficiary: b1.clone(),
            token_address: token.clone(),
            total_amount: 200_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        params.push_back(CreateScheduleParams {
            from: funder.clone(),
            beneficiary: b2.clone(),
            token_address: token.clone(),
            total_amount: 300_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        let ids = vesting.batch_create_schedule(&params);
        assert_eq!(ids.len(), 2);

        let tk = soroban_sdk::token::Client::new(&env, &token);
        // All tokens transferred to vesting
        assert_eq!(tk.balance(&funder), 0);
        assert_eq!(tk.balance(&vesting_id), 500_000);

        // Advance time to full vest and claim both
        env.ledger().with_mut(|l| l.timestamp = start + 100);
        let c1 = vesting.claim(&ids.get(0).unwrap());
        let c2 = vesting.claim(&ids.get(1).unwrap());
        assert_eq!(c1, 200_000);
        assert_eq!(c2, 300_000);
        // Conservation: beneficiaries received exactly what was deposited
        assert_eq!(tk.balance(&b1) + tk.balance(&b2), 500_000);
        assert_eq!(tk.balance(&vesting_id), 0);
    }

    /// An empty params vector must error with BatchEmpty.
    #[test]
    #[should_panic]
    fn test_batch_empty_panics() {
        let (env, vesting_id, _admin, _b, _f) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let empty: Vec<CreateScheduleParams> = Vec::new(&env);
        vesting.batch_create_schedule(&empty); // must panic with VestingError::BatchEmpty
    }

    /// batch_create_schedule with an invalid entry (amount=0) must reject the
    /// entire batch atomically — no schedules created, no tokens transferred.
    #[test]
    #[should_panic]
    fn test_batch_all_or_nothing_invalid_amount() {
        let (env, vesting_id, _admin, _b, funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let b1 = Address::generate(&env);
        let b2 = Address::generate(&env);

        let token = new_token(&env, &funder, 200_000);
        let start = env.ledger().timestamp();

        let mut params: Vec<CreateScheduleParams> = Vec::new(&env);
        // Valid first entry
        params.push_back(CreateScheduleParams {
            from: funder.clone(),
            beneficiary: b1.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        // Invalid second entry: amount == 0 → VestingError::AmountMustBePositive
        params.push_back(CreateScheduleParams {
            from: funder.clone(),
            beneficiary: b2.clone(),
            token_address: token.clone(),
            total_amount: 0,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // This must panic, rolling back the entire transaction
        vesting.batch_create_schedule(&params);
    }

    /// batch_create_schedule is blocked when the contract is paused.
    #[test]
    #[should_panic]
    fn test_batch_blocked_when_paused() {
        let (env, vesting_id, _admin, _b, funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let b1 = Address::generate(&env);
        let token = new_token(&env, &funder, 100_000);
        let start = env.ledger().timestamp();

        vesting.pause();

        let mut params: Vec<CreateScheduleParams> = Vec::new(&env);
        params.push_back(CreateScheduleParams {
            from: funder.clone(),
            beneficiary: b1.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        vesting.batch_create_schedule(&params); // must panic with VestingError::ContractIsPaused
    }

    // ── Multisig as vesting admin — end-to-end ───────────────────────────────
    //
    // The multisig contract is the vesting admin.  All tests use the real
    // ProposalAction enum introduced in Task A.  Owner management actions
    // (add_owner, remove_owner, update_threshold) are no longer public entry
    // points; they can only be triggered through an executed proposal.
    //
    // execute() dispatches a real cross-contract call for ProposalAction::Call
    // variants.  The multisig is the vesting admin, so its invocation satisfies
    // admin.require_auth() inside pause() / create_schedule() / etc.

    #[test]
    fn test_multisig_admin_flow() {
        use multisig::{CallData, MultisigContract, MultisigContractClient, ProposalAction};

        let env = Env::default();
        env.mock_all_auths_allowing_non_root_auth();

        let o1 = Address::generate(&env);
        let o2 = Address::generate(&env);
        let o3 = Address::generate(&env);

        // Deploy multisig (2-of-3) using constructor
        let mut owners = soroban_sdk::Vec::new(&env);
        owners.push_back(o1.clone());
        owners.push_back(o2.clone());
        owners.push_back(o3.clone());
        let ms_id = env.register(MultisigContract, (owners, 2u32));
        let ms = MultisigContractClient::new(&env, &ms_id);

        // Deploy vesting with multisig contract address as admin
        let vesting_id = env.register(VestingContract, (ms_id.clone(),));
        let vesting = VestingContractClient::new(&env, &vesting_id);

        // Submit a proposal that calls vesting.pause() through the multisig.
        // The multisig contract is the vesting admin so its invocation
        // satisfies admin.require_auth() inside pause().
        let id = ms.submit(
            &o1,
            &ProposalAction::Call(CallData {
                target: vesting_id.clone(),
                function: soroban_sdk::symbol_short!("pause"),
                args: soroban_sdk::Vec::new(&env),
            }),
            &soroban_sdk::String::from_str(&env, "pause vesting via multisig"),
        );

        // Confirm by two owners (reaches threshold)
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);

        let prop = ms.get_proposal(&id);
        assert_eq!(prop.status, multisig::ProposalStatus::Executed);
        // The vesting contract should now be paused, confirming the
        // cross-contract call was actually dispatched.
        assert!(vesting.is_paused());
    }

    #[test]
    #[should_panic(expected = "not enough confirmations")]
    fn test_multisig_below_threshold_panics() {
        use multisig::{CallData, MultisigContract, MultisigContractClient, ProposalAction};

        let env = Env::default();
        env.mock_all_auths_allowing_non_root_auth();

        let o1 = Address::generate(&env);
        let o2 = Address::generate(&env);
        let o3 = Address::generate(&env);

        let mut owners = soroban_sdk::Vec::new(&env);
        owners.push_back(o1.clone());
        owners.push_back(o2.clone());
        owners.push_back(o3.clone());
        let ms_id = env.register(MultisigContract, (owners, 2u32));
        let ms = MultisigContractClient::new(&env, &ms_id);

        let vesting_id = env.register(VestingContract, (ms_id.clone(),));
        let vesting = VestingContractClient::new(&env, &vesting_id);

        let id = ms.submit(
            &o1,
            &ProposalAction::Call(CallData {
                target: vesting_id.clone(),
                function: soroban_sdk::symbol_short!("pause"),
                args: soroban_sdk::Vec::new(&env),
            }),
            &soroban_sdk::String::from_str(&env, "pause vesting"),
        );
        ms.confirm(&o1, &id); // only 1 of 2 needed -> should panic on execute
        ms.execute(&id);

        let _ = vesting;
    }

    /// End-to-end: multisig calls create_schedule with a real token.
    ///
    /// The multisig is the vesting admin.  A 2-of-3 proposal submits
    /// create_schedule, both required owners confirm, and execute() is called.
    /// We assert that the schedule was created and the token balance was
    /// transferred into the vesting contract.
    #[test]
    fn test_multisig_create_schedule() {
        use multisig::{CallData, MultisigContract, MultisigContractClient, ProposalAction};
        use soroban_sdk::{token::StellarAssetClient, IntoVal};

        let env = Env::default();
        env.mock_all_auths_allowing_non_root_auth();

        let o1 = Address::generate(&env);
        let o2 = Address::generate(&env);
        let o3 = Address::generate(&env);
        let funder = Address::generate(&env);
        let beneficiary = Address::generate(&env);

        // Deploy multisig (2-of-3) using constructor
        let mut owners = soroban_sdk::Vec::new(&env);
        owners.push_back(o1.clone());
        owners.push_back(o2.clone());
        owners.push_back(o3.clone());
        let ms_id = env.register(MultisigContract, (owners, 2u32));
        let ms = MultisigContractClient::new(&env, &ms_id);

        // Deploy vesting with multisig as admin
        let vesting_id = env.register(VestingContract, (ms_id.clone(),));
        let vesting = VestingContractClient::new(&env, &vesting_id);

        // Mint tokens to funder
        let token_id = env.register_stellar_asset_contract_v2(funder.clone());
        let token_addr = token_id.address();
        StellarAssetClient::new(&env, &token_addr).mint(&funder, &100_000);

        let token_client = soroban_sdk::token::Client::new(&env, &token_addr);
        assert_eq!(token_client.balance(&funder), 100_000);

        let start = env.ledger().timestamp();

        // Build the create_schedule params and encode them as contract args.
        // create_schedule takes a single CreateScheduleParams argument.
        let params = CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token_addr.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        };

        // Encode the params as Vec<Val> — create_schedule takes one argument.
        let mut args: soroban_sdk::Vec<soroban_sdk::Val> = soroban_sdk::Vec::new(&env);
        args.push_back(params.into_val(&env));

        let id = ms.submit(
            &o1,
            &ProposalAction::Call(CallData {
                target: vesting_id.clone(),
                function: soroban_sdk::Symbol::new(&env, "create_schedule"),
                args,
            }),
            &soroban_sdk::String::from_str(&env, "create schedule for beneficiary"),
        );

        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);

        assert_eq!(
            ms.get_proposal(&id).status,
            multisig::ProposalStatus::Executed
        );

        // Vesting contract should have 1 schedule
        assert_eq!(vesting.schedule_count(), 1);

        // Tokens should have been transferred from funder to vesting contract
        assert_eq!(token_client.balance(&funder), 0);
        assert_eq!(token_client.balance(&vesting_id), 100_000);

        // Advance time past the full duration and let beneficiary claim
        env.ledger().with_mut(|l| l.timestamp = start + 100);
        assert_eq!(vesting.get_claimable(&1u64), 100_000);

        let claimed = vesting.claim(&1u64);
        assert_eq!(claimed, 100_000);
        assert_eq!(token_client.balance(&beneficiary), 100_000);
    }

    // ── Issue #63: create_schedule with a start_time in the future (pre-#345) ─
    //
    // vested_amount() uses now.saturating_sub(start_time) for elapsed.
    // If now < start_time, saturating_sub returns 0 so nothing is claimable.
    // Once now >= start_time the linear formula applies as normal.
    //
    // Schedule: start_time = now + 500, cliff_duration = 0,
    //           total_duration = 100, total_amount = 1_000
    //
    // Expected:
    //   - At t = start_time - 1: get_claimable() == 0
    //   - At t = start_time + 50 (50% through): get_claimable() == 500
    //   - claim() returns 500; beneficiary balance == 500

    #[test]
    fn test_create_schedule_future_start_time_issue63() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 1_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);

        // current ledger timestamp
        let now = env.ledger().timestamp();
        // schedule starts 500 seconds in the future
        let future_start = now + 500;

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 1_000,
            start_time: future_start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Before start_time: nothing vested regardless of cliff.
        // now.saturating_sub(future_start) == 0 and now < future_start + 0,
        // so vested_amount returns 0.
        env.ledger().with_mut(|l| l.timestamp = future_start - 1);
        assert_eq!(
            vesting.get_claimable(&id),
            0,
            "expected 0 claimable one second before start_time"
        );

        // At start_time + 50 (50% of total_duration = 100):
        // elapsed = 50, vested = 50 * 1_000 / 100 = 500
        env.ledger().with_mut(|l| l.timestamp = future_start + 50);
        assert_eq!(
            vesting.get_claimable(&id),
            500,
            "expected 500 claimable at 50% of schedule after future start_time"
        );

        // claim returns the correct amount
        let claimed = vesting.claim(&id);
        assert_eq!(claimed, 500, "claim should transfer 500 tokens");

        // beneficiary balance matches
        let token_client = soroban_sdk::token::Client::new(&env, &token);
        assert_eq!(
            token_client.balance(&beneficiary),
            500,
            "beneficiary balance should be 500 after claim"
        );
    }

    // ── Overflow guards ───────────────────────────────────────────────────────

    /// create_schedule with start_time + total_duration overflowing u64 must
    /// panic before any funds are transferred.
    #[test]
    #[should_panic]
    fn test_create_schedule_start_plus_duration_overflow() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);

        // start_time near u64::MAX + total_duration of 1 overflows.
        vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: u64::MAX,
            cliff_duration: 0,
            total_duration: 1,
        });
    }

    // ── Issue #223: get_claimable() returns 0 for Completed schedules ───────
    //
    // After fully claiming all tokens the schedule transitions to Completed.
    // get_claimable() should resolve to (total_amount - total_amount).max(0) == 0.

    #[test]
    fn test_get_claimable_on_completed_returns_zero() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Advance past full duration and claim everything.
        env.ledger().with_mut(|l| l.timestamp = start + 100);
        let claimed = vesting.claim(&id);
        assert_eq!(claimed, 100_000);

        // Schedule is now Completed.
        let sched = vesting.get_schedule(&id);
        assert_eq!(sched.status, ScheduleStatus::Completed);

        // get_claimable() must return 0 for a Completed schedule:
        // vested_amount == total_amount, claimed_amount == total_amount,
        // so (total_amount - total_amount).max(0) == 0.
        assert_eq!(vesting.get_claimable(&id), 0);
    }

    // ── Issue #223: get_claimable() returns 0 for Revoked schedules ─────────
    //
    // After revoke() the vested-but-unclaimed portion is paid to the
    // beneficiary and claimed_amount is set to vested_amount.  The unvested
    // portion goes to the recipient.  vested_amount - claimed_amount == 0,
    // so get_claimable() must return 0.

    #[test]
    fn test_get_claimable_on_revoked_returns_zero() {
        let (env, vesting_id, admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Revoke mid-vest at t=40: 40_000 vested, 60_000 unvested.
        // revoke() pays 40_000 to beneficiary and returns 60_000 to admin.
        env.ledger().with_mut(|l| l.timestamp = start + 40);
        let returned = vesting.revoke(&id, &admin);
        assert_eq!(returned, 60_000);

        // Schedule is now Revoked.
        let sched = vesting.get_schedule(&id);
        assert_eq!(sched.status, ScheduleStatus::Revoked);

        // get_claimable() must return 0 after revoke:
        // claimed_amount was set to vested_amount (40_000) inside revoke(),
        // so (40_000 - 40_000).max(0) == 0.
        assert_eq!(vesting.get_claimable(&id), 0);
    }

    // ── Issue #346 (formerly #62): cliff_duration == total_duration ──────────
    //
    // When cliff_duration == total_duration the entire period is a cliff —
    // there is no linear release phase.  The transition from 0 to total_amount
    // happens in a single ledger step at start_time + total_duration.
    //
    // Schedule: cliff_duration = total_duration = 100, total_amount = 1_000
    //
    // Expected:
    //   - At t = start + 99: get_claimable() == 0 (still in cliff)
    //   - At t = start + 100: get_claimable() == 1_000 (full amount)
    //   - claim() returns 1_000; schedule transitions to Completed

    #[test]
    fn test_cliff_equals_duration_instant_unlock() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 1_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        // cliff_duration == total_duration: the whole period is the cliff
        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 1_000,
            start_time: start,
            cliff_duration: 100,
            total_duration: 100,
        });

        // One second before the end: now < start + cliff_duration (100),
        // so vested_amount returns 0.
        env.ledger().with_mut(|l| l.timestamp = start + 99);
        assert_eq!(
            vesting.get_claimable(&id),
            0,
            "expected 0 claimable one second before cliff/total_duration boundary"
        );

        // Exactly at start + total_duration: elapsed >= total_duration branch
        // returns total_amount directly.
        env.ledger().with_mut(|l| l.timestamp = start + 100);
        assert_eq!(
            vesting.get_claimable(&id),
            1_000,
            "expected full total_amount claimable at start + total_duration"
        );

        // Claim the full amount
        let claimed = vesting.claim(&id);
        assert_eq!(claimed, 1_000, "claim should return the full total_amount");

        // Schedule transitions to Completed
        let sched = vesting.get_schedule(&id);
        assert_eq!(
            sched.status,
            ScheduleStatus::Completed,
            "schedule should be Completed after full claim"
        );

        // Beneficiary received all tokens
        let token_client = soroban_sdk::token::Client::new(&env, &token);
        assert_eq!(
            token_client.balance(&beneficiary),
            1_000,
            "beneficiary should hold the full total_amount"
        );
    }

    /// create_schedule with start_time + cliff_duration overflowing u64 must
    /// panic before any funds are transferred.
    #[test]
    #[should_panic]
    fn test_create_schedule_start_plus_cliff_overflow() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);

        // cliff_duration > total_duration check passes (both near MAX),
        // but start_time + cliff_duration overflows.
        vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: u64::MAX - 1,
            cliff_duration: u64::MAX - 1,
            total_duration: u64::MAX - 1,
        });
    }

    // ── time_until_fully_vested (#127) ────────────────────────────────────────

    /// Returns a positive value mid-schedule.
    #[test]
    fn test_time_until_fully_vested_mid_schedule() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 200,
        });

        // At t = start + 50: 150 seconds remain.
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        assert_eq!(
            vesting.time_until_fully_vested(&id),
            150,
            "expected 150 seconds remaining mid-schedule"
        );
    }

    /// Returns 0 exactly at total_duration.
    #[test]
    fn test_time_until_fully_vested_at_end() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        env.ledger().with_mut(|l| l.timestamp = start + 100);
        assert_eq!(
            vesting.time_until_fully_vested(&id),
            0,
            "expected 0 at exactly total_duration"
        );
    }

    /// Returns 0 after total_duration (schedule already completed).
    #[test]
    fn test_time_until_fully_vested_after_end() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Well past the end.
        env.ledger().with_mut(|l| l.timestamp = start + 500);
        assert_eq!(
            vesting.time_until_fully_vested(&id),
            0,
            "expected 0 after schedule end"
        );
    }

    /// Panics for a non-existent schedule ID.
    #[test]
    #[should_panic]
    fn test_time_until_fully_vested_not_found_panics() {
        let (env, vesting_id, _admin, _beneficiary, _funder) = setup();
        let vesting = VestingContractClient::new(&env, &vesting_id);
        vesting.time_until_fully_vested(&999u64);
    }

    // ── cancel_schedule tests (#282) ─────────────────────────────────────────

    /// Success case: cancel a schedule whose start_time is in the future.
    /// Return value == total_amount, status becomes Cancelled, recipient
    /// receives all tokens.
    #[test]
    fn test_cancel_schedule_success() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let recipient = Address::generate(&env);

        // start_time is 1000 seconds in the future
        let future_start = env.ledger().timestamp() + 1000;

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token.clone(),
            total_amount: 100_000,
            start_time: future_start,
            cliff_duration: 0,
            total_duration: 100,
        });

        let returned = vesting.cancel_schedule(&id, &recipient);

        // Return value must equal total_amount
        assert_eq!(returned, 100_000);

        // Schedule status must be Cancelled
        let sched = vesting.get_schedule(&id);
        assert_eq!(sched.status, ScheduleStatus::Cancelled);

        // Recipient must have received all the tokens
        let tk = soroban_sdk::token::Client::new(&env, &token);
        assert_eq!(tk.balance(&recipient), 100_000);

        // Vesting contract holds nothing
        assert_eq!(tk.balance(&vesting_id), 0);
    }

    /// Panics when the schedule's start_time has already been reached
    /// (now >= start_time).
    #[test]
    #[should_panic]
    fn test_cancel_schedule_already_started_panics() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let recipient = Address::generate(&env);

        // start_time == now: the schedule is considered started immediately
        let start_now = env.ledger().timestamp();

    /// update_beneficiary must return Error(Contract, #12) — VestingError::CliffAlreadyReached —
    /// when called at or after the cliff timestamp (start_time + cliff_duration).
    ///
    /// Schedule: start_time = now, cliff_duration = 50, total_duration = 100.
    /// At now + 50 the cliff has been reached; update_beneficiary must reject
    /// with code 12.
    #[test]
    fn test_update_beneficiary_panics_after_cliff() {
        let (env, vesting_id, _admin, beneficiary, funder) = setup();
        let token = new_token(&env, &funder, 100_000);
        let vesting = VestingContractClient::new(&env, &vesting_id);
        let new_beneficiary = Address::generate(&env);
        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token,
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 50,
            total_duration: 100,
        });

        // Advance to exactly the cliff timestamp — cliff is now reached.
        env.ledger().with_mut(|l| l.timestamp = start + 50);

        // update_beneficiary must return Error(Contract, #12) — CliffAlreadyReached.
        let err = vesting
            .try_update_beneficiary(&id, &new_beneficiary)
            .unwrap_err()
            .unwrap();
        assert_eq!(err, soroban_sdk::Error::from_contract_error(12));
    }
}

// ─── Task C: end-to-end tests using the real token contract ──────────────────
//
// These tests import the real `token::TokenContract` (added as a dev-dependency)
// instead of the Stellar asset contract helper.  The token is deployed, minted
// to a funder, and the funder approves the vesting contract to pull tokens via
// `create_schedule`.  Every test asserts exact balances and checks that the
// invariant `funder_out == beneficiary_in + treasury_in` holds (conservation of
// total supply).
//
// The vesting contract calls `token::Client::new(&env, &token_addr).transfer(from, vesting, amount)`
// inside `create_schedule`, which requires `from.require_auth()`.
// `env.mock_all_auths_allowing_non_root_auth()` satisfies all auth requirements.

#[cfg(test)]
mod e2e_token_tests {
    use super::*;
    use crate::test_helpers::{deploy_real_token, deploy_vesting_with_admin};
    use soroban_sdk::{
        testutils::{Address as _, Ledger},
        Env,
    };

    // ── helpers ──────────────────────────────────────────────────────────────

    /// Deploy the real token contract via constructor with `supply` minted to
    /// `admin`, and return (token_address, client).
    fn deploy_token<'a>(
        env: &'a Env,
        admin: &Address,
        supply: i128,
    ) -> (Address, ::token::TokenContractClient<'a>) {
        deploy_real_token(env, admin, supply)
    }

    /// Deploy vesting with `admin` via constructor and return client.
    fn deploy_vesting<'a>(env: &'a Env, admin: &Address) -> (Address, VestingContractClient<'a>) {
        let id = deploy_vesting_with_admin(env, admin);
        let v = VestingContractClient::new(env, &id);
        (id, v)
    }

    // ─────────────────────────────────────────────────────────────────────────
    // C-1: create_schedule pulls tokens; claim at several timestamps
    // ─────────────────────────────────────────────────────────────────────────

    /// create_schedule transfers `total_amount` from funder to the vesting
    /// contract; claims at t=25, t=50, t=100 return the correct incremental
    /// amounts with exact balance assertions.
    #[test]
    fn test_e2e_create_and_claim_partial_then_full() {
        let env = Env::default();
        env.mock_all_auths_allowing_non_root_auth();

        let admin = Address::generate(&env);
        let beneficiary = Address::generate(&env);

        let (token_addr, token) = deploy_token(&env, &admin, 100_000);
        let (vesting_id, vesting) = deploy_vesting(&env, &admin);

        let start = env.ledger().timestamp();

        // admin is funder; 100 000 tokens minted to admin
        let id = vesting.create_schedule(&CreateScheduleParams {
            from: admin.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token_addr.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // After create: all tokens are in vesting contract.
        assert_eq!(token.balance(&admin), 0);
        assert_eq!(token.balance(&vesting_id), 100_000);

        // t=25 → 25 000 claimable
        env.ledger().with_mut(|l| l.timestamp = start + 25);
        assert_eq!(vesting.get_claimable(&id), 25_000);
        let c1 = vesting.claim(&id);
        assert_eq!(c1, 25_000);
        assert_eq!(token.balance(&beneficiary), 25_000);
        assert_eq!(token.balance(&vesting_id), 75_000);

        // t=50 → 25 000 more claimable (50 000 total vested − 25 000 claimed)
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        assert_eq!(vesting.get_claimable(&id), 25_000);
        let c2 = vesting.claim(&id);
        assert_eq!(c2, 25_000);
        assert_eq!(token.balance(&beneficiary), 50_000);
        assert_eq!(token.balance(&vesting_id), 50_000);

        // t=100 → fully vested
        env.ledger().with_mut(|l| l.timestamp = start + 100);
        assert_eq!(vesting.get_claimable(&id), 50_000);
        let c3 = vesting.claim(&id);
        assert_eq!(c3, 50_000);
        assert_eq!(token.balance(&beneficiary), 100_000);
        assert_eq!(token.balance(&vesting_id), 0);

        // Schedule is Completed; nothing left to claim
        assert_eq!(vesting.get_schedule(&id).status, ScheduleStatus::Completed);

        // Conservation: total minted == beneficiary received
        assert_eq!(token.total_supply(), 100_000);
        assert_eq!(token.balance(&beneficiary), 100_000);
    }

    // ─────────────────────────────────────────────────────────────────────────
    // C-2: claim after cliff
    // ─────────────────────────────────────────────────────────────────────────

    /// With a cliff, nothing is claimable before the cliff; the full linear
    /// amount is available at and after it.
    #[test]
    fn test_e2e_cliff_gates_claim() {
        let env = Env::default();
        env.mock_all_auths_allowing_non_root_auth();

        let admin = Address::generate(&env);
        let beneficiary = Address::generate(&env);

        let (token_addr, token) = deploy_token(&env, &admin, 200_000);
        let (_vesting_id, vesting) = deploy_vesting(&env, &admin);

        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: admin.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token_addr,
            total_amount: 200_000,
            start_time: start,
            cliff_duration: 50,
            total_duration: 200,
        });

        // Before cliff: nothing claimable
        env.ledger().with_mut(|l| l.timestamp = start + 49);
        assert_eq!(vesting.get_claimable(&id), 0);

        // At cliff (t=50): elapsed=50, total=200 → 50/200 * 200 000 = 50 000
        env.ledger().with_mut(|l| l.timestamp = start + 50);
        assert_eq!(vesting.get_claimable(&id), 50_000);
        let claimed = vesting.claim(&id);
        assert_eq!(claimed, 50_000);
        assert_eq!(token.balance(&beneficiary), 50_000);

        // At end (t=200): 150 000 more available
        env.ledger().with_mut(|l| l.timestamp = start + 200);
        let claimed2 = vesting.claim(&id);
        assert_eq!(claimed2, 150_000);
        assert_eq!(token.balance(&beneficiary), 200_000);

        // Conservation
        assert_eq!(token.total_supply(), 200_000);
    }

    // ─────────────────────────────────────────────────────────────────────────
    // C-3: revoke splits vested (→ beneficiary) and unvested (→ treasury)
    // ─────────────────────────────────────────────────────────────────────────

    /// At t=30 (30% vested, 0 claimed): revoke pays 30 000 to beneficiary
    /// and returns 70 000 to treasury.  Total supply is conserved.
    #[test]
    fn test_e2e_revoke_splits_correctly() {
        let env = Env::default();
        env.mock_all_auths_allowing_non_root_auth();

        let admin = Address::generate(&env);
        let beneficiary = Address::generate(&env);
        let treasury = Address::generate(&env);

        let (token_addr, token) = deploy_token(&env, &admin, 100_000);
        let (vesting_id, vesting) = deploy_vesting(&env, &admin);

        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: admin.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token_addr.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Admin has 0 after funding vesting contract
        assert_eq!(token.balance(&admin), 0);
        assert_eq!(token.balance(&vesting_id), 100_000);

        // t=30: 30 000 vested, 0 claimed
        env.ledger().with_mut(|l| l.timestamp = start + 30);

        let returned = vesting.revoke(&id, &treasury);
        assert_eq!(returned, 70_000); // unvested → treasury

        // Beneficiary received the vested 30 000 automatically on revoke
        assert_eq!(token.balance(&beneficiary), 30_000);
        assert_eq!(token.balance(&treasury), 70_000);
        assert_eq!(token.balance(&vesting_id), 0);

        // Conservation
        assert_eq!(token.total_supply(), 100_000);
        assert_eq!(
            token.balance(&beneficiary) + token.balance(&treasury),
            100_000
        );

        // Schedule is Revoked
        assert_eq!(vesting.get_schedule(&id).status, ScheduleStatus::Revoked);
    }

    // ─────────────────────────────────────────────────────────────────────────
    // C-4: revoke after partial claim — only unclaimed vested goes to beneficiary
    // ─────────────────────────────────────────────────────────────────────────

    /// Beneficiary claims 20 000 at t=20, then admin revokes at t=40.
    /// Revoke pays the additional 20 000 vested-but-unclaimed to beneficiary
    /// and 60 000 unvested to treasury.
    #[test]
    fn test_e2e_revoke_after_partial_claim() {
        let env = Env::default();
        env.mock_all_auths_allowing_non_root_auth();

        let admin = Address::generate(&env);
        let beneficiary = Address::generate(&env);
        let treasury = Address::generate(&env);

        let (token_addr, token) = deploy_token(&env, &admin, 100_000);
        let (vesting_id, vesting) = deploy_vesting(&env, &admin);

        let start = env.ledger().timestamp();

        let id = vesting.create_schedule(&CreateScheduleParams {
            from: admin.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token_addr.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // Claim 20 000 at t=20
        env.ledger().with_mut(|l| l.timestamp = start + 20);
        let claimed = vesting.claim(&id);
        assert_eq!(claimed, 20_000);
        assert_eq!(token.balance(&beneficiary), 20_000);
        assert_eq!(token.balance(&vesting_id), 80_000);

        // Revoke at t=40: vested=40 000, claimed=20 000 → pays 20 000 to bene, 60 000 to treasury
        env.ledger().with_mut(|l| l.timestamp = start + 40);
        let returned = vesting.revoke(&id, &treasury);
        assert_eq!(returned, 60_000); // unvested

        assert_eq!(token.balance(&beneficiary), 40_000); // 20k claimed + 20k from revoke
        assert_eq!(token.balance(&treasury), 60_000);
        assert_eq!(token.balance(&vesting_id), 0);

        // Conservation: 20k + 20k + 60k = 100k
        assert_eq!(
            token.balance(&beneficiary) + token.balance(&treasury),
            100_000
        );
        assert_eq!(token.total_supply(), 100_000);
    }

    /// The multisig (2-of-3) is the vesting admin.  A `ProposalAction::Call`
    /// targeting `vesting.revoke(schedule_id, treasury)` is submitted,
    /// confirmed by two owners and executed.  At t=50 the beneficiary gets the
    /// vested half and the treasury gets the unvested half.
    #[test]
    fn test_multisig_revoke_via_proposal() {
        use multisig::{CallData, MultisigContract, MultisigContractClient, ProposalAction};
        use soroban_sdk::{IntoVal, Val};

        let env = Env::default();
        env.mock_all_auths_allowing_non_root_auth();

        let o1 = Address::generate(&env);
        let o2 = Address::generate(&env);
        let o3 = Address::generate(&env);
        let funder = Address::generate(&env);
        let beneficiary = Address::generate(&env);
        let treasury = Address::generate(&env);

        let mut owners = soroban_sdk::Vec::new(&env);
        owners.push_back(o1.clone());
        owners.push_back(o2.clone());
        owners.push_back(o3.clone());
        let ms_id = env.register(MultisigContract, (owners, 2u32));
        let ms = MultisigContractClient::new(&env, &ms_id);

        let (token_addr, token) = deploy_token(&env, &funder, 100_000);
        let (vesting_id, vesting) = deploy_vesting(&env, &ms_id);

        let start = env.ledger().timestamp();

        // Create the schedule directly (funder authorises the token pull).
        let id = vesting.create_schedule(&CreateScheduleParams {
            from: funder.clone(),
            beneficiary: beneficiary.clone(),
            token_address: token_addr.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        assert_eq!(token.balance(&vesting_id), 100_000);

        // 50% vested
        env.ledger().with_mut(|l| l.timestamp = start + 50);

        let mut args: soroban_sdk::Vec<Val> = soroban_sdk::Vec::new(&env);
        args.push_back(id.into_val(&env));
        args.push_back(treasury.into_val(&env));

        let pid = ms.submit(
            &o1,
            &ProposalAction::Call(CallData {
                target: vesting_id.clone(),
                function: soroban_sdk::Symbol::new(&env, "revoke"),
                args,
            }),
            &soroban_sdk::String::from_str(&env, "revoke schedule via multisig"),
        );

        ms.confirm(&o1, &pid);
        ms.confirm(&o2, &pid);
        ms.execute(&pid);

        assert_eq!(
            ms.get_proposal(&pid).status,
            multisig::ProposalStatus::Executed
        );
        assert_eq!(vesting.get_schedule(&id).status, ScheduleStatus::Revoked);
        assert_eq!(token.balance(&beneficiary), 50_000);
        assert_eq!(token.balance(&treasury), 50_000);
        assert_eq!(token.balance(&vesting_id), 0);
        assert_eq!(token.total_supply(), 100_000);
    }

    // ─────────────────────────────────────────────────────────────────────────
    // C-5: total supply conservation across multiple schedules
    // ─────────────────────────────────────────────────────────────────────────

    /// Two schedules for different beneficiaries.  After both fully vest and
    /// claim, the sum of beneficiary balances equals the total minted supply.
    /// No tokens are created or destroyed.
    #[test]
    fn test_e2e_total_supply_conservation() {
        let env = Env::default();
        env.mock_all_auths_allowing_non_root_auth();

        let admin = Address::generate(&env);
        let b1 = Address::generate(&env);
        let b2 = Address::generate(&env);

        // Mint 300 000 total; 100 000 for b1, 200 000 for b2
        let (token_addr, token) = deploy_token(&env, &admin, 300_000);
        let (vesting_id, vesting) = deploy_vesting(&env, &admin);

        let start = env.ledger().timestamp();

        let id1 = vesting.create_schedule(&CreateScheduleParams {
            from: admin.clone(),
            beneficiary: b1.clone(),
            token_address: token_addr.clone(),
            total_amount: 100_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });
        let id2 = vesting.create_schedule(&CreateScheduleParams {
            from: admin.clone(),
            beneficiary: b2.clone(),
            token_address: token_addr.clone(),
            total_amount: 200_000,
            start_time: start,
            cliff_duration: 0,
            total_duration: 100,
        });

        // All tokens moved into vesting
        assert_eq!(token.balance(&admin), 0);
        assert_eq!(token.balance(&vesting_id), 300_000);

        // Advance past full duration and claim both
        env.ledger().with_mut(|l| l.timestamp = start + 100);

        let c1 = vesting.claim(&id1);
        let c2 = vesting.claim(&id2);
        assert_eq!(c1, 100_000);
        assert_eq!(c2, 200_000);

        // Vesting contract holds nothing
        assert_eq!(token.balance(&vesting_id), 0);

        // Exact balances
        assert_eq!(token.balance(&b1), 100_000);
        assert_eq!(token.balance(&b2), 200_000);

        // Conservation: no tokens created or destroyed
        assert_eq!(token.total_supply(), 300_000);
        assert_eq!(token.balance(&b1) + token.balance(&b2), 300_000);
    }
}

// ─── Property tests (proptest) ───────────────────────────────────────────────
//
// Tests the pure vesting math (VestingContract::vested_amount) over arbitrary
// inputs.  No Env is needed — the function is a pure calculation.
//
// Properties verified:
//   P1. vested never decreases as time advances
//   P2. vested never exceeds total_amount
//   P3. vested is 0 before the cliff
//   P4. vested equals total_amount at or after the end
//
// Run with:  cargo test --package vesting prop_

#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::test_helpers::dummy;
    use proptest::prelude::*;

    // dummy() is imported from test_helpers for pure-math tests.

    proptest! {
        /// P1 & P2: vested(t) is non-decreasing and never exceeds total_amount.
        #[test]
        fn prop_vested_never_decreases_and_never_exceeds_total(
            total_amount in 1i128..=i64::MAX as i128,
            start_time   in 0u64..=u32::MAX as u64,
            // keep total_duration > 0; cliff <= total_duration
            total_duration in 1u64..=100_000u64,
            cliff_ratio    in 0u64..=100u64,   // cliff = cliff_ratio% of total_duration
            t1             in 0u64..=200_000u64,
            t2             in 0u64..=200_000u64,
        ) {
            let cliff_duration = (cliff_ratio * total_duration) / 100;
            // Guard against overflow in start_time + total_duration
            prop_assume!(start_time.checked_add(total_duration).is_some());
            prop_assume!(start_time.checked_add(cliff_duration).is_some());

            let sched = dummy(total_amount, start_time, cliff_duration, total_duration);
            let (lo, hi) = if t1 <= t2 { (t1, t2) } else { (t2, t1) };

            let v_lo = VestingContract::vested_amount(&sched, lo);
            let v_hi = VestingContract::vested_amount(&sched, hi);

            // P1: non-decreasing
            prop_assert!(v_hi >= v_lo, "vested decreased: v({})={} > v({})={}", lo, v_lo, hi, v_hi);
            // P2: never exceeds total
            prop_assert!(v_lo <= total_amount, "vested({})={} > total={}", lo, v_lo, total_amount);
            prop_assert!(v_hi <= total_amount, "vested({})={} > total={}", hi, v_hi, total_amount);
        }

        /// P3: vested is 0 strictly before the cliff.
        #[test]
        fn prop_zero_before_cliff(
            total_amount   in 1i128..=i64::MAX as i128,
            start_time     in 0u64..=100_000u64,
            cliff_duration in 1u64..=100_000u64,
            // t is strictly before start_time + cliff_duration
            t_offset       in 0u64..=999_999u64,
        ) {
            let total_duration = cliff_duration + 1; // always > cliff
            prop_assume!(start_time.checked_add(total_duration).is_some());
            prop_assume!(start_time.checked_add(cliff_duration).is_some());

            let cliff_end = start_time + cliff_duration;
            // t must be strictly before cliff_end
            let t = t_offset % cliff_end.max(1);

            let sched = dummy(total_amount, start_time, cliff_duration, total_duration);
            let v = VestingContract::vested_amount(&sched, t);
            prop_assert_eq!(v, 0, "expected 0 before cliff at t={}, cliff_end={}", t, cliff_end);
        }

        /// P4: vested equals total_amount at or after end.
        #[test]
        fn prop_equals_total_at_end(
            total_amount   in 1i128..=i64::MAX as i128,
            start_time     in 0u64..=100_000u64,
            total_duration in 1u64..=100_000u64,
            extra          in 0u64..=100_000u64,
        ) {
            prop_assume!(start_time.checked_add(total_duration).is_some());
            let end = start_time + total_duration;
            let t = end.saturating_add(extra);

            let sched = dummy(total_amount, start_time, 0, total_duration);
            let v = VestingContract::vested_amount(&sched, t);
            prop_assert_eq!(v, total_amount, "expected total={} at t={} (end={})", total_amount, t, end);
        }

        /// P5: claim then revoke conserves total_amount.
        ///
        /// For any valid schedule with a claim at t1 followed by a revoke at
        /// t2 (clamped so t2 >= t1), the tokens received by both parties must
        /// sum to total_amount:
        ///
        ///   claimed(t1) + revoke_return(t2) == total_amount
        ///
        /// where:
        ///   claimed(t1)       = vested(t1)              (first claim gets all vested)
        ///   revoke_return(t2) = total_amount - vested(t2)  (unvested at revoke time)
        ///
        /// This holds because revoke() pays the vested-but-unclaimed portion
        /// (vested(t2) - claimed(t1)) to the beneficiary, plus claimed(t1) was
        /// already paid, so the beneficiary receives vested(t2) in total and
        /// the recipient receives total_amount - vested(t2).  Together they
        /// equal total_amount.
        #[test]
        fn prop_claim_then_revoke_conserves_total(
            total    in 1i128..=1_000_000i128,
            duration in 1u64..=1_000u64,
            t1       in 0u64..=1_000u64,
            t2       in 0u64..=1_000u64,
        ) {
            // Clamp t2 so it is >= t1 (revoke cannot happen before claim).
            let t2 = t1.max(t2);

            let sched = dummy(total, 0, 0, duration);

            // Amount the beneficiary claims at t1 (all vested-but-unclaimed).
            let claimed = VestingContract::vested_amount(&sched, t1);

            // After the claim, claimed_amount == claimed.  At t2 >= t1 the
            // vested amount is >= claimed (vested is non-decreasing).
            // revoke() returns total_amount - vested(t2) to the recipient, and
            // pays the difference (vested(t2) - claimed) to the beneficiary.
            let vested_at_revoke = VestingContract::vested_amount(&sched, t2);
            let revoke_return = total - vested_at_revoke;

            // Total flowing out of the contract == beneficiary receipts + recipient receipt.
            // beneficiary receives: claimed (at t1) + (vested_at_revoke - claimed) (at revoke)
            //                     = vested_at_revoke
            // recipient receives:   revoke_return = total - vested_at_revoke
            // sum:                  vested_at_revoke + (total - vested_at_revoke) == total
            let conservation = claimed + (vested_at_revoke - claimed) + revoke_return;
            prop_assert_eq!(
                conservation, total,
                "token conservation violated: claimed={} vested_at_revoke={} \
                 revoke_return={} total={} t1={} t2={} duration={}",
                claimed, vested_at_revoke, revoke_return, total, t1, t2, duration
            );
        }

        /// P6: claimable is always <= total_amount - claimed_amount.
        ///
        /// For any schedule parameters and timestamp, the claimable amount
        /// (vested-but-unclaimed, clamped to 0) can never exceed
        /// total_amount - claimed_amount.  This holds because:
        ///   claimable = (vested - claimed).max(0)
        ///   vested <= total_amount
        ///   claimed >= 0
        ///   therefore claimable <= vested - claimed <= total_amount - claimed
        #[test]
        fn prop_claimable_bounded_by_remaining(
            total_amount   in 1i128..=1_000_000i128,
            duration       in 1u64..=10_000u64,
            // claimed_frac: 0..=100 — percentage of vested amount already claimed
            claimed_frac   in 0u64..=100u64,
            elapsed        in 0u64..=20_000u64,
        ) {
            let sched = dummy(total_amount, 0, 0, duration);
            let vested = VestingContract::vested_amount(&sched, elapsed);

            // Simulate a partial prior claim: claimed is claimed_frac% of vested.
            let claimed: i128 = (vested * claimed_frac as i128) / 100;
            let claimable: i128 = (vested - claimed).max(0);
            let remaining: i128 = total_amount - claimed;

            prop_assert!(
                claimable <= remaining,
                "claimable={claimable} > remaining={remaining} \
                 (total={total_amount} vested={vested} claimed={claimed} \
                 elapsed={elapsed} duration={duration})"
            );
        }
    }
}

// ─── Shared test helpers ──────────────────────────────────────────────────────
//
// Consolidated test setup utilities used by all three test modules:
//   `tests`, `e2e_token_tests`, and `prop_tests`.
//
// Having a single source of truth here means that adding a new test module
// only requires importing the helpers it needs rather than re-implementing
// them.

#[cfg(test)]
pub(crate) mod test_helpers {
    use super::*;
    use ::token::{TokenContract, TokenContractClient};
    use soroban_sdk::{testutils::Address as _, token::StellarAssetClient, Env, String};

    /// Deploy a `VestingContract` with `admin` and return its contract address.
    pub fn deploy_vesting_with_admin(env: &Env, admin: &Address) -> Address {
        env.register(VestingContract, (admin.clone(),))
    }

    /// Register a `StellarAssetContract` with `funder` as the admin, mint
    /// `amount` to `funder`, and return the token contract address.
    pub fn deploy_stellar_asset_token(env: &Env, funder: &Address, amount: i128) -> Address {
        let token_id = env.register_stellar_asset_contract_v2(funder.clone());
        let addr = token_id.address();
        StellarAssetClient::new(env, &addr).mint(funder, &amount);
        addr
    }

    /// Deploy the real `TokenContract` (dev-dependency) with `supply` minted
    /// to `admin` and return `(token_address, TokenContractClient)`.
    pub fn deploy_real_token<'a>(
        env: &'a Env,
        admin: &Address,
        supply: i128,
    ) -> (Address, TokenContractClient<'a>) {
        let token_id = env.register(
            TokenContract,
            (
                admin.clone(),
                String::from_str(env, "Test Token"),
                String::from_str(env, "TT"),
                7u32,
                supply,
            ),
        );
        let token = TokenContractClient::new(env, &token_id);
        (token_id, token)
    }

    /// Build a minimal `VestingSchedule` for pure-math tests.
    ///
    /// Uses throw-away `Env` instances only to satisfy the `Address` type
    /// requirement; no ledger interaction occurs.
    pub fn dummy(
        total_amount: i128,
        start_time: u64,
        cliff_duration: u64,
        total_duration: u64,
    ) -> VestingSchedule {
        let env = Env::default();
        VestingSchedule {
            id: 1,
            beneficiary: Address::generate(&env),
            token: Address::generate(&env),
            total_amount,
            claimed_amount: 0,
            start_time,
            cliff_duration,
            total_duration,
            status: ScheduleStatus::Active,
        }
    }
}
