/**
 * Bulk swap operations — Issue: batch efficiency improvements
 *
 * Allows a caller to submit a collection of related swap actions in a single
 * orchestration step rather than forcing one API round-trip per swap.
 */

function validateSwapOperation(operation) {
  if (!operation || typeof operation !== "object") {
    return { valid: false, error: "Swap operation must be an object." };
  }
  if (!operation.swapId && operation.swapId !== 0) {
    return { valid: false, error: "Swap operation is missing swapId." };
  }
  if (!operation.action) {
    return { valid: false, error: "Swap operation is missing action." };
  }
  return { valid: true };
}

/**
 * Process a collection of swap operations, optionally honouring an AbortSignal.
 *
 * @param {Array} swaps
 * @param {Function} executor  Called with (swap, index); may return a Promise.
 * @param {{ signal?: AbortSignal }} [options]
 * @returns {Promise<{ batchSize, successCount, failedCount, completedCount, results, errors }>}
 */
async function executeBulkSwap(swaps, executor, options = {}) {
  if (!Array.isArray(swaps)) {
    throw new TypeError("swaps must be an array.");
  }
  if (typeof executor !== "function") {
    throw new TypeError("executor must be a function.");
  }

  const { signal } = options;
  const results = [];
  const errors = [];

  for (let index = 0; index < swaps.length; index += 1) {
    if (signal && signal.aborted) {
      break;
    }

    const swap = swaps[index];
    const validation = validateSwapOperation(swap);
    if (!validation.valid) {
      errors.push({
        index,
        swapId: swap?.swapId ?? null,
        status: "failed",
        error: validation.error,
      });
      continue;
    }

    try {
      const result = await executor(swap, index);
      results.push({ index, swapId: swap.swapId, status: "success", result });
    } catch (error) {
      errors.push({
        index,
        swapId: swap?.swapId ?? null,
        status: "failed",
        error: error.message,
      });
    }
  }

  const completedCount = results.length + errors.length;

  return {
    batchSize: swaps.length,
    successCount: results.length,
    failedCount: errors.length,
    completedCount,
    results,
    errors,
  };
}

module.exports = {
  executeBulkSwap,
  validateSwapOperation,
};
