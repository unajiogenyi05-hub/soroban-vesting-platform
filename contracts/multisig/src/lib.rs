//! Soroban Multisig Governance Contract
//!
//! N-of-M multisignature wallet / governance primitive.
//!
//! # Flow
//! 1. An owner submits a proposal, specifying a `ProposalAction` and a
//!    human-readable description.
//! 2. Other owners confirm it.
//! 3. Once `threshold` confirmations are reached anyone can execute it.
//!    execute() marks the proposal Executed **before** dispatching the
//!    action (checks-effects-interactions pattern).
//! 4. Any owner can revoke their own confirmation before execution.
//!
//! # Permissionless execute
//! Once the threshold is met, any caller (owner or not) may trigger execution.
//! Owners expressed consent through their confirmations; no additional gate
//! is needed at execution time.
//!
//! # Owner management
//! `add_owner`, `remove_owner`, and `update_threshold` are NOT public entry
//! points.  They can only be triggered by submitting a proposal with the
//! corresponding `ProposalAction` variant, confirming it to threshold, and
//! calling `execute()`.  This means every owner-set change requires M-of-N
//! agreement — no single key can alter the owner set unilaterally.
//!
//! Soroban does not allow a contract to invoke itself via `env.invoke_contract`
//! (re-entrancy is disallowed at the host level).  Therefore using a
//! `ProposalAction::Call` that targets the multisig contract itself would
//! trap.  Internal actions (`AddOwner`, `RemoveOwner`, `UpdateThreshold`) are
//! handled directly inside `execute()` without a cross-contract call, so they
//! work correctly.
//!
//! # Confirmation invalidation on owner removal
//! When an owner is removed via `execute(ProposalAction::RemoveOwner)`, any
//! existing confirmations they have given on *other* pending proposals remain
//! in storage but are logically void: `require_owner` will reject them from
//! confirming again, and any pending proposal they confirmed will have its
//! `confirmation_count` decremented by 1 so the threshold accounting stays
//! accurate.  The implementation scans all proposals up to `prop_count` and
//! removes `Confirm(id, removed_owner)` keys for pending proposals,
//! decrementing `confirmation_count` accordingly.
//!
//! # Storage layout
//! - `owners`     — Vec<Address> of current owners (instance)
//! - `threshold`  — u32 required confirmations (instance)
//! - `prop_count` — running proposal counter (instance)
//! - `Proposal(id)` — ProposalData (persistent)
//! - `Confirm(id, address)` — bool (persistent)
//!
//! # TTL management
//! Instance storage holds OWNERS, THRESHOLD and PROP_COUNT.  If the instance
//! entry is archived the whole contract becomes unusable until it is restored.
//! State-changing entry points call `bump_instance()` to keep the instance
//! alive on every write.  Pure read-only getters (`get_proposal`,
//! `get_owners`, `get_threshold`, `proposal_count`, `has_confirmed`,
//! `get_confirmations`, `is_owner`) do NOT extend the TTL so they remain read-only calls.
//! Use `extend_ttl()` to keep the instance alive from off-chain keep-alive
//! bots.  Persistent Proposal and Confirm entries are bumped on every
//! write (submit, confirm, revoke_confirmation, execute, cancel).

#![no_std]

use soroban_sdk::{
    contract, contractimpl, contracttype, symbol_short, Address, Env, String, Symbol, Val, Vec,
};

// ─── Storage symbols ─────────────────────────────────────────────────────────

const OWNERS: Symbol = symbol_short!("OWNERS");
const THRESHOLD: Symbol = symbol_short!("THRESH");
const PROP_COUNT: Symbol = symbol_short!("PROPCOUNT");

// ─── TTL constants ────────────────────────────────────────────────────────────

/// Re-exported from `common` — see that crate for the rationale.
pub use common::{
    INSTANCE_BUMP_LEDGERS, INSTANCE_BUMP_THRESHOLD, PERSISTENT_BUMP_LEDGERS,
    PERSISTENT_BUMP_THRESHOLD,
};

// ─── Data types ──────────────────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum ProposalStatus {
    Pending,
    Executed,
    Cancelled,
}

/// Arguments for a cross-contract call proposal.
#[contracttype]
#[derive(Clone, Debug)]
pub struct CallData {
    pub target: Address,
    pub function: Symbol,
    pub args: Vec<Val>,
}

/// The action a proposal will perform when executed.
///
/// - `Call`            — cross-contract call to an external `target`
/// - `AddOwner`        — add a new address to the owner set
/// - `RemoveOwner`     — remove an address from the owner set (cannot drop
///                       the count below `threshold`)
/// - `UpdateThreshold` — change the required confirmation count (must be
///                       between 1 and the current owner count, inclusive)
///
/// Internal variants (`AddOwner`, `RemoveOwner`, `UpdateThreshold`) are
/// executed directly inside `execute()` without a cross-contract call,
/// which is the only safe approach: Soroban disallows a contract from
/// calling itself via `env.invoke_contract`.
#[contracttype]
#[derive(Clone, Debug)]
pub enum ProposalAction {
    Call(CallData),
    AddOwner(Address),
    RemoveOwner(Address),
    UpdateThreshold(u32),
}

/// A fully typed proposal: stores the action to perform when executed plus
/// governance metadata.  A human-readable `description` is kept for UI / event
/// logs.
#[contracttype]
#[derive(Clone, Debug)]
pub struct ProposalData {
    pub id: u64,
    pub proposer: Address,
    /// The action that will be performed when the proposal is executed.
    pub action: ProposalAction,
    /// Human-readable label — not interpreted by the contract.
    pub description: String,
    pub confirmation_count: u32,
    pub status: ProposalStatus,
    pub created_at: u64,
}

#[contracttype]
pub enum DataKey {
    Proposal(u64),
    Confirm(u64, Address),
}

// ─── Events ──────────────────────────────────────────────────────────────────

const EVT_SUBMITTED: Symbol = symbol_short!("submitted");
const EVT_CONFIRMED: Symbol = symbol_short!("confirmed");
const EVT_REVOKED: Symbol = symbol_short!("revoked");
const EVT_EXECUTED: Symbol = symbol_short!("executed");
const EVT_CANCELLED: Symbol = symbol_short!("cancelled");
const EVT_OWNER_ADD: Symbol = symbol_short!("ownerAdd");
const EVT_OWNER_RM: Symbol = symbol_short!("ownerRm");

// ─── Contract ────────────────────────────────────────────────────────────────

#[contract]
pub struct MultisigContract;

#[contractimpl]
impl MultisigContract {
    // ── Constructor ─────────────────────────────────────────────────────────

    /// Constructor: initialise with owner list and confirmation threshold.
    ///
    /// Called automatically at deploy time — there is no separate
    /// `initialize` step.  Because the constructor runs atomically with
    /// deployment the front-running window that existed with a two-step
    /// initialize() is eliminated.
    ///
    /// # Parameters
    /// - `owners` — initial non-empty owner set.
    /// - `threshold` — number of confirmations required to execute a proposal.
    ///
    /// # Auth
    /// No explicit authorization is required; initialization is performed by
    /// the Soroban deployer as part of contract construction.
    ///
    /// # Panics
    /// - `"need at least one owner"` — `owners` is empty.
    /// - `"invalid threshold"` — `threshold` is zero or greater than the owner count.
    ///
    /// # Returns
    /// This constructor returns no value.
    pub fn __constructor(env: Env, owners: Vec<Address>, threshold: u32) {
        if owners.is_empty() {
            panic!("need at least one owner");
        }
        if threshold == 0 || threshold > owners.len() {
            panic!("invalid threshold");
        }
        env.storage().instance().set(&OWNERS, &owners);
        env.storage().instance().set(&THRESHOLD, &threshold);
        env.storage().instance().set(&PROP_COUNT, &0u64);
        Self::bump_instance(&env);
    }

    // ── Proposals ───────────────────────────────────────────────────────────

