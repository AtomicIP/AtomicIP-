/**
 * Swap Batch Royalty Distribution — Issue #511
 * ─────────────────────────────────────────────
 * Distributes royalties for a batch of completed swaps.
 *
 * Each swap may reference an IP asset with a royalty config.
 * Royalties are calculated per-swap and aggregated per beneficiary
 * so a single payout pass can settle all obligations.
 */

const { computeRoyaltyPayouts, resolveBeneficiaryId, BPS_DENOM: CANONICAL_BPS_DENOM } = require("../royalty/royaltyCalculation");

const MAX_ROYALTY_RATE_BPS = 3000; // 30% ceiling
const BPS_DENOM = CANONICAL_BPS_DENOM;
const MAX_BATCH_SIZE = 100;
const MAX_BENEFICIARIES = 10;

function validateRoyaltyConfig(config, index) {
  if (!config || typeof config !== "object")
    throw new TypeError(`Swap at index ${index}: royaltyConfig must be an object.`);
  if (!config.assetId)
    throw new TypeError(`Swap at index ${index}: royaltyConfig.assetId is required.`);
  if (typeof config.rateBps !== "number" || config.rateBps < 0 || config.rateBps > MAX_ROYALTY_RATE_BPS)
    throw new RangeError(`Swap at index ${index}: rateBps must be 0–${MAX_ROYALTY_RATE_BPS}.`);
  if (!Array.isArray(config.beneficiaries) || config.beneficiaries.length === 0)
    throw new TypeError(`Swap at index ${index}: beneficiaries must be a non-empty array.`);
  if (config.beneficiaries.length > MAX_BENEFICIARIES)
    throw new RangeError(`Swap at index ${index}: max ${MAX_BENEFICIARIES} beneficiaries.`);

  config.beneficiaries.forEach((b, i) => {
    try {
      resolveBeneficiaryId(b, i);
    } catch (err) {
      throw new TypeError(`Swap at index ${index}: ${err.message}`);
    }
  });

  const totalShare = config.beneficiaries.reduce((s, b) => s + (b.shareBps ?? 0), 0);
  if (totalShare !== BPS_DENOM)
    throw new RangeError(`Swap at index ${index}: beneficiary shares must sum to ${BPS_DENOM} (got ${totalShare}).`);
}

function validateSwapEntry(swap, index) {
  if (!swap || typeof swap !== "object")
    throw new TypeError(`Entry at index ${index} must be an object.`);
  if (!swap.swapId)
    throw new TypeError(`Entry at index ${index}: swapId is required.`);
  if (typeof swap.salePrice !== "number" || swap.salePrice <= 0)
    throw new RangeError(`Entry at index ${index}: salePrice must be a positive number.`);
  validateRoyaltyConfig(swap.royaltyConfig, index);
}

function calculateSwapRoyalty(swapId, salePrice, royaltyConfig) {
  const { totalRoyalty, sellerProceeds, payouts } = computeRoyaltyPayouts(
    salePrice,
    royaltyConfig.rateBps,
    royaltyConfig.beneficiaries
  );

  return {
    swapId,
    assetId: royaltyConfig.assetId,
    salePrice,
    rateBps: royaltyConfig.rateBps,
    totalRoyalty,
    sellerProceeds,
    payouts,
  };
}

