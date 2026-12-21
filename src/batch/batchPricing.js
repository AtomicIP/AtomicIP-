/**
 * Swap Batch Pricing — Issue #512
 * ────────────────────────────────
 * Dynamic pricing for batch swaps.
 *
 * Supports:
 *  - Volume-tiered pricing (bulk discounts)
 *  - Per-swap price overrides
 *  - Oracle-based price feeds (pluggable)
 *  - Price floor / ceiling guards
 *  - Batch price summary with effective rates
 *
 * Money: every price is an integer in minor units (see batchMoney.js).
 * Discounts and surcharges are reported separately; totals are exact.
 */

const { assertMinorUnits, sumMinorUnits, floorDivExact } = require("./batchMoney");

const BPS_DENOM         = 10_000;
const MAX_BATCH_SIZE    = 100;
const MIN_ADJUSTED_PRICE = 1; // minor units; markdowns may not go below this

// ── Default pricing tiers (discount in BPS off base price) ───────────────────
const DEFAULT_VOLUME_TIERS = [
  { minCount: 1,  discountBps: 0   }, // no discount
  { minCount: 5,  discountBps: 50  }, // 0.5% off
  { minCount: 10, discountBps: 100 }, // 1.0% off
  { minCount: 25, discountBps: 200 }, // 2.0% off
  { minCount: 50, discountBps: 300 }, // 3.0% off
];

// ── Validation ────────────────────────────────────────────────────────────────

function validateSwapPriceEntry(entry, index) {
  if (!entry || typeof entry !== "object")
    throw new TypeError(`Entry at index ${index} must be an object.`);
  if (!entry.swapId)
    throw new TypeError(`Entry at index ${index}: swapId is required.`);
  if (!Number.isSafeInteger(entry.basePrice) || entry.basePrice <= 0)
    throw new RangeError(`Entry at index ${index}: basePrice must be a positive integer in minor units.`);
}

/**
 * An optional price (override or oracle) is either absent/non-positive (meaning
 * "not provided") or a positive integer in minor units. Anything else is rejected.
 */
function isProvidedPrice(value, label) {
  if (typeof value !== "number" || value <= 0) {
    return false;
  }
  if (!Number.isSafeInteger(value)) {
    throw new RangeError(`${label} must be a positive integer in minor units.`);
  }
  return true;
}

