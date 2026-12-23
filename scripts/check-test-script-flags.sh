#!/usr/bin/env bash

################################################################################
# check-test-script-flags.sh
#
# Verifies that every scripts/test_*.sh file sets `set -euo pipefail` so that
# errors are never silently swallowed.  Run as a CI lint step.
#
# Closes #1580.
#
# Exit: 0 all test scripts set the flag, 1 one or more are missing it
################################################################################

set -euo pipefail

SCRIPTS_DIR="$(cd "$(dirname "$0")" && pwd)"
failures=0

while IFS= read -r -d '' script; do
    if ! grep -qE '^set -euo pipefail$' "$script"; then
        echo "FAIL  $script: missing 'set -euo pipefail'"
        failures=$((failures + 1))
    else
        echo "PASS  $script"
    fi
done < <(find "$SCRIPTS_DIR" -maxdepth 1 -name 'test_*.sh' -print0 | sort -z)

if [[ $failures -gt 0 ]]; then
    echo ""
    echo "$failures test script(s) are missing 'set -euo pipefail'"
    exit 1
fi
echo ""
echo "All test scripts set 'set -euo pipefail'"
