/**
 * Bulk swap operations — Issue: batch efficiency improvements
 *
 * Allows a caller to submit a collection of related swap actions in a single
 * orchestration step rather than forcing one API round-trip per swap.
 * Supported actions are 'swap' and 'cancel'.
 * Duplicate swapIds are reported as failed entries and none of those entries
 * are passed to the executor.
 */

const ALLOWED_ACTIONS = new Set(['swap', 'cancel']);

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
  if (!ALLOWED_ACTIONS.has(operation.action)) {
    throw new TypeError(`Swap operation at index ${index} has an unsupported action.`);
  }
}

function bulkProcessSwaps(swaps, executor, options = {}) {
  if (!Array.isArray(swaps)) {
    throw new TypeError("swaps must be an array.");
  }
  if (typeof executor !== "function") {
    throw new TypeError("executor must be a function.");
  }

  const maxConcurrency = (options.maxConcurrency ?? swaps.length) || 1;
  const results = [];
  const errors = [];
  const validationErrors = new Map();
  const seenSwapIds = new Set();
  const duplicateSwapIds = new Set();

  for (let index = 0; index < swaps.length; index += 1) {
    try {
      validateSwapOperation(swaps[index], index);
    } catch (error) {
      validationErrors.set(index, error);
      continue;
    }

    const swapId = swaps[index].swapId;
    if (seenSwapIds.has(swapId)) {
      duplicateSwapIds.add(swapId);
    } else {
      seenSwapIds.add(swapId);
    }
  }

  for (let index = 0; index < swaps.length; index += 1) {
    const swap = swaps[index];
    const validationError = validationErrors.get(index);
    if (validationError) {
      errors.push({
        index,
        swapId: swap?.swapId ?? null,
        status: "failed",
        error: validationError.message,
        errorCode: "ERR_INVALID_SWAP_OPERATION",
      });
      continue;
    }

    if (duplicateSwapIds.has(swap.swapId)) {
      errors.push({
        index,
        swapId: swap.swapId,
        status: 'failed',
        error: 'Duplicate swapId in batch.',
        errorCode: 'ERR_DUPLICATE_SWAP_ID'
      });
      continue;
    }

    try {
      const result = executor(swap, index);
      results.push({ index, swapId: swap.swapId, status: "success", result });
    } catch (error) {
      errors.push({
        index,
        swapId: swap?.swapId ?? null,
        status: "failed",
        error: error.message,
        errorCode: "ERR_SWAP_EXECUTION",
      });
    }
  }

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
