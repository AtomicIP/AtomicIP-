#!/usr/bin/env bash

################################################################################
# Tests for #1581: curl timeouts in health-check.sh
#
# Verifies that every curl call in health-check.sh carries --connect-timeout
# and --max-time, and that the timeout values are configurable through
# environment variables.  Also tests behaviour against a server that accepts
# TCP connections but never sends a response.
#
# Closes #1581.
#
# Run with: ./scripts/test_health_check_timeouts.sh
################################################################################

set -euo pipefail

SCRIPTS_DIR="$(cd "$(dirname "$0")" && pwd)"
HEALTH_SCRIPT="$SCRIPTS_DIR/health-check.sh"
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

# Every curl invocation in the script must carry both timeout flags.
test_all_curl_calls_have_connect_timeout() {
    local calls without
    calls=$(grep -c 'curl ' "$HEALTH_SCRIPT" || true)
    without=$(grep 'curl ' "$HEALTH_SCRIPT" | grep -cv -- '--connect-timeout' || true)
    [[ $without -eq 0 && $calls -gt 0 ]]
}

test_all_curl_calls_have_max_time() {
    local without
    without=$(grep 'curl ' "$HEALTH_SCRIPT" | grep -cv -- '--max-time' || true)
    [[ $without -eq 0 ]]
}

# Timeout values must be driven by environment variables.
test_connect_timeout_uses_env_var() {
    grep -q 'HEALTH_CHECK_CONNECT_TIMEOUT' "$HEALTH_SCRIPT"
}

test_max_time_uses_env_var() {
    grep -q 'HEALTH_CHECK_MAX_TIME' "$HEALTH_SCRIPT"
}

# The script must carry set -euo pipefail.
test_script_sets_errexit_flag() {
    grep -qE '^set -euo pipefail$' "$HEALTH_SCRIPT"
}

# Against a non-responding server the script must finish within the timeout
# window rather than hanging.  We start a TCP listener that accepts connections
# but never replies, then confirm the script exits within a reasonable bound.
test_times_out_against_non_responding_server() {
    # Find an unused port.
    local port
    port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("",0)); print(s.getsockname()[1]); s.close()')

    # nc -l without -k accepts one connection and blocks indefinitely.
    nc -l "$port" &>/dev/null &
    local nc_pid=$!
    trap 'kill "$nc_pid" 2>/dev/null || true' RETURN

    local start elapsed
    start=$(date +%s)

    # Use a 2 s max-time so the test completes quickly.
    set +e
    HEALTH_CHECK_CONNECT_TIMEOUT=2 HEALTH_CHECK_MAX_TIME=2 \
        bash "$HEALTH_SCRIPT" "http://127.0.0.1:$port" >/dev/null 2>&1
    set -e

    elapsed=$(( $(date +%s) - start ))
    kill "$nc_pid" 2>/dev/null || true

    # Script should return well under 30 s (each curl has max-time=2, three
    # calls at most → ≤ 6 s plus a small margin).
    [[ $elapsed -lt 30 ]]
}

check "all curl calls carry --connect-timeout"               test_all_curl_calls_have_connect_timeout
check "all curl calls carry --max-time"                      test_all_curl_calls_have_max_time
check "connect timeout is driven by HEALTH_CHECK_CONNECT_TIMEOUT" test_connect_timeout_uses_env_var
check "max time is driven by HEALTH_CHECK_MAX_TIME"          test_max_time_uses_env_var
check "health-check.sh sets -euo pipefail"                   test_script_sets_errexit_flag
check "script finishes within timeout against a non-responding server" test_times_out_against_non_responding_server

if [[ $failures -gt 0 ]]; then
    echo "$failures check(s) failed"
    exit 1
fi
echo "All health-check timeout checks passed"
