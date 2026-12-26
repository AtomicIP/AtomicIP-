#!/bin/bash
# smoke-test.sh
# Quick smoke tests for critical functionality

set -euo pipefail

API_URL="${API_URL:-https://api.atomicip.io}"
# shellcheck disable=SC2034  # NETWORK is kept for callers/parity with other scripts; not used in smoke tests
NETWORK="${NETWORK:-testnet}"
CONNECT_TIMEOUT="${SMOKE_CONNECT_TIMEOUT:-5}"
MAX_TIME="${SMOKE_MAX_TIME:-15}"

run_curl() {
    local label="$1"
    local endpoint="$2"
    shift 2
    local url="${API_URL}${endpoint}"
    local rc=0
    local raw_output=""
    local http_code=""

    raw_output=$(curl -sS --connect-timeout "$CONNECT_TIMEOUT" --max-time "$MAX_TIME" -w "\n%{http_code}" "$@" "$url") || rc=$?
    if [ "$rc" -eq 28 ]; then
        echo "✗ $label timed out after ${MAX_TIME}s ($endpoint)"
        return 1
    elif [ "$rc" -ne 0 ]; then
        echo "✗ $label failed (exit $rc on $endpoint)"
        return 1
    fi

    http_code=$(printf '%s' "$raw_output" | tail -n 1)
    RESPONSE=$(printf '%s' "$raw_output" | sed '$d')

    if [ "$http_code" -eq 404 ]; then
        echo "✗ $label returned HTTP 404 Not Found ($endpoint)"
        return 1
    elif [ "$http_code" -lt 200 ] || [ "$http_code" -ge 300 ]; then
        echo "✗ $label failed with HTTP $http_code ($endpoint)"
        return 1
    fi
}

echo "=== Running Smoke Tests ==="
echo ""

# Test 1: IP Registration
echo "Test 1: IP Registration..."
if run_curl "IP registration" "/v1/ip/commit" \
    -X POST \
    -H "Content-Type: application/json" \
    -d '{
        "owner": "test_owner",
        "commitment_hash": "0000000000000000000000000000000000000000000000000000000000000001"
    }' && [ -n "${RESPONSE:-}" ]; then
    echo "✓ IP registration works"
else
    exit 1
fi

# Test 2: IP Retrieval
echo ""
echo "Test 2: IP Retrieval..."
if run_curl "IP retrieval" "/v1/ip/1"; then
    echo "✓ IP retrieval works"
else
    exit 1
fi

# Test 3: Swap Initiation
echo ""
echo "Test 3: Swap Initiation..."
if run_curl "Swap initiation" "/v1/swap/initiate" \
    -X POST \
    -H "Content-Type: application/json" \
    -d '{
        "ip_id": 1,
        "price": 1000,
        "buyer": "test_buyer"
    }' && [ -n "${RESPONSE:-}" ]; then
    echo "✓ Swap initiation works"
else
    exit 1
fi

# Test 4: Stats Endpoint
echo ""
echo "Test 4: Stats Endpoint..."
if run_curl "Stats endpoint" "/v1/analytics/commitments"; then
    echo "✓ Stats endpoint works"
else
    exit 1
fi

echo ""
echo "=== All Smoke Tests Passed ==="
exit 0
