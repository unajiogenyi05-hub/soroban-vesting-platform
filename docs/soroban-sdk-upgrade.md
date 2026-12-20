# Upgrading `soroban-sdk` across the workspace

This is the step-by-step guide for bumping the Rust `soroban-sdk` version used
by every contract in this repository. It covers the version pin, the lockfile,
tests, breaking changes, and the deployment consequences of a changed WASM.
For a shorter summary, see the "SDK upgrade procedure" section in
[docs/architecture.md](architecture.md).

## Where the version lives

The workspace pins the SDK exactly once, in the root
[`Cargo.toml`](../Cargo.toml):

```toml
[workspace.dependencies]
soroban-sdk = { version = "30.0.0" }   # ← the only place to edit
```

Every crate inherits that pin:

- `contracts/token`, `contracts/vesting`, `contracts/multisig` declare
  `soroban-sdk = { workspace = true }` as a normal dependency and
  `soroban-sdk = { workspace = true, features = ["testutils"] }` as a
  dev-dependency.
- `contracts/common` holds shared types and does not depend on the SDK
  directly, but it compiles as part of the same workspace, so it must still
  build cleanly after the bump.

Because all crates share one pin, a single edit updates the whole workspace;
never add per-crate version numbers.

Two things that are *not* coupled to this pin:

- [`Cargo.lock`](../Cargo.lock) records the resolved versions of the SDK and
  its transitive dependencies (`soroban-env-*`, `stellar-xdr`, …). It must be
  regenerated and committed together with the pin change; CI runs
  `cargo test --all --locked`, which fails if the lockfile does not match.
- The JavaScript SDK (`@stellar/stellar-sdk`) used by `backend/` and the
  frontend is released on its own schedule. Bump it separately if needed.

## Step 0 — Pre-flight

```bash
# Clean tree so the diff contains only the upgrade
git status --porcelain        # should be empty
git checkout -b chore/sdk-upgrade-<new-version>

# Toolchain prerequisites (CI installs the same target)
rustup target add wasm32v1-none
command -v stellar            # stellar-cli, used for build/verify below
```

Then read the release notes of every version between the current pin and the
target version:

<https://github.com/stellar/rs-soroban-sdk/releases>

Note each breaking change; the "Handling breaking changes" section below lists
the areas of this codebase where they usually land.

## Step 1 — Bump the pin

Edit the root `Cargo.toml`:

```toml
[workspace.dependencies]
soroban-sdk = { version = "31.0.0" }   # ← new version
```

Version-selection guidance:

- Prefer the newest patch release of the current line for a low-risk bump.
- A minor release may deprecate items; clippy with `-D warnings` (Step 3)
  surfaces them.
- Treat a new major release as a coordinated upgrade: expect API changes in
  `Env`, auth/test helpers, and derive macros, and budget extra time.

## Step 2 — Refresh the lockfile

```bash
# Resolve the new pin and its transitive dependencies only
cargo update -p soroban-sdk

# For a major bump, let cargo re-resolve the full dependency graph
cargo update

# Sanity-check what the SDK pulls in now
cargo tree -p token -i soroban-sdk
```

Commit `Cargo.toml` **and** `Cargo.lock` in the same change. Omitting the
lockfile is the most common cause of a red `cargo test --all --locked` job
after an otherwise clean upgrade.

## Step 3 — Regenerate or verify generated artifacts

This workspace generates **no bindings** from the SDK (there is no
`stellar-bindings`/bindings crate), so there is nothing to regenerate. What an
upgrade can change instead:

- The contract interface embedded in the WASM (spec entries), when types or
  function signatures change.
- The WASM bytes and therefore the WASM hash (Step 6).

After building, you can diff the interface against the previous build:

```bash
stellar contract build
stellar contract info interface --wasm target/wasm32v1-none/release/token.wasm
```

## Step 4 — Fix compile-time breakage

Run the checks in CI order and fix what they report, contract by contract:

```bash
cargo check --all
cargo fmt --all
cargo clippy --all --target wasm32v1-none -- -D warnings
cargo test --all --locked
```

A quick way to enumerate SDK touchpoints before upgrading:

```bash
grep -rn "soroban_sdk::" contracts/ | sort
```

### Handling breaking changes

Typical breakage areas in this repo:

- **`Env` and host functions** — signature changes in
  `soroban_sdk::Env` calls (`env.storage()`, `env.events()`,
  `env.invoke_contract()`), and changed borrowing rules for arguments passed
  across the contract boundary.
- **Derive macros** — `#[contracttype]`, `#[contracterror]`,
  `#[contractimpl]`, `#[contractclient]`: attribute syntax, enum/struct
  encoding changes, or new required attributes. These changes also alter the
  contract spec, so update the per-contract READMEs (error codes, function
  signatures) listed in [docs/architecture.md](architecture.md).
- **Token interface** — the SDK-generated `soroban_sdk::token::Client` that
  the vesting contract uses to call the token contract: method renames or
  changed argument types ripple into those call sites, and into the multisig
  proposal actions that wrap token calls.
- **Test utilities** — `testutils`, `mock_all_auths`, budget/assertion APIs in
  `#[cfg(test)]` blocks and proptest harnesses under `contracts/token`.
- **Error/panic helpers** — renamed macros such as `symbol_short!` or
  `panic_with_error!`.

Work through them until `cargo clippy --all --target wasm32v1-none -- -D
warnings` passes with zero warnings; warnings are errors in CI.

## Step 5 — Run the full verification loop

The Makefile mirrors CI, so one command covers contracts and backend:

```bash
make ci-check
```

That runs, in order: `cargo fmt --all -- --check`, clippy with `-D warnings`,
`cargo test --all --locked`, `stellar contract build`, and the backend install
plus lint/test steps. Equivalently, run the contract part manually:

```bash
make test            # cargo test --all
stellar contract build
```

## Step 6 — Deployment consequences of the new WASM

A rebuilt WASM almost always has a new SHA-256 hash, and on-chain contracts
run an immutable hash. Before touching the network, confirm what changed:

```bash
# Compare local build hash with the hash each deployed contract runs
./scripts/verify-wasm.sh
```

`verify-wasm.sh` exits non-zero when the local and on-chain hashes differ,
which is expected right after an SDK bump. To ship the new code, follow the
immutable-contract workflow described in [docs/architecture.md](architecture.md)
("Upgrade path") and [docs/upgrade-path.md](upgrade-path.md): deploy the rebuilt WASM with `make deploy-testnet`
(or `scripts/deploy.sh <contract> <network>`), let the script record the new
contract IDs in `deployments.json`, and re-run `./scripts/verify-wasm.sh`,
which should now report a match.

## Step 7 — Update CI pins and docs if required

Check whether the SDK release notes call for a newer `stellar-cli`, and update
the pinned action tag in [`.github/workflows/ci.yml`](../.github/workflows/ci.yml):

```yaml
- uses: stellar/stellar-cli@vX.Y.Z
```

Finally, add an entry to [`CHANGELOG.md`](../CHANGELOG.md) recording the old
and new SDK versions and any contract changes made to accommodate the bump.

## Rollback

The upgrade is two files plus any code fixes, so reverting is cheap while it
is still on a branch:

```bash
git checkout main -- Cargo.toml Cargo.lock
git checkout -- contracts/     # discard code fixes, if any
cargo test --all --locked
```

If the bump already merged and broke something, revert the merge commit — CI
runs the same locked test set on the revert.

## Checklist

| # | Step | Command / artifact |
|---|------|--------------------|
| 1 | Read SDK release notes | rs-soroban-sdk releases page |
| 2 | Bump the pin | root `Cargo.toml` |
| 3 | Refresh and commit the lockfile | `cargo update -p soroban-sdk` |
| 4 | Fix compile-time breakage | `cargo clippy --all --target wasm32v1-none -- -D warnings` |
| 5 | Tests and WASM build | `make ci-check` |
| 6 | Hash comparison / redeploy | `./scripts/verify-wasm.sh`, `deployments.json` |
| 7 | CLI pin + changelog | `.github/workflows/ci.yml`, `CHANGELOG.md` |
