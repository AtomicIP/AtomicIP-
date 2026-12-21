const {
  calculateBatchFees,
  getTierRate,
  FEE_TIERS,
  BASE_FEE_PER_SWAP,
  MAX_BATCH_SIZE,
  MAX_OVERRIDE_FEE_BPS,
} = require("../batch/batchFeeCalculator");

describe("getTierRate", () => {
  test("returns default 30bps for low volume", () => {
    expect(getTierRate(0)).toBe(30);
    expect(getTierRate(9999)).toBe(30);
  });
  test("returns 25bps at 10k threshold", () => {
    expect(getTierRate(10_000)).toBe(25);
  });
  test("returns 15bps at institutional threshold", () => {
    expect(getTierRate(1_000_000)).toBe(15);
  });
});

describe("calculateBatchFees — validation", () => {
  test("throws on empty array", () => {
    expect(() => calculateBatchFees([])).toThrow(TypeError);
  });
  test("throws on non-array", () => {
    expect(() => calculateBatchFees(null)).toThrow(TypeError);
  });
  test("throws on batch size > MAX_BATCH_SIZE", () => {
    const big = Array.from({ length: MAX_BATCH_SIZE + 1 }, (_, i) => ({ amount: 1, value: 100 }));
    expect(() => calculateBatchFees(big)).toThrow(RangeError);
  });
  test("throws on negative amount", () => {
    expect(() => calculateBatchFees([{ amount: -1, value: 100 }])).toThrow(RangeError);
  });
  test("throws on zero value", () => {
    expect(() => calculateBatchFees([{ amount: 1, value: 0 }])).toThrow(RangeError);
  });
});

describe("#1443 — overrideFeeBps range", () => {
  const swaps = [{ amount: 1, value: 1000 }];

  test("documents the range as 0 to the highest tier rate", () => {
    expect(MAX_OVERRIDE_FEE_BPS).toBe(Math.max(...FEE_TIERS.map((t) => t.bps)));
  });

  test.each([0, MAX_OVERRIDE_FEE_BPS])("accepts boundary value %p", (bps) => {
    expect(calculateBatchFees(swaps, { overrideFeeBps: bps }).effectiveFeeBps).toBe(bps);
  });

  test.each([-1, -30, MAX_OVERRIDE_FEE_BPS + 1, 10_000])("rejects out-of-range value %p", (bps) => {
    expect(() => calculateBatchFees(swaps, { overrideFeeBps: bps })).toThrow(RangeError);
  });

  test.each([NaN, Infinity, -Infinity, "10", true])("rejects non-finite or non-numeric value %p", (bps) => {
    expect(() => calculateBatchFees(swaps, { overrideFeeBps: bps })).toThrow(RangeError);
  });

  test("a negative override never produces a negative fee", () => {
    expect(() => calculateBatchFees(swaps, { overrideFeeBps: -5 })).toThrow(RangeError);
  });

  test("null and undefined fall back to the tier rate", () => {
    expect(calculateBatchFees(swaps, { overrideFeeBps: undefined }).effectiveFeeBps).toBe(30);
    expect(calculateBatchFees(swaps, { overrideFeeBps: null }).effectiveFeeBps).toBe(30);
  });
});

describe("calculateBatchFees — fee maths", () => {
  const swaps = [
    { id: "a", amount: 10, value: 1000 },
    { id: "b", amount: 5,  value: 500  },
  ];

  test("returns correct batch size and total volume", () => {
    const result = calculateBatchFees(swaps);
    expect(result.batchSize).toBe(2);
    expect(result.totalVolume).toBeCloseTo(1500);
  });

  test("netFee < grossFee when batch discount applied", () => {
    const result = calculateBatchFees(swaps);
    result.swapFees.forEach((f) => {
      expect(f.netFee).toBeLessThan(f.grossFee);
    });
  });

  test("protocolFee + lpFee === netFee for each swap", () => {
    const result = calculateBatchFees(swaps);
    result.swapFees.forEach((f) => {
      expect(f.protocolFee + f.lpFee).toBeCloseTo(f.netFee, 6);
    });
  });

  test("totals match sum of individual swap fees", () => {
    const result = calculateBatchFees(swaps);
    const sumNet = result.swapFees.reduce((s, f) => s + f.netFee, 0);
    expect(result.totalNetFee).toBeCloseTo(sumNet, 6);
  });

  test("overrideFeeBps is respected", () => {
    const result = calculateBatchFees(swaps, { overrideFeeBps: 10 });
    expect(result.effectiveFeeBps).toBe(10);
  });

  test("no discount when applyBatchDiscount=false", () => {
    const result = calculateBatchFees(swaps, { applyBatchDiscount: false });
    result.swapFees.forEach((f) => expect(f.discountAmount).toBe(0));
  });

  test("uses lower tier for high-volume batch", () => {
    const bigSwaps = [{ amount: 1, value: 1_000_000 }];
    const result = calculateBatchFees(bigSwaps);
    expect(result.effectiveFeeBps).toBe(15);
  });
});

describe("calculateBatchFees — reconciliation (#1458)", () => {
  // Deterministic batch of 100 swaps with awkward values so that the
  // unrounded fee parts land on 9+ decimal places.
  const batch = Array.from({ length: 100 }, (_, i) => ({
    id: `swap-${i}`,
    amount: 1 + (i % 7),
    value: 0.37 + i * 1.91234567,
  }));

  test("protocolFee + lpFee equals netFee exactly for every swap", () => {
    const result = calculateBatchFees(batch);
    for (const f of result.swapFees) {
      expect(+(f.protocolFee + f.lpFee).toFixed(8)).toBe(f.netFee);
    }
  });

  test("treasury and LP totals reconcile to the net fee across 100 swaps", () => {
    const result = calculateBatchFees(batch);
    const split = result.totalProtocolFee + result.totalLpFee;
    // Each swap reconciles exactly, so the batch-level drift is only float summation noise.
    expect(Math.abs(split - result.totalNetFee)).toBeLessThan(1e-7);
  });

  test("each split part is a value already rounded to 8 decimals", () => {
    const result = calculateBatchFees(batch);
    for (const f of result.swapFees) {
      expect(f.protocolFee).toBe(+f.protocolFee.toFixed(8));
      expect(f.lpFee).toBe(+f.lpFee.toFixed(8));
    }
  });
});