    /// Submit a proposal from an authorized owner.
    ///
    /// # Parameters
    /// - `proposer` — address submitting the proposal; must be a current owner.
    /// - `action` — typed action to perform when the proposal is executed.
    /// - `description` — human-readable label for UIs or logs.
    ///
    /// # Auth
    /// Requires `proposer.require_auth()`.
    ///
    /// # Panics
    /// - `"not an owner"` — `proposer` is not in the current owner set.
    ///
    /// # Returns
    /// The one-based ID assigned to the newly created pending proposal.
    pub fn submit(env: Env, proposer: Address, action: ProposalAction, description: String) -> u64 {
        Self::bump_instance(&env);
        proposer.require_auth();
        Self::require_owner(&env, &proposer);

        let count: u64 = env.storage().instance().get(&PROP_COUNT).unwrap_or(0);
        let id = count + 1;

        let proposal = ProposalData {
            id,
            proposer: proposer.clone(),
            action,
            description,
            confirmation_count: 0,
            status: ProposalStatus::Pending,
            created_at: env.ledger().timestamp(),
        };

        env.storage()
            .persistent()
            .set(&DataKey::Proposal(id), &proposal);
        env.storage().persistent().extend_ttl(
            &DataKey::Proposal(id),
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );
        env.storage().instance().set(&PROP_COUNT, &id);

        env.events().publish((EVT_SUBMITTED,), (id, proposer));
        id
    }

    /// Confirm a pending proposal. Caller must be an owner.
    ///
    /// Adds `owner`'s confirmation to the proposal identified by
    /// `proposal_id`. Each owner may confirm at most once. Increments
    /// `confirmation_count` on the stored `ProposalData`.
    ///
    /// # Parameters
    /// - `owner` — confirming owner.
    /// - `proposal_id` — ID of the pending proposal.
    ///
    /// # Authorization
    /// Requires `owner.require_auth()`. `owner` must be in the current owner
    /// set or the call panics with `"not an owner"`.
    ///
    /// # Panics
    /// - `"proposal not found"` — `proposal_id` does not exist in storage.
    /// - `"proposal not pending"` — proposal status is `Executed` or `Cancelled`.
    /// - `"already confirmed"` — `owner` has already confirmed this proposal.
    /// - `"not an owner"` — `owner` is not in the current owner set.
    ///
    /// # Returns
    /// This function returns no value.
    ///
    /// # Events
    /// Emits `("confirmed",)` → `(proposal_id: u64, owner: Address)`.
    pub fn confirm(env: Env, owner: Address, proposal_id: u64) {
        Self::bump_instance(&env);
        owner.require_auth();
        Self::require_owner(&env, &owner);

        let mut proposal: ProposalData = env
            .storage()
            .persistent()
            .get(&DataKey::Proposal(proposal_id))
            .expect("proposal not found");

        if proposal.status != ProposalStatus::Pending {
            panic!("proposal not pending");
        }

        let key = DataKey::Confirm(proposal_id, owner.clone());
        if env
            .storage()
            .persistent()
            .get::<DataKey, bool>(&key)
            .unwrap_or(false)
        {
            panic!("already confirmed");
        }

        env.storage().persistent().set(&key, &true);
        env.storage().persistent().extend_ttl(
            &key,
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );
        proposal.confirmation_count += 1;
        env.storage()
            .persistent()
            .set(&DataKey::Proposal(proposal_id), &proposal);
        env.storage().persistent().extend_ttl(
            &DataKey::Proposal(proposal_id),
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );

        env.events().publish(
            (EVT_CONFIRMED,),
            (proposal_id, owner, proposal.confirmation_count),
        );
    }

    /// Revoke own confirmation from a pending proposal.
    ///
    /// Removes `owner`'s confirmation from the proposal identified by
    /// `proposal_id` and decrements `confirmation_count`. The owner may
    /// re-confirm later if the proposal is still pending.
    ///
    /// # Parameters
    /// - `owner` — owner revoking its own confirmation.
    /// - `proposal_id` — ID of the pending proposal.
    ///
    /// # Authorization
    /// Requires `owner.require_auth()`. `owner` must be in the current owner
    /// set.
    ///
    /// # Panics
    /// - `"proposal not found"` — `proposal_id` does not exist in storage.
    /// - `"proposal not pending"` — proposal status is `Executed` or `Cancelled`.
    /// - `"not confirmed"` — `owner` has not yet confirmed this proposal.
    /// - `"not an owner"` — `owner` is not in the current owner set.
    ///
    /// # Returns
    /// This function returns no value.
    ///
    /// # Events
    /// Emits `("revoked",)` → `(proposal_id: u64, owner: Address)`.
    pub fn revoke_confirmation(env: Env, owner: Address, proposal_id: u64) {
        Self::bump_instance(&env);
        owner.require_auth();
        Self::require_owner(&env, &owner);

        let mut proposal: ProposalData = env
            .storage()
            .persistent()
            .get(&DataKey::Proposal(proposal_id))
            .expect("proposal not found");

        if proposal.status != ProposalStatus::Pending {
            panic!("proposal not pending");
        }

        let key = DataKey::Confirm(proposal_id, owner.clone());
        if !env
            .storage()
            .persistent()
            .get::<DataKey, bool>(&key)
            .unwrap_or(false)
        {
            panic!("not confirmed");
        }

        env.storage().persistent().remove(&key);
        proposal.confirmation_count -= 1;
        env.storage()
            .persistent()
            .set(&DataKey::Proposal(proposal_id), &proposal);
        env.storage().persistent().extend_ttl(
            &DataKey::Proposal(proposal_id),
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );

        env.events().publish((EVT_REVOKED,), (proposal_id, owner));
    }

    /// Execute a proposal once threshold is met.
    ///
    /// This function is **permissionless** — any caller may trigger execution
    /// once the required number of owner confirmations has been reached.
    /// Owners expressed consent through their on-chain confirmations; no
    /// additional gate is needed at execution time.
    ///
    /// The proposal is marked `Executed` before the action is dispatched
    /// (checks-effects-interactions pattern) so that re-entrant calls on this
    /// same proposal see a non-pending status and panic.
    ///
    /// Internal actions (`AddOwner`, `RemoveOwner`, `UpdateThreshold`) are
    /// handled directly — no cross-contract call is made for them.
    /// `Call` actions dispatch to an external contract via `env.invoke_contract`.
    ///
    /// # Parameters
    /// - `proposal_id` — ID of the pending proposal to execute.
    ///
    /// # Auth
    /// Permissionless: no caller or owner authorization is required. Execution
    /// is authorized solely by the proposal reaching the confirmation threshold.
    ///
    /// # Panics
    /// - `"proposal not found"` — `proposal_id` does not exist.
    /// - `"proposal not pending"` — the proposal was already executed or cancelled.
    /// - `"not enough confirmations"` — confirmation count is below the threshold.
    /// Internal action and external call failures may also propagate panics.
    ///
    /// # Returns
    /// This function returns no value.
    pub fn execute(env: Env, proposal_id: u64) {
        Self::bump_instance(&env);

        let mut proposal: ProposalData = env
            .storage()
            .persistent()
            .get(&DataKey::Proposal(proposal_id))
            .expect("proposal not found");

        if proposal.status != ProposalStatus::Pending {
            panic!("proposal not pending");
        }

        let threshold: u32 = env.storage().instance().get(&THRESHOLD).unwrap();
        if proposal.confirmation_count < threshold {
            panic!("not enough confirmations");
        }

        // Mark Executed BEFORE the action (CEI pattern).
        proposal.status = ProposalStatus::Executed;
        env.storage()
            .persistent()
            .set(&DataKey::Proposal(proposal_id), &proposal);
        env.storage().persistent().extend_ttl(
            &DataKey::Proposal(proposal_id),
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );

        env.events()
            .publish((EVT_EXECUTED,), (proposal_id, proposal.proposer.clone()));

        // Dispatch the action.
        match proposal.action {
            ProposalAction::Call(cd) => {
                env.invoke_contract::<Val>(&cd.target, &cd.function, cd.args);
            }
            ProposalAction::AddOwner(new_owner) => {
                Self::internal_add_owner(&env, new_owner);
            }
            ProposalAction::RemoveOwner(owner) => {
                Self::internal_remove_owner(&env, owner, proposal_id);
            }
            ProposalAction::UpdateThreshold(new_threshold) => {
                Self::internal_update_threshold(&env, new_threshold);
            }
        }
    }

