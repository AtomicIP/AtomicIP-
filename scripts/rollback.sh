#!/usr/bin/env bash
# rollback.sh
# Automatic rollback trigger for blue-green deployment.
# Monitors error rate and triggers rollback if threshold exceeded.
#
# Usage: ./rollback.sh --env ENV --url URL [--threshold RATE] [--duration SECS]
#        [--yes] [--dry-run]
# Production/mainnet require --yes or typing the environment at the prompt.
# --dry-run prints the plan without contacting services or changing symlinks.

set -euo pipefail

URL=""
ENVIRONMENT=""
CONFIRMED=false
DRY_RUN=false
ERROR_THRESHOLD=0.05
DURATION=60

# Timeout configuration — override via environment variables.
ROLLBACK_CONNECT_TIMEOUT="${ROLLBACK_CONNECT_TIMEOUT:-5}"
ROLLBACK_MAX_TIME="${ROLLBACK_MAX_TIME:-15}"

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
NC='\033[0m'

log() { echo -e "${BLUE}[$(date +'%H:%M:%S')]${NC} $*"; }
ok()  { echo -e "${GREEN}✓ $*${NC}"; }
warn(){ echo -e "${YELLOW}⚠ $*${NC}"; }
fail(){ echo -e "${RED}✗ $*${NC}"; exit 1; }

parse_args() {
    while [[ $# -gt 0 ]]; do
        case $1 in
            --env|--url|--threshold|--duration)
                [[ $# -ge 2 && -n "$2" && "$2" != --* ]] || fail "Missing value for $1"
                case $1 in
                    --env) ENVIRONMENT="$2" ;;
                    --url) URL="$2" ;;
                    --threshold) ERROR_THRESHOLD="$2" ;;
                    --duration) DURATION="$2" ;;
                esac
                shift 2 ;;
            --yes) CONFIRMED=true; shift ;;
            --dry-run) DRY_RUN=true; shift ;;
            --help) sed -n '2,10p' "$0"; exit 0 ;;
            *) fail "Unknown option: $1" ;;
        esac
    done
    [[ -n "$URL" ]] || fail "Required: --url URL"
    [[ -n "$ENVIRONMENT" ]] || fail "Required: --env ENV"
    case "$ENVIRONMENT" in
        production|mainnet|staging|testnet|standalone|local|development) ;;
        *) fail "Unknown environment: $ENVIRONMENT" ;;
    esac
}

confirm_environment() {
    log "Target environment: $ENVIRONMENT; metrics URL: $URL"
    if [[ "$ENVIRONMENT" == production || "$ENVIRONMENT" == mainnet ]]; then
        if [[ "$CONFIRMED" != true ]]; then
            [[ -t 0 ]] || fail "Refusing $ENVIRONMENT rollback without confirmation; pass --yes or use an interactive terminal"
            local answer
            read -r -p "Type '$ENVIRONMENT' to authorize rollback monitoring for $URL: " answer || fail "Confirmation cancelled"
            [[ "$answer" == "$ENVIRONMENT" ]] || fail "Environment confirmation did not match"
        fi
    fi
}

check_active_slot() {
    local active
    if [[ -L "/tmp/atomicip-active" ]]; then
        active=$(readlink "/tmp/atomicip-active")
        log "Active slot: $(basename "$active")"
    else
        warn "No active deployment symlink found"
        return 1
    fi
}

perform_rollback() {
    log "=== Initiating Rollback ==="
    local previous
    if [[ -L "/tmp/atomicip-previous" ]]; then
        previous=$(readlink "/tmp/atomicip-previous")
        local slot_name
        slot_name=$(basename "$previous")
        log "Rolling back to $slot_name ($previous)..."
        ln -sfn "$previous" "/tmp/atomicip-active"
        ok "Rollback to $slot_name completed"
    else
        fail "No previous deployment found for rollback"
    fi
}

monitor_and_rollback() {
    log "Monitoring error rate at $URL (threshold: ${ERROR_THRESHOLD}, duration: ${DURATION}s)..."
    local interval=10
    local elapsed=0

    while [[ $elapsed -lt $DURATION ]]; do
        local metrics
        if ! metrics=$(curl -sf \
            --connect-timeout "$ROLLBACK_CONNECT_TIMEOUT" \
            --max-time "$ROLLBACK_MAX_TIME" \
            "$URL/metrics" 2>/dev/null); then
            fail "Metrics fetch timed out or failed for $URL/metrics — rollback aborted to prevent acting on stale data"
        fi

        if [[ -n "$metrics" ]]; then
            local requests errors error_rate
            requests=$(echo "$metrics" | grep "^http_requests_total" | awk '{sum+=$NF} END {print sum+0}')
            errors=$(echo "$metrics" | grep "^http_errors_total" | awk '{sum+=$NF} END {print sum+0}')

            if [[ $requests -gt 0 ]]; then
                error_rate=$(echo "scale=6; $errors / $requests" | bc 2>/dev/null || echo "0")
                local pct
                pct=$(echo "scale=2; $error_rate * 100" | bc)
                log "Error rate: ${pct}% ($errors / $requests)"

                # shellcheck disable=SC2317 # bc output is a numeric string; the || fallback keeps the check safe if bc is missing
                if (( $(echo "$error_rate > $ERROR_THRESHOLD" | bc -l 2>/dev/null || echo "0") )); then
                    warn "Error rate ${pct}% exceeds threshold $(echo "$ERROR_THRESHOLD * 100" | bc)%"
                    perform_rollback
                    return 1
                fi
            fi
        fi

        sleep "$interval"
        elapsed=$((elapsed + interval))
    done

    ok "Error rate within threshold for ${DURATION}s — no rollback needed"
    return 0
}

main() {
    parse_args "$@"
    confirm_environment
    log "=== Rollback Monitor ==="
    if [[ "$DRY_RUN" == true ]]; then
        log "[DRY-RUN] Would monitor $URL/metrics for ${DURATION}s (threshold: $ERROR_THRESHOLD) in $ENVIRONMENT"
        log "[DRY-RUN] On threshold breach, would switch /tmp/atomicip-active to the target of /tmp/atomicip-previous"
        return 0
    fi
    # shellcheck disable=SC2317 # check_active_slot returns 1 when no symlink exists; we warn and continue monitoring
    check_active_slot || true
    monitor_and_rollback
}

main "$@"
