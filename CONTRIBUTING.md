# Contributing to Atomic Patent

Thank you for your interest in contributing to Atomic Patent! This document outlines our contribution guidelines and development workflow.

## Code of Conduct

We are committed to providing a welcoming and inclusive environment for all contributors.

## Getting Started

### Prerequisites

- Rust — the exact version is pinned in [`rust-toolchain.toml`](rust-toolchain.toml) (currently stable, with the `wasm32` target). If you use `rustup`, running any `cargo` command in the repo automatically installs and selects the pinned toolchain.
- Node.js — the exact version is pinned in [`.nvmrc`](.nvmrc). Run `nvm use` in the repository root to switch to it. `package.json` declares the minimum supported version in its `engines` field.
- npm (bundled with Node.js)
- Soroban CLI
- Stellar CLI
- Redis (for local testing)

### Development Setup

1. Fork the repository
2. Clone your fork: `git clone https://github.com/YOUR_USERNAME/AtomicIP-.git`
3. Add upstream: `git remote add upstream https://github.com/AtomicIP/AtomicIP-.git`
4. Create a feature branch: `git checkout -b feat/your-feature`

### Building and Testing

```bash
# Install dependencies
npm install
cargo build --workspace

# Run all tests
./scripts/test.sh        # Rust tests
npm test                 # JS tests with coverage

# Run specific test suites
cargo test --package ip_registry
npm test -- path/to/test.js

# Check formatting
npm run format:check
cargo fmt --check

# Lint code
npm run lint
cargo clippy --workspace
```

### Deploy Test Scripts

The deploy guard tests require Python 3 with PyYAML. The Kubernetes policy test
also performs a full render check when `kubectl` is installed.

```bash
python3 -m pip install --user PyYAML
bash scripts/test_deploy_config_validation.sh
bash scripts/test_deploy_fresh_guard.sh
bash scripts/test_rollback_guard.sh
bash scripts/test_image_signing_workflow.sh
bash scripts/test_ip_registry_init.sh
bash scripts/test_k8s_networkpolicy.sh
```

Repository administrators must select `deploy-tests` as a required status check
in the branch protection rules for `main` (Settings > Branches or Rules >
Rulesets). Merely naming the CI job does not enforce merge protection; the
repository setting is required.

## Toolchain and Node Version Pins

To keep local builds, CI, and the release matrix on the same compiler and runtime, the repository pins both toolchains in files at the root:

- **Rust:** `rust-toolchain.toml` (channel + `wasm32` target)
- **Node.js:** `.nvmrc` (used by CI) and the `engines` field in `package.json` (minimum supported version)

### Updating the Rust Pin

1. Edit `rust-toolchain.toml` and change the `channel` value to the new stable version.
2. If the new compiler requires dependency updates, run `cargo update` and commit the resulting `Cargo.lock` changes.
3. Run the full Rust checks locally: `cargo build --workspace`, `./scripts/test.sh`, `cargo fmt --check`, and `cargo clippy --workspace`.
4. Open a PR — CI reads the version from `rust-toolchain.toml`, so no workflow edits are needed. Verify the Rust build/test jobs pass.

### Updating Cargo.lock

CI runs every `cargo` command with `--locked`, so it fails if `Cargo.lock` is not in sync with `Cargo.toml`. If you see an error like `Cargo.lock needs to be updated` in the Build or Test steps, regenerate the lockfile locally and commit it:

```bash
# Regenerate Cargo.lock to match the current Cargo.toml dependency graph
cargo update

# Verify the workspace builds and tests pass against the new lockfile
cargo build --workspace --locked
cargo test --workspace --locked

# Commit the updated lockfile alongside your other changes
git add Cargo.lock
git commit -m "chore: update Cargo.lock"
```

Never delete or `.gitignore` `Cargo.lock`. It is the source of truth for the exact dependency versions used in CI and by other contributors.

### Updating the Node Version

1. Edit `.nvmrc` to the new version (CI reads this file).
2. Update the `engines.node` field in `package.json` at the same time so the declared minimum stays in sync.
3. Run `nvm use` and reinstall dependencies if needed, then run `npm test`, `npm run lint`, and `npm run format:check`.
4. Open a PR and verify the JavaScript CI jobs pass.

Keep both pins in sync with CI: never change a workflow to hardcode a version that differs from these files.

## Merge Conflict FIXME Policy

