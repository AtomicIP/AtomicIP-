/**
 * Swap Batch Dispute Resolution
 * ─────────────────────────────
 * Resolves disputes for multiple swaps in a single batch operation.
 *
 * Dispute lifecycle:
 *   OPEN → (RESOLVED | REJECTED | ESCALATED)
 *
 * Resolution types:
 *   - REFUND:   Return funds to initiator
 *   - RELEASE:  Release funds to counterparty
 *   - SPLIT:    Split funds by a configured ratio
 *   - ESCALATE: Hand off to human arbitration
 */

const DISPUTE_STATES = Object.freeze({
  OPEN:      "OPEN",
  RESOLVED:  "RESOLVED",
  REJECTED:  "REJECTED",
  ESCALATED: "ESCALATED",
});

const RESOLUTION_TYPES = Object.freeze({
  REFUND:       "REFUND",
  RELEASE:      "RELEASE",
  SPLIT:        "SPLIT",
  MULTI_PARTY:  "MULTI_PARTY",
  ESCALATE:     "ESCALATE",
});

const MAX_BATCH_SIZE       = 50;

// Split shares are carried internally as integer basis points (1 bp = 0.01%).
// Integers avoid float artefacts such as 0.1 + 0.2 !== 0.3 when validating
// bounds. `splitBps` is the canonical field; `splitRatio` is accepted as a
// legacy alias but must still map onto a whole number of basis points.
const BPS_DENOMINATOR      = 10000;
const DEFAULT_SPLIT_BPS    = 5000; // 50/50 if not specified
const VALID_SPLIT_BPS      = [100, 9900]; // 1% .. 99%, inclusive
const RATIO_TOLERANCE_BPS  = 1e-6;

/**
 * Resolve a SPLIT resolution to integer basis points.
 * Throws RangeError / TypeError when the requested split is not representable.
 */
function resolveSplitBps(resolution, dispute) {
  const { splitBps, splitRatio } = resolution;
  const range = `${VALID_SPLIT_BPS[0]} and ${VALID_SPLIT_BPS[1]} basis points`;

  if (splitBps !== undefined) {
    if (!Number.isInteger(splitBps) || splitBps < VALID_SPLIT_BPS[0] || splitBps > VALID_SPLIT_BPS[1])
      throw new RangeError(
        `Dispute ${dispute.swapId}: splitBps must be an integer between ${range}.`
      );
    return splitBps;
  }

  if (splitRatio === undefined) return DEFAULT_SPLIT_BPS;

  if (typeof splitRatio !== "number" || !Number.isFinite(splitRatio))
    throw new RangeError(`Dispute ${dispute.swapId}: splitRatio must be a finite number.`);

  const scaled = splitRatio * BPS_DENOMINATOR;
  const bps    = Math.round(scaled);
  if (Math.abs(scaled - bps) > RATIO_TOLERANCE_BPS)
    throw new RangeError(
      `Dispute ${dispute.swapId}: splitRatio must correspond to a whole number of basis points (e.g. 0.3000 = 3000 bps).`
    );
  if (bps < VALID_SPLIT_BPS[0] || bps > VALID_SPLIT_BPS[1])
    throw new RangeError(
      `Dispute ${dispute.swapId}: splitRatio must be between ${range}.`
    );
  return bps;
}

// ── Validators ────────────────────────────────────────────────────────────────

function validateDispute(dispute, index) {
  if (!dispute || typeof dispute !== "object")
    throw new TypeError(`Dispute at index ${index} must be an object.`);
  if (!dispute.swapId)
    throw new TypeError(`Dispute at index ${index}: swapId is required.`);
  if (!Object.values(DISPUTE_STATES).includes(dispute.state))
    throw new TypeError(`Dispute at index ${index}: invalid state '${dispute.state}'.`);
  if (dispute.state !== DISPUTE_STATES.OPEN)
    throw new Error(`Dispute ${dispute.swapId}: only OPEN disputes can be resolved (got '${dispute.state}').`);
  if (typeof dispute.amount !== "number" || dispute.amount <= 0)
    throw new RangeError(`Dispute ${dispute.swapId}: amount must be a positive number.`);
}

