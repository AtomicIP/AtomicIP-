#!/usr/bin/env bash

################################################################################
# Tests for #1256: NetworkPolicy on deploy/k8s/base
#
# Verifies that the base manifests contain a default-deny ingress policy for
# the namespace, that the api-server is reachable only from the ingress
# controller and the monitoring namespace, and that kustomize renders them.
#
# Run with: ./scripts/test_k8s_networkpolicy.sh
################################################################################

set -euo pipefail

BASE_DIR="$(cd "$(dirname "$0")/.." && pwd)/deploy/k8s/base"
POLICY_FILE="$BASE_DIR/networkpolicy.yaml"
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

# Print the policies as JSON so assertions can be made with python.
policies_json() {
    python3 -c '
import json, sys, yaml
docs = [d for d in yaml.safe_load_all(open(sys.argv[1])) if d]
print(json.dumps(docs))
' "$POLICY_FILE"
}

assert_py() {
    # The python snippet is passed as a positional argument and interpolated
    # into the heredoc-free -c string; quoting is intentional here.
    # shellcheck disable=SC2016
    python3 -c "
import json, sys
docs = json.load(sys.stdin)
by_name = {d['metadata']['name']: d for d in docs}
$1
" <<< "$(policies_json)"
}

test_file_exists() {
    [[ -f "$POLICY_FILE" ]]
}

test_default_deny_selects_all_pods() {
    policies_json | assert_py "
d = by_name['atomicip-default-deny-ingress']
assert d['kind'] == 'NetworkPolicy'
assert d['spec']['podSelector'] == {}
assert d['spec']['policyTypes'] == ['Ingress']
assert 'ingress' not in d['spec'] or d['spec']['ingress'] == []
"
}

test_api_allow_only_from_ingress_and_monitoring() {
    policies_json | assert_py "
d = by_name['atomicip-api-allow-ingress']
assert d['spec']['podSelector']['matchLabels'] == {'app': 'atomicip-api'}
rules = d['spec']['ingress']
sources = sorted(
    p['namespaceSelector']['matchLabels']['kubernetes.io/metadata.name']
    for r in rules for p in r['from']
)
assert sources == ['ingress-nginx', 'monitoring'], sources
ports = {r['from'][0]['namespaceSelector']['matchLabels']['kubernetes.io/metadata.name']: r['ports'][0]['port'] for r in rules}
assert ports == {'ingress-nginx': 'http', 'monitoring': 'metrics'}, ports
"
}

test_no_allow_all_rule() {
    policies_json | assert_py "
for d in docs:
    for r in d['spec'].get('ingress', []) or []:
        assert r.get('from'), 'rule without from would allow all sources: ' + d['metadata']['name']
"
}

# --- #1591: egress -----------------------------------------------------------

test_api_egress_selects_api_pods() {
    policies_json | assert_py "
d = by_name['atomicip-api-allow-egress']
assert d['kind'] == 'NetworkPolicy'
assert d['spec']['podSelector']['matchLabels'] == {'app': 'atomicip-api'}
assert d['spec']['policyTypes'] == ['Egress']
"
}

test_api_egress_rules_are_fully_specified() {
    policies_json | assert_py "
d = by_name['atomicip-api-allow-egress']
rules = d['spec']['egress']
assert rules, 'no egress rules defined'
for r in rules:
    assert r.get('to'), 'egress rule without to would allow all destinations'
    assert r.get('ports'), 'egress rule without ports would allow all ports'
"
}

test_api_egress_allows_dns() {
    policies_json | assert_py "
d = by_name['atomicip-api-allow-egress']
dns = [r for r in d['spec']['egress']
       if any(p.get('namespaceSelector', {}).get('matchLabels', {}).get('kubernetes.io/metadata.name') == 'kube-system'
              and p.get('podSelector', {}).get('matchLabels', {}).get('k8s-app') == 'kube-dns'
              for p in r['to'])]
assert len(dns) == 1, 'expected exactly one DNS rule'
ports = {(p['protocol'], p['port']) for p in dns[0]['ports']}
assert ports == {('UDP', 53), ('TCP', 53)}, ports
"
}

