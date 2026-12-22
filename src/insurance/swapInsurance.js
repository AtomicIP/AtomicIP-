/**
 * Swap Insurance — Issue #473
 * ────────────────────────────
 * Offers insurance policies for swap transactions.
 *
 * Policy types:
 *  - BASIC:    covers non-delivery
 *  - STANDARD: covers non-delivery + item-not-as-described
 *  - PREMIUM:  covers non-delivery + INAD + fraud + force majeure
 *
 * Premium = base_rate × coverage_multiplier × risk_factor × value
 */

const { randomUUID } = require("crypto");

const POLICY_TYPES = Object.freeze({
  BASIC:    "BASIC",
  STANDARD: "STANDARD",
  PREMIUM:  "PREMIUM",
});

const COVERAGE_EVENTS = Object.freeze({
  NON_DELIVERY:          "NON_DELIVERY",
  ITEM_NOT_AS_DESCRIBED: "ITEM_NOT_AS_DESCRIBED",
  FRAUD:                 "FRAUD",
  FORCE_MAJEURE:         "FORCE_MAJEURE",
});

const POLICY_COVERAGE = Object.freeze({
  [POLICY_TYPES.BASIC]:    new Set([COVERAGE_EVENTS.NON_DELIVERY]),
  [POLICY_TYPES.STANDARD]: new Set([COVERAGE_EVENTS.NON_DELIVERY, COVERAGE_EVENTS.ITEM_NOT_AS_DESCRIBED]),
  [POLICY_TYPES.PREMIUM]:  new Set(Object.values(COVERAGE_EVENTS)),
});

const BASE_RATE = 0.01;
const POLICY_MULTIPLIERS = Object.freeze({
  [POLICY_TYPES.BASIC]:    1.0,
  [POLICY_TYPES.STANDARD]: 1.6,
  [POLICY_TYPES.PREMIUM]:  2.5,
});

const CLAIM_STATUSES = Object.freeze({
  PENDING:  "PENDING",
  APPROVED: "APPROVED",
  REJECTED: "REJECTED",
  PAID:     "PAID",
  MANUAL_REVIEW: "MANUAL_REVIEW",
});

const MAX_COVERAGE_RATIO = 1.0;
const DEDUCTIBLE_RATIO   = 0.05;

// Numeric inputs read by assessRiskFactor. Each must be a finite number when
// supplied; NaN and ±Infinity would otherwise propagate through Math.min/max
// and produce a NaN premium without any error.
const NUMERIC_RISK_FIELDS = Object.freeze([
  "swapValue",
  "sellerReputationScore",
  "sellerSwapCount",
  "previousClaimsCount",
  "completionRate",
  "disputeRate",
  "priceVolatilityPct",
  "assetLiquidityScore",
]);

/**
 * Assess a risk multiplier for a swap based on seller reputation, claim history,
 * transaction value, and asset category.
 *
 * @param {object} swapMeta
 * @param {number} [swapMeta.sellerReputationScore]  - 0–1000 reputation score
 * @param {number} [swapMeta.previousClaimsCount]    - number of past insurance claims
 * @param {number} [swapMeta.swapValue]              - nominal swap value
 * @param {string} [swapMeta.assetCategory]          - e.g. "high_risk", "software"
 * @returns {number} risk factor ≥ 0.5 (applied as a premium multiplier)
 * @throws {RangeError} if any supplied numeric field is not a finite number
 */
