const {
  calculatePremium,
  issuePolicy,
  clearPolicyIndex,
  fileClaim,
  assessRiskFactor,
  evaluateDisputePayout,
  processDisputeResolutions,
  POLICY_TYPES,
  COVERAGE_EVENTS,
  CLAIM_STATUSES,
  DEDUCTIBLE_RATIO,
} = require("../insurance/swapInsurance");

const {
  resolveBatchDisputes,
  RESOLUTION_TYPES,
} = require("../batch/batchDisputeResolver");

beforeEach(() => {
  clearPolicyIndex();
});

describe("assessRiskFactor", () => {
  test("baseline risk factor is ~1.0", () => {
    expect(assessRiskFactor({ swapValue: 1000 })).toBeCloseTo(1.0, 1);
  });
  test("low reputation increases risk", () => {
    expect(assessRiskFactor({ swapValue: 1000, sellerReputationScore: 200 })).toBeGreaterThan(1.0);
  });
  test("swapValue drives the volume-based risk adjustment", () => {
    const base = assessRiskFactor({ swapValue: 1000 });
    expect(assessRiskFactor({ swapValue: 60_000 })).toBeCloseTo(base + 0.5, 5);
    expect(assessRiskFactor({ swapValue: 250_000 })).toBeCloseTo(base + 1.0, 5);
  });
  test("high reputation decreases risk", () => {
    expect(assessRiskFactor({ swapValue: 1000, sellerReputationScore: 900 })).toBeLessThan(1.0);
  });
  test("risk factor clamped to [0.5, 3.0]", () => {
    const worst = assessRiskFactor({ swapValue: 500_000, sellerReputationScore: 0, sellerSwapCount: 0 });
    expect(worst).toBeLessThanOrEqual(3.0);
    const best = assessRiskFactor({ swapValue: 1, sellerReputationScore: 1000, sellerSwapCount: 100 });
    expect(best).toBeGreaterThanOrEqual(0.5);
  });
  test("risk factor responds to claim, dispute, volatility, and liquidity signals", () => {
    const lowRisk = assessRiskFactor({
      swapValue: 1000,
      previousClaimsCount: 0,
      completionRate: 1,
      disputeRate: 0,
      priceVolatilityPct: 0,
      assetLiquidityScore: 100,
    });
    const highRisk = assessRiskFactor({
      swapValue: 1000,
      previousClaimsCount: 5,
      completionRate: 0.5,
      disputeRate: 0.4,
      priceVolatilityPct: 80,
      assetLiquidityScore: 0,
    });

    expect(highRisk).toBeGreaterThan(lowRisk);
    expect(highRisk).toBeLessThanOrEqual(3.0);
  });
});

describe("assessRiskFactor non-finite inputs (#1424)", () => {
  const NUMERIC_FIELDS = [
    "swapValue",
    "sellerReputationScore",
    "sellerSwapCount",
    "previousClaimsCount",
    "completionRate",
    "disputeRate",
    "priceVolatilityPct",
    "assetLiquidityScore",
  ];
  const NON_FINITE = [
    ["NaN", NaN],
    ["Infinity", Infinity],
    ["-Infinity", -Infinity],
  ];

  test.each(NUMERIC_FIELDS.flatMap((field) => NON_FINITE.map(([label, value]) => [field, label, value])))(
    "%s = %s throws RangeError",
    (field, _label, value) => {
      expect(() => assessRiskFactor({ swapValue: 1000, [field]: value })).toThrow(RangeError);
      expect(() => assessRiskFactor({ swapValue: 1000, [field]: value })).toThrow(new RegExp(`${field} must be a finite number`));
    }
  );

  test("a NaN swapValue is rejected by calculatePremium rather than producing a NaN premium", () => {
    expect(() => calculatePremium(NaN, POLICY_TYPES.BASIC)).toThrow(RangeError);
    expect(() => calculatePremium(Infinity, POLICY_TYPES.BASIC)).toThrow(RangeError);
  });

  test("a NaN risk input is rejected by calculatePremium rather than producing a NaN premium", () => {
    expect(() => calculatePremium(10_000, POLICY_TYPES.STANDARD, { completionRate: NaN })).toThrow(RangeError);
    expect(() => calculatePremium(10_000, POLICY_TYPES.STANDARD, { disputeRate: Infinity })).toThrow(RangeError);
  });

  test("absent (null/undefined) optional fields are still accepted", () => {
    expect(() => assessRiskFactor({ swapValue: 1000, completionRate: undefined, disputeRate: null })).not.toThrow();
  });
});