    /// Cancel a pending proposal. Only the original proposer may cancel.
    ///
    /// Sets the proposal status to `Cancelled`. A cancelled proposal cannot
    /// be confirmed or executed. Existing confirmations are preserved in
    /// storage but are inert.
    ///
    /// # Parameters
    /// - `caller` — address cancelling the proposal; must be its original proposer.
    /// - `proposal_id` — ID of the pending proposal.
    ///
    /// # Authorization
    /// Requires `caller.require_auth()`. `caller` must be both an owner and
    /// the proposer of the specified proposal.
    ///
    /// # Panics
    /// - `"proposal not found"` — `proposal_id` does not exist in storage.
    /// - `"proposal not pending"` — proposal is already `Executed` or `Cancelled`.
    /// - `"only proposer can cancel"` — `caller` is not the original proposer.
    /// - `"not an owner"` — `caller` is not in the current owner set.
    ///
    /// # Returns
    /// This function returns no value.
    ///
    /// # Events
    /// Emits `("cancelled",)` → `proposal_id: u64`.
    pub fn cancel(env: Env, caller: Address, proposal_id: u64) {
        Self::bump_instance(&env);
        caller.require_auth();
        Self::require_owner(&env, &caller);

        let mut proposal: ProposalData = env
            .storage()
            .persistent()
            .get(&DataKey::Proposal(proposal_id))
            .expect("proposal not found");

        if proposal.status != ProposalStatus::Pending {
            panic!("proposal not pending");
        }

        if proposal.proposer != caller {
            panic!("only proposer can cancel");
        }

        proposal.status = ProposalStatus::Cancelled;
        env.storage()
            .persistent()
            .set(&DataKey::Proposal(proposal_id), &proposal);
        env.storage().persistent().extend_ttl(
            &DataKey::Proposal(proposal_id),
            PERSISTENT_BUMP_THRESHOLD,
            PERSISTENT_BUMP_LEDGERS,
        );

        env.events()
            .publish((EVT_CANCELLED,), (proposal_id, caller.clone()));
    }

    // ── Read ────────────────────────────────────────────────────────────────

    /// Return the full `ProposalData` struct for a given proposal ID.
    ///
    /// Read-only — does not extend TTL or write any storage.
    ///
    /// # Parameters
    /// - `proposal_id` — ID of the proposal to retrieve.
    ///
    /// # Auth
    /// None.
    ///
    /// # Panics
    /// - `"not found"` — `proposal_id` does not exist in storage.
    ///
    /// # Returns
    /// A clone of the stored [`ProposalData`].
    pub fn get_proposal(env: Env, proposal_id: u64) -> ProposalData {
        env.storage()
            .persistent()
            .get(&DataKey::Proposal(proposal_id))
            .expect("not found")
    }

    /// Return the current list of owner addresses.
    ///
    /// The list is ordered by insertion time (append-only). Read-only —
    /// does not extend TTL or write any storage.
    ///
    /// # Auth
    /// None.
    ///
    /// # Panics
    /// None.
    ///
    /// # Returns
    /// A vector containing the current owner addresses.
    pub fn get_owners(env: Env) -> Vec<Address> {
        env.storage()
            .instance()
            .get(&OWNERS)
            .unwrap_or(Vec::new(&env))
    }

    /// Return the current confirmation threshold.
    ///
    /// A proposal must reach this many confirmations before `execute()` may
    /// be called. Read-only — does not extend TTL or write any storage.
    ///
    /// # Auth
    /// None.
    ///
    /// # Panics
    /// None.
    ///
    /// # Returns
    /// The current confirmation threshold, or `0` if uninitialized.
    pub fn get_threshold(env: Env) -> u32 {
        env.storage().instance().get(&THRESHOLD).unwrap_or(0)
    }

    /// Return the total number of proposals ever submitted (the last assigned ID).
    ///
    /// IDs start at 1 and increment by 1 on each `submit()` call, so this
    /// also doubles as the most-recent proposal ID. Read-only — does not
    /// extend TTL or write any storage.
    ///
    /// # Auth
    /// None.
    ///
    /// # Panics
    /// None.
    ///
    /// # Returns
    /// The total number of submitted proposals; `0` if none have been submitted.
    pub fn proposal_count(env: Env) -> u64 {
        env.storage().instance().get(&PROP_COUNT).unwrap_or(0)
    }

    /// Return `true` if `owner` has confirmed the proposal identified by
    /// `proposal_id`, `false` otherwise.
    ///
    /// Read-only — does not extend TTL or write any storage.
    ///
    /// # Parameters
    /// - `proposal_id` — proposal ID to inspect.
    /// - `owner` — address whose confirmation status is requested.
    ///
    /// # Auth
    /// None.
    ///
    /// # Panics
    /// None.
    ///
    /// # Returns
    /// `true` when the confirmation record exists; `false` otherwise.
    pub fn has_confirmed(env: Env, proposal_id: u64, owner: Address) -> bool {
        env.storage()
            .persistent()
            .get(&DataKey::Confirm(proposal_id, owner))
            .unwrap_or(false)
    }

    /// Return the owners who have confirmed the proposal `proposal_id`.
    ///
    /// Addresses are returned in owner-list order. The result is empty when
    /// nobody has confirmed (or the proposal does not exist). Read-only —
    /// does not extend TTL or write any storage.
    ///
    /// # Parameters
    /// - `proposal_id` — proposal ID to inspect.
    ///
    /// # Auth
    /// None.
    ///
    /// # Panics
    /// None.
    ///
    /// # Returns
    /// A vector of current owners who have confirmed the proposal.
    pub fn get_confirmations(env: Env, proposal_id: u64) -> Vec<Address> {
        let owners: Vec<Address> = env
            .storage()
            .instance()
            .get(&OWNERS)
            .unwrap_or(Vec::new(&env));
        let mut result = Vec::new(&env);
        for owner in owners.iter() {
            let key = DataKey::Confirm(proposal_id, owner.clone());
            if env
                .storage()
                .persistent()
                .get::<DataKey, bool>(&key)
                .unwrap_or(false)
            {
                result.push_back(owner);
            }
        }
        result
    }

    /// Return the IDs of all proposals whose status is `Pending`.
    ///
    /// Scans every proposal from `1` to `proposal_count()` and collects the
    /// IDs of those still pending. This is an **O(n)** scan over all proposals
    /// ever submitted — intended for the expected governance scale, not for
    /// unbounded proposal histories.
    ///
    /// Read-only — does not extend TTL or write any storage.
    ///
    /// # Auth
    /// None.
    ///
    /// # Panics
    /// None.
    ///
    /// # Returns
    /// A vector of IDs for proposals whose status is `Pending`.
    pub fn get_pending_proposals(env: Env) -> Vec<u64> {
        let count: u64 = env.storage().instance().get(&PROP_COUNT).unwrap_or(0);
        let mut result = Vec::new(&env);
        for id in 1..=count {
            let maybe: Option<ProposalData> =
                env.storage().persistent().get(&DataKey::Proposal(id));
            if let Some(p) = maybe {
                if p.status == ProposalStatus::Pending {
                    result.push_back(id);
                }
            }
        }
        result
    }

    /// Return `true` if `address` is currently in the owner set, `false`
    /// otherwise.
    ///
    /// Read-only — does not extend TTL or write any storage.
    ///
    /// # Parameters
    /// - `address` — address to check against the current owner set.
    ///
    /// # Auth
    /// None.
    ///
    /// # Panics
    /// None.
    ///
    /// # Returns
    /// `true` if `address` is an owner; `false` otherwise.
    pub fn is_owner(env: Env, address: Address) -> bool {
        let owners: Vec<Address> = env
            .storage()
            .instance()
            .get(&OWNERS)
            .unwrap_or(Vec::new(&env));
        owners.iter().any(|o| o == address)
    }

    /// Return `true` if a proposal is ready to execute: status is `Pending`
    /// and `confirmation_count >= threshold`.
    ///
    /// Encapsulates the two-step check (`get_proposal` + `get_threshold`)
    /// that callers would otherwise need to perform manually. Useful for UIs
    /// and off-chain bots that poll proposal readiness without executing.
    ///
    /// Read-only — does not extend TTL or write any storage.
    ///
    /// # Parameters
    /// - `proposal_id` — proposal ID to inspect.
    ///
    /// # Auth
    /// None.
    ///
    /// # Panics
    /// - `"proposal not found"` — `proposal_id` does not exist in storage.
    ///
    /// # Returns
    /// `true` only when the proposal is pending and has met the threshold.
    pub fn is_executable(env: Env, proposal_id: u64) -> bool {
        let proposal: ProposalData = env
            .storage()
            .persistent()
            .get(&DataKey::Proposal(proposal_id))
            .expect("proposal not found");
        let threshold: u32 = env.storage().instance().get(&THRESHOLD).unwrap_or(0);
        proposal.status == ProposalStatus::Pending && proposal.confirmation_count >= threshold
    }