function assessRiskFactor(swapMeta) {
  for (const field of NUMERIC_RISK_FIELDS) {
    const value = swapMeta[field];
    if (value != null && !Number.isFinite(value))
      throw new RangeError(`${field} must be a finite number, got ${String(value)}.`);
  }

  let factor = 1.0;

  if (swapMeta.sellerReputationScore != null) {
    const rep = swapMeta.sellerReputationScore;
    if (rep < 300)      factor += 1.2;
    else if (rep < 500) factor += 0.6;
    else if (rep < 700) factor += 0.2;
    else                factor -= 0.2;
  }

  if (swapMeta.swapValue > 50_000)  factor += 0.5;
  if (swapMeta.swapValue > 200_000) factor += 0.5;

  if (swapMeta.sellerSwapCount != null && swapMeta.sellerSwapCount < 5)
    factor += 0.4;

  if (swapMeta.previousClaimsCount != null) {
    if (swapMeta.previousClaimsCount >= 5) factor += 0.8;
    else if (swapMeta.previousClaimsCount >= 2) factor += 0.4;
    else if (swapMeta.previousClaimsCount === 0) factor -= 0.1;
  }

  if (swapMeta.completionRate != null) {
    const completionRate = Math.max(0, Math.min(1, swapMeta.completionRate));
    if (completionRate < 0.8) factor += (0.8 - completionRate) * 1.5;
    else if (completionRate > 0.98) factor -= 0.15;
  }

  if (swapMeta.disputeRate != null) {
    const disputeRate = Math.max(0, Math.min(1, swapMeta.disputeRate));
    factor += disputeRate * 1.2;
  }

  if (swapMeta.priceVolatilityPct != null) {
    factor += Math.min(0.6, Math.max(0, swapMeta.priceVolatilityPct) / 100);
  }

  if (swapMeta.assetLiquidityScore != null) {
    const liquidity = Math.max(0, Math.min(100, swapMeta.assetLiquidityScore));
    factor += (50 - liquidity) / 100;
  }

  return Math.max(0.5, Math.min(3.0, +factor.toFixed(2)));
}

/**
 * Calculate insurance premium for a swap.
 *
 * @param {number} swapValue
 * @param {string} policyType - BASIC | STANDARD | PREMIUM
 * @param {object} [swapMeta]
 * @returns {{ premium, riskFactor, coverageAmount, policyType, swapValue }}
 */
function calculatePremium(swapValue, policyType, swapMeta = {}) {
  if (typeof swapValue !== "number" || swapValue <= 0)
    throw new RangeError("swapValue must be a positive number.");
  if (!Object.values(POLICY_TYPES).includes(policyType))
    throw new TypeError(`Invalid policyType: '${policyType}'.`);

  const riskFactor     = assessRiskFactor({ swapValue, ...swapMeta });
  const multiplier     = POLICY_MULTIPLIERS[policyType];
  const premium        = +(swapValue * BASE_RATE * multiplier * riskFactor).toFixed(2);
  const coverageAmount = +(swapValue * MAX_COVERAGE_RATIO).toFixed(2);

  return { premium, riskFactor, coverageAmount, policyType, swapValue };
}

// Index of issued policies, keyed by swapId. A swap may carry at most one
// policy; a second issuance for the same swap is rejected.
const issuedPoliciesBySwapId = new Map();

/**
 * Clear the issued-policy index. Intended for tests and for process restarts
 * in environments that rebuild the index from persistent storage.
 */
function clearPolicyIndex() {
  issuedPoliciesBySwapId.clear();
}

/**
 * Issue an insurance policy for a swap.
 *
 * @param {{ swapId, policyType, swapValue, buyerId, swapMeta? }} req
 * @returns {InsurancePolicy}
 * @throws {Error} if a policy has already been issued for `swapId`
 */
function issuePolicy(req) {
  const { swapId, policyType, swapValue, buyerId, swapMeta = {}, now = Date.now() } = req;
  if (!swapId)  throw new TypeError("swapId is required.");
  if (!buyerId) throw new TypeError("buyerId is required.");

  if (issuedPoliciesBySwapId.has(swapId))
    throw new Error(`A policy has already been issued for swap '${swapId}'.`);

  const { premium, riskFactor, coverageAmount } = calculatePremium(swapValue, policyType, swapMeta);

  const policy = {
    policyId:      `pol-${randomUUID()}`,
    swapId,
    buyerId,
    policyType,
    swapValue,
    premium,
    riskFactor,
    coverageAmount,
    coveredEvents: [...POLICY_COVERAGE[policyType]],
    issuedAt:      new Date(now).toISOString(),
    status:        "ACTIVE",
    coverageUsed:  0,
    paidTotal:     0,
    claims:        [],
  };

  issuedPoliciesBySwapId.set(swapId, policy);
  return policy;
}