function validatePriceBounds(price, floor, ceiling, swapId) {
  if (floor > 0 && price < floor)
    throw new RangeError(`Swap ${swapId}: price ${price} is below floor ${floor}.`);
  if (ceiling > 0 && price > ceiling)
    throw new RangeError(`Swap ${swapId}: price ${price} exceeds ceiling ${ceiling}.`);
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/**
 * Resolve the volume-tier discount for a given batch count.
 *
 * @param {number} count
 * @param {object[]} [tiers]
 * @returns {number} discountBps
 */
function resolveVolumeTierDiscount(count, tiers = DEFAULT_VOLUME_TIERS) {
  // Pick the reached tier with the highest minCount. The table may be in any
  // order, so it is not assumed to be sorted (#1440).
  let best = null;
  for (const tier of tiers) {
    if (count >= tier.minCount && (best === null || tier.minCount > best.minCount)) {
      best = tier;
    }
  }
  return best === null ? 0 : best.discountBps;
}

/**
 * Apply a discount (in BPS) to a price.
 *
 * @param {number} price
 * @param {number} discountBps
 * @returns {number}
 */
function applyDiscount(price, discountBps) {
  assertMinorUnits(price, "price");
  const product = price * discountBps;
  if (!Number.isSafeInteger(product)) {
    throw new RangeError("price * discountBps exceeds the safe integer range.");
  }
  return price - floorDivExact(product, BPS_DENOM);
}

// ── Core ──────────────────────────────────────────────────────────────────────

/**
 * Calculate dynamic prices for a batch of swaps.
 *
 * All prices are integers in minor units. Override and oracle prices, when
 * provided, must be positive integers. A price above base is a surcharge
 * (surchargeAmount); only a price below base is a discount (discountAmount).
 *
 * @param {Array<{ swapId, basePrice, overridePrice?: number }>} swaps
 * @param {object} [options]
 * @param {number}   [options.priceFloor=0]       - minimum allowed price (0 = no floor)
 * @param {number}   [options.priceCeiling=0]     - maximum allowed price (0 = no ceiling)
 * @param {boolean}  [options.applyVolumeTier=true]
 * @param {object[]} [options.volumeTiers]        - custom tier table
 * @param {Function} [options.oracleFn]           - async/sync fn(swapId) → price override
 * @returns {BatchPricingResult}
 *
 * @typedef {Object} SwapPriceEntry
 * @property {string|number} swapId
 * @property {number}        basePrice
 * @property {number}        discountBps
 * @property {number}        discountAmount   - >= 0, reduction below base
 * @property {number}        surchargeAmount  - >= 0, increase above base
 * @property {number}        finalPrice
 * @property {string}        priceSource   - "override" | "oracle" | "volume_tier" | "base"
 *
 * @typedef {Object} BatchPricingResult
 * @property {number}          batchSize
 * @property {number}          volumeDiscountBps
 * @property {number}          totalBaseValue
 * @property {number}          totalFinalValue
 * @property {number}          totalDiscount    - sum of discountAmount
 * @property {number}          totalSurcharge   - sum of surchargeAmount
 * @property {SwapPriceEntry[]} prices
 */
function calculateBatchPrices(swaps, options = {}) {
  if (!Array.isArray(swaps) || swaps.length === 0)
    throw new TypeError("swaps must be a non-empty array.");
  if (swaps.length > MAX_BATCH_SIZE)
    throw new RangeError(`Batch size ${swaps.length} exceeds maximum of ${MAX_BATCH_SIZE}.`);

  swaps.forEach(validateSwapPriceEntry);

  const {
    priceFloor      = 0,
    priceCeiling    = 0,
    applyVolumeTier = true,
    volumeTiers     = DEFAULT_VOLUME_TIERS,
    oracleFn        = null,
  } = options;

  const volumeDiscountBps = applyVolumeTier
    ? resolveVolumeTierDiscount(swaps.length, volumeTiers)
    : 0;

  const prices = swaps.map((swap) => {
    let finalPrice;
    let priceSource;
    let discountBps = 0;

    const hasOverride = isProvidedPrice(swap.overridePrice, `Swap ${swap.swapId}: overridePrice`);
    // The oracle is consulted only when no override applies.
    const oraclePrice = !hasOverride && oracleFn ? oracleFn(swap.swapId) : undefined;

    if (hasOverride) {
      finalPrice  = swap.overridePrice;
      priceSource = "override";
    } else if (isProvidedPrice(oraclePrice, `Swap ${swap.swapId}: oracle price`)) {
      finalPrice  = oraclePrice;
      priceSource = "oracle";
    } else if (volumeDiscountBps > 0) {
      finalPrice  = applyDiscount(swap.basePrice, volumeDiscountBps);
      discountBps = volumeDiscountBps;
      priceSource = "volume_tier";
    } else {
      finalPrice  = swap.basePrice;
      priceSource = "base";
    }

    validatePriceBounds(finalPrice, priceFloor, priceCeiling, swap.swapId);

    // Discount and surcharge are mutually exclusive per entry and both non-negative,
    // so an override above base is reported as a surcharge, never as a negative discount.
    const discountAmount  = Math.max(0, swap.basePrice - finalPrice);
    const surchargeAmount = Math.max(0, finalPrice - swap.basePrice);

    return {
      swapId:        swap.swapId,
      basePrice:     swap.basePrice,
      discountBps,
      discountAmount,
      surchargeAmount,
      finalPrice,
      priceSource,
    };
  });

  const totalBaseValue  = sumMinorUnits(prices.map((p) => p.basePrice), "totalBaseValue");
  const totalFinalValue = sumMinorUnits(prices.map((p) => p.finalPrice), "totalFinalValue");

  return {
    batchSize:        swaps.length,
    volumeDiscountBps,
    totalBaseValue,
    totalFinalValue,
    totalDiscount:    sumMinorUnits(prices.map((p) => p.discountAmount), "totalDiscount"),
    totalSurcharge:   sumMinorUnits(prices.map((p) => p.surchargeAmount), "totalSurcharge"),
    prices,
  };
}

/**
 * Apply a flat percentage markup/markdown to all prices in a batch.
 *
 * `adjustmentBps` must be a finite number within [-BPS_DENOM, BPS_DENOM],
 * i.e. between -100% and +100%. A markdown that would take a price below
 * MIN_ADJUSTED_PRICE (1 minor unit) is rejected with RangeError rather than
 * clamped, so no swap is silently repriced to a value the caller did not ask for.
 *
 * @param {Array<{ swapId, basePrice }>} swaps
 * @param {number} adjustmentBps  - positive = markup, negative = markdown; finite, in [-10000, 10000]
 * @returns {Array<{ swapId, basePrice, adjustedPrice, adjustmentBps }>}
 */
function applyBatchPriceAdjustment(swaps, adjustmentBps) {
  if (!Array.isArray(swaps) || swaps.length === 0)
    throw new TypeError("swaps must be a non-empty array.");
  if (typeof adjustmentBps !== "number" || !Number.isFinite(adjustmentBps))
    throw new TypeError("adjustmentBps must be a finite number.");
  if (adjustmentBps < -BPS_DENOM || adjustmentBps > BPS_DENOM)
    throw new RangeError(
      `adjustmentBps must be between -${BPS_DENOM} and ${BPS_DENOM} inclusive.`
    );

  return swaps.map((swap, i) => {
    validateSwapPriceEntry(swap, i);
    const delta = floorDivExact(swap.basePrice * Math.abs(adjustmentBps), BPS_DENOM);
    if (adjustmentBps >= 0) {
      return {
        swapId: swap.swapId,
        basePrice: swap.basePrice,
        adjustedPrice: swap.basePrice + delta,
        adjustmentBps
      };
    }

    const adjustedPrice = swap.basePrice - delta;
    if (adjustedPrice < MIN_ADJUSTED_PRICE) {
      throw new RangeError(
        `Entry at index ${i}: markdown of ${adjustmentBps} bps would reduce price ${swap.basePrice} below minimum ${MIN_ADJUSTED_PRICE}.`
      );
    }
    return { swapId: swap.swapId, basePrice: swap.basePrice, adjustedPrice, adjustmentBps };
  });
}

/**
 * Validate that all prices in a batch are within allowed bounds.
 *
 * @param {Array<{ swapId, price }>} swaps
 * @param {{ floor?: number, ceiling?: number }} bounds
 * @returns {{ valid: object[], invalid: object[] }}
 */
function validateBatchPriceBounds(swaps, bounds = {}) {
  if (!Array.isArray(swaps)) throw new TypeError("swaps must be an array.");

  const { floor = 0, ceiling = 0 } = bounds;
  const valid   = [];
  const invalid = [];

  for (const swap of swaps) {
    const violations = [];
    if (floor > 0 && swap.price < floor)     violations.push(`below floor ${floor}`);
    if (ceiling > 0 && swap.price > ceiling) violations.push(`above ceiling ${ceiling}`);

    if (violations.length === 0) {
      valid.push(swap);
    } else {
      invalid.push({ swapId: swap.swapId, price: swap.price, violations });
    }
  }

  return { valid, invalid };
}

module.exports = {
  calculateBatchPrices,
  applyBatchPriceAdjustment,
  validateBatchPriceBounds,
  resolveVolumeTierDiscount,
  applyDiscount,
  DEFAULT_VOLUME_TIERS,
  MAX_BATCH_SIZE,
  BPS_DENOM,
};