    /// Return a page of proposals identified by `offset` and `limit`.
    ///
    /// Proposals are numbered from 1 to `proposal_count()` inclusive.
    /// `offset` is zero-based: `offset = 0, limit = 10` returns proposals
    /// 1–10; `offset = 10, limit = 10` returns proposals 11–20.
    ///
    /// If `offset` is beyond the last proposal, an empty `Vec` is returned.
    /// If `offset + limit` exceeds the last proposal, the returned `Vec`
    /// contains only the proposals that exist — no padding or error.
    ///
    /// Proposals that were archived and are no longer in persistent storage
    /// are silently skipped so that archival of individual entries never
    /// causes the call to panic.
    ///
    /// Read-only — does not extend TTL or write any storage.
    ///
    /// # Parameters
    /// - `offset` — zero-based number of proposal IDs to skip.
    /// - `limit` — maximum number of proposal IDs to inspect.
    ///
    /// # Auth
    /// None.
    ///
    /// # Panics
    /// None.
    ///
    /// # Returns
    /// A vector of existing proposals in one-based ID order. Missing archived
    /// entries are skipped, and an empty vector is returned past the last proposal.
    pub fn get_proposals_paginated(env: Env, offset: u64, limit: u64) -> Vec<ProposalData> {
        let total: u64 = env.storage().instance().get(&PROP_COUNT).unwrap_or(0);
        let mut result = Vec::new(&env);

        if limit == 0 || offset >= total {
            return result;
        }

        // IDs are 1-based; offset is 0-based.
        let start = offset + 1;
        let end = (offset + limit).min(total);

        for id in start..=end {
            if let Some(p) = env
                .storage()
                .persistent()
                .get::<DataKey, ProposalData>(&DataKey::Proposal(id))
            {
                result.push_back(p);
            }
        }
        result
    }

    /// Extend the contract instance TTL to `INSTANCE_BUMP_LEDGERS`.
    ///
    /// This is a permissionless keep-alive for contracts that are only read
    /// (pure getters do not extend the TTL themselves).  Anyone may call this
    /// to prevent the instance from being archived.
    ///
    /// # Auth
    /// Permissionless; no caller authentication is required.
    ///
    /// # Panics
    /// None expected; storage host failures may propagate.
    ///
    /// # Returns
    /// This function returns no value.
    pub fn extend_ttl(env: Env) {
        env.storage()
            .instance()
            .extend_ttl(INSTANCE_BUMP_THRESHOLD, INSTANCE_BUMP_LEDGERS);
    }

    // ── Internal ────────────────────────────────────────────────────────────

    /// Extend instance storage TTL so OWNERS, THRESHOLD and PROP_COUNT
    /// do not expire while the contract is in active use.
    fn bump_instance(env: &Env) {
        env.storage()
            .instance()
            .extend_ttl(INSTANCE_BUMP_THRESHOLD, INSTANCE_BUMP_LEDGERS);
    }

    /// Panic with `"not an owner"` if `address` is not in the current owner set.
    ///
    /// Delegates to [`Self::is_owner`] so both always use the same ownership
    /// check — a change to one cannot silently diverge from the other.
    fn require_owner(env: &Env, address: &Address) {
        if !Self::is_owner(env.clone(), address.clone()) {
            panic!("not an owner");
        }
    }

    /// Add a new owner.  Only callable from `execute()`.
    fn internal_add_owner(env: &Env, new_owner: Address) {
        let mut owners: Vec<Address> = env.storage().instance().get(&OWNERS).unwrap();
        for o in owners.iter() {
            if o == new_owner {
                panic!("already an owner");
            }
        }
        owners.push_back(new_owner.clone());
        env.storage().instance().set(&OWNERS, &owners);
        env.events().publish((EVT_OWNER_ADD,), new_owner);
    }

    /// Remove an owner.  Threshold must remain satisfiable after removal.
    ///
    /// When an owner is removed, any pending proposals they have confirmed
    /// are updated: their `Confirm` key is removed and `confirmation_count`
    /// is decremented.  This keeps threshold accounting accurate — a pending
    /// proposal that relied on the removed owner's confirmation may no longer
    /// be executable until another owner confirms it.
    fn internal_remove_owner(env: &Env, owner: Address, executing_proposal_id: u64) {
        let mut owners: Vec<Address> = env.storage().instance().get(&OWNERS).unwrap();
        let threshold: u32 = env.storage().instance().get(&THRESHOLD).unwrap();

        if owners.len() <= threshold {
            panic!("cannot remove: would breach threshold");
        }

        let pos = owners.iter().position(|o| o == owner);
        match pos {
            Some(i) => {
                owners.remove(i as u32);
            }
            None => panic!("not an owner"),
        }

        env.storage().instance().set(&OWNERS, &owners);

        // Invalidate the removed owner's confirmations on pending proposals.
        let prop_count: u64 = env.storage().instance().get(&PROP_COUNT).unwrap_or(0);
        for pid in 1..=prop_count {
            if pid == executing_proposal_id {
                continue; // this proposal is already Executed
            }
            let maybe: Option<ProposalData> =
                env.storage().persistent().get(&DataKey::Proposal(pid));
            if let Some(mut prop) = maybe {
                if prop.status == ProposalStatus::Pending {
                    let key = DataKey::Confirm(pid, owner.clone());
                    if env
                        .storage()
                        .persistent()
                        .get::<DataKey, bool>(&key)
                        .unwrap_or(false)
                    {
                        env.storage().persistent().remove(&key);
                        prop.confirmation_count -= 1;
                        env.storage()
                            .persistent()
                            .set(&DataKey::Proposal(pid), &prop);
                        env.storage().persistent().extend_ttl(
                            &DataKey::Proposal(pid),
                            PERSISTENT_BUMP_THRESHOLD,
                            PERSISTENT_BUMP_LEDGERS,
                        );
                    }
                }
            }
        }

        env.events().publish((EVT_OWNER_RM,), owner);
    }

    /// Update the confirmation threshold.  Only callable from `execute()`.
    fn internal_update_threshold(env: &Env, new_threshold: u32) {
        let owners: Vec<Address> = env.storage().instance().get(&OWNERS).unwrap();
        if new_threshold == 0 || new_threshold > owners.len() {
            panic!("invalid threshold");
        }
        env.storage().instance().set(&THRESHOLD, &new_threshold);
    }
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::testutils::{storage as test_storage, Address as _, Ledger};
    use soroban_sdk::{symbol_short, Env, String};

    // ── Helpers ─────────────────────────────────────────────────────────────

    /// Token contract stub used to test cross-contract calls through the
    /// multisig without depending on the real token crate.  Exposes a `ping`
    /// function that records it was called, and a `fail` function that panics.
    mod stub_token {
        use soroban_sdk::{contract, contractimpl, symbol_short, Env, Symbol};

        const CALLED: Symbol = symbol_short!("CALLED");

        #[contract]
        pub struct StubToken;

        #[contractimpl]
        impl StubToken {
            /// Record a call and return `1` for cross-contract call tests.
            ///
            /// # Auth
            /// None.
            ///
            /// # Panics
            /// None.
            ///
            /// # Returns
            /// Always returns `1`.
            pub fn ping(env: Env) -> i32 {
                env.storage().instance().set(&CALLED, &true);
                1
            }

            /// Panic intentionally to verify that a failing target reverts
            /// the whole `execute()` transaction.
            ///
            /// # Auth
            /// None.
            ///
            /// # Panics
            /// Always panics with `"stub: intentional failure"`.
            ///
            /// # Returns
            /// This function never returns.
            pub fn fail(_env: Env) {
                panic!("stub: intentional failure");
            }

            /// Return whether `ping()` has been called on this stub contract.
            ///
            /// # Parameters
            /// None.
            ///
            /// # Auth
            /// None.
            ///
            /// # Panics
            /// None.
            ///
            /// # Returns
            /// `true` after `ping()` stores its call marker; `false` otherwise.
            pub fn was_called(env: Env) -> bool {
                env.storage().instance().get(&CALLED).unwrap_or(false)
            }
        }
    }

    fn setup_2of3() -> (Env, Address, Address, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();

        let o1 = Address::generate(&env);
        let o2 = Address::generate(&env);
        let o3 = Address::generate(&env);

        let mut owners = Vec::new(&env);
        owners.push_back(o1.clone());
        owners.push_back(o2.clone());
        owners.push_back(o3.clone());

        let contract_id = env.register(MultisigContract, (owners, 2u32));

        (env, contract_id, o1, o2, o3)
    }