/**
 * File an insurance claim against a policy.
 *
 * Approved claims are recorded on the policy and count against its aggregate
 * coverage limit: `policy.coverageUsed` is the sum of capped covered amounts,
 * `policy.paidTotal` the sum of payouts, and `policy.claims` the approved
 * claims. Each approval is capped at the remaining coverage, and the policy
 * moves to `EXHAUSTED` once `coverageUsed` reaches `coverageAmount`.
 * The policy object is mutated in place.
 *
 * @param {object} policy
 * @param {{ event, claimedAmount, evidence? }} claim
 * @returns {{ status, payout, reason, remainingCoverage?, ... }}
 */
function fileClaim(policy, claim) {
  if (policy?.status === "EXHAUSTED")
    return { status: CLAIM_STATUSES.REJECTED, reason: "Policy coverage is exhausted.", payout: 0 };

  if (!policy || policy.status !== "ACTIVE")
    return { status: CLAIM_STATUSES.REJECTED, reason: "Policy is not active.", payout: 0 };

  const { event, claimedAmount, evidence = "" } = claim;

  if (!POLICY_COVERAGE[policy.policyType]?.has(event)) {
    return {
      status: CLAIM_STATUSES.REJECTED,
      reason: `Event '${event}' is not covered under ${policy.policyType} policy.`,
      payout: 0,
    };
  }

  if (typeof claimedAmount !== "number" || claimedAmount <= 0)
    return { status: CLAIM_STATUSES.REJECTED, reason: "claimedAmount must be positive.", payout: 0 };

  if (!evidence.trim())
    return { status: CLAIM_STATUSES.PENDING, reason: "Evidence required before approval.", payout: 0 };

  const coverageUsed = policy.coverageUsed ?? 0;
  const remaining    = +(policy.coverageAmount - coverageUsed).toFixed(2);

  if (remaining <= 0) {
    policy.status = "EXHAUSTED";
    return { status: CLAIM_STATUSES.REJECTED, reason: "Policy coverage is exhausted.", payout: 0 };
  }

  const capped     = Math.min(claimedAmount, remaining);
  const deductible = +(capped * DEDUCTIBLE_RATIO).toFixed(2);
  const payout     = +(capped - deductible).toFixed(2);

  policy.coverageUsed = +(coverageUsed + capped).toFixed(2);
  policy.paidTotal    = +((policy.paidTotal ?? 0) + payout).toFixed(2);
  if (!policy.claims) policy.claims = [];
  policy.claims.push({ event, claimedAmount, coverageApplied: capped, deductible, payout, status: CLAIM_STATUSES.APPROVED });

  if (policy.coverageUsed >= policy.coverageAmount)
    policy.status = "EXHAUSTED";

  return {
    status:            CLAIM_STATUSES.APPROVED,
    payout,
    deductible,
    claimedAmount,
    coverageApplied:   capped,
    remainingCoverage: +(policy.coverageAmount - policy.coverageUsed).toFixed(2),
    reason:            "Claim approved.",
  };
}

