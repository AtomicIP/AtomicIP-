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

Write clear, descriptive commit messages:

```
feat: add new feature description

More detailed explanation of the changes, why they were made,
and any relevant context. Reference issues when applicable.

Fixes #123
```

**Format:**
- Start with conventional type: `feat`, `fix`, `docs`, `test`, `refactor`, `chore`
- Keep subject line under 50 characters
- Separate subject from body with blank line
- Wrap body at 72 characters
- Reference issues: `Fixes #XXX`, `Related to #XXX`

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

## Questions?

- Check [docs/](docs/) for architecture and design
- Review [SECURITY.md](SECURITY.md) for security guidelines
- Open an issue for discussion
- Reach out to maintainers

Thank you for contributing to Atomic Patent! ðŸš€