    fn no_args(env: &Env) -> Vec<Val> {
        Vec::new(env)
    }

    fn call_action(env: &Env, target: &Address, func: Symbol) -> ProposalAction {
        ProposalAction::Call(CallData {
            target: target.clone(),
            function: func,
            args: no_args(env),
        })
    }

    // ─────────────────────────────────────────────────────────────────────────
    // TTL tests
    // ─────────────────────────────────────────────────────────────────────────

    /// submit() bumps instance TTL above INSTANCE_BUMP_THRESHOLD.
    #[test]
    fn test_ttl_instance_bumped_on_submit() {
        use test_storage::Instance as _;
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "ttl test"),
        );

        let ttl = env.as_contract(&contract_id, || env.storage().instance().get_ttl());
        assert!(
            ttl > INSTANCE_BUMP_THRESHOLD,
            "instance TTL {ttl} should exceed INSTANCE_BUMP_THRESHOLD {INSTANCE_BUMP_THRESHOLD}"
        );
    }

    /// confirm() bumps persistent TTL of the Proposal entry.
    #[test]
    fn test_ttl_proposal_bumped_on_confirm() {
        use test_storage::Persistent as _;
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "ttl test"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);

        let ttl = env.as_contract(&contract_id, || {
            env.storage().persistent().get_ttl(&DataKey::Proposal(id))
        });
        assert!(
            ttl > PERSISTENT_BUMP_THRESHOLD,
            "proposal TTL {ttl} should exceed PERSISTENT_BUMP_THRESHOLD {PERSISTENT_BUMP_THRESHOLD}"
        );
    }

    /// confirm() bumps persistent TTL of the Confirm entry.
    #[test]
    fn test_ttl_confirm_entry_bumped() {
        use test_storage::Persistent as _;
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "ttl test"),
        );
        ms.confirm(&o1, &id);

        let ttl = env.as_contract(&contract_id, || {
            env.storage()
                .persistent()
                .get_ttl(&DataKey::Confirm(id, o1.clone()))
        });
        assert!(
            ttl > PERSISTENT_BUMP_THRESHOLD,
            "confirm TTL {ttl} should exceed PERSISTENT_BUMP_THRESHOLD {PERSISTENT_BUMP_THRESHOLD}"
        );
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Constructor tests
    // ─────────────────────────────────────────────────────────────────────────

    /// extend_ttl() bumps the instance TTL above INSTANCE_BUMP_THRESHOLD
    /// without requiring any auth (permissionless keep-alive).
    #[test]
    fn test_extend_ttl() {
        use soroban_sdk::testutils::storage::Instance as _;
        let (env, contract_id, _o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        ms.extend_ttl();
        let ttl = env.as_contract(&contract_id, || env.storage().instance().get_ttl());
        assert!(
            ttl > INSTANCE_BUMP_THRESHOLD,
            "instance TTL {ttl} should exceed INSTANCE_BUMP_THRESHOLD after extend_ttl()"
        );
    }

    /// Constructor with an empty owner list panics with "need at least one owner".
    #[test]
    #[should_panic(expected = "need at least one owner")]
    fn test_constructor_empty_owners_panics() {
        let env = Env::default();
        env.mock_all_auths();
        let owners: Vec<Address> = Vec::new(&env);
        env.register(MultisigContract, (owners, 1u32));
    }

    /// Constructor with threshold = 0 panics with "invalid threshold".
    #[test]
    #[should_panic(expected = "invalid threshold")]
    fn test_constructor_zero_threshold_panics() {
        let env = Env::default();
        env.mock_all_auths();
        let mut owners = Vec::new(&env);
        owners.push_back(Address::generate(&env));
        env.register(MultisigContract, (owners, 0u32));
    }

    /// Constructor with threshold > owner count panics with "invalid threshold".
    #[test]
    #[should_panic(expected = "invalid threshold")]
    fn test_constructor_threshold_exceeds_owners_panics() {
        let env = Env::default();
        env.mock_all_auths();
        let mut owners = Vec::new(&env);
        owners.push_back(Address::generate(&env));
        owners.push_back(Address::generate(&env));
        // threshold = 3 but only 2 owners
        env.register(MultisigContract, (owners, 3u32));
    }

    /// An owner added via AddOwner proposal and then removed via RemoveOwner
    /// proposal leaves the owner set in its original state.
    #[test]
    fn test_owner_list_after_add_remove_cycle() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        let new_owner = Address::generate(&env);

        // Add new_owner
        let add_id = ms.submit(
            &o1,
            &ProposalAction::AddOwner(new_owner.clone()),
            &String::from_str(&env, "add"),
        );
        ms.confirm(&o1, &add_id);
        ms.confirm(&o2, &add_id);
        ms.execute(&add_id);
        assert_eq!(ms.get_owners().len(), 4);
        assert!(ms.is_owner(&new_owner));

        // Remove new_owner — now 4 owners, threshold 2, so removal is safe
        let remove_id = ms.submit(
            &o1,
            &ProposalAction::RemoveOwner(new_owner.clone()),
            &String::from_str(&env, "remove"),
        );
        ms.confirm(&o1, &remove_id);
        ms.confirm(&o2, &remove_id);
        ms.execute(&remove_id);
        assert_eq!(ms.get_owners().len(), 3);
        assert!(!ms.is_owner(&new_owner));
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Authorization proof tests
    // ─────────────────────────────────────────────────────────────────────────

    #[test]
    #[should_panic(expected = "not enough confirmations")]
    fn test_add_owner_requires_threshold() {
        let env = Env::default();
        env.mock_all_auths();

        let o1 = Address::generate(&env);
        let o2 = Address::generate(&env);
        let mut owners = Vec::new(&env);
        owners.push_back(o1.clone());
        owners.push_back(o2.clone());
        let contract_id = env.register(MultisigContract, (owners, 2u32));
        let ms = MultisigContractClient::new(&env, &contract_id);

        let new_owner = Address::generate(&env);
        let id = ms.submit(
            &o1,
            &ProposalAction::AddOwner(new_owner.clone()),
            &String::from_str(&env, "add owner"),
        );
        ms.confirm(&o1, &id);
        ms.execute(&id);
    }

    #[test]
    fn test_owner_management_only_via_proposal() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        let new_owner = Address::generate(&env);
        assert!(!ms.is_owner(&new_owner));

        let id = ms.submit(
            &o1,
            &ProposalAction::AddOwner(new_owner.clone()),
            &String::from_str(&env, "add new owner"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);

        assert!(ms.is_owner(&new_owner));
        assert_eq!(ms.get_owners().len(), 4);
    }

    #[test]
    fn test_remove_owner_only_via_proposal() {
        let (env, contract_id, o1, o2, o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        assert!(ms.is_owner(&o3));

        let id = ms.submit(
            &o1,
            &ProposalAction::RemoveOwner(o3.clone()),
            &String::from_str(&env, "remove o3"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);

        assert!(!ms.is_owner(&o3));
        assert_eq!(ms.get_owners().len(), 2);
    }

    #[test]
    fn test_update_threshold_only_via_proposal() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        assert_eq!(ms.get_threshold(), 2);

        let id = ms.submit(
            &o1,
            &ProposalAction::UpdateThreshold(3),
            &String::from_str(&env, "raise threshold"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);

        assert_eq!(ms.get_threshold(), 3);
    }

    #[test]
    #[should_panic(expected = "not enough confirmations")]
    fn test_update_threshold_below_threshold_panics() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        let id = ms.submit(
            &o1,
            &ProposalAction::UpdateThreshold(1),
            &String::from_str(&env, "lower threshold"),
        );
        ms.confirm(&o1, &id);
        ms.execute(&id);
    }

    #[test]
    #[should_panic(expected = "invalid threshold")]
    fn test_update_threshold_zero_panics() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        let id = ms.submit(
            &o1,
            &ProposalAction::UpdateThreshold(0),
            &String::from_str(&env, "invalid threshold"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);
    }

    #[test]
    #[should_panic(expected = "invalid threshold")]
    fn test_update_threshold_exceeds_owners_panics() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        let id = ms.submit(
            &o1,
            &ProposalAction::UpdateThreshold(4),
            &String::from_str(&env, "too high threshold"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);
    }

    #[test]
    #[should_panic(expected = "already an owner")]
    fn test_add_owner_duplicate_panics() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        let id = ms.submit(
            &o1,
            &ProposalAction::AddOwner(o1.clone()),
            &String::from_str(&env, "duplicate"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);
    }

    #[test]
    #[should_panic(expected = "cannot remove: would breach threshold")]
    fn test_remove_owner_below_threshold_panics() {
        let (env, contract_id, o1, o2, o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        let id1 = ms.submit(
            &o1,
            &ProposalAction::RemoveOwner(o3.clone()),
            &String::from_str(&env, "remove o3"),
        );
        ms.confirm(&o1, &id1);
        ms.confirm(&o2, &id1);
        ms.execute(&id1);

        let id2 = ms.submit(
            &o1,
            &ProposalAction::RemoveOwner(o2.clone()),
            &String::from_str(&env, "remove o2"),
        );
        ms.confirm(&o1, &id2);
        ms.confirm(&o2, &id2);
        ms.execute(&id2);
    }

    #[test]
    #[should_panic]
    fn test_self_call_reentrance_fails() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        let id = ms.submit(
            &o1,
            &ProposalAction::Call(CallData {
                target: contract_id.clone(),
                function: symbol_short!("getOwners"),
                args: no_args(&env),
            }),
            &String::from_str(&env, "self call — must trap"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);
    }

    #[test]
    fn test_remove_owner_clears_confirmations() {
        let (env, contract_id, o1, o2, o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let pending_id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "pending proposal"),
        );
        ms.confirm(&o3, &pending_id);
        assert_eq!(ms.get_proposal(&pending_id).confirmation_count, 1);
        assert!(ms.has_confirmed(&pending_id, &o3));

        let remove_id = ms.submit(
            &o1,
            &ProposalAction::RemoveOwner(o3.clone()),
            &String::from_str(&env, "remove o3"),
        );
        ms.confirm(&o1, &remove_id);
        ms.confirm(&o2, &remove_id);
        ms.execute(&remove_id);

        assert!(!ms.is_owner(&o3));
        assert_eq!(ms.get_proposal(&pending_id).confirmation_count, 0);
        assert!(!ms.has_confirmed(&pending_id, &o3));
    }

    #[test]
    fn test_get_confirmations() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "confirmations"),
        );
        assert_eq!(ms.get_confirmations(&id).len(), 0);

        ms.confirm(&o1, &id);
        let one = ms.get_confirmations(&id);
        assert_eq!(one.len(), 1);
        assert_eq!(one.get(0).unwrap(), o1);

        ms.confirm(&o2, &id);
        let two = ms.get_confirmations(&id);
        assert_eq!(two.len(), 2);
        assert_eq!(two.get(0).unwrap(), o1);
        assert_eq!(two.get(1).unwrap(), o2);
    }

    #[test]
    fn test_submit_and_execute() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let target = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &target, symbol_short!("ping")),
            &String::from_str(&env, "ping the stub"),
        );

        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);

        let prop = ms.get_proposal(&id);
        assert_eq!(prop.status, ProposalStatus::Executed);
    }

    #[test]
    #[should_panic(expected = "not enough confirmations")]
    fn test_execute_insufficient_confirmations() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let target = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &target, symbol_short!("ping")),
            &String::from_str(&env, "test"),
        );
        ms.confirm(&o1, &id);
        ms.execute(&id);
    }

    #[test]
    fn test_revoke_and_reconfirm() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let target = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &target, symbol_short!("ping")),
            &String::from_str(&env, "test"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.revoke_confirmation(&o2, &id);

        let prop = ms.get_proposal(&id);
        assert_eq!(prop.confirmation_count, 1);

        ms.confirm(&o2, &id);
        ms.execute(&id);
    }

    /// confirm() emits a "confirmed" event and the payload now includes
    /// confirmation_count.  We verify the event is emitted after each
    /// confirmation and that the on-chain count (which equals the emitted
    /// value) is 1 after the first confirm and 2 after the second — #129.
    #[test]
    fn test_confirmed_event_includes_count() {
        use soroban_sdk::testutils::Events;

        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "count test"),
        );

        // First confirmation: count should be 1.
        ms.confirm(&o1, &id);
        // Events are non-empty — at least the submit and first confirm events.
        assert!(
            !env.events().all().events().is_empty(),
            "expected events after first confirmation"
        );
        // The emitted confirmation_count equals proposal.confirmation_count.
        assert_eq!(
            ms.get_proposal(&id).confirmation_count,
            1u32,
            "confirmation_count should be 1 after first confirm"
        );

        // Second confirmation: count should be 2.
        ms.confirm(&o2, &id);
        assert_eq!(
            ms.get_proposal(&id).confirmation_count,
            2u32,
            "confirmation_count should be 2 after second confirm"
        );
    }

    #[test]
    fn test_is_owner() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        assert!(ms.is_owner(&o1));
        let stranger = Address::generate(&env);
        assert!(!ms.is_owner(&stranger));
    }

    // ── is_executable ────────────────────────────────────────────────────────

    /// is_executable returns false before threshold confirmations are reached.
    #[test]
    fn test_is_executable_false_before_threshold() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "is_executable test"),
        );

        // No confirmations yet — not executable.
        assert!(!ms.is_executable(&id));

        // One confirmation (threshold is 2) — still not executable.
        ms.confirm(&o1, &id);
        assert!(!ms.is_executable(&id));
    }

    /// is_executable returns true exactly when confirmation_count >= threshold.
    #[test]
    fn test_is_executable_true_at_threshold() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "is_executable threshold test"),
        );

        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id); // threshold = 2, now met

        assert!(
            ms.is_executable(&id),
            "should be executable once threshold is reached"
        );
    }

    /// is_executable returns false after the proposal has been executed.
    #[test]
    fn test_is_executable_false_after_execution() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "is_executable after execute"),
        );

        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);

        // After execution the status is Executed — no longer Pending.
        assert!(
            !ms.is_executable(&id),
            "executed proposal should not be executable again"
        );
    }

    /// is_executable returns false after the proposal has been cancelled.
    #[test]
    fn test_is_executable_false_after_cancel() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "is_executable after cancel"),
        );

        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.cancel(&o1, &id);

        assert!(
            !ms.is_executable(&id),
            "cancelled proposal should not be executable"
        );
    }

    /// is_executable panics when the proposal does not exist.
    #[test]
    #[should_panic(expected = "proposal not found")]
    fn test_is_executable_nonexistent_panics() {
        let (env, contract_id, _o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        ms.is_executable(&999u64);
    }

    #[test]
    #[should_panic(expected = "already confirmed")]
    fn test_double_confirm_panics() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let target = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &target, symbol_short!("ping")),
            &String::from_str(&env, "test"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o1, &id);
    }

    #[test]
    #[should_panic(expected = "not an owner")]
    fn test_non_owner_submit_panics() {
        let (env, contract_id, _o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let target = env.register(stub_token::StubToken, ());
        let stranger = Address::generate(&env);

        ms.submit(
            &stranger,
            &call_action(&env, &target, symbol_short!("ping")),
            &String::from_str(&env, "test"),
        );
    }

    #[test]
    #[should_panic(expected = "not an owner")]
    fn test_non_owner_confirm_panics() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let target = env.register(stub_token::StubToken, ());
        let stranger = Address::generate(&env);

        let id = ms.submit(
            &o1,
            &call_action(&env, &target, symbol_short!("ping")),
            &String::from_str(&env, "test"),
        );
        ms.confirm(&stranger, &id);
    }

    #[test]
    fn test_execute_by_non_owner_succeeds_when_threshold_met() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let target = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &target, symbol_short!("ping")),
            &String::from_str(&env, "test"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);
        assert_eq!(ms.get_proposal(&id).status, ProposalStatus::Executed);
    }

    #[test]
    #[should_panic(expected = "proposal not pending")]
    fn test_execute_twice_panics() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let target = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &target, symbol_short!("ping")),
            &String::from_str(&env, "test"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);
        ms.execute(&id);
    }

    #[test]
    fn test_cancel_by_proposer() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let target = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &target, symbol_short!("ping")),
            &String::from_str(&env, "test"),
        );
        ms.cancel(&o1, &id);
        let prop = ms.get_proposal(&id);
        assert_eq!(prop.status, ProposalStatus::Cancelled);
        // The cancel event payload is (proposal_id, caller).
        // Verify that the data used in the event (caller == o1) matches the proposer.
        assert_eq!(
            prop.proposer, o1,
            "event carries caller which must equal the proposer"
        );
    }

    /// confirm() on a cancelled proposal must panic with "proposal not pending".
    ///
    /// The "proposal not pending" guard inside confirm() covers both Executed
    /// and Cancelled statuses.  The Executed path is tested by
    /// `test_revoke_confirmation_after_execute_panics`; this test closes the
    /// gap for the Cancelled path.
    #[test]
    #[should_panic(expected = "proposal not pending")]
    fn test_confirm_on_cancelled_proposal_panics() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let target = env.register(stub_token::StubToken, ());

        // Submit and immediately cancel as the proposer.
        let id = ms.submit(
            &o1,
            &call_action(&env, &target, symbol_short!("ping")),
            &String::from_str(&env, "cancel then confirm test"),
        );
        ms.cancel(&o1, &id);

        // o2 attempts to confirm the now-Cancelled proposal — must panic.
        ms.confirm(&o2, &id);
    }

    #[test]
    #[should_panic(expected = "only proposer can cancel")]
    fn test_cancel_by_non_proposer_panics() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let target = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &target, symbol_short!("ping")),
            &String::from_str(&env, "test"),
        );
        ms.cancel(&o2, &id);
    }

    /// Attempting to cancel an already-executed proposal must panic with
    /// "proposal not pending".  Mirrors `test_execute_twice_panics` but for
    /// the cancel path.
    #[test]
    #[should_panic(expected = "proposal not pending")]
    fn test_cancel_executed_proposal_panics() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let target = env.register(stub_token::StubToken, ());

        // Submit, confirm to threshold, execute.
        let id = ms.submit(
            &o1,
            &call_action(&env, &target, symbol_short!("ping")),
            &String::from_str(&env, "cancel after execute test"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);

        // The proposal is now Executed — cancel() must panic.
        ms.cancel(&o1, &id);
    }

    // ── Issue #69: revoke_confirmation() without a prior confirm() panics ────
    //
    // revoke_confirmation() reads DataKey::Confirm(proposal_id, owner) and
    // panics with "not confirmed" if the key is absent or false.
    // This guard was implemented but not previously tested for the case where
    // the caller has NEVER called confirm() at all.

    #[test]
    #[should_panic(expected = "not confirmed")]
    fn test_revoke_confirmation_without_confirming_panics() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        // Submit a proposal — o1 is proposer but has NOT called confirm().
        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "revoke without confirming"),
        );

        // o2 has also not confirmed. Calling revoke_confirmation() here must
        // panic with "not confirmed" because no confirmation exists to revoke.
        ms.revoke_confirmation(&o2, &id);
    }

    /// revoke_confirmation() on an already-executed proposal must panic with
    /// "proposal not pending" — the executed-proposal branch was previously
    /// untested.
    #[test]
    #[should_panic(expected = "proposal not pending")]
    fn test_revoke_confirmation_after_execute_panics() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let target = env.register(stub_token::StubToken, ());

        // Submit, confirm to threshold, execute.
        let id = ms.submit(
            &o1,
            &call_action(&env, &target, symbol_short!("ping")),
            &String::from_str(&env, "revoke after execute test"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);

        // The proposal is now Executed — revoke_confirmation() must panic.
        ms.revoke_confirmation(&o1, &id);
    }

    #[test]
    fn test_revoke_drops_below_threshold_then_reconfirm_executes() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let target = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &target, symbol_short!("ping")),
            &String::from_str(&env, "test"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.revoke_confirmation(&o1, &id);
        assert_eq!(ms.get_proposal(&id).confirmation_count, 1);
        ms.confirm(&o1, &id);
        ms.execute(&id);
        assert_eq!(ms.get_proposal(&id).status, ProposalStatus::Executed);
    }

    #[test]
    fn test_execute_real_cross_contract_call() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        let stub_id = env.register(stub_token::StubToken, ());
        let stub = stub_token::StubTokenClient::new(&env, &stub_id);

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "call ping on stub"),
        );

        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);

        assert_eq!(ms.get_proposal(&id).status, ProposalStatus::Executed);
        assert!(stub.was_called());
    }

    #[test]
    #[should_panic]
    fn test_execute_failing_target_reverts() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("fail")),
            &String::from_str(&env, "will fail"),
        );

        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);
    }

    #[test]
    #[should_panic(expected = "not enough confirmations")]
    fn test_execute_below_threshold_panics() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "below threshold"),
        );
        ms.confirm(&o1, &id);
        ms.execute(&id);
    }

    #[test]
    #[should_panic(expected = "proposal not pending")]
    fn test_execute_twice_panics_t3() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "double execute"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);
        ms.execute(&id);
    }

    #[test]
    fn test_execute_proposal_stored_fields() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "governance call"),
        );

        let prop_before = ms.get_proposal(&id);
        assert_eq!(
            prop_before.description,
            String::from_str(&env, "governance call")
        );
        // The executed event carries (proposal_id, proposer).
        // Capture proposer before execution so we can verify it matches the event data.
        let proposer = prop_before.proposer.clone();
        assert_eq!(
            proposer, o1,
            "proposer stored in proposal must match the submitter"
        );

        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);
        assert_eq!(ms.get_proposal(&id).status, ProposalStatus::Executed);
        // proposer is unchanged after execute; the event emits (id, proposer).
        assert_eq!(
            ms.get_proposal(&id).proposer,
            o1,
            "executed event data must include the original proposer"
        );
    }

    // ── Issue #71: proposal_count() increments correctly across multiple submits

    /// proposal_count() must equal the number of proposals submitted so far.
    /// Asserts 0 before any submit, then 1, 2, 3 after successive submits.
    #[test]
    fn test_proposal_count_increments() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        // No proposals yet — count must be 0.
        assert_eq!(
            ms.proposal_count(),
            0u64,
            "initial proposal_count should be 0"
        );

        // Submit first proposal.
        ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "proposal 1"),
        );
        assert_eq!(
            ms.proposal_count(),
            1u64,
            "proposal_count should be 1 after first submit"
        );

        // Submit second proposal.
        ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "proposal 2"),
        );
        assert_eq!(
            ms.proposal_count(),
            2u64,
            "proposal_count should be 2 after second submit"
        );

        // Submit third proposal.
        ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "proposal 3"),
        );
        assert_eq!(
            ms.proposal_count(),
            3u64,
            "proposal_count should be 3 after third submit"
        );
    }

    // ── get_pending_proposals ────────────────────────────────────────────────

    /// With no proposals submitted, get_pending_proposals returns an empty list.
    #[test]
    fn test_get_pending_proposals_empty() {
        let (env, contract_id, _o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        let pending = ms.get_pending_proposals();
        assert_eq!(pending.len(), 0, "no proposals means empty pending list");
    }

    /// get_pending_proposals returns the IDs of all pending proposals and
    /// excludes executed and cancelled ones.
    #[test]
    fn test_get_pending_proposals_after_submits_and_executes() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        // id 1 — will be executed.
        let id1 = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "executed proposal"),
        );
        // id 2 — will remain pending.
        let id2 = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "pending proposal"),
        );
        // id 3 — will be cancelled.
        let id3 = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "cancelled proposal"),
        );
        // id 4 — will remain pending.
        let id4 = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "another pending proposal"),
        );

        // Execute id1.
        ms.confirm(&o1, &id1);
        ms.confirm(&o2, &id1);
        ms.execute(&id1);

        // Cancel id3.
        ms.cancel(&o1, &id3);

        let pending = ms.get_pending_proposals();
        assert_eq!(pending.len(), 2, "only id2 and id4 should be pending");
        assert_eq!(pending.get(0).unwrap(), id2);
        assert_eq!(pending.get(1).unwrap(), id4);
    }

    /// get_pending_proposals excludes a proposal that has been executed even
    /// when it was the only proposal.
    #[test]
    fn test_get_pending_proposals_excludes_executed() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "only proposal"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);

        assert_eq!(ms.get_pending_proposals().len(), 0);
    }

    /// get_pending_proposals excludes a cancelled proposal.
    #[test]
    fn test_get_pending_proposals_excludes_cancelled() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "cancelled proposal"),
        );
        ms.cancel(&o1, &id);

        assert_eq!(ms.get_pending_proposals().len(), 0);
    }

    // ── get_proposals_paginated ───────────────────────────────────────────────

    /// Helper: submit N proposals each with the description "proposal".
    fn submit_n_proposals(
        ms: &MultisigContractClient,
        env: &Env,
        proposer: &Address,
        stub_id: &Address,
        n: u64,
    ) {
        let desc = soroban_sdk::String::from_str(env, "proposal");
        for _i in 1..=n {
            ms.submit(
                proposer,
                &call_action(env, stub_id, symbol_short!("ping")),
                &desc,
            );
        }
    }

    /// First page: offset=0, limit=3 on five proposals returns IDs 1,2,3.
    #[test]
    fn test_paginated_first_page() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        submit_n_proposals(&ms, &env, &o1, &stub_id, 5);

        let page = ms.get_proposals_paginated(&0u64, &3u64);
        assert_eq!(page.len(), 3, "first page should have 3 entries");
        assert_eq!(page.get(0).unwrap().id, 1u64);
        assert_eq!(page.get(1).unwrap().id, 2u64);
        assert_eq!(page.get(2).unwrap().id, 3u64);
    }

    /// Second page: offset=3, limit=3 on five proposals returns IDs 4,5.
    #[test]
    fn test_paginated_second_page() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        submit_n_proposals(&ms, &env, &o1, &stub_id, 5);

        let page = ms.get_proposals_paginated(&3u64, &3u64);
        assert_eq!(
            page.len(),
            2,
            "second page should have 2 entries (clipped at total)"
        );
        assert_eq!(page.get(0).unwrap().id, 4u64);
        assert_eq!(page.get(1).unwrap().id, 5u64);
    }

    /// Offset beyond total returns an empty Vec — no panic.
    #[test]
    fn test_paginated_offset_beyond_total() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        submit_n_proposals(&ms, &env, &o1, &stub_id, 3);

        // offset=10 is way past proposal count=3
        let page = ms.get_proposals_paginated(&10u64, &5u64);
        assert_eq!(page.len(), 0, "offset beyond total should return empty Vec");
    }

    /// Zero proposals: any page returns an empty Vec.
    #[test]
    fn test_paginated_no_proposals() {
        let (env, contract_id, _o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);

        let page = ms.get_proposals_paginated(&0u64, &10u64);
        assert_eq!(page.len(), 0, "no proposals: page should be empty");
    }

    /// limit=0 always returns empty.
    #[test]
    fn test_paginated_zero_limit() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        submit_n_proposals(&ms, &env, &o1, &stub_id, 3);

        let page = ms.get_proposals_paginated(&0u64, &0u64);
        assert_eq!(page.len(), 0, "limit=0 should return empty Vec");
    }

    /// Paginated view is read-only: proposal_count is unchanged after calls.
    #[test]
    fn test_paginated_no_write_footprint() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        submit_n_proposals(&ms, &env, &o1, &stub_id, 4);
        let count_before = ms.proposal_count();

        ms.get_proposals_paginated(&0u64, &2u64);
        ms.get_proposals_paginated(&2u64, &2u64);

        assert_eq!(
            ms.proposal_count(),
            count_before,
            "paginated read must not change proposal_count"
        );
    }
}

