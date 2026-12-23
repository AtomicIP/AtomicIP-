# Security Scanning and Test Quality

This guide distinguishes checks run by GitHub Actions from additional Rust checks
that contributors can run locally. The CI configuration is in
[`.github/workflows/ci.yml`](../.github/workflows/ci.yml).

## Security Scanning

CI runs [Gitleaks](../.github/workflows/ci.yml) on pushes and pull requests to detect
secrets. The repository's Gitleaks rules are in [`.gitleaks.toml`](../.gitleaks.toml).
Run the supply-chain policy check locally with:

```bash
./scripts/security-checks.sh deny
```

## Dependency Scanning

The local security-check script provides both Rust dependency checks:

```bash
./scripts/security-checks.sh audit  # RustSec advisories via cargo-audit
./scripts/security-checks.sh deny   # advisories, bans, licenses, and sources
```

These checks are not currently run by the GitHub Actions workflow.
Dependabot checks Cargo and npm dependencies weekly; its configuration is in
[`.github/dependabot.yml`](../.github/dependabot.yml).

### npm Audit Gate

CI runs the following step against `package-lock.json` on every push and pull
request:

```bash
npm audit --audit-level=high --omit=dev
```

The build fails on any new **high** or **critical** advisory in production
dependencies. Lower-severity findings are reported but do not fail the build.

#### Exception Process for Unfixable Advisories

If a high or critical advisory cannot be fixed (for example, no patched version
exists yet or the vulnerable code path is unreachable), an exception may be
accepted. To record one:

1. Open a tracking issue labelled `security` and `npm-audit-exception` that
   describes the advisory (package, advisory ID, severity, and affected range).
2. Include a written justification explaining why the advisory is not
   exploitable in this project or why no fix is available yet.
3. Set an expiry/review date (no more than 90 days out) by which the exception
   must be re-evaluated or removed.
4. Add the exception to the table in
   [`docs/npm-audit-exceptions.md`](./npm-audit-exceptions.md), linking the
   tracking issue and review date.

Exceptions are reviewed at each expiry date; expired exceptions must be renewed
with a new justification or the advisory must be remediated.

## Code Coverage

CI runs JavaScript tests with coverage and enforces configured thresholds with
[`scripts/coverage-threshold-gate.sh`](../scripts/coverage-threshold-gate.sh).
The local Rust coverage gate uses `cargo-tarpaulin` and defaults to 70%:

```bash
./scripts/security-checks.sh coverage
```

## Mutation Testing

The local mutation gate uses `cargo-mutants` for the `ip_registry` and `atomic_swap`
packages:

```bash
./scripts/security-checks.sh mutants
```

For contract-specific strategy and examples, see the
[Atomic Swap mutation testing guide](../contracts/atomic_swap/MUTATION_TESTING.md).

## Run All Local Rust Gates

```bash
./scripts/security-checks.sh
```
