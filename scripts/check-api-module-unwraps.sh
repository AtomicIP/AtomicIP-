#!/usr/bin/env bash
# Guard the six smaller API modules tracked by issue #1540 against production
# unwraps. Test modules are excluded because assertions commonly unwrap their
# fixtures and setup results.
set -euo pipefail

files=(
  api-server/src/metrics.rs
  api-server/src/events.rs
  api-server/src/audit.rs
  api-server/src/error_recovery.rs
  api-server/src/load_testing.rs
  api-server/src/request_signing.rs
)

failed=0
for file in "${files[@]}"; do
  if ! [[ -f "$file" ]]; then
    echo "::error file=$file::expected API module not found"
    failed=1
    continue
  fi

  # Remove all cfg(test) modules before checking production code. The targeted
  # files use a conventional trailing #[cfg(test)] mod tests block.
  production=$(sed '/^#\[cfg(test)\]/,$d' "$file")
  if rg -n '\.unwrap\s*\(' <<<"$production"; then
    echo "::error file=$file::production unwrap found (issue #1540)"
    failed=1
  fi
done

exit "$failed"