test_api_egress_allows_redis() {
    policies_json | assert_py "
d = by_name['atomicip-api-allow-egress']
redis = [r for r in d['spec']['egress']
         if any(p.get('podSelector', {}).get('matchLabels', {}).get('app') == 'redis' for p in r['to'])]
assert len(redis) == 1, 'expected exactly one Redis rule'
assert redis[0]['ports'] == [{'protocol': 'TCP', 'port': 6379}], redis[0]['ports']
"
}

test_api_egress_allows_only_https_rpc() {
    policies_json | assert_py "
d = by_name['atomicip-api-allow-egress']
rpc = [r for r in d['spec']['egress']
       if any(p.get('ipBlock', {}).get('cidr') == '0.0.0.0/0' for p in r['to'])]
assert len(rpc) == 1, 'expected exactly one internet rule for the RPC endpoint'
assert rpc[0]['ports'] == [{'protocol': 'TCP', 'port': 443}], rpc[0]['ports']
"
}

test_api_egress_blocks_metadata_and_private_ranges() {
    policies_json | assert_py "
d = by_name['atomicip-api-allow-egress']
blocks = [p['ipBlock'] for r in d['spec']['egress'] for p in r['to'] if 'ipBlock' in p]
v4 = [b for b in blocks if b['cidr'] == '0.0.0.0/0']
assert len(v4) == 1, 'expected one IPv4 internet block'
excepted = set(v4[0].get('except', []))
for cidr in ['169.254.0.0/16', '10.0.0.0/8', '172.16.0.0/12', '192.168.0.0/16', '127.0.0.0/8']:
    assert cidr in excepted, cidr + ' must be excluded (metadata/cluster/loopback)'
"
}

test_no_allow_all_egress() {
    policies_json | assert_py "
for d in docs:
    for r in d['spec'].get('egress', []) or []:
        assert r.get('to'), 'egress rule without to would allow all destinations: ' + d['metadata']['name']
"
}

test_kustomization_includes_policy() {
    grep -q "^  - networkpolicy.yaml$" "$BASE_DIR/kustomization.yaml"
}

test_kustomize_renders_policies() {
    if ! command -v kubectl &> /dev/null; then
        echo "      (kubectl not installed; skipping render check)"
        return 0
    fi
    # jobs/ loads scripts from outside its directory, so relax the restrictor.
    kubectl kustomize --load-restrictor=LoadRestrictionsNone "$BASE_DIR" 2>/dev/null | grep -q "kind: NetworkPolicy"
}

check "policy file exists" test_file_exists
check "default-deny ingress selects all pods" test_default_deny_selects_all_pods
check "api allows only ingress-nginx and monitoring" test_api_allow_only_from_ingress_and_monitoring
check "no rule allows all sources" test_no_allow_all_rule
check "egress policy selects the api pods" test_api_egress_selects_api_pods
check "every egress rule is fully specified" test_api_egress_rules_are_fully_specified
check "egress allows DNS to kube-dns" test_api_egress_allows_dns
check "egress allows Redis on 6379" test_api_egress_allows_redis
check "egress allows only HTTPS for the RPC endpoint" test_api_egress_allows_only_https_rpc
check "egress blocks metadata, cluster and loopback ranges" test_api_egress_blocks_metadata_and_private_ranges
check "no rule allows all egress destinations" test_no_allow_all_egress
check "kustomization includes networkpolicy.yaml" test_kustomization_includes_policy
check "kustomize renders NetworkPolicy" test_kustomize_renders_policies

if [[ $failures -gt 0 ]]; then
    echo "$failures check(s) failed"
    exit 1
fi
echo "All NetworkPolicy checks passed"