function distributeBatchRoyalties(swaps) {
  if (!Array.isArray(swaps) || swaps.length === 0)
    throw new TypeError("swaps must be a non-empty array.");
  if (swaps.length > MAX_BATCH_SIZE)
    throw new RangeError(`Batch size ${swaps.length} exceeds maximum of ${MAX_BATCH_SIZE}.`);

  const distributions = [];
  const errors = [];

  for (let i = 0; i < swaps.length; i++) {
    const swap = swaps[i];
    try {
      validateSwapEntry(swap, i);
      const result = calculateSwapRoyalty(swap.swapId, swap.salePrice, swap.royaltyConfig);
      distributions.push(result);
    } catch (err) {
      if (swaps.length === 1) throw err;
      errors.push({ swapId: swap?.swapId ?? `index-${i}`, error: err.message });
    }
  }

  const beneficiaryMap = new Map();
  for (const dist of distributions) {
    for (const payout of dist.payouts) {
      const existing = beneficiaryMap.get(payout.beneficiaryId) ?? { beneficiaryId: payout.beneficiaryId, totalAmount: 0, swapCount: 0 };
      existing.totalAmount += payout.amount;
      existing.swapCount += 1;
      beneficiaryMap.set(payout.beneficiaryId, existing);
    }
  }

  return {
    batchSize: swaps.length,
    processed: distributions.length,
    failed: errors.length,
    totalRoyaltiesGenerated: distributions.reduce((s, d) => s + d.totalRoyalty, 0),
    distributions,
    aggregated: Array.from(beneficiaryMap.values()),
    errors,
  };
}

function settleBeneficiaryPayouts(ledger, beneficiaryId, options = {}) {
  if (!Array.isArray(ledger)) throw new TypeError("ledger must be an array.");
  if (!beneficiaryId) throw new TypeError("beneficiaryId is required.");

  // maxAmount is a cumulative cap on the total settled in this call. An entry
  // that would exceed the remaining budget is skipped, not treated as the end
  // of the ledger, so smaller later entries can still be settled (#1455).
  const maxAmount = options.maxAmount ?? Infinity;
  let remaining = maxAmount;
  const paidAt = new Date(options.now ?? Date.now()).toISOString();
  const paid = [];

  for (const entry of ledger) {
    if (entry.beneficiaryId !== beneficiaryId) continue;
    if (entry.status !== "PENDING") continue;
    if (entry.amount > remaining) continue;

    entry.status = "PAID";
    entry.paidAt = paidAt;
    paid.push(entry);
    remaining -= entry.amount;
  }

  return { paid, totalPaid: paid.reduce((s, e) => s + e.amount, 0) };
}

/**
 * Appends PENDING ledger entries for each distribution.
 *
 * Idempotent on (swapId, assetId): if a distribution has already been recorded
 * (in this ledger, or earlier in the same call), it is skipped. A retried batch
 * therefore does not create duplicate entries that could be paid twice (#1456).
 *
 * @param {object} [options]  options.now: injectable clock returning epoch ms.
 * @returns {object[]} only the entries created by this call
 */
function recordBatchToLedger(ledger, distributions, options = {}) {
  if (!Array.isArray(ledger)) throw new TypeError("ledger must be an array.");
  if (!Array.isArray(distributions)) throw new TypeError("distributions must be an array.");

  const recordKey = (swapId, assetId) => `${swapId}\u0000${assetId}`;
  const recorded = new Set(ledger.map((e) => recordKey(e.swapId, e.assetId)));

  const createdAt = new Date(options.now ?? Date.now()).toISOString();
  const entries = [];

  for (const dist of distributions) {
    const key = recordKey(dist.swapId, dist.assetId);
    if (recorded.has(key)) continue;
    recorded.add(key);

    for (let i = 0; i < dist.payouts.length; i++) {
      const p = dist.payouts[i];
      const entry = {
        entryId: `${dist.swapId}-${dist.assetId}-${i}`,
        swapId: dist.swapId,
        assetId: dist.assetId,
        beneficiaryId: p.beneficiaryId,
        amount: p.amount,
        status: "PENDING",
        createdAt,
      };
      ledger.push(entry);
      entries.push(entry);
    }
  }

  return entries;
}

module.exports = {
  distributeBatchRoyalties,
  calculateSwapRoyalty,
  settleBeneficiaryPayouts,
  recordBatchToLedger,
  validateRoyaltyConfig,
  MAX_ROYALTY_RATE_BPS,
  MAX_BATCH_SIZE,
  BPS_DENOM,
};
