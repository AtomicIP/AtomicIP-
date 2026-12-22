#!/usr/bin/env bash
set -euo pipefail

COVERAGE_CONFIG="scripts/coverage-config.json"
COVERAGE_FLOOR=$(jq -r '.coverage_floor' "$COVERAGE_CONFIG")
LCOV_REPORT=$(jq -r '.artifacts.lcov_report' "$COVERAGE_CONFIG")
SUMMARY_FILE=$(jq -r '.artifacts.summary' "$COVERAGE_CONFIG")

echo "=== Coverage Threshold Gate ==="
echo "Minimum required coverage: ${COVERAGE_FLOOR}%"
echo ""

if [ ! -f "$LCOV_REPORT" ]; then
  echo "Error: LCOV report not found at $LCOV_REPORT"
  echo "Make sure to run coverage collection first: cargo llvm-cov"
  exit 1
fi

total_coverage=$(grep "^  <div class=\"percentage\">" "$LCOV_REPORT" 2>/dev/null | head -1 | sed 's/.*>\([0-9.]*\).*/\1/' || echo "0")

if [ -z "$total_coverage" ] || [ "$total_coverage" = "0" ]; then
  echo "Warning: Could not extract coverage percentage from LCOV report"
  echo "Attempting alternative extraction method..."
  # shellcheck disable=SC2016 # single quotes intentional: the pattern is a regex, not a shell expansion
  total_coverage=$(grep -oP '(?<=<span class="coverage">)[0-9.]+' "$LCOV_REPORT" | head -1 || echo "0")
fi

# Validate that both values are numeric before invoking bc to avoid a
# syntax error being treated as a failed comparison.
if ! [[ "$total_coverage" =~ ^[0-9]+(\.[0-9]+)?$ ]]; then
  echo "Error: Could not parse a numeric coverage value (got: '${total_coverage}')"
  exit 1
fi

if ! [[ "$COVERAGE_FLOOR" =~ ^[0-9]+(\.[0-9]+)?$ ]]; then
  echo "Error: Invalid coverage floor in ${COVERAGE_CONFIG} (got: '${COVERAGE_FLOOR}')"
  exit 1
fi

# shellcheck disable=SC2312 # bc output is a single 0/1 value; masking is intentional
if [ "$(echo "$total_coverage >= $COVERAGE_FLOOR" | bc -l)" -eq 1 ]; then
  echo "✓ Coverage requirement met: ${total_coverage}% >= ${COVERAGE_FLOOR}%"
  exit 0
else
  echo "✗ Coverage below threshold: ${total_coverage}% < ${COVERAGE_FLOOR}%"
  exit 1
fi