function validateResolution(resolution, dispute) {
  if (!resolution || typeof resolution !== "object")
    throw new TypeError(`Resolution for swap ${dispute.swapId} must be an object.`);
  if (!Object.values(RESOLUTION_TYPES).includes(resolution.type))
    throw new TypeError(`Resolution for swap ${dispute.swapId}: invalid type '${resolution.type}'.`);
  if (resolution.type === RESOLUTION_TYPES.SPLIT) {
    resolveSplitBps(resolution, dispute); // throws on invalid input
  }
  if (resolution.type === RESOLUTION_TYPES.MULTI_PARTY) {
    const allocations = resolution.allocations;
    if (!allocations || typeof allocations !== "object" || Array.isArray(allocations))
      throw new TypeError(`Dispute ${dispute.swapId}: allocations must map parties to amounts.`);
    const parties = Object.keys(allocations);
    if (parties.length < 2)
      throw new RangeError(`Dispute ${dispute.swapId}: multi-party resolution requires at least two parties.`);
    const total = parties.reduce((sum, party) => {
      const amount = allocations[party];
      if (typeof amount !== "number" || !Number.isFinite(amount) || amount < 0)
        throw new RangeError(`Dispute ${dispute.swapId}: allocation for '${party}' must be a non-negative number.`);
      return sum + amount;
    }, 0);
    if (Math.abs(total - dispute.amount) > 1e-8)
      throw new RangeError(
        `Dispute ${dispute.swapId}: allocations must total ${dispute.amount}.`
      );
  }
}

// ── Resolution logic ──────────────────────────────────────────────────────────

function resolveOne(dispute, resolution, resolvedAt) {
  const { type, reason = "" } = resolution;

  switch (type) {
    case RESOLUTION_TYPES.REFUND:
      return {
        swapId:           dispute.swapId,
        originalState:    dispute.state,
        newState:         DISPUTE_STATES.RESOLVED,
        resolutionType:   type,
        initiatorAmount:  dispute.amount,
        counterpartyAmount: 0,
        reason,
        resolvedAt:       resolvedAt,
      };

    case RESOLUTION_TYPES.RELEASE:
      return {
        swapId:             dispute.swapId,
        originalState:      dispute.state,
        newState:           DISPUTE_STATES.RESOLVED,
        resolutionType:     type,
        initiatorAmount:    0,
        counterpartyAmount: dispute.amount,
        reason,
        resolvedAt:         resolvedAt,
      };

    case RESOLUTION_TYPES.SPLIT: {
      const splitBps          = resolveSplitBps(resolution, dispute);
      const initiatorShare    = +((dispute.amount * splitBps) / BPS_DENOMINATOR).toFixed(8);
      const counterpartyShare = +(dispute.amount - initiatorShare).toFixed(8);
      return {
        swapId:             dispute.swapId,
        originalState:      dispute.state,
        newState:           DISPUTE_STATES.RESOLVED,
        resolutionType:     type,
        splitBps,
        splitRatio:         splitBps / BPS_DENOMINATOR,
        initiatorAmount:    initiatorShare,
        counterpartyAmount: counterpartyShare,
        reason,
        resolvedAt:         resolvedAt,
      };
    }

    case RESOLUTION_TYPES.MULTI_PARTY: {
      const participantAmounts = Object.fromEntries(
        Object.entries(resolution.allocations).map(([party, amount]) => [
          party,
          +amount.toFixed(8),
        ])
      );
      return {
        swapId:             dispute.swapId,
        originalState:      dispute.state,
        newState:           DISPUTE_STATES.RESOLVED,
        resolutionType:     type,
        participantAmounts,
        totalAllocated:     dispute.amount,
        initiatorAmount:    participantAmounts[dispute.initiator] ?? 0,
        counterpartyAmount: participantAmounts[dispute.counterparty] ?? 0,
        reason,
        resolvedAt:         resolvedAt,
      };
    }

    case RESOLUTION_TYPES.ESCALATE:
      return {
        swapId:           dispute.swapId,
        originalState:    dispute.state,
        newState:         DISPUTE_STATES.ESCALATED,
        resolutionType:   type,
        initiatorAmount:  null,
        counterpartyAmount: null,
        reason,
        resolvedAt:       resolvedAt,
      };

    default:
      throw new Error(`Unknown resolution type: ${type}`);
  }
}

