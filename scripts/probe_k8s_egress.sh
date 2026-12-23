#!/usr/bin/env bash

################################################################################
# Connectivity probe for the api-server egress policy (#1591).
#
# Runs inside a throwaway pod that carries the `app: atomicip-api` label, so the
# atomicip-api-allow-egress NetworkPolicy applies to it exactly as it does to
# the real API pods. Checks that:
#   - DNS resolution works
#   - Redis is reachable
#   - the Soroban RPC endpoint is reachable over HTTPS
#   - everything else is blocked: the cloud metadata endpoint, the Kubernetes
#     API server, and arbitrary internet hosts on non-allowed ports
#
# Requirements: kubectl pointed at a cluster whose CNI enforces
# NetworkPolicy, and permission to create pods in the target namespace.
#
# Usage:
#   ./scripts/probe_k8s_egress.sh [-n namespace] [-i probe-image]
#
# Optional environment variables:
#   REDIS_HOST / REDIS_PORT  Redis endpoint to probe (default: redis / 6379)
#   RPC_URL                  RPC endpoint to probe
#                            (default: https://soroban-testnet.stellar.org)
#
# Run from: a workstation with kubectl access, not from inside the cluster.
################################################################################

set -euo pipefail

NAMESPACE="${NAMESPACE:-atomicip-staging}"
PROBE_IMAGE="${PROBE_IMAGE:-nicolaka/netshoot:latest}"
REDIS_HOST="${REDIS_HOST:-redis}"
REDIS_PORT="${REDIS_PORT:-6379}"
RPC_URL="${RPC_URL:-https://soroban-testnet.stellar.org}"
POD_NAME="egress-probe-${RANDOM}"
failures=0

while getopts "n:i:" opt; do
    case "$opt" in
        n) NAMESPACE="$OPTARG" ;;
        i) PROBE_IMAGE="$OPTARG" ;;
        *) echo "usage: $0 [-n namespace] [-i probe-image]" >&2; exit 2 ;;
    esac
done

if ! command -v kubectl &> /dev/null; then
    echo "kubectl is required" >&2
    exit 2
fi

cleanup() {
    kubectl -n "$NAMESPACE" delete pod "$POD_NAME" --ignore-not-found --wait=false &> /dev/null || true
}
trap cleanup EXIT

echo "Starting probe pod ${POD_NAME} in ${NAMESPACE} (image: ${PROBE_IMAGE})"
kubectl -n "$NAMESPACE" run "$POD_NAME" \
    --image="$PROBE_IMAGE" \
    --labels="app=atomicip-api" \
    --restart=Never \
    --command -- sleep 600 > /dev/null

kubectl -n "$NAMESPACE" wait --for=condition=Ready "pod/${POD_NAME}" --timeout=120s > /dev/null

probe() {
    # probe <description> <must: allow|block> <shell command...>
    local description="$1"
    local expectation="$2"
    shift 2
    if kubectl -n "$NAMESPACE" exec "$POD_NAME" -- "$@" &> /dev/null; then
        outcome="allow"
    else
        outcome="block"
    fi
    if [[ "$outcome" == "$expectation" ]]; then
        echo "PASS  ${description} (${outcome}ed as expected)"
    else
        echo "FAIL  ${description} (expected ${expectation}, got ${outcome})"
        failures=$((failures + 1))
    fi
}

rpc_host="$(echo "$RPC_URL" | sed -E 's#^https?://##; s#/.*$##')"

probe "DNS resolves ${rpc_host}" allow   getent hosts "$rpc_host"
probe "Redis ${REDIS_HOST}:${REDIS_PORT}" allow nc -z -w 3 "$REDIS_HOST" "$REDIS_PORT"
probe "RPC endpoint ${RPC_URL}" allow   curl -s -o /dev/null --max-time 10 "$RPC_URL"
probe "metadata endpoint 169.254.169.254 is blocked" block curl -s -o /dev/null --max-time 5 http://169.254.169.254/latest/meta-data/
probe "Kubernetes API is blocked" block  sh -c 'nc -z -w 3 "$KUBERNETES_SERVICE_HOST" "$KUBERNETES_SERVICE_PORT"'
probe "arbitrary internet host on port 80 is blocked" block nc -z -w 3 1.1.1.1 80

if [[ $failures -gt 0 ]]; then
    echo "$failures probe(s) failed"
    exit 1
fi
echo "All egress probes behaved as expected"
