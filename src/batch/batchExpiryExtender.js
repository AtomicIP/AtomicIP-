/**
 * Swap Batch Expiry Extension
 * ────────────────────────────
 * Extends the expiry timestamp for multiple swaps in one batch operation.
 *
 * Rules:
 *  - Only PENDING or ACTIVE swaps can be extended
 *  - Extension must be a positive duration
 *  - New expiry must not exceed MAX_EXTENSION_MS from now
 *  - Total extension accumulated across all calls for one swap is capped at
 *    MAX_TOTAL_EXTENSION_MS (#1448). Each swap carries `totalExtensionMs`
 *    (default 0); callers persist the `totalExtensionMs` returned in each
 *    result and pass it back on the next call.
 *  - Extensions that would exceed the cap are clamped to the remaining
 *    allowance; once none remains the swap is recorded as an error
 *  - A swap whose expiresAt is at or before now is recorded as an error and is
 *    not revived (#1449)
 *  - Only the swap's seller may extend it; a missing or different requester is
 *    recorded as an error (fail closed, #1450)
 *  - Already EXPIRED swaps are recorded as errors (non-throwing)
 *  - Swaps whose expiresAt is at or before now are recorded as errors and never revived
 */

const EXTENDABLE_STATES = new Set(['PENDING', 'ACTIVE']);
const MAX_EXTENSION_MS = 30 * 24 * 60 * 60 * 1000; // 30 days (per call)
const MAX_TOTAL_EXTENSION_MS = 30 * 24 * 60 * 60 * 1000; // 30 days (cumulative per swap)
const MIN_EXTENSION_MS = 60 * 1000; // 1 minute
const MAX_BATCH_SIZE = 100;

// ── Validators ────────────────────────────────────────────────────────────────

function validateSwap(swap, index) {
  if (!swap || typeof swap !== 'object') {
    throw new TypeError(`Swap at index ${index} must be an object.`);
  }
  if (!swap.swapId) {
    throw new TypeError(`Swap at index ${index}: swapId is required.`);
  }
  if (!swap.expiresAt || isNaN(Date.parse(swap.expiresAt))) {
    throw new TypeError(
      `Swap ${swap.swapId}: expiresAt must be a valid ISO date string.`
    );
  }
  if (!swap.state) {
    throw new TypeError(`Swap ${swap.swapId}: state is required.`);
  }
  const prior = swap.totalExtensionMs;
  if (
    prior !== undefined &&
    (typeof prior !== 'number' || !Number.isFinite(prior) || prior < 0)
  ) {
    throw new TypeError(
      `Swap ${swap.swapId}: totalExtensionMs must be a non-negative number when provided.`
    );
  }
}

function validateExtension(extension, swap) {
  if (typeof extension !== 'number' || extension <= 0) {
    throw new RangeError(
      `Swap ${swap.swapId}: extensionMs must be a positive number.`
    );
  }
  if (extension < MIN_EXTENSION_MS) {
    throw new RangeError(
      `Swap ${swap.swapId}: extensionMs must be at least ${MIN_EXTENSION_MS}ms (1 minute).`
    );
  }
  if (extension > MAX_EXTENSION_MS) {
    throw new RangeError(
      `Swap ${swap.swapId}: extensionMs must not exceed ${MAX_EXTENSION_MS}ms (30 days).`
    );
  }
}

function authorizeRequester(swap, requester) {
  // Fail closed: a missing requester or a requester that is not the seller is rejected.
  if (requester === undefined || requester === null || swap.seller !== requester) {
    throw new Error(
      `Swap ${swap.swapId}: requester is not the seller and cannot extend this swap.`
    );
  }
}

// ── Core logic ────────────────────────────────────────────────────────────────