describe("calculatePremium", () => {
  test("throws on non-positive swapValue", () => {
    expect(() => calculatePremium(0, POLICY_TYPES.BASIC)).toThrow(RangeError);
    expect(() => calculatePremium(-100, POLICY_TYPES.BASIC)).toThrow(RangeError);
  });
  test("throws on invalid policyType", () => {
    expect(() => calculatePremium(1000, "ULTRA")).toThrow(TypeError);
  });
  test("premium increases BASIC → STANDARD → PREMIUM", () => {
    const meta = { sellerReputationScore: 500, sellerSwapCount: 10 };
    const b = calculatePremium(10_000, POLICY_TYPES.BASIC,    meta);
    const s = calculatePremium(10_000, POLICY_TYPES.STANDARD, meta);
    const p = calculatePremium(10_000, POLICY_TYPES.PREMIUM,  meta);
    expect(s.premium).toBeGreaterThan(b.premium);
    expect(p.premium).toBeGreaterThan(s.premium);
  });
  test("coverageAmount equals swapValue", () => {
    const { coverageAmount, swapValue } = calculatePremium(5_000, POLICY_TYPES.STANDARD);
    expect(coverageAmount).toBe(swapValue);
  });
});

describe("issuePolicy", () => {
  const req = { swapId: "swap-1", policyType: POLICY_TYPES.PREMIUM, swapValue: 10_000, buyerId: "buyer-1" };

  test("issues active policy with correct covered events", () => {
    const policy = issuePolicy(req);
    expect(policy.coveredEvents).toContain(COVERAGE_EVENTS.FRAUD);
    expect(policy.status).toBe("ACTIVE");
  });
  test("throws if swapId missing", () => {
    expect(() => issuePolicy({ ...req, swapId: undefined })).toThrow(TypeError);
  });
  test("BASIC policy does not cover FRAUD", () => {
    const p = issuePolicy({ ...req, policyType: POLICY_TYPES.BASIC });
    expect(p.coveredEvents).not.toContain(COVERAGE_EVENTS.FRAUD);
  });

  describe("double issuance (#1423)", () => {
    test("rejects a second policy for the same swap", () => {
      issuePolicy(req);
      expect(() => issuePolicy(req)).toThrow(/already been issued for swap 'swap-1'/);
    });

    test("rejects a second policy for the same swap even with a different policy type", () => {
      issuePolicy(req);
      expect(() => issuePolicy({ ...req, policyType: POLICY_TYPES.BASIC })).toThrow(/already been issued/);
    });

    test("issues policies for different swaps independently", () => {
      const a = issuePolicy(req);
      const b = issuePolicy({ ...req, swapId: "swap-1b" });
      expect(a.swapId).not.toBe(b.swapId);
      expect(a.policyId).not.toBe(b.policyId);
    });

    test("policy IDs are not derived from the swap and type", () => {
      const p = issuePolicy(req);
      expect(p.policyId).toMatch(/^pol-[0-9a-f-]{36}$/);
      expect(p.policyId).not.toContain("swap-1");
      expect(p.policyId).not.toContain("premium");
    });

    test("policy IDs are unique across issued policies", () => {
      const ids = new Set();
      for (let i = 0; i < 50; i++) ids.add(issuePolicy({ ...req, swapId: `swap-bulk-${i}` }).policyId);
      expect(ids.size).toBe(50);
    });

    test("clearing the index allows the same swap to be issued again", () => {
      issuePolicy(req);
      clearPolicyIndex();
      expect(() => issuePolicy(req)).not.toThrow();
    });
  });
});

