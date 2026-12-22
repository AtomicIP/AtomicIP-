/**
 * Bulk swap operations — Issue: batch efficiency improvements
 *
 * Allows a caller to submit a collection of related swap actions in a single
 * orchestration step rather than forcing one API round-trip per swap.
 */

function validateSwapOperation(operation, index) {
  if (!operation || typeof operation !== "object") {
    throw new TypeError(`Swap operation at index ${index} must be an object.`);
  }
  if (!operation.swapId && operation.swapId !== 0) {
    throw new TypeError(`Swap operation at index ${index} is missing swapId.`);
  }
  if (!operation.action) {
    throw new TypeError(`Swap operation at index ${index} is missing action.`);
  }
}

/**
 * Process a batch of swap operations with bounded concurrency.
 *
 * @param {Array<object>} swaps - Swap operations to process.
 * @param {Function} executor - Called as `executor(swap, index)`; may return a
 *   value or a promise. At most `maxConcurrency` calls are in flight at once.
 * @param {object} [options]
 * @param {number} [options.maxConcurrency] - Maximum number of executor calls
 *   in flight simultaneously. Defaults to `swaps.length` (i.e. unbounded for
 *   the given batch), falling back to `1` when the batch is empty.
 * @returns {Promise<object>} Batch summary including the effective
 *   `maxConcurrency`.
 */
async function bulkProcessSwaps(swaps, executor, options = {}) {
  if (!Array.isArray(swaps)) {
    throw new TypeError("swaps must be an array.");
  }
  if (typeof executor !== "function") {
    throw new TypeError("executor must be a function.");
  }

  const maxConcurrency = (options.maxConcurrency ?? swaps.length) || 1;
  const results = [];
  const errors = [];

  let nextIndex = 0;

  async function worker() {
    while (nextIndex < swaps.length) {
      const index = nextIndex;
      nextIndex += 1;
      const swap = swaps[index];
      try {
        validateSwapOperation(swap, index);
        const result = await executor(swap, index);
        results.push({ index, swapId: swap.swapId, status: "success", result });
      } catch (error) {
        errors.push({ index, swapId: swap?.swapId ?? null, status: "failed", error: error.message });
      }
    }
  }

  const workerCount = Math.min(maxConcurrency, swaps.length);
  await Promise.all(Array.from({ length: workerCount }, () => worker()));

  results.sort((a, b) => a.index - b.index);
  errors.sort((a, b) => a.index - b.index);

  return {
    batchSize: swaps.length,
    successCount: results.length,
    failedCount: errors.length,
    maxConcurrency,
    results,
    errors,
  };
}

module.exports = {
  bulkProcessSwaps,
  validateSwapOperation,
};