**Critical:** PRs must not be merged with commented-out tests or disabled modules due to unresolved merge conflicts, even under deadline pressure.

### What This Means

When a merge conflict occurs during development:

1. **Do Not** leave disabled test modules (e.g., `// mod tests;`) in the PR
2. **Do Not** commit temporary `// FIXME #XXX: merge conflict` comments without:
   - Opening a corresponding tracking issue
   - Removing the disabled module/test
   - Or resolving the merge conflict itself

3. **Prefer** resolving the conflict immediately by:
   - Rebasing onto the latest main
   - Manually reconciling changes
   - Running full test suite to verify resolution

### CI Enforcement

Our CI pipeline includes automated checks:
- Gitleaks scans for secrets
- Merge-conflict FIXME detector validates no stale disabled modules
- All Rust and JavaScript tests must pass
- Format and lint checks enforced

**Blocked modules** (tracked separately, allowed to remain commented):
- `contracts/ip_registry/src/benchmarks.rs` â€” Issue #817
- `contracts/ip_registry/src/invariant_tests.rs` â€” Tracked in separate issue

Any **new** merge-conflict FIXMEs outside the allowlist will block merge.

## Pull Request Workflow

### Before Submitting

1. **Update from main**: `git rebase upstream/main`
2. **Run full test suite**:
   ```bash
   ./scripts/test.sh && npm test && cargo fmt --check && npm run format:check
   ```
3. **Check for disabled tests**: Run CI checks locally if possible
4. **One feature per branch**: Keep PRs focused and reviewable

### Creating a PR

1. Push your branch: `git push origin feat/your-feature`
2. Open a PR against `main`
3. Link any related issues: "Fixes #XXX" or "Related to #XXX"
4. Provide a clear description of changes and rationale
5. Ensure CI checks pass

### Review Process

- At least one approval required before merge
- All CI checks must pass
- Address review feedback with new commits (no force-pushing during review)
- Use "Squash and merge" for single-commit clarity when appropriate
- Any PR adding, removing, or modifying a public contract function's authorization in `contracts/` must update the [Contract Function Authorization Matrix](#contract-function-authorization-matrix) in `CONTRIBUTING.md`, and reviewers must verify it against the implementation before approval

## Code Ownership
The repository uses a `.github/CODEOWNERS` file to automatically request review from the responsible team whenever a PR touches an owned path.

| Path | Owner team | Rationale |
|------|------------|-----------|
| `/contracts/` | `@AtomicIP/contracts` | Soroban smart contracts — security-critical |
| `/api-server/` | `@AtomicIP/backend` | HTTP API and cache layer |
| `/deploy/` | `@AtomicIP/devops` | Deployment manifests |
| `/.github/workflows/` | `@AtomicIP/devops`, `@AtomicIP/core` | CI/CD pipelines |
| Everything else | `@AtomicIP/core` | Default fallback |

**Required review from code owners** is enforced in branch protection for `main`. A PR that touches an owned path cannot be merged until the designated owner team approves it. If you need to modify an owner mapping, update `.github/CODEOWNERS` and get approval from `@AtomicIP/core`.
## Branch Protection Rules

The following checks are **required to pass** before merging to `main`:

| Check | Type | Purpose |
|-------|------|---------|
| Gitleaks Secret Scan | Automated | Prevent credential leaks |
| Disabled Test Check | Automated | Enforce merge-conflict FIXME policy |
| Rust Build | Automated | Verify compilation |
| Rust Tests | Automated | Functional correctness |
| Rust Clippy Lint | Automated | Code quality |
| JavaScript Lint | Automated | Code standards |
| JavaScript Format | Automated | Consistent styling |
| JavaScript Tests | Automated | Functional correctness |
| deploy-tests | Automated | Deploy configuration, guard, signing, initialization, and NetworkPolicy tests |

**At least 1 approval** is required from the team. For paths listed in CODEOWNERS, the approving reviewer must be a member of the designated owner team.

## Areas of Contribution

### Smart Contracts (Rust)

- `/contracts` â€” Soroban contracts
- Test coverage for new features
- Performance optimizations
- Security audits and fixes

### API Server (Rust)

- `/api-server` â€” HTTP API and cache layer
- Load balancer improvements
- Integration testing
- Redis interaction fixes

### JavaScript SDK & Tests

