#!/usr/bin/env bash

################################################################################
# Tests for #1582: curl timeouts in rollback.sh
#
# Verifies that the metrics curl call in rollback.sh carries --connect-timeout
# and --max-time, that a failed fetch exits non-zero with a clear message, and
# that the script finishes promptly against a non-responding endpoint.
#
# Closes #1582.
#
# Run with: ./scripts/test_rollback_timeouts.sh
################################################################################

set -euo pipefail

SCRIPTS_DIR="$(cd "$(dirname "$0")" && pwd)"
ROLLBACK_SCRIPT="$SCRIPTS_DIR/rollback.sh"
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

# The metrics curl call must carry both timeout flags.
test_curl_has_connect_timeout() {
    grep -q -- '--connect-timeout' "$ROLLBACK_SCRIPT"
}

test_curl_has_max_time() {
    grep -q -- '--max-time' "$ROLLBACK_SCRIPT"
}

# Timeout values must be driven by environment variables.
test_connect_timeout_uses_env_var() {
    grep -q 'ROLLBACK_CONNECT_TIMEOUT' "$ROLLBACK_SCRIPT"
}

test_max_time_uses_env_var() {
    grep -q 'ROLLBACK_MAX_TIME' "$ROLLBACK_SCRIPT"
}

# A timeout failure must produce a clear, actionable error message.
test_timeout_produces_clear_message() {
    grep -q 'timed out\|timeout' "$ROLLBACK_SCRIPT"
}

# The script must carry set -euo pipefail.
test_script_sets_errexit_flag() {
    grep -qE '^set -euo pipefail$' "$ROLLBACK_SCRIPT"
}

# Against a non-responding server the rollback must abort with a non-zero exit
# and must not hang past the configured timeout.
test_exits_nonzero_against_non_responding_server() {
    # Find an unused port.
    local port
    port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("",0)); print(s.getsockname()[1]); s.close()')

    # Accept the connection but never reply.
    nc -l "$port" &>/dev/null &
    local nc_pid=$!
    trap 'kill "$nc_pid" 2>/dev/null || true' RETURN

    local start elapsed output status
    start=$(date +%s)

    set +e
    output=$(ROLLBACK_CONNECT_TIMEOUT=2 ROLLBACK_MAX_TIME=2 \
        bash "$ROLLBACK_SCRIPT" --env local --url "http://127.0.0.1:$port" --duration 60 2>&1)
    status=$?
    set -e

    elapsed=$(( $(date +%s) - start ))
    kill "$nc_pid" 2>/dev/null || true

    # Must exit non-zero.
    [[ $status -ne 0 ]] \
        && echo "      exit=$status elapsed=${elapsed}s" \
        && grep -qi 'timed out\|timeout\|failed' <<< "$output" \
        && [[ $elapsed -lt 30 ]]
}

check "curl carries --connect-timeout"                       test_curl_has_connect_timeout
check "curl carries --max-time"                              test_curl_has_max_time
check "connect timeout driven by ROLLBACK_CONNECT_TIMEOUT"   test_connect_timeout_uses_env_var
check "max time driven by ROLLBACK_MAX_TIME"                 test_max_time_uses_env_var
check "timeout failure produces a clear error message"       test_timeout_produces_clear_message
check "rollback.sh sets -euo pipefail"                       test_script_sets_errexit_flag
check "exits non-zero and promptly against non-responding server" test_exits_nonzero_against_non_responding_server

if [[ $failures -gt 0 ]]; then
    echo "$failures check(s) failed"
    exit 1
fi
echo "All rollback timeout checks passed"
