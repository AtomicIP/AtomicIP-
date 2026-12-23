#!/usr/bin/env bash
# health-check.sh
# Validate API server health with detailed component checks.
# Used by blue-green deployment for pre/post-deployment validation.
#
# Usage: ./health-check.sh [URL] [--detailed]

set -euo pipefail

URL="${1:-http://localhost:8080}"
DETAILED=false
if [[ "${2:-}" == "--detailed" ]]; then
    DETAILED=true
fi

# Timeout configuration — override via environment variables.
HEALTH_CHECK_CONNECT_TIMEOUT="${HEALTH_CHECK_CONNECT_TIMEOUT:-5}"
HEALTH_CHECK_MAX_TIME="${HEALTH_CHECK_MAX_TIME:-15}"

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m'

# shellcheck disable=SC2059  # Color variables are intentionally interpolated into the format string.
ok()   { printf "${GREEN}✓ %s${NC}\n" "$*"; }
# shellcheck disable=SC2059  # Color variables are intentionally interpolated into the format string.
warn() { printf "${YELLOW}⚠ %s${NC}\n" "$*"; }
# shellcheck disable=SC2059  # Color variables are intentionally interpolated into the format string.
fail() { printf "${RED}✗ %s${NC}\n" "$*"; exit 1; }

echo "Health Check: $URL"
echo ""

# Basic health check
HEALTH_URL="$URL/health"
RESPONSE=$(curl -sf \
    --connect-timeout "$HEALTH_CHECK_CONNECT_TIMEOUT" \
    --max-time "$HEALTH_CHECK_MAX_TIME" \
    "$HEALTH_URL" 2>/dev/null || echo "")

if [[ -z "$RESPONSE" ]]; then
    fail "Cannot reach health endpoint at $HEALTH_URL"
fi

STATUS=$(printf '%s' "$RESPONSE" | jq -r '.status // "unknown"' 2>/dev/null)
UPTIME=$(printf '%s' "$RESPONSE" | jq -r '.uptime_seconds // "unknown"' 2>/dev/null)

if [[ "$STATUS" == "healthy" ]]; then
    ok "Overall status: healthy (uptime: ${UPTIME}s)"
elif [[ "$STATUS" == "degraded" ]]; then
    warn "Overall status: degraded"
else
    fail "Overall status: $STATUS"
fi

# Component checks
if [[ "$DETAILED" == true ]]; then
    echo ""
    echo "Component Health:"
    for component in contract_connectivity database cache memory disk; do
        COMP_STATUS=$(printf '%s' "$RESPONSE" | jq -r --arg c "$component" '.components[$c].status // "unknown"' 2>/dev/null)
        COMP_LATENCY=$(printf '%s' "$RESPONSE" | jq -r --arg c "$component" '.components[$c].latency_ms // "0"' 2>/dev/null)
        if [[ "$COMP_STATUS" == "healthy" ]]; then
            ok "${component}: ${COMP_STATUS} (${COMP_LATENCY}ms)"
        else
            warn "${component}: ${COMP_STATUS}"
        fi
    done
fi

# Metrics endpoint check
echo ""
if curl -sf \
    --connect-timeout "$HEALTH_CHECK_CONNECT_TIMEOUT" \
    --max-time "$HEALTH_CHECK_MAX_TIME" \
    "$URL/metrics" > /dev/null 2>&1; then
    ok "Metrics endpoint accessible"
else
    warn "Metrics endpoint not available"
fi

# API endpoint check
API_STATUS=$(curl -s -o /dev/null -w "%{http_code}" \
    --connect-timeout "$HEALTH_CHECK_CONNECT_TIMEOUT" \
    --max-time "$HEALTH_CHECK_MAX_TIME" \
    "$URL/v1/ip/1" 2>/dev/null || true)
API_STATUS="${API_STATUS:-000}"
if [[ "$API_STATUS" != "000" ]]; then
    ok "API endpoint responds (HTTP $API_STATUS)"
else
    warn "API endpoint not reachable"
fi

echo ""
ok "Health check complete"
