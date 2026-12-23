#!/usr/bin/env bash
# Offline CLI regression tests: external commands are mocked, no deployment changes.
set -euo pipefail
SCRIPT="$(cd "$(dirname "$0")" && pwd)/rollback.sh"
WORK_DIR=$(mktemp -d)
trap 'rm -rf "$WORK_DIR"' EXIT
mkdir "$WORK_DIR/bin"
export CALL_LOG="$WORK_DIR/calls"
for tool in curl ln readlink sleep; do
    cat > "$WORK_DIR/bin/$tool" <<'MOCK'
#!/usr/bin/env bash
printf '%s\n' "${0##*/} $*" >> "$CALL_LOG"
exit 28
MOCK
    chmod +x "$WORK_DIR/bin/$tool"
done
export PATH="$WORK_DIR/bin:$PATH"

run() {
    : > "$CALL_LOG"
    STATUS=0
    OUTPUT=$(bash "$SCRIPT" "$@" </dev/null 2>&1) || STATUS=$?
}
expect_failure() {
    [[ $STATUS -ne 0 ]] || { echo "Expected refusal: $OUTPUT"; exit 1; }
    [[ "$OUTPUT" == *"$1"* ]] || { echo "Missing refusal reason: $OUTPUT"; exit 1; }
    [[ ! -s "$CALL_LOG" ]] || { cat "$CALL_LOG"; exit 1; }
}
run --url https://example.invalid
expect_failure 'Required: --env'
run --env
expect_failure 'Missing value'
run --env --yes
expect_failure 'Missing value'
run --env prod --url https://example.invalid --yes
expect_failure 'Unknown environment'
for environment in production mainnet; do
    run --env "$environment" --url https://example.invalid
    expect_failure 'without confirmation'
    run --env "$environment" --url https://example.invalid --dry-run
    expect_failure 'without confirmation'
    run --env "$environment" --url https://example.invalid --yes --duration 0
    [[ $STATUS -eq 0 && "$OUTPUT" == *'no rollback needed'* ]] || exit 1
    # Duration zero must not contact the metrics endpoint or change a symlink.
    ! grep -Eq '^(curl|ln|sleep) ' "$CALL_LOG"
done
for environment in local testnet staging production mainnet; do
    run --env "$environment" --url https://example.invalid --yes --dry-run
    [[ $STATUS -eq 0 && "$OUTPUT" == *'[DRY-RUN] Would monitor'* ]] || exit 1
    [[ "$OUTPUT" == *'would switch /tmp/atomicip-active'* ]] || exit 1
    [[ ! -s "$CALL_LOG" ]] || exit 1
done
run --env testnet --url https://example.invalid --duration 0
[[ $STATUS -eq 0 ]] || exit 1
run --env mainnet --url https://example.invalid --yes --duration 10
[[ $STATUS -ne 0 && "$OUTPUT" == *'Metrics fetch timed out or failed'* ]] || exit 1
grep -q '^curl ' "$CALL_LOG"
! grep -q '^ln ' "$CALL_LOG"
echo 'All rollback environment, confirmation, dry-run and failed-fetch checks passed'