function extendOne(swap, extensionMs, now) {
  if (!EXTENDABLE_STATES.has(swap.state)) {
    throw new Error(
      `Swap ${swap.swapId}: only PENDING or ACTIVE swaps can be extended (got '${swap.state}').`
    );
  }

  const currentExpiry = new Date(swap.expiresAt).getTime();
  // An expired swap must not be revived by extension, so the base is never moved forward to `now`.
  if (currentExpiry <= now) {
    throw new Error(
      `Swap ${swap.swapId}: already expired at ${swap.expiresAt}; expired swaps cannot be extended.`
    );
  }

  const priorTotal = swap.totalExtensionMs ?? 0;
  const remaining = MAX_TOTAL_EXTENSION_MS - priorTotal;
  if (remaining < MIN_EXTENSION_MS) {
    throw new Error(
      `Swap ${swap.swapId}: cumulative extension cap of ${MAX_TOTAL_EXTENSION_MS}ms reached.`
    );
  }

  const applied = Math.min(extensionMs, remaining);
  const newExpiryMs = currentExpiry + applied;
  const newExpiresAt = new Date(newExpiryMs).toISOString();

  return {
    swapId: swap.swapId,
    state: swap.state,
    previousExpiry: swap.expiresAt,
    newExpiry: newExpiresAt,
    extensionMs: applied,
    requestedExtensionMs: extensionMs,
    capped: applied < extensionMs,
    totalExtensionMs: priorTotal + applied,
    extendedAt: new Date(now).toISOString()
  };
}

// ── Batch entry point ─────────────────────────────────────────────────────────

/**
 * Extend expiry for a batch of swaps.
 *
 * @param {Array<SwapEntry>} swaps
 * @param {Array<number>|number} extensions  - per-swap extensionMs OR single value applied to all
 * @param {{ now?: number, requester?: string }} [options]  - requester is the caller's identity; must match each swap's seller
 * @returns {BatchExpiryResult}
 *
 * @typedef {{ swapId: string, seller: string, expiresAt: string, state: string, totalExtensionMs?: number }} SwapEntry
 *
 * @typedef {Object} BatchExpiryResult
 * @property {number} batchSize
 * @property {number} extendedCount
 * @property {number} failedCount
 * @property {number} totalExtensionMs  - sum of extensions applied in this batch
 * @property {Array}  results           - each has extensionMs (applied), capped, and the
 *                                        swap's new cumulative totalExtensionMs
 * @property {Array}  errors
 */
function extendBatchExpiry(swaps, extensions, options = {}) {
  if (!Array.isArray(swaps) || swaps.length === 0) {
    throw new TypeError('swaps must be a non-empty array.');
  }
  if (swaps.length > MAX_BATCH_SIZE) {
    throw new RangeError(
      `Batch size ${swaps.length} exceeds maximum of ${MAX_BATCH_SIZE}.`
    );
  }

  const now = options.now ?? Date.now();
  const requester = options.requester;

  const extensionArr =
    typeof extensions === 'number'
      ? Array(swaps.length).fill(extensions)
      : extensions;

  if (!Array.isArray(extensionArr) || extensionArr.length !== swaps.length) {
    throw new TypeError(
      'extensions must be a number or an array matching swaps length.'
    );
  }

  const results = [];
  const errors = [];

  for (let i = 0; i < swaps.length; i++) {
    try {
      validateSwap(swaps[i], i);
      validateExtension(extensionArr[i], swaps[i]);
      authorizeRequester(swaps[i], requester);
      results.push(extendOne(swaps[i], extensionArr[i], now));
    } catch (err) {
      errors.push({
        index: i,
        swapId: swaps[i]?.swapId ?? null,
        error: err.message
      });
    }
  }

  const totalExtensionMs = results.reduce((s, r) => s + r.extensionMs, 0);

  return {
    batchSize: swaps.length,
    extendedCount: results.length,
    failedCount: errors.length,
    totalExtensionMs,
    results,
    errors
  };
}

module.exports = {
  extendBatchExpiry,
  EXTENDABLE_STATES,
  MAX_EXTENSION_MS,
  MAX_TOTAL_EXTENSION_MS,
  MIN_EXTENSION_MS,
  MAX_BATCH_SIZE
};