- `/src` â€” SDK and utilities (JSDoc-annotated)
- `/tests` â€” Integration and unit tests
- Type safety (expanding JSDoc coverage)
- Documentation and examples

### Documentation

- `/docs` â€” Architecture, design docs
- README updates
- API reference improvements
- Deployment guides

## Commit Messages

Commit messages are linted in CI on every pull request commit using
[commitlint](https://commitlint.js.org/) with the
`@commitlint/config-conventional` rule set. Follow the
[Conventional Commits](https://www.conventionalcommits.org/) format:

```
<type>(<optional scope>): <description>

More detailed explanation of the changes, why they were made,
and any relevant context. Reference issues when applicable.

Fixes #123
```

**Format:**
- Start with a conventional type: `feat`, `fix`, `docs`, `style`, `refactor`,
  `perf`, `test`, `build`, `ci`, `chore`, or `revert`
- Optionally include a scope in parentheses, e.g. `fix(api):` or
  `feat(contracts):`
- Use a lowercase, imperative subject with no trailing period
- Keep the header under 100 characters (aim for 50 or fewer)
- Separate subject from body with a blank line
- Wrap body lines at 72 characters
- Reference issues in the footer: `Fixes #XXX`, `Closes #XXX`, or `Refs #XXX`

Examples:

```
feat(contracts): add batch transfer validation
fix(api): reject expired swap signatures
docs: document commit message conventions
```

Run the linter locally against your branch:

```bash
npx commitlint --from upstream/main --to HEAD --verbose
```

## Running Tests Locally

### Rust Tests

```bash
# Full test suite
cargo test --workspace --verbose

# Specific package
cargo test --package ip_registry

# With output
cargo test -- --nocapture
```

### JavaScript Tests

```bash
# Run all tests with coverage
npm test

# Watch mode
npm run test:watch

# Specific test file
npm test -- src/__tests__/atomic-swap.test.js
```

### Integration Tests

```bash
# Start Redis (if not running)
redis-server

# Run integration tests
REDIS_URL=redis://localhost:6379 cargo test --test '*'
```

## Reporting Issues

When reporting a bug:

1. Check if the issue already exists
2. Include reproduction steps
3. Provide environment details (OS, Rust version, Node version)
4. Share error messages and logs

For security issues, see [SECURITY.md](SECURITY.md).

## Documentation Style

- Use Markdown for all docs
- Code examples should be tested
- Reference related documentation
- Update table of contents if adding sections
- Keep API documentation in-code (Rust doc comments, JSDoc)
- **Filenames in `docs/` use kebab-case** (`security-hardening.md`, `faq.md`).
  Do not use `UPPER_CASE` names. Root-level files such as `README.md`,
  `CONTRIBUTING.md` and `SECURITY.md` keep their conventional names.
- Link to docs by their exact current filename. Check links after renaming a file.
- Security guidance: see [`docs/security-index.md`](docs/security-index.md) for which file is authoritative.

## CI/CD and Deployment

- CI runs on every push and PR
- Deployments to testnet trigger on release tags (`v*`)
- All tests and checks must pass before merging
- Never bypass or force-push CI checks

## Dependency Updates

### Automated Updates (Dependabot)

Dependabot automatically creates PRs for dependency updates every Monday:

**Rust Dependencies (Cargo.toml)**
- Scheduled weekly on Monday at 3:00 UTC
- Groups patch, minor, and major updates
- Auto-merges patch releases after CI passes
- Minor/major updates require manual review

**JavaScript Dependencies (package.json)**
- Scheduled weekly on Monday at 3:00 UTC
- Groups patch, minor, and major updates
- Auto-merges patch releases after CI passes
- Minor/major updates require manual review

### Reviewing Dependency Updates

When reviewing Dependabot PRs:

1. **Check the changelog** of any non-patch updates
2. **Run tests locally** if updating major versions:
   ```bash
   cargo test --workspace
   npm test
   ```
3. **Look for breaking changes** in release notes
4. **Approve and merge** patch updates quickly
5. **Comment with concerns** if a major update looks risky

### Manual Dependency Updates

If you need to update dependencies manually:

1. Update `Cargo.toml` (Rust) or `package.json` (JavaScript)
2. Run: `cargo update` or `npm update`
3. Test thoroughly: `./scripts/test.sh && npm test`
4. Commit with message: `chore(deps): update dependency-name to X.Y.Z`
5. Open PR for review

Never force-update dependencies or ignore Dependabot PRs â€” stale dependencies create security risks and compatibility issues.

## Contract Function Authorization Matrix

Every public entry point (`pub fn` inside `#[contractimpl]`) in `contracts/atomic_swap/src/lib.rs` and `contracts/ip_registry/src/lib.rs` is listed below with its caller authorization requirement. Any PR that adds, removes, or changes a public contract function's authorization **must** update these tables before approval.

### `atomic_swap` Contract (`contracts/atomic_swap/src/lib.rs`)

| Function | Caller Requirement | Safe Reason (if Permissionless) / Auth Notes |
| --- | --- | --- |
| `initialize` | Deployer (`deployer.require_auth()`) | One-time initialization; sets initial `Admin`. |
| `set_oracle` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `get_oracle_config` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `get_oracle_price` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `initiate_swap_with_oracle_price` | Seller (`seller.require_auth()`) | Delegates to `initiate_swap` which enforces `seller.require_auth()`. |
| `initiate_swap` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `add_contingency` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `get_contingencies` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `accept_swap_conditional` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `accept_swap` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `reveal_key` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `mark_invalid_key_claimable` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `raise_dispute` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `resolve_dispute` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `admin_rollback_swap` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `batch_rollback_swaps` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `auto_resolve_dispute` | Permissionless (state-mutating) | Safe: only executes after `dispute_timeout_secs` elapses on a `Disputed` swap, deterministically refunding the buyer and releasing bonds/reservations. |
| `set_arbitrator` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `arbitrate_dispute` | Arbitrator committee (`require_committee_threshold`) | Requires M-of-N committee `signers`, each calling `signer.require_auth()`. |
| `cancel_pending_ruling` | Arbitrator committee (`require_committee_threshold`) | Requires M-of-N committee `signers`, each calling `signer.require_auth()`. |
| `execute_ruling` | Permissionless (state-mutating) | Safe: only executes a pre-approved `PendingRuling` (set by M-of-N committee) after `arbitration_ruling_delay_secs` elapses. |
| `submit_dispute_evidence` | Swap party (`submitter.require_auth()`) | Caller must be `swap.buyer` or `swap.seller` and authorize. |
| `get_dispute_evidence` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `accept_swap_partial` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `renegotiate_swap` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `accept_renegotiation` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `get_insurance_reservation` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `get_insurance_pool_status` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `fund_insurance_pool` | Funder (`funder.require_auth()`) | Caller authorizes their own pool deposit/withdrawal. |
| `withdraw_insurance_pool` | Insurance admin (`admin.require_auth()`) | Checks `require_insurance_admin` + `admin.require_auth()`. |
| `get_funder_balance` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `withdraw_funder_balance` | Funder (`funder.require_auth()`) | Caller authorizes their own pool deposit/withdrawal. |
| `claim_insurance` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `cancel_swap` | Seller or Buyer (`require_auth()` + party check) | Caller must be `swap.seller` or `swap.buyer` and authorize. |
| `cancel_expired_swap` | Buyer check (`caller == swap.buyer`, no `require_auth()`) | Checks `require_buyer(&env, &caller, &swap)` and `require_swap_expired`; does not call `caller.require_auth()` in current code. |
| `upgrade` | Admin (`admin.require_auth()`) | Verifies caller matches stored `Admin`. |
| `validate_upgrade` | Admin (`admin.require_auth()`) | Verifies caller matches stored `Admin`. |
| `admin_set_protocol_config` | Admin (`admin.require_auth()`) | Verifies caller matches stored `Admin`. |
| `get_swaps_by_seller` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `get_swaps_by_buyer` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `get_swaps_by_ip` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `get_swaps_by_ip_page` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `set_admin` | Current admin + new admin (`require_auth()`) | Both `current` and `new_admin` must call `require_auth()`. |
| `accept_admin` | Pending admin + current admin (`require_auth()`) | Requires `pending.require_auth()` and `require_current_admin` check. |
| `cancel_admin_proposal` | Admin (`require_current_admin().require_auth()`) | Only current admin can cancel pending admin handover. |
| `get_pending_admin` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `pause` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `unpause` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `initialize_multi_currency` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `get_multi_currency_config` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `get_supported_tokens` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `is_token_supported` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `get_token_metadata` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `add_supported_token` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `remove_supported_token` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `has_active_swap` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `get_swap` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `get_cancellation_reason` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `swap_count` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `cancel_pending_swap` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `extend_swap_expiry` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `get_swap_history` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `approve_swap` | Approver (`approver.require_auth()`) | Caller authorizes their own swap approval. |
| `get_swap_approvals` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `batch_initiate_swap` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `start_ip_auction` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `place_bid` | Bidder (`bidder.require_auth()`) | Caller authorizes their own bid/refund withdrawal. |
| `withdraw_refund` | Bidder (`bidder.require_auth()`) | Caller authorizes their own bid/refund withdrawal. |
| `get_pending_refund` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `finalize_auction` | Permissionless (state-mutating) | Safe: only runs once after `auction.end_time` passes, deterministically settling the winning bid or refunding if the seller no longer owns the IP. |
| `get_auction` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `initiate_swap_with_schedule` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `make_scheduled_payment` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `get_payment_schedule` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `get_payments_made` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `initiate_swap_installment` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `submit_installment_payment` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `get_installment_status` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `get_swap_collateral` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `request_arbitration` | Swap party (`requester.require_auth()`) | Caller must be `swap.buyer` or `swap.seller` and authorize. |
| `auto_refund_timeout` | Permissionless (state-mutating) | Safe: only executes after `arbitration_timeout_seconds` elapses on a `Disputed` swap, deterministically refunding the buyer. |
| `arbitrate_swap` | Assigned arbitrator (`arbitrator.require_auth()`) | Caller must match `swap.arbitrator` and authorize. |
| `verify_and_complete_swap` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `batch_accept_swaps` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `batch_reveal_keys` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `batch_cancel_swaps` | Seller or Buyer (`require_auth()` + party check) | Caller must be `swap.seller` or `swap.buyer` and authorize. |
| `batch_initiate_swap_insured` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `batch_arbitrate_swaps` | Permissionless (state-mutating) | Safe (disabled stub): unconditionally panics with `BatchArbitrationDisabled` after validating unique IDs; no state is mutated. |
| `initiate_escrow_swap` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `batch_initiate_escrow` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `batch_escrow_deposit` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `escrow_deposit` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `escrow_withdraw` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `release_to_seller` | Buyer (`swap.buyer.require_auth()`) | Delegates to `release_escrow_to_seller` which enforces `swap.buyer.require_auth()`. |
| `release_partial_to_seller` | Buyer (`swap.buyer.require_auth()`) | Delegates to `release_escrow_to_seller` which enforces `swap.buyer.require_auth()`. |
| `lock_escrow` | Seller or Buyer (`require_auth()` + party check) | Caller must be `swap.seller` or `swap.buyer` and authorize. |
| `resolve_escrow_dispute` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `get_escrow_remaining` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `is_escrow_locked_for` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `create_liquidity_pool` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `swap_via_pool` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `withdraw_liquidity` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `close_liquidity_pool` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `get_liquidity_pool` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `get_pool_price` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `get_pool_holdings` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `set_finality_blocks` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `get_settlement_finality` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `is_settlement_final` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `register_finality_callback` | Seller or Buyer (`require_auth()` + party check) | Caller must be `swap.seller` or `swap.buyer` and authorize. |
| `execute_finality_callbacks` | Permissionless (state-mutating) | Safe: only invokes pre-registered callbacks once `settlement_is_final` is true, and removes the callback key before execution to prevent replay. |
| `validate_and_rollback_swap` | Buyer (`require_auth()`) | Restricted to `swap.buyer`. |
| `initiate_swap_with_signers` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `sign_swap_reveal` | Authorized signer (`signer.require_auth()`) | Caller must be in swap's `signers` list and authorize. |
| `batch_sign_swap_reveal` | Authorized signer (`signer.require_auth()`) | Caller must be in swap's `signers` list and authorize. |
| `get_expired_penalty` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `set_expired_penalty` | Admin (`require_auth()` + `require_admin`) | Restricted to stored contract `Admin`. |
| `get_reputation` | Permissionless (read-only) | Safe: read-only query/getter; no state mutation or fund movement. |
| `set_reputation_multiplier` | Seller (`require_auth()`) | Restricted to `swap.seller`. |
| `batch_escrow_arbitration` | Swap party (`requester.require_auth()`) | Caller must be `swap.buyer` or `swap.seller` and authorize. |
| `batch_timeout_auto_resolve` | Permissionless (state-mutating) | Safe: pre-validates unique IDs and `arbitration_timeout_seconds` expiry on every `Disputed` swap, deterministically refunding buyers. |
| `execute_batch_swaps` | Permissionless (state-mutating) | Safe: only transitions `Pending` swaps whose pre-registered contingencies pass (`validate_contingencies`), rejecting duplicate IDs. |
| `execute_batch_swaps_prioritized` | Permissionless (state-mutating) | Safe: sorts unique `Pending` swap IDs by priority and delegates to `execute_batch_swaps_ordered`, only completing swaps whose contingencies pass. |
| `execute_batch_with_deps` | Permissionless (state-mutating) | Safe: validates an in-batch DAG (`order_batch_dependencies`) and delegates to `execute_batch_swaps_ordered`. |

### `ip_registry` Contract (`contracts/ip_registry/src/lib.rs`)

| Function | Caller Requirement | Safe Reason (if Permissionless) / Auth Notes |
| --- | --- | --- |
| `initialize` | Admin (`admin.require_auth()`) | One-time initialization; sets initial `Admin`. |
| `propose_admin` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `accept_admin` | Pending admin + current admin (`require_auth()`) | Requires `pending.require_auth()` and `require_admin` check. |
| `cancel_admin_proposal` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `get_pending_admin` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `pause` | Admin (`require_admin().require_auth()`) | Delegates to `set_paused` which enforces `Admin` auth. |
| `unpause` | Admin (`require_admin().require_auth()`) | Delegates to `set_paused` which enforces `Admin` auth. |
| `is_paused` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `commit_ip` | Owner (`owner.require_auth()`) | Delegates to `*_with_algorithm` which enforces `owner.require_auth()`. |
| `commit_ip_with_algorithm` | Owner (`owner.require_auth()`) | Caller must authorize as `owner`. |
| `batch_commit_ip` | Owner (`owner.require_auth()`) | Delegates to `*_with_algorithm` which enforces `owner.require_auth()`. |
| `batch_commit_ip_with_algorithm` | Owner (`owner.require_auth()`) | Caller must authorize as `owner`. |
| `batch_commit_ip_anonymous` | Permissionless (state-mutating) | Safe: `blinded_owner` is single-use (`UsedBlindedOwner`), per-ledger rate limits (`MAX_ANON_COMMITS_PER_LEDGER`) cap spam, and records remain contract-owned until claimed via `claim_anonymous_ip`. |
| `get_anonymous_owner` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_blinded_owner_batch` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `compute_blinded_owner` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `claim_anonymous_ip` | Claimant (`claimant.require_auth()` + preimage proof) | Caller must authorize and prove knowledge of `real_owner` + `nonce` matching `blinded_owner`. |
| `batch_commit_merkle` | Owner (`owner.require_auth()`) | Caller must authorize as `owner`. |
| `verify_merkle_proof` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `create_time_locked_commitment` | Owner (`owner.require_auth()`) | Caller must authorize as `owner`. |
| `unlock_commitment` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `amend_commitment` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `set_commitment_privacy` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `check_commitment_access` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `batch_escrow_commitments` | Depositor (`depositor.require_auth()`) | Restricted to the escrow `depositor`. |
| `get_batch_escrow` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `list_escrows_by_depositor` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `release_batch_escrow` | Depositor (`depositor.require_auth()`) | Restricted to the escrow `depositor`. |
| `cancel_batch_escrow` | Depositor (`depositor.require_auth()`) | Restricted to the escrow `depositor`. |
| `transfer_ip` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `transfer_ip_ownership` | Owner (`record.owner.require_auth()`) | Delegates to `transfer_ip` which enforces `record.owner.require_auth()`. |
| `revoke_ip` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `reinstate_ip` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `validate_upgrade` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `upgrade` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `set_upgrade_timelock` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `get_upgrade_timelock` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `propose_upgrade` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `cancel_upgrade` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `get_pending_upgrade` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_ip` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `require_threshold_signatures` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_threshold_config` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `add_threshold_signature` | Threshold signer (`signer.require_auth()`) | Caller must authorize their threshold signature. |
| `get_threshold_signatures` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `verify_threshold_signatures` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `set_batch_metadata` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_batch_metadata` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_commitment_compression` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `set_commitment_compression` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_compressed_bytes` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `encrypt_commitment` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_encrypted_commitment` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `verify_commitment` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `list_ip_by_owner` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_pow_difficulty` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `set_pow_difficulty` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `get_ip_strength` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `verify_commitment_pow` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `reveal_partial` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `reveal_partial_by_delegate` | Authorized delegate (`delegate.require_auth()`) | Caller must be an active delegate and authorize. |
| `archive_commitment` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `is_commitment_archived` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `unarchive_commitment` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `archive_by_policy` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `get_partial_disclosure` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `is_ip_owner` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `grant_license` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `revoke_license` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_licenses` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_licenses_for_licensee` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `set_ip_suggested_price` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_ip_suggested_price` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `add_co_owner` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `remove_co_owner` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_ownership_shares` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `create_ip_version` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_ip_lineage` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `commit_ip_version` | Owner (`owner.require_auth()`) | Caller must authorize as `owner`. |
| `get_ip_versions` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_ip_version_chain` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `compute_ip_merkle_root` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_merkle_root` | Permissionless (state-mutating) | Safe (lazy cache): deterministically recomputes and caches the owner's Merkle root from on-chain `IpRecord` commitments when stale. |
| `verify_ip_merkle_proof` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `generate_merkle_proof` | Permissionless (state-mutating) | Safe (lazy cache): deterministically computes and caches the Merkle inclusion proof for an existing `ip_id`. |
| `grant_ip_access` | Owner (`record.owner.require_auth()`) | Delegates to `grant_ip_access_with_expiry` which enforces `record.owner.require_auth()`. |
| `grant_ip_access_with_expiry` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `revoke_ip_access` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_ip_access_grants` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_ip_access_grants_page` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `check_ip_access` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `set_notary_public_key` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `get_notary_key_at` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_notary_key_history` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `notarize_ip_timestamp` | Permissionless (state-mutating) | Safe (signature-gated): verifies an Ed25519 signature from the stored `NotaryPublicKey` over `(contract, ip_id, timestamp)` and allows notarizing only once. |
| `get_ip_notary_signature` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `find_duplicate_commitment` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `merge_duplicate_commitment` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_compressed_commitment` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_commitment_shard` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `list_ip_by_shard` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_ip_audit_trail` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `verify_commitment_integrity` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `check_expiration_warning` | Permissionless (state-mutating) | Safe: computes remaining TTL from `record.timestamp` and emits an advisory `exp_warn` event without mutating storage. |
| `issue_ownership_challenge` | Challenger (`challenger.require_auth()`) | Caller authorizes initiating the challenge/dispute. |
| `respond_to_ownership_challenge` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `verify_ownership_challenge` | Permissionless (state-mutating) | Safe: only marks `challenge.verified = true` when `challenge.response_hash == sha256(commitment_hash || nonce)`. |
| `get_ownership_challenge` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `set_challenge_ttl` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `expire_challenge` | Permissionless (state-mutating) | Safe: only removes an `OwnershipChallenge` after `env.ledger().timestamp() > challenge.expires_at`, freeing ledger rent. |
| `challenge_ownership` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `respond_to_commitment_challenge` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_challenge_stats` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_challenge_success_rate_bps` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `rotate_commitment_key` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_key_rotation_history` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `initiate_dispute` | Challenger (`challenger.require_auth()`) | Caller authorizes initiating the challenge/dispute. |
| `submit_dispute_evidence` | Dispute party (`submitter.require_auth()`) | Caller authorizes submitting dispute evidence. |
| `get_dispute_evidence_count` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_dispute_evidence` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `resolve_dispute` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `get_dispute` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `stake_commitment` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `batch_stake_commitments` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `slash_stake` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `unstake` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_stake` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_reputation` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `update_reputation` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `batch_update_reputation` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `nominate_arbitrator` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `remove_arbitrator` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `get_dispute_arbitration` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `open_arbitration` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `vote_on_dispute` | Arbitrator (`voter.require_auth()`) | Caller must be an active arbitrator and authorize vote. |
| `finalize_arbitration` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `get_arbitration` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `renew_ip` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_renewal_count` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `delegate_commitment_authority` | Delegator (`delegator.require_auth()`) | Caller must be IP owner/delegator and authorize. |
| `revoke_delegation` | Owner (`owner.require_auth()`) | Caller must authorize as `owner`. |
| `is_delegate` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `commit_ip_delegated` | Owner (`owner.require_auth()`) | Caller must authorize as `owner`. |
| `reveal_and_verify_commitments` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `batch_verify_commitments` | Permissionless (state-mutating) | Safe: verifies ZK proofs against stored `commitment_hash` values and caches deterministic aggregate verification results. |
| `verify_batch_proof` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `register_category_path` | Caller (`caller.require_auth()`) | Caller authorizes registering category path. |
| `set_category_quota` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `get_category_quota` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_category_count` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `validate_category` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `assign_ip_to_category` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `list_ip_by_category` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `list_owner_categories` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `move_ip_category` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `merge_categories` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `batch_delegate_commitment` | Delegator (`delegator.require_auth()`) | Caller must be IP owner/delegator and authorize. |
| `batch_renew_ip` | Owner (`owner.require_auth()`) | Caller must authorize as `owner`. |
| `set_ip_expiry` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_ip_expiry` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `notify_ip_expiry` | Permissionless (state-mutating) | Safe: only emits an `EXPIRY_TOPIC` event once per expiry (`ExpiryNotified`) after `record.expiry_timestamp` has passed. |
| `renew_ip_commitment` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `set_swap_contract` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `get_cleanup_blocker` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `cleanup_expired_ips` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `store_commitment_metadata` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `search_commitment_metadata` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `search_my_commitment_metadata` | Owner (`owner.require_auth()`) | Caller must authorize as `owner`. |
| `get_commitment_metadata` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `register_metadata_key` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `rotate_metadata_key` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `retire_metadata_key` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `get_metadata_key` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_active_metadata_key` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `store_encrypted_metadata` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `get_encrypted_metadata_info` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_encrypted_metadata_field` | Authorized requester (`requester.require_auth()`) | Caller must have read access and authorize. |
| `register_notary` | Notary (`notary.require_auth()`) | Caller authorizes as registered notary. |
| `notarize_commitment` | Notary (`notary.require_auth()`) | Caller authorizes as registered notary. |
| `require_multi_notary` | Notary (`notary.require_auth()`) | Caller authorizes as registered notary. |
| `set_notary_fee` | Notary (`notary.require_auth()`) | Caller authorizes as registered notary. |
| `get_notary_fee` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `is_multi_notarized` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_notary_record` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_multi_notary_record` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `list_notaries` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `set_snapshot_cooldown` | Admin (`require_admin` + `require_auth()`) | Restricted to stored contract `Admin`. |
| `get_snapshot_cooldown` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `list_notaries_page` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `take_commitment_snapshot` | Permissionless (state-mutating) | Safe: builds a deterministic Merkle snapshot of existing commitments in bounded pages (`MAX_SNAPSHOT_PAGE_SIZE`) and enforces `LastSnapshotLedger` cooldown. |
| `generate_non_existence_proof` | Permissionless (state-mutating) | Safe: deterministically derives a `NonExistenceProof` against an existing finalized snapshot (after verifying `_hash_in_snapshot` is false) and emits `nex_gen`. |
| `verify_non_existence` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_commitment_snapshot` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `grant_access` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `delegate_access` | Delegator (`delegator.require_auth()`) | Caller must be IP owner/delegator and authorize. |
| `revoke_access_delegation` | Revoker (`revoker.require_auth()`) | Caller must be IP owner or delegator and authorize. |
| `check_hierarchical_access` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_access_level` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `list_access_delegations` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `register_insurance` | IP Owner (`owner.require_auth()`) | Restricted to the IP record's current `owner`. |
| `initiate_insurance_claim` | Owner (`owner.require_auth()`) | Caller must authorize as `owner`. |
| `verify_insurance_claim` | Insurance provider (`policy.provider.require_auth()`) | Restricted to the insurance policy `provider`. |
| `complete_insurance_payout` | Insurance provider (`policy.provider.require_auth()`) | Restricted to the insurance policy `provider`. |
| `cancel_insurance` | Owner (`owner.require_auth()`) | Caller must authorize as `owner`. |
| `get_insurance_policy` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_insurance_claim` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_policy_claim_id` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |
| `get_ip_insurance_policy_id` | Permissionless (read-only) | Safe: read-only query/verification; no state mutation. |

## Questions?

- Check [docs/](docs/) for architecture and design
- Review [SECURITY.md](SECURITY.md) for security guidelines
- Open an issue for discussion
- Reach out to maintainers

Thank you for contributing to Atomic Patent! ðŸš€