describe("fileClaim", () => {
  let policy;
  beforeEach(() => {
    policy = issuePolicy({
      swapId: "swap-2", policyType: POLICY_TYPES.STANDARD, swapValue: 10_000, buyerId: "b1",
    });
  });

  test("rejects claim for uncovered event", () => {
    const result = fileClaim(policy, { event: COVERAGE_EVENTS.FRAUD, claimedAmount: 5000, evidence: "proof" });
    expect(result.status).toBe(CLAIM_STATUSES.REJECTED);
  });

  test("pends claim with no evidence", () => {
    const result = fileClaim(policy, { event: COVERAGE_EVENTS.NON_DELIVERY, claimedAmount: 5000, evidence: "" });
    expect(result.status).toBe(CLAIM_STATUSES.PENDING);
  });

  test("approves valid claim with deductible", () => {
    const result = fileClaim(policy, { event: COVERAGE_EVENTS.NON_DELIVERY, claimedAmount: 5000, evidence: "screenshot" });
    expect(result.status).toBe(CLAIM_STATUSES.APPROVED);
    expect(result.deductible).toBeCloseTo(5000 * DEDUCTIBLE_RATIO, 2);
    expect(result.payout).toBeCloseTo(5000 * (1 - DEDUCTIBLE_RATIO), 2);
  });

  test("caps payout at coverageAmount", () => {
    const result = fileClaim(policy, { event: COVERAGE_EVENTS.NON_DELIVERY, claimedAmount: 999_999, evidence: "proof" });
    expect(result.coverageApplied).toBe(policy.coverageAmount);
  });

  test("rejects claim against inactive policy", () => {
    const cancelled = { ...policy, status: "CANCELLED" };
    const result = fileClaim(cancelled, { event: COVERAGE_EVENTS.NON_DELIVERY, claimedAmount: 100, evidence: "proof" });
    expect(result.status).toBe(CLAIM_STATUSES.REJECTED);
  });

  describe("aggregate coverage limit (#1421)", () => {
    const claim = (claimedAmount, evidence = "proof") => ({
      event: COVERAGE_EVENTS.NON_DELIVERY, claimedAmount, evidence,
    });

    test("two claims that together exceed coverage pay only the remainder", () => {
      const first = fileClaim(policy, claim(9_000));
      expect(first.status).toBe(CLAIM_STATUSES.APPROVED);
      expect(first.coverageApplied).toBe(9_000);

      const second = fileClaim(policy, claim(5_000));
      expect(second.status).toBe(CLAIM_STATUSES.APPROVED);
      expect(second.coverageApplied).toBeCloseTo(1_000, 2);
      expect(second.payout).toBeCloseTo(1_000 * (1 - DEDUCTIBLE_RATIO), 2);
      expect(second.remainingCoverage).toBe(0);
    });

    test("tracks coverageUsed, paidTotal and the approved claims on the policy", () => {
      fileClaim(policy, claim(9_000));
      fileClaim(policy, claim(5_000));

      expect(policy.coverageUsed).toBe(policy.coverageAmount);
      expect(policy.paidTotal).toBeCloseTo(9_000 * (1 - DEDUCTIBLE_RATIO) + 1_000 * (1 - DEDUCTIBLE_RATIO), 2);
      expect(policy.claims).toHaveLength(2);
      expect(policy.claims.map((c) => c.coverageApplied)).toEqual([9_000, 1_000]);
    });

    test("marks the policy EXHAUSTED once the cap is reached", () => {
      fileClaim(policy, claim(policy.coverageAmount));
      expect(policy.status).toBe("EXHAUSTED");
    });

    test("rejects further claims on an exhausted policy", () => {
      fileClaim(policy, claim(policy.coverageAmount));
      const result = fileClaim(policy, claim(100));
      expect(result.status).toBe(CLAIM_STATUSES.REJECTED);
      expect(result.reason).toMatch(/exhausted/i);
      expect(result.payout).toBe(0);
      expect(policy.claims).toHaveLength(1);
    });

    test("repeated filings of the same claim never pay out more than the coverage amount", () => {
      let totalCovered = 0;
      for (let i = 0; i < 10; i++) {
        const result = fileClaim(policy, claim(policy.coverageAmount));
        if (result.status === CLAIM_STATUSES.APPROVED) totalCovered += result.coverageApplied;
      }
      expect(totalCovered).toBe(policy.coverageAmount);
      expect(policy.coverageUsed).toBeLessThanOrEqual(policy.coverageAmount);
      expect(policy.paidTotal).toBeLessThanOrEqual(policy.coverageAmount);
    });

    test("pending and rejected claims do not consume coverage or get recorded", () => {
      fileClaim(policy, claim(3_000, ""));
      fileClaim(policy, { event: COVERAGE_EVENTS.FRAUD, claimedAmount: 3_000, evidence: "proof" });

      expect(policy.coverageUsed).toBe(0);
      expect(policy.claims).toEqual([]);
      expect(policy.status).toBe("ACTIVE");

      const full = fileClaim(policy, claim(policy.coverageAmount));
      expect(full.coverageApplied).toBe(policy.coverageAmount);
    });

    test("a policy without tracking fields (legacy object) is treated as having no coverage used", () => {
      const legacy = { ...policy, coverageUsed: undefined, paidTotal: undefined, claims: undefined };
      const result = fileClaim(legacy, claim(4_000));
      expect(result.status).toBe(CLAIM_STATUSES.APPROVED);
      expect(legacy.claims).toHaveLength(1);
    });
  });
});

