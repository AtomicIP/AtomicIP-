#!/usr/bin/env bash

################################################################################
# Tests for #1579: verify_deployment.sh exits non-zero when a check fails
#
# Exercises the script with stub `stellar` binaries that simulate the three
# distinct outcomes: admin set (AlreadyInitialized error 37), admin missing
# (simulate succeeds), and an unrelated error.  Each case verifies that the
# script's exit code matches the expected result.
#
# Closes #1579.
#
# Run with: ./scripts/test_verify_deployment.sh
################################################################################

set -euo pipefail

SCRIPTS_DIR="$(cd "$(dirname "$0")" && pwd)"
VERIFY_SCRIPT="$SCRIPTS_DIR/verify_deployment.sh"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT
failures=0

check() {
    local name="$1"; shift
    if "$@"; then
        echo "PASS  $name"
    else
        echo "FAIL  $name"
        failures=$((failures + 1))
    fi
}

# Build a stub stellar binary whose invoke behaviour is controlled by $1.
make_stub() {
    local mode="$1"
    mkdir -p "$WORK_DIR/bin"
    # shellcheck disable=SC2087 # variable expansion into the stub is intentional
    cat > "$WORK_DIR/bin/stellar" << STUB
#!/usr/bin/env bash
if [[ "\$1" == "keys" && "\$2" == "address" ]]; then
    echo "GDEPLOYERTESTADDRESS"
    exit 0
fi
case "$mode" in
    initialized)
        echo "error: transaction simulation failed: Error(Contract, #37)" >&2
        exit 1 ;;
    uninitialized)
        echo "ok"
        exit 0 ;;
    unrelated_error)
        echo "error: network timeout" >&2
        exit 1 ;;
esac
STUB
    chmod +x "$WORK_DIR/bin/stellar"
}

run_verify() {
    set +e
    OUTPUT="$(PATH="$WORK_DIR/bin:$PATH" bash "$VERIFY_SCRIPT" CABC testnet 2>&1)"
    STATUS=$?
    set -e
}

# A failing check (uninitialized admin) must produce a non-zero exit code.
test_exits_nonzero_when_admin_missing() {
    make_stub uninitialized
    run_verify
    [[ $STATUS -ne 0 ]]
}

# A passing check (admin already set) must produce exit code 0.
test_exits_zero_when_admin_set() {
    make_stub initialized
    run_verify
    [[ $STATUS -eq 0 ]]
}

# An unrelated stellar error must also exit non-zero — not silently pass.
test_exits_nonzero_on_unrelated_error() {
    make_stub unrelated_error
    run_verify
    [[ $STATUS -ne 0 ]]
}

# Missing arguments must exit non-zero (guard for the usage check).
test_exits_nonzero_with_no_arguments() {
    set +e
    OUTPUT="$(bash "$VERIFY_SCRIPT" 2>&1)"
    STATUS=$?
    set -e
    [[ $STATUS -ne 0 ]]
}

# The script must carry set -euo pipefail so partial failures are not ignored.
test_script_sets_errexit_flag() {
    grep -qE '^set -euo pipefail$' "$VERIFY_SCRIPT"
}

check "exits non-zero when admin is missing (uninitialized)" test_exits_nonzero_when_admin_missing
check "exits zero when admin is set (AlreadyInitialized)"    test_exits_zero_when_admin_set
check "exits non-zero on unrelated stellar error"            test_exits_nonzero_on_unrelated_error
check "exits non-zero when called with no arguments"         test_exits_nonzero_with_no_arguments
check "verify_deployment.sh sets -euo pipefail"              test_script_sets_errexit_flag

if [[ $failures -gt 0 ]]; then
    echo "$failures check(s) failed"
    exit 1
fi
echo "All verify_deployment checks passed"
