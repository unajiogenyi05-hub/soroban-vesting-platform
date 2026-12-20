# Mainnet Deployment Checklist

> **Status:** This codebase has not been formally audited. The contracts handle
> real token transfers. Do not deploy to mainnet with real value until every
> item in this checklist is complete.

This document lists the conditions a team must meet before deploying the
Soroban Vesting Platform to Stellar mainnet. Each section is a required gate,
not a suggestion. Work through them in order — later sections depend on earlier
ones being complete.

---

## 1. Security audit

A professional audit is the highest-impact item on this list. All other
preparations are wasted if the contracts have exploitable logic.

- [ ] Engage a Soroban-specialised audit firm. Firms with public Stellar/Soroban
      experience include [OtterSec](https://osec.io), [Halborn](https://halborn.com),
      [Certora](https://www.certora.com), and [Trail of Bits](https://www.trailofbits.com).
      Verify their Rust and Soroban track record before signing.
- [ ] Provide auditors with the contracts source (`contracts/`), the common
      crate (`contracts/common/`), `Cargo.lock`, this README, and the events
      and error-reference documentation.
- [ ] Scope must cover at minimum: `contracts/vesting/src/lib.rs`,
      `contracts/token/src/lib.rs`, and `contracts/multisig/src/lib.rs`.
- [ ] Review all findings. Fix every Critical and High severity finding before
      deploying. Document the disposition (fix, accept, or mitigate) of every
      Medium and Low finding in a public audit report.
- [ ] Re-audit any patch that changes contract logic after the initial audit.
- [ ] Publish the audit report in the repository (e.g. `docs/audit-report.pdf`)
      and link it from the README.

**Why:** The contract handles real token transfers. An unaudited contract is
the leading cause of losses in on-chain token platforms.

---

## 2. Key management

The admin key controls `create_schedule`, `revoke`, `pause`, and
`transfer_admin`. A compromised admin key is equivalent to a full platform
compromise.

- [ ] Do not deploy with an individual's hot wallet as admin. Use the multisig
      contract (already included in this repository) as the vesting admin so
      that no single key can act unilaterally.
- [ ] Choose a threshold that balances security and liveness. A 3-of-5 or
      3-of-7 configuration is a common starting point for a DAO treasury.
- [ ] Store owner keys on hardware wallets (Ledger or Trezor) that support
      Stellar. Never store mainnet secret keys in a `.env` file, in source
      control, or on a shared server.
- [ ] Run a key ceremony before deployment:
      1. Each key holder generates a keypair on an air-gapped device.
      2. Public keys are shared and recorded in the deployment log.
      3. The multisig is deployed with those public keys as owners.
      4. The vesting contract's admin is immediately transferred to the
         multisig address (see `transfer_admin`).
- [ ] Record the multisig contract address, owner addresses, and threshold in
      `deployments.json` and in an internal ops runbook.
- [ ] Test the full multisig flow on testnet (submit → confirm × threshold →
      execute) before the mainnet key ceremony.
- [ ] Define and document an emergency procedure for a compromised owner key
      (threshold revocation, key replacement via `internal_remove_owner` /
      `internal_add_owner`).

---

## 3. TTL constants review

The TTL constants in `contracts/common/src/lib.rs` are set for the current
`max_entry_ttl` of 3 110 400 ledgers (≈ 180 days at 5 s/ledger). Mainnet and
testnet share the same protocol settings as of protocol 29. If Stellar governance
changes `max_entry_ttl` in a future protocol upgrade, the constants must be
updated.

- [ ] Confirm the current `max_entry_ttl` on mainnet before deploying:

  ```bash
  stellar network info --network mainnet | grep max_entry_ttl
  ```

- [ ] Verify that `INSTANCE_BUMP_LEDGERS` and `PERSISTENT_BUMP_LEDGERS` do not
      exceed `max_entry_ttl`. Values above the ceiling are silently clamped by
      the host, making the documentation misleading without causing a failure.
- [ ] Ensure vesting schedules with long durations (e.g. a 4-year schedule)
      have a keep-alive strategy. A schedule created on day 1 will outlive one
      180-day TTL window; persistent storage for that schedule must be extended
      before it expires. See the keep-alive section below.
- [ ] Review `docs/ttl.md` for the full TTL reference and rent cost estimation.
      Budget for recurring `extend_ttl` transaction fees based on the number of
      active schedules and expected call frequency.

---

## 4. CI hygiene

Before mainnet, every dependency and security scan must be green and automated.

- [ ] `cargo audit` passes with zero known vulnerabilities on the current
      `Cargo.lock`. Run:

  ```bash
  cargo audit
  ```

- [ ] `npm audit` passes (or all findings are accepted and documented) for both
      `backend/` and `frontend/`:

  ```bash
  cd backend && npm audit
  cd frontend && npm audit
  ```

- [ ] Dependabot is enabled for all four ecosystems: Cargo (`/`), npm
      (`/backend`), npm (`/frontend`), and GitHub Actions (`/`). The
      `.github/dependabot.yml` in this repository covers all four.
- [ ] CI is green on the target branch (`main`): contracts job, backend job,
      and frontend job all pass. Specifically:
  - `cargo fmt --all -- --check` passes
  - `cargo clippy --all --target wasm32v1-none -- -D warnings` passes with no warnings
  - `cargo test --all --locked` passes with no failures
  - `cargo audit` passes
  - `cd backend && npm run lint` passes
  - `cd backend && npm test` passes
- [ ] All workflow actions are pinned to a commit SHA or a reviewed tag. Review
      the `.github/workflows/` files and confirm no action is pinned to a
      floating `@latest` or `@main` reference.

---

## 5. Monitoring and keep-alive

Contracts that are not regularly called will have their TTL approach expiry.
Instance storage expiry makes a contract completely unusable until restored.

- [ ] Deploy an off-chain keep-alive bot or cron job that calls `extend_ttl()`
      on each of the three contracts at least once every 150 days (well before
      the 180-day threshold). See `docs/offchain-keepalive.md` for shell and
      Node.js examples.
- [ ] Set up monitoring for the TTL of each contract. The script
      `scripts/check-ttl.sh` queries the remaining TTL and prints a warning
      when any contract is within 30 days of expiry.
- [ ] Test the keep-alive job on testnet by deploying a contract, waiting for
      the TTL to drop (or by advancing past the threshold in a local test), and
      confirming `extend_ttl()` raises it back to `INSTANCE_BUMP_LEDGERS`.
- [ ] For long-running vesting schedules (> 180 days), ensure the
      `BeneficiarySchedules` and `Schedule` persistent entries for active
      schedules are also extended. The vesting contract extends these entries
      on every `create_schedule`, `claim`, and `revoke` call. Schedules that
      see no activity for 180 days must be extended explicitly via
      `stellar contract restore` before they can be claimed. See
      `docs/disaster-recovery.md` for the restore procedure.
- [ ] Define an alert threshold and responsible party. Someone must own the
      task of responding to a TTL warning before the contract archives.

---

## 6. Contract upgrade plan

Soroban contracts are immutable — the WASM bytecode at a contract address
cannot be replaced. There is no `upgrade_wasm` or `set_code` instruction.

- [ ] Read and understand `docs/upgrade-path.md`. It covers state export,
      schedule replay with `batch_create_schedule`, admin pointer migration via
      `transfer_admin`, and decommissioning the old contract.
- [ ] Accept the implications:
  - Bugs found after mainnet deployment cannot be patched in place.
  - A new deployment requires a full state migration and admin hand-off.
  - The old contract address continues to exist on-chain.
- [ ] Before deploying, write an internal runbook that specifies:
  - The trigger conditions for a forced migration (e.g. critical vulnerability
    found in audit or post-launch).
  - Which team is responsible for the migration.
  - The communication plan for affected beneficiaries.
- [ ] Confirm that `batch_create_schedule` is in the deployed contract. It is
      present in this repository and is the key function that makes state
      migration tractable.

---

## 7. Frontend wallet integration

The frontend currently uses hardcoded example addresses. For mainnet use with
real users it must integrate a live wallet.

- [ ] Integrate [Freighter](https://www.freighter.app/), the most widely used
      Stellar browser extension wallet. The
      [@stellar/freighter-api](https://www.npmjs.com/package/@stellar/freighter-api)
      package provides `isConnected()`, `getPublicKey()`, and `signTransaction()`.
- [ ] Never display or transmit a user's secret key. All signing must happen
      inside the user's wallet (Freighter or hardware wallet via Freighter).
- [ ] The backend constructs unsigned XDR and returns it to the frontend, which
      forwards it to the wallet for signing. Confirm this flow works end-to-end
      on testnet before mainnet.
- [ ] Handle the case where Freighter is not installed: prompt the user to
      install it rather than silently failing.
- [ ] Test the full claim flow with a real Freighter wallet on testnet:
      connect wallet → load schedules → sign a `claim` transaction → confirm
      the beneficiary balance on-chain.
- [ ] Display network warnings if the user's wallet is set to a different
      network than the deployed contract.

---

## 8. Legal and compliance considerations

Tokens with real monetary value may be subject to securities laws, AML/KYC
requirements, and other regulations depending on jurisdiction and token design.

> **This section identifies questions to raise with legal counsel.** It is not
> legal advice. Engage qualified legal counsel in your jurisdiction before
> issuing or distributing tokens of real value.

- [ ] Determine whether the tokens distributed via vesting schedules are
      classified as securities in your jurisdiction (e.g. under the Howey test
      in the US, or equivalent tests elsewhere). If so, determine the applicable
      registration, disclosure, or exemption requirements.
- [ ] If the platform is used for employee compensation (equity-equivalent
      tokens), consult employment and tax counsel. Vesting events may be taxable
      in some jurisdictions at the time of vesting, not at the time of sale.
- [ ] Consider AML/KYC obligations. If the beneficiaries include external
      investors or the public, some jurisdictions require identity verification
      before token distribution.
- [ ] Review the terms of service and privacy policy. If beneficiary addresses
      are stored on-chain (they are, as part of `VestingSchedule`), confirm
      that this is consistent with applicable data privacy regulations (e.g.
      GDPR's right to erasure is not compatible with immutable blockchain
      storage — this is a known tension that legal counsel should address).
- [ ] Consult a tax advisor on how to record and report token issuance and
      vesting events for accounting purposes.

---

## Final sign-off

Before executing the mainnet deployment:

- [ ] All eight sections above are complete.
- [ ] Testnet dry-run of the full deployment sequence passes without errors
      (see `docs/testnet-demo.md` and `docs/upgrade-path.md`).
- [ ] At least two team members (independent of the deployer) have reviewed
      the deployment configuration (`deployments.json`, constructor arguments,
      multisig threshold and owners).
- [ ] An incident response plan exists and is known to the team.
- [ ] README "Status and limitations" is updated to reflect the audit status
      and mainnet deployment.

---

## See also

- [docs/ttl.md](ttl.md) — TTL constants, rent cost estimation, and keep-alive strategy
- [docs/offchain-keepalive.md](offchain-keepalive.md) — keep-alive bot examples
- [docs/disaster-recovery.md](disaster-recovery.md) — restoring archived contract entries
- [docs/upgrade-path.md](upgrade-path.md) — state migration guide for contract upgrades
- [SECURITY.md](../SECURITY.md) — vulnerability reporting and security architecture
- [Stellar mainnet deployment docs](https://developers.stellar.org/docs/build/smart-contracts/getting-started/deploy-to-mainnet)