// ── Batch entry point ─────────────────────────────────────────────────────────

/**
 * Resolve disputes for a batch of swaps.
 *
 * @param {Array<DisputeEntry>} disputes
 * @param {Array<ResolutionEntry>} resolutions  - parallel array, same order as disputes
 * @returns {BatchDisputeResult}
 *
 * @typedef {{ swapId: string, state: string, amount: number }} DisputeEntry
 * @typedef {{ type: string, splitBps?: number, splitRatio?: number, reason?: string }} ResolutionEntry
 *   splitBps: integer in [100, 9900] (preferred). splitRatio: legacy, must equal a whole bps value.
 *
 * @typedef {Object} BatchDisputeResult
 * @property {number} batchSize
 * @property {number} resolvedCount
 * @property {number} escalatedCount
 * @property {number} failedCount
 * @property {number} totalRefunded
 * @property {number} totalReleased
 * @property {number} totalSplit
 * @property {Array}  results
 * @property {Array}  errors
 */
function resolveBatchDisputes(disputes, resolutions, options = {}) {
  if (!Array.isArray(disputes) || disputes.length === 0)
    throw new TypeError("disputes must be a non-empty array.");
  if (!Array.isArray(resolutions) || resolutions.length !== disputes.length)
    throw new TypeError("resolutions must be an array of the same length as disputes.");
  if (disputes.length > MAX_BATCH_SIZE)
    throw new RangeError(`Batch size ${disputes.length} exceeds maximum of ${MAX_BATCH_SIZE}.`);

  const results = [];
  const errors  = [];

  // One timestamp for the whole batch, from the injectable clock (options.now, epoch ms).
  const resolvedAt = new Date(options.now ?? Date.now()).toISOString();

  for (let i = 0; i < disputes.length; i++) {
    try {
      validateDispute(disputes[i], i);
      validateResolution(resolutions[i], disputes[i]);
      results.push(resolveOne(disputes[i], resolutions[i], resolvedAt));
    } catch (err) {
      errors.push({ index: i, swapId: disputes[i]?.swapId ?? null, error: err.message });
    }
  }

  const resolved   = results.filter((r) => r.newState === DISPUTE_STATES.RESOLVED);
  const escalated  = results.filter((r) => r.newState === DISPUTE_STATES.ESCALATED);

  const totalRefunded  = resolved.filter((r) => r.resolutionType === RESOLUTION_TYPES.REFUND)
                                  .reduce((s, r) => s + r.initiatorAmount, 0);
  const totalReleased  = resolved.filter((r) => r.resolutionType === RESOLUTION_TYPES.RELEASE)
                                  .reduce((s, r) => s + r.counterpartyAmount, 0);
  const totalSplit     = resolved.filter((r) =>
    r.resolutionType === RESOLUTION_TYPES.SPLIT ||
    r.resolutionType === RESOLUTION_TYPES.MULTI_PARTY
  ).reduce((s, r) => s + r.totalAllocated, 0);

  return {
    batchSize:       disputes.length,
    resolvedCount:   resolved.length,
    escalatedCount:  escalated.length,
    failedCount:     errors.length,
    totalRefunded:   +totalRefunded.toFixed(8),
    totalReleased:   +totalReleased.toFixed(8),
    totalSplit:      +totalSplit.toFixed(8),
    results,
    errors,
  };
}

module.exports = {
  resolveBatchDisputes,
  DISPUTE_STATES,
  RESOLUTION_TYPES,
  MAX_BATCH_SIZE,
};
