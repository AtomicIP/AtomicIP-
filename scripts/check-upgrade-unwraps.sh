#!/usr/bin/env bash
# #1519: Fails if upgrade.rs gains an `unwrap()` in non-test code.
#
# Schema comparison runs inside the upgrade path, where a panic aborts the
# upgrade instead of returning a structured ContractError. Production code must
# use `ok_or(...)?` (or equivalent) so a bad index reports an error. Test code
# below the `#[cfg(test)]` module may still unwrap.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FILE="$ROOT/contracts/atomic_swap/src/upgrade.rs"

test_start="$(grep -n '^#\[cfg(test)\]' "$FILE" | head -n 1 | cut -d: -f1 || true)"
if [ -z "$test_start" ]; then
  test_start=$(( $(wc -l < "$FILE") + 1 ))
fi

# Production section only, ignoring comment lines that mention unwrap().
matches="$(head -n $((test_start - 1)) "$FILE" \
  | grep -n 'unwrap()' \
  | grep -v '^[0-9]*:[[:space:]]*//' || true)"

if [ -n "$matches" ]; then
  echo "::error file=contracts/atomic_swap/src/upgrade.rs::unwrap() found in non-test upgrade code (#1519)." >&2
  printf '%s\n' "$matches" >&2
  echo "Use ok_or(ContractError::...)? so a bad index returns an error instead of panicking." >&2
  exit 1
fi

echo "upgrade.rs has no unwrap() outside its test module — OK (#1519)"
