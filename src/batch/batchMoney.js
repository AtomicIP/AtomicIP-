/**
 * Batch Money Helpers — Issues #1441, #1442, #1443, #1444
 * ────────────────────────────────────────────────────────
 * Shared integer minor-unit arithmetic for the batch modules.
 *
 * All money fields are integers in minor units (e.g. stroops or cents).
 * Floats are rejected at the boundary so that sums, comparisons and
 * "fully paid" checks are exact: 0.1 + 0.2 never reaches the totals.
 */

/**
 * Assert that a value is a safe integer amount in minor units (>= 0).
 *
 * @param {*}      value
 * @param {string} label  - field name used in the error message
 * @returns {number}      the same value
 */
function assertMinorUnits(value, label) {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new RangeError(`${label} must be a non-negative integer in minor units.`);
  }
  return value;
}

/**
 * Exact integer sum of minor-unit amounts.
 * Throws if any addend is not a safe integer or if the running total leaves
 * the safe integer range (where float addition would silently lose precision).
 *
 * @param {number[]} values
 * @param {string}   label
 * @returns {number}
 */
function sumMinorUnits(values, label) {
  let total = 0;
  for (const value of values) {
    assertMinorUnits(value, label);
    total += value;
    if (!Number.isSafeInteger(total)) {
      throw new RangeError(`${label} total exceeds the safe integer range.`);
    }
  }
  return total;
}

/**
 * Exact floor division of a non-negative safe integer by a positive integer.
 * Uses the remainder so the result never depends on float rounding of the quotient.
 *
 * @param {number} numerator
 * @param {number} denominator
 * @returns {number}
 */
function floorDivExact(numerator, denominator) {
  return (numerator - (numerator % denominator)) / denominator;
}

module.exports = {
  assertMinorUnits,
  sumMinorUnits,
  floorDivExact
};