// ── Dispute-resolution → insurance payout link (#876) ──────────────────────────
//
// `swapInsurance.js` and the contract's dispute/arbitration flow
// (`arbitration_tests.rs`, `resolve_dispute`) are otherwise two separate
// systems: a dispute is resolved on-chain (or via `batchDisputeResolver.js`
// off-chain) with no awareness that the swap it concerns might be insured.
//
// Trigger condition: an insurance payout fires automatically when a dispute
// resolution leaves the insured buyer without full on-chain recovery of the
// swap amount. Concretely, given a `resolveOne()`/`resolveBatchDisputes()`
// result item for the same swap as the policy:
//
//   - REFUND   → the buyer already recovers the full amount via escrow;
//                no insurance payout is needed.
//   - RELEASE  → the buyer recovers nothing on-chain (the counterparty keeps
//                the full amount); the entire swap value is a shortfall.
//   - SPLIT    → the buyer recovers `initiatorAmount`; the remainder
//                (`counterpartyAmount`) is the shortfall the policy covers.
//   - ESCALATE → the dispute has not reached a final ruling; nothing is
//                triggered until it resolves to one of the above.
//
// The arbitration ruling stands in as the claim's evidence — a buyer who
// already went through on-chain/committee arbitration should not have to
// separately re-litigate the same facts. The ruling must be referenced by a
// verifiable identifier (`rulingRef.eventId`, e.g. an on-chain event ID) that
// is bound to the same swap as the policy; a bare generated string is not
// accepted. Approvals above `MANUAL_REVIEW_THRESHOLD` are routed to manual
// review and do not consume coverage.
//
// See docs/atomic-swap.md, "#876: Dispute-to-Insurance Payout Link".

const DISPUTE_RESOLVED_STATE = "RESOLVED";

/** Shortfalls above this amount are routed to manual review instead of auto-approval. */
const MANUAL_REVIEW_THRESHOLD = 50_000;

/**
 * Swap IDs may arrive as strings (on-chain, JSON) or numbers (internal
 * registries). Normalise to a string so the two sides always compare equal.
 */
function normaliseSwapId(swapId) {
  return swapId === undefined || swapId === null ? swapId : String(swapId);
}

/** True when a resolution amount is missing (null or undefined). */
function isUnknownAmount(amount) {
  return amount === undefined || amount === null;
}

/**
 * Determine whether a resolved swap dispute should trigger an automatic
 * insurance payout for the insured buyer, and if so, file (and adjudicate)
 * the resulting claim against the policy.
 *
 * This is the "explicit API call" side of the link: a dispute-resolution
 * consumer (an on-chain event listener, a webhook handler for
 * `resolve_dispute`, or a caller of `batchDisputeResolver.js`) calls this
 * with the policy and the matching resolution result.
 *
 * @param {InsurancePolicy} policy
 * @param {{ swapId: string, newState: string, resolutionType: string, initiatorAmount: number|null, counterpartyAmount: number|null, rulingRef: { eventId: string, swapId: string } }} disputeResolution
 *        A single result entry as produced by `resolveOne`/`resolveBatchDisputes`
 *        in `src/batch/batchDisputeResolver.js`, plus the `rulingRef` identifying
 *        the arbitration ruling that finalised it.
 * @param {{ event?: string, manualReviewThreshold?: number }} [options]
 * @returns {{ triggered: boolean, reason?: string, shortfall?: number, claim?: object }}
 */
