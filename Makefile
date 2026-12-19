# ── Soroban Vesting Platform — Makefile ──────────────────────────────────────
# Usage: make <target>

CONTRACTS := vesting multisig token
NETWORK   ?= testnet
# SOURCE_ACCOUNT may be a stellar-cli key name, a G... public key, or an S... secret.
# fund.sh resolves it to a G... address before calling Friendbot.
SOURCE    ?= $(shell grep -v '^#' .env 2>/dev/null | grep '^SOURCE_ACCOUNT=' | cut -d= -f2-)

.PHONY: help setup build build-optimized test test-coverage fmt fmt-fix \
        fmt-check lint lint-all ci-check check-env clean \
        deploy-testnet deploy-mainnet fund \
        backend-install backend-dev backend-start backend-test backend-ci-check

# Default target
help:
	@echo ""
	@echo "  Soroban Vesting Platform"
	@echo ""
	@echo "  Contracts"
	@echo "    make setup            Install Rust target + stellar-cli"
	@echo "    make build            Build all contracts (WASM via stellar contract build)"
	@echo "    make build-optimized  Build + optimize WASM sizes"
	@echo "    make test             Run all contract unit tests"
	@echo "    make test-coverage    Run tarpaulin and produce HTML coverage report"
	@echo "    make fmt              Alias for fmt-fix (format Rust code)"
	@echo "    make fmt-fix          Format Rust code in place (cargo fmt --all)"
	@echo "    make fmt-check        Check Rust formatting without rewriting files"
	@echo "    make lint             fmt-check + clippy (--target wasm32v1-none)"
	@echo "    make ci-check         Run CI checks locally (fmt, clippy, tests,"
	@echo "                         WASM build, backend install + lint + tests)"
	@echo "    make clean            Remove build artifacts"
	@echo ""
	@echo "  Deploy"
	@echo "    make fund             Fund SOURCE_ACCOUNT on testnet (resolves key name to public key)"
	@echo "    make check-env        Verify deployment inputs (SOURCE_ACCOUNT, ADMIN)"
	@echo "    make check-contracts  Verify deployed contract IDs are set (post-deploy)"
	@echo "    make deploy-testnet   Deploy all contracts to testnet"
	@echo "    make deploy-mainnet   Deploy all contracts to mainnet"
	@echo ""
	@echo "  Backend"
	@echo "    make backend-install  npm ci in backend/"
	@echo "    make backend-dev      Start backend in dev mode (nodemon)"
	@echo "    make backend-start    Start backend in production mode"
	@echo "    make backend-test     Run backend tests"
	@echo ""

# ── Setup ─────────────────────────────────────────────────────────────────────
setup:
	rustup target add wasm32v1-none
	cargo install --locked stellar-cli --features opt

# ── Build ─────────────────────────────────────────────────────────────────────
build:
	stellar contract build

build-optimized: build
	@for c in $(CONTRACTS); do \
	  wasm="target/wasm32v1-none/release/$${c}.wasm"; \
	  if [ -f "$$wasm" ]; then \
	    stellar contract optimize --wasm "$$wasm"; \
	    echo "Optimized: $$wasm"; \
	  fi; \
	done

# ── Test ──────────────────────────────────────────────────────────────────────
test:
	cargo test --all

# ── Lint ──────────────────────────────────────────────────────────────────────
fmt: fmt-fix

fmt-fix:
	cargo fmt --all

fmt-check:
	cargo fmt --all -- --check

lint:
	cargo fmt --all -- --check
	cargo clippy --all --target wasm32v1-none -- -D warnings

# ── CI parity ─────────────────────────────────────────────────────────────────
# Runs the contract and backend checks in CI order. Each recipe line stops the
# target, so the first failing command fails `make ci-check` immediately.
ci-check:
	cargo fmt --all -- --check
	cargo clippy --all --target wasm32v1-none -- -D warnings
	cargo test --all --locked
	stellar contract build
	$(MAKE) backend-ci-check
	@echo "All CI checks passed locally."

# ── Environment ──────────────────────────────────────────────────────────────

# Verify deployment inputs are set before deploying.
# .env is sourced automatically below.  You can also run:
#   set -a; . .env; set +a; make check-env
check-env:
	@[ -f .env ] && export $$(grep -v '^#' .env | xargs) 2>/dev/null; \
	test -n "$${SOURCE_ACCOUNT:-$(SOURCE_ACCOUNT)}" || (echo "Error: SOURCE_ACCOUNT is not set. Add it to .env or export it."; exit 1); \
	test -n "$${ADMIN:-$(ADMIN)}" || (echo "Error: ADMIN is not set. Add it to .env or export it."; exit 1); \
	echo "Deployment inputs verified (SOURCE_ACCOUNT, ADMIN)."

# Verify deployed contract IDs are set (for runtime / backend use).
# Run after make deploy-testnet once you have populated the IDs in .env.
check-contracts:
	@[ -f .env ] && export $$(grep -v '^#' .env | xargs) 2>/dev/null; \
	test -n "$${VESTING_CONTRACT_ID:-$(VESTING_CONTRACT_ID)}" || (echo "Error: VESTING_CONTRACT_ID is not set"; exit 1); \
	test -n "$${TOKEN_CONTRACT_ID:-$(TOKEN_CONTRACT_ID)}" || (echo "Error: TOKEN_CONTRACT_ID is not set"; exit 1); \
	test -n "$${MULTISIG_CONTRACT_ID:-$(MULTISIG_CONTRACT_ID)}" || (echo "Error: MULTISIG_CONTRACT_ID is not set"; exit 1); \
	echo "All deployed contract IDs set."

# ── Test coverage ─────────────────────────────────────────────────────────────
test-coverage:
	cargo tarpaulin --all --engine llvm --out Html --output-dir coverage/
	@echo "Coverage report: coverage/tarpaulin-report.html"

lint-all: lint
	cd backend && npm run lint

# ── Clean ─────────────────────────────────────────────────────────────────────
clean:
	cargo clean

# ── Deploy ────────────────────────────────────────────────────────────────────
fund:
	./scripts/fund.sh $(SOURCE)

deploy-testnet: check-env
	@for c in $(CONTRACTS); do \
	  ./scripts/deploy.sh $$c testnet; \
	done

deploy-mainnet:
	@echo "⚠  Deploying to MAINNET in 5 seconds. Ctrl-C to abort."
	@sleep 5
	@for c in $(CONTRACTS); do \
	  ./scripts/deploy.sh $$c mainnet; \
	done

# ── Backend ───────────────────────────────────────────────────────────────────
backend-install:
	cd backend && npm ci

backend-dev:
	cd backend && npm run dev

backend-start:
	cd backend && npm start

backend-test:
	cd backend && npm test

backend-ci-check:
	cd backend && npm ci --ignore-scripts && npm run lint && npm test