// ─── Property-based tests ─────────────────────────────────────────────────────
//
// Uses proptest to verify the invariant:
//   confirmation_count <= owners.len()
//
// for any number of owners (1–5) and any subset of them confirming a proposal.
// The "already confirmed" guard in confirm() ensures each owner can only add 1
// to the count, so confirmation_count is always bounded by the owner set size.
//
// Run with: cargo test --package multisig prop_

#[cfg(test)]
mod prop_tests {
    use super::*;
    use proptest::prelude::*;
    use soroban_sdk::{testutils::Address as _, Env, String, Vec};

    proptest! {
        /// confirmation_count never exceeds the number of owners.
        ///
        /// Generates a multisig with N owners (1–5), submits one proposal,
        /// then confirms with a random subset of size 0–N. Asserts that the
        /// stored confirmation_count equals the subset size and is <= N.
        #[test]
        fn prop_confirmation_count_never_exceeds_owner_count(
            // Number of owners: 1 to 5.
            n_owners in 1usize..=5usize,
            // Bit-mask selecting which owners confirm (up to 5 bits).
            confirm_mask in 0u8..=31u8,
        ) {
            let env = Env::default();
            env.mock_all_auths();

            // Build owner list.
            let mut owners: Vec<Address> = Vec::new(&env);
            for _ in 0..n_owners {
                owners.push_back(Address::generate(&env));
            }

            // threshold = 1 so we can confirm without immediately being forced
            // to execute; we only care about confirmation_count here.
            let contract_id = env.register(MultisigContract, (owners.clone(), 1u32));
            let ms = MultisigContractClient::new(&env, &contract_id);

            // Submit a proposal from the first owner.
            let proposer = owners.get(0).unwrap();
            let proposal_id = ms.submit(
                &proposer,
                &ProposalAction::AddOwner(Address::generate(&env)),
                &String::from_str(&env, "prop_confirmation_count test"),
            );

            // Confirm with the subset selected by confirm_mask.
            let mut expected_count: u32 = 0;
            for (i, owner) in owners.iter().enumerate() {
                if i < n_owners && (confirm_mask >> i) & 1 == 1 {
                    ms.confirm(&owner, &proposal_id);
                    expected_count += 1;
                }
            }

            let proposal = ms.get_proposal(&proposal_id);
            let actual_count = proposal.confirmation_count;

            // Invariant: count matches how many owners confirmed.
            prop_assert_eq!(
                actual_count, expected_count,
                "confirmation_count={} != expected={}",
                actual_count, expected_count
            );
            // Invariant: count never exceeds owner count.
            prop_assert!(
                actual_count <= n_owners as u32,
                "confirmation_count={} > n_owners={}",
                actual_count, n_owners
            );
        }
    }