function evaluateDisputePayout(policy, disputeResolution, options = {}) {
  if (!policy || policy.status !== "ACTIVE")
    return { triggered: false, reason: "Policy is not active." };

  if (!disputeResolution || normaliseSwapId(disputeResolution.swapId) !== normaliseSwapId(policy.swapId))
    return { triggered: false, reason: "Dispute resolution does not concern this policy's swap." };

  if (disputeResolution.newState !== DISPUTE_RESOLVED_STATE)
    return {
      triggered: false,
      reason: `Dispute is '${disputeResolution.newState}', not finally resolved.`,
    };

  const { initiatorAmount, counterpartyAmount, resolutionType } = disputeResolution;
  let shortfall;

  const initiatorUnknown = isUnknownAmount(initiatorAmount);
  const counterpartyUnknown = isUnknownAmount(counterpartyAmount);

  if (initiatorUnknown && counterpartyUnknown && resolutionType === 'RELEASE') {
    // RELEASE: the buyer recovers nothing, so the whole swap value is the shortfall.
    if (typeof policy.swapValue !== 'number' || !(policy.swapValue > 0)) {
      return {
        triggered: false,
        reason: 'Policy does not record its swap value; cannot size the RELEASE shortfall.'
      };
    }
    shortfall = +policy.swapValue.toFixed(8);
  } else if (initiatorUnknown || counterpartyUnknown) {
    // REFUND always leaves the buyer whole, so unknown amounts do not change that.
    // Any other ruling with an unknown amount is incomplete: never treat it as zero.
    if (resolutionType !== 'REFUND') {
      return {
        triggered: false,
        reason: 'Dispute resolution amounts are incomplete; cannot determine the shortfall.'
      };
    }
    shortfall = 0;
  } else {
    shortfall = +Number(counterpartyAmount).toFixed(8);
  }

  if (shortfall <= 0)
    return { triggered: false, reason: "Buyer received full recovery from dispute resolution; no payout needed." };

  const ruling = disputeResolution.rulingRef;
  if (!ruling || typeof ruling.eventId !== "string" || ruling.eventId.trim() === "")
    return { triggered: false, reason: "Missing verifiable arbitration ruling reference (eventId)." };

  if (ruling.swapId !== policy.swapId)
    return { triggered: false, reason: "Arbitration ruling reference does not match this policy's swap." };

  const event     = options.event ?? COVERAGE_EVENTS.NON_DELIVERY;
  const threshold = options.manualReviewThreshold ?? MANUAL_REVIEW_THRESHOLD;

  if (shortfall > threshold) {
    return {
      triggered: true,
      shortfall,
      claim: {
        status:        CLAIM_STATUSES.MANUAL_REVIEW,
        payout:        0,
        claimedAmount: shortfall,
        reason:        `Shortfall ${shortfall} exceeds manual review threshold ${threshold}.`,
        rulingEventId: ruling.eventId,
      },
    };
  }

  const evidence = `arbitration ruling ${ruling.eventId} for swap ${policy.swapId}`;
  const claim    = fileClaim(policy, { event, claimedAmount: shortfall, evidence });

  return { triggered: true, shortfall, claim };
}

/**
 * Batch form of `evaluateDisputePayout` for a webhook/event-consumer style
 * integration: apply a set of dispute resolutions against the policies that
 * cover their swaps.
 *
 * @param {Array<InsurancePolicy>} policies
 * @param {Array<object>} disputeResolutions - results from `resolveBatchDisputes(...).results`, each with a `rulingRef`
 * @param {{ event?: string, manualReviewThreshold?: number }} [options]
 * @returns {Array<{ swapId: string, triggered: boolean, reason?: string, shortfall?: number, claim?: object }>}
 */
function processDisputeResolutions(policies, disputeResolutions, options = {}) {
  if (!Array.isArray(policies)) throw new TypeError("policies must be an array.");
  if (!Array.isArray(disputeResolutions)) throw new TypeError("disputeResolutions must be an array.");

  const policyBySwapId = new Map(policies.map((p) => [normaliseSwapId(p.swapId), p]));

  return disputeResolutions.map((resolution) => {
    const swapId = normaliseSwapId(resolution.swapId);
    const policy = policyBySwapId.get(swapId);
    if (!policy)
      return { swapId, triggered: false, reason: "No insurance policy found for this swap." };

    return { swapId, ...evaluateDisputePayout(policy, resolution, options) };
  });
}

module.exports = {
  calculatePremium,
  issuePolicy,
  clearPolicyIndex,
  fileClaim,
  assessRiskFactor,
  evaluateDisputePayout,
  processDisputeResolutions,
  POLICY_TYPES,
  COVERAGE_EVENTS,
  POLICY_COVERAGE,
  CLAIM_STATUSES,
  BASE_RATE,
  DEDUCTIBLE_RATIO,
};