// ── #876: dispute-resolution → insurance payout integration ───────────────────

const withRuling = (result, eventId = "evt-ruling-1") => ({
  ...result,
  rulingRef: { eventId, swapId: result.swapId },
});

describe("evaluateDisputePayout", () => {
  const buildPolicy = (overrides = {}) =>
    issuePolicy({
      swapId: "swap-dispute-1",
      policyType: POLICY_TYPES.STANDARD,
      swapValue: 10_000,
      buyerId: "buyer-1",
      ...overrides,
    });

  const resolveOneDispute = (policy, resolution) => {
    const dispute = { swapId: policy.swapId, state: "OPEN", amount: policy.coverageAmount };
    return resolveBatchDisputes([dispute], [resolution]).results[0];
  };

  test("full dispute → payout flow: RELEASE against the buyer triggers an approved claim", () => {
    const policy = buildPolicy();
    const resolution = withRuling(resolveOneDispute(policy, { type: RESOLUTION_TYPES.RELEASE }));

    const outcome = evaluateDisputePayout(policy, resolution);

    expect(outcome.triggered).toBe(true);
    expect(outcome.shortfall).toBe(10_000);
    expect(outcome.claim.status).toBe(CLAIM_STATUSES.APPROVED);
    expect(outcome.claim.coverageApplied).toBe(policy.coverageAmount);
  });

  test("REFUND resolution does not trigger a payout (buyer already made whole via escrow)", () => {
    const policy = buildPolicy();
    const resolution = withRuling(resolveOneDispute(policy, { type: RESOLUTION_TYPES.REFUND }));

    const outcome = evaluateDisputePayout(policy, resolution);

    expect(outcome.triggered).toBe(false);
    expect(outcome.reason).toMatch(/no payout needed/i);
  });

  test("ESCALATE resolution does not trigger a payout (no final ruling yet)", () => {
    const policy = buildPolicy();
    const resolution = withRuling(resolveOneDispute(policy, { type: RESOLUTION_TYPES.ESCALATE }));

    const outcome = evaluateDisputePayout(policy, resolution);

    expect(outcome.triggered).toBe(false);
    expect(outcome.reason).toMatch(/ESCALATED/);
  });

  test("SPLIT resolution triggers a payout for only the buyer's shortfall", () => {
    const policy = buildPolicy();
    const resolution = withRuling(
      resolveOneDispute(policy, { type: RESOLUTION_TYPES.SPLIT, splitRatio: 0.3 }) // buyer keeps 30%, 70% shortfall
    );

    const outcome = evaluateDisputePayout(policy, resolution);

    expect(outcome.triggered).toBe(true);
    expect(outcome.shortfall).toBeCloseTo(7_000);
    expect(outcome.claim.status).toBe(CLAIM_STATUSES.APPROVED);
  });

  test("does not trigger when the resolution concerns a different swap", () => {
    const policy = buildPolicy();
    const outcome = evaluateDisputePayout(policy, {
      swapId: "other-swap",
      newState: "RESOLVED",
      resolutionType: RESOLUTION_TYPES.RELEASE,
      initiatorAmount: 0,
      counterpartyAmount: 10_000,
      rulingRef: { eventId: "evt-1", swapId: "other-swap" },
    });
    expect(outcome.triggered).toBe(false);
    expect(outcome.reason).toMatch(/does not concern this policy/i);
  });

  test("does not trigger against an inactive policy", () => {
    const policy = { ...buildPolicy(), status: "CANCELLED" };
    const outcome = evaluateDisputePayout(policy, {
      swapId: policy.swapId,
      newState: "RESOLVED",
      resolutionType: RESOLUTION_TYPES.RELEASE,
      initiatorAmount: 0,
      counterpartyAmount: 10_000,
      rulingRef: { eventId: "evt-1", swapId: policy.swapId },
    });
    expect(outcome.triggered).toBe(false);
    expect(outcome.reason).toMatch(/not active/i);
  });

  describe("arbitration ruling reference (#1422)", () => {
    const resolvedRelease = (policy, rulingRef, amount = 10_000) => ({
      swapId: policy.swapId,
      newState: "RESOLVED",
      resolutionType: RESOLUTION_TYPES.RELEASE,
      initiatorAmount: 0,
      counterpartyAmount: amount,
      rulingRef,
    });

    test("rejects a payout when the ruling reference is missing", () => {
      const policy = buildPolicy();
      const outcome = evaluateDisputePayout(policy, resolvedRelease(policy, undefined));

      expect(outcome.triggered).toBe(false);
      expect(outcome.reason).toMatch(/missing verifiable arbitration ruling reference/i);
      expect(outcome.claim).toBeUndefined();
      expect(policy.claims).toEqual([]);
    });

    test("a second resolved dispute on the same policy cannot exceed the coverage limit", () => {
      const policy = buildPolicy();
      const first = evaluateDisputePayout(policy, resolvedRelease(policy, { eventId: "evt-a", swapId: policy.swapId }));
      const second = evaluateDisputePayout(policy, resolvedRelease(policy, { eventId: "evt-b", swapId: policy.swapId }));

      expect(first.claim.status).toBe(CLAIM_STATUSES.APPROVED);
      expect(policy.status).toBe("EXHAUSTED");
      expect(second.triggered).toBe(false);
      expect(second.reason).toMatch(/not active/i);
      expect(policy.coverageUsed).toBe(policy.coverageAmount);
      expect(policy.claims).toHaveLength(1);
    });

    test("rejects a ruling reference with a blank eventId", () => {
      const policy = buildPolicy();
      const outcome = evaluateDisputePayout(policy, resolvedRelease(policy, { eventId: "   ", swapId: policy.swapId }));

      expect(outcome.triggered).toBe(false);
      expect(outcome.reason).toMatch(/missing verifiable arbitration ruling reference/i);
    });

    test("rejects a ruling reference that belongs to a different swap", () => {
      const policy = buildPolicy();
      const outcome = evaluateDisputePayout(policy, resolvedRelease(policy, { eventId: "evt-9", swapId: "swap-other" }));

      expect(outcome.triggered).toBe(false);
      expect(outcome.reason).toMatch(/does not match this policy's swap/i);
      expect(outcome.claim).toBeUndefined();
    });

    test("routes a shortfall above the threshold to manual review without consuming coverage", () => {
      const policy = buildPolicy({ swapValue: 100_000 });
      const outcome = evaluateDisputePayout(policy, resolvedRelease(policy, { eventId: "evt-42", swapId: policy.swapId }, 100_000));

      expect(outcome.triggered).toBe(true);
      expect(outcome.shortfall).toBe(100_000);
      expect(outcome.claim.status).toBe(CLAIM_STATUSES.MANUAL_REVIEW);
      expect(outcome.claim.payout).toBe(0);
      expect(outcome.claim.rulingEventId).toBe("evt-42");
    });

    test("a shortfall exactly at the default threshold is still auto-approved", () => {
      const policy = buildPolicy({ swapValue: 50_000 });
      const outcome = evaluateDisputePayout(policy, resolvedRelease(policy, { eventId: "evt-7", swapId: policy.swapId }, 50_000));

      expect(outcome.shortfall).toBe(50_000);
      expect(outcome.claim.status).toBe(CLAIM_STATUSES.APPROVED);
    });

    test("manualReviewThreshold option overrides the default", () => {
      const policy = buildPolicy();
      const outcome = evaluateDisputePayout(
        policy,
        resolvedRelease(policy, { eventId: "evt-8", swapId: policy.swapId }),
        { manualReviewThreshold: 5_000 }
      );

      expect(outcome.claim.status).toBe(CLAIM_STATUSES.MANUAL_REVIEW);
    });
  });
});

describe("processDisputeResolutions", () => {
  test("applies a batch of dispute resolutions across multiple policies by swapId", () => {
    const policyA = issuePolicy({ swapId: "swap-a", policyType: POLICY_TYPES.PREMIUM, swapValue: 5_000, buyerId: "b1" });
    const policyB = issuePolicy({ swapId: "swap-b", policyType: POLICY_TYPES.PREMIUM, swapValue: 8_000, buyerId: "b2" });

    const disputes = [
      { swapId: "swap-a", state: "OPEN", amount: 5_000 },
      { swapId: "swap-b", state: "OPEN", amount: 8_000 },
    ];
    const { results } = resolveBatchDisputes(disputes, [
      { type: RESOLUTION_TYPES.RELEASE },
      { type: RESOLUTION_TYPES.REFUND },
    ]);

    const outcomes = processDisputeResolutions([policyA, policyB], results.map((r) => withRuling(r)));

    expect(outcomes).toHaveLength(2);
    expect(outcomes[0].swapId).toBe("swap-a");
    expect(outcomes[0].triggered).toBe(true);
    expect(outcomes[1].swapId).toBe("swap-b");
    expect(outcomes[1].triggered).toBe(false);
  });

  test("reports no policy found for a swap with no matching policy", () => {
    const outcomes = processDisputeResolutions([], [
      {
        swapId: "orphan-swap",
        newState: "RESOLVED",
        resolutionType: RESOLUTION_TYPES.RELEASE,
        initiatorAmount: 0,
        counterpartyAmount: 100,
        rulingRef: { eventId: "evt-1", swapId: "orphan-swap" },
      },
    ]);
    expect(outcomes[0].triggered).toBe(false);
    expect(outcomes[0].reason).toMatch(/no insurance policy found/i);
  });

  test("matches swap IDs across string and numeric types (#1426)", () => {
    const numericPolicy = issuePolicy({ swapId: 42, policyType: POLICY_TYPES.STANDARD, swapValue: 4_000, buyerId: "b1" });
    const resolution = {
      swapId: "42",
      newState: "RESOLVED",
      resolutionType: RESOLUTION_TYPES.RELEASE,
      initiatorAmount: 0,
      counterpartyAmount: 4_000,
    };

    const [outcome] = processDisputeResolutions([numericPolicy], [resolution]);
    expect(outcome.swapId).toBe("42");
    expect(outcome.triggered).toBe(true);
    expect(outcome.shortfall).toBe(4_000);

    const direct = evaluateDisputePayout(numericPolicy, resolution);
    expect(direct.triggered).toBe(true);
    expect(direct.reason).toBeUndefined();
  });
});

describe("evaluateDisputePayout with unknown amounts (#1425)", () => {
  const policy = issuePolicy({
    swapId: "swap-null-1",
    policyType: POLICY_TYPES.STANDARD,
    swapValue: 10_000,
    buyerId: "buyer-1",
  });
  const resolved = (overrides) => ({
    swapId: policy.swapId,
    newState: "RESOLVED",
    resolutionType: "RELEASE",
    initiatorAmount: null,
    counterpartyAmount: null,
    ...overrides,
  });

  test("records the swap value on issued policies", () => {
    expect(policy.swapValue).toBe(10_000);
  });

  test("RELEASE with both amounts unknown treats the full swap value as the shortfall", () => {
    const outcome = evaluateDisputePayout(policy, resolved({ resolutionType: "RELEASE" }));

    expect(outcome.triggered).toBe(true);
    expect(outcome.shortfall).toBe(10_000);
    expect(outcome.claim.status).toBe(CLAIM_STATUSES.APPROVED);
  });

  test("RELEASE with unknown amounts rejects when the policy has no swap value", () => {
    const legacyPolicy = { ...policy };
    delete legacyPolicy.swapValue;
    const outcome = evaluateDisputePayout(legacyPolicy, resolved({ resolutionType: "RELEASE" }));

    expect(outcome.triggered).toBe(false);
    expect(outcome.reason).toMatch(/swap value/i);
  });

  test("REFUND with unknown amounts still means the buyer is whole", () => {
    const outcome = evaluateDisputePayout(policy, resolved({ resolutionType: "REFUND" }));

    expect(outcome.triggered).toBe(false);
    expect(outcome.reason).toMatch(/no payout needed/i);
  });

  test("SPLIT with an unknown amount is rejected as incomplete, not treated as zero", () => {
    const outcome = evaluateDisputePayout(
      policy,
      resolved({ resolutionType: "SPLIT", initiatorAmount: 3_000, counterpartyAmount: null })
    );

    expect(outcome.triggered).toBe(false);
    expect(outcome.reason).toMatch(/incomplete/i);
  });
});