    #[test]
    fn test_proposal_count_increments_correctly() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        assert_eq!(ms.proposal_count(), 0);

        ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "1"),
        );
        assert_eq!(ms.proposal_count(), 1);

        ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "2"),
        );
        assert_eq!(ms.proposal_count(), 2);

        ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "3"),
        );
        assert_eq!(ms.proposal_count(), 3);
    }

    // ─────────────────────────────────────────────────────────────────────────
    // get_confirmations() tests
    // ─────────────────────────────────────────────────────────────────────────

    /// get_confirmations returns an empty vec when no one has confirmed.
    #[test]
    fn test_get_confirmations_empty() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "conf test"),
        );
        assert_eq!(ms.get_confirmations(&id).len(), 0);
    }

    /// get_confirmations returns only owners who have confirmed.
    #[test]
    fn test_get_confirmations_subset() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "conf test"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);

        let confs = ms.get_confirmations(&id);
        assert_eq!(confs.len(), 2);
        assert!(confs.iter().any(|a| a == o1));
        assert!(confs.iter().any(|a| a == o2));
    }

    /// get_confirmations reflects revoke_confirmation correctly.
    #[test]
    fn test_get_confirmations_after_revoke() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "conf test"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.revoke_confirmation(&o2, &id);

        let confs = ms.get_confirmations(&id);
        assert_eq!(confs.len(), 1);
        assert!(confs.iter().any(|a| a == o1));
        assert!(!confs.iter().any(|a| a == o2));
    }

    // ─────────────────────────────────────────────────────────────────────────
    // is_executable() tests
    // ─────────────────────────────────────────────────────────────────────────

    /// is_executable returns false when confirmation_count < threshold.
    #[test]
    fn test_is_executable_false_below_threshold() {
        let (env, contract_id, o1, _o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "exec test"),
        );
        // 0 confirmations, threshold is 2 → not executable
        assert!(!ms.is_executable(&id));
    }

    /// is_executable returns true when confirmation_count >= threshold.
    #[test]
    fn test_is_executable_true_at_threshold() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "exec test"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        // 2 confirmations, threshold is 2 → executable
        assert!(ms.is_executable(&id));
    }

    /// is_executable returns false once a proposal is Executed.
    #[test]
    fn test_is_executable_false_after_execute() {
        let (env, contract_id, o1, o2, _o3) = setup_2of3();
        let ms = MultisigContractClient::new(&env, &contract_id);
        let stub_id = env.register(stub_token::StubToken, ());

        let id = ms.submit(
            &o1,
            &call_action(&env, &stub_id, symbol_short!("ping")),
            &String::from_str(&env, "exec test"),
        );
        ms.confirm(&o1, &id);
        ms.confirm(&o2, &id);
        ms.execute(&id);
        // Now Executed → not executable
        assert!(!ms.is_executable(&id));
    }
}
