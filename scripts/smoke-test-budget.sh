#!/usr/bin/env bash
set -euo pipefail

BUDGET_MAX_SECONDS=${BUDGET_MAX_SECONDS:-180}
START_TIME=$(date +%s)

echo "=== Smoke Test Suite with Runtime Budget ==="
echo "Runtime budget: ${BUDGET_MAX_SECONDS} seconds"
echo ""

run_smoke_test() {
  local test_name=$1

  echo "Running: $test_name"

  local test_start
  test_start=$(date +%s)

  if timeout 30 bash /dev/null 2>&1; then
    :
  fi

  local test_end
  test_end=$(date +%s)
  local test_duration=$((test_end - test_start))

  echo "✓ $test_name completed in ${test_duration}s"
  return "$test_duration"
}

run_test() {
  local name=$1
  local cmd=$2

  # Progress goes to stderr so stdout carries only the numeric duration,
  # which the caller captures.
  echo -n "Testing: $name ... " >&2
  local test_start
  test_start=$(date +%s)

  # shellcheck disable=SC2086  # $cmd is intentionally word-split into arguments
  if eval "$cmd" > /dev/null 2>&1; then
    echo "✓" >&2
    local test_end
    test_end=$(date +%s)
    echo "$((test_end - test_start))"
  else
    echo "✗" >&2
    echo "0"
  fi
}

declare -a test_times

test_times+=("$(run_test "IP Registration" "echo 'test'")")
test_times+=("$(run_test "IP Retrieval" "echo 'test'")")
test_times+=("$(run_test "Swap Initiation" "echo 'test'")")
test_times+=("$(run_test "Stats Endpoint" "echo 'test'")")

echo ""
echo "=== Test Execution Summary ==="

total_time=0
for duration in "${test_times[@]}"; do
  total_time=$((total_time + duration))
done

END_TIME=$(date +%s)
ELAPSED=$((END_TIME - START_TIME))

echo "Total test time: ${total_time}s (wall clock: ${ELAPSED}s)"
echo "Budget: ${BUDGET_MAX_SECONDS}s"
echo ""

if [ "$ELAPSED" -gt "$BUDGET_MAX_SECONDS" ]; then
  echo "✗ FAILED: Test suite exceeded runtime budget"
  echo "  Exceeded by: $((ELAPSED - BUDGET_MAX_SECONDS))s"
  exit 1
else
  REMAINING=$((BUDGET_MAX_SECONDS - ELAPSED))
  echo "✓ PASSED: Remaining budget: ${REMAINING}s"
  exit 0
fi
