const {
  processBatchPartialPayments,
  applyPartialPayment,
  calculateRemainingInstallments,
  batchPaymentSummary,
  remainingBalance,
  installmentAmount,
  MAX_BATCH_SIZE,
} = require("../batch/batchPartialPayment");

const swap = (swapId, totalPrice, paidAmount = 0) => ({ swapId, totalPrice, paidAmount });

describe("batch partial payment — validation", () => {
  test("rejects an empty batch", () => {
    expect(() => processBatchPartialPayments([], 100)).toThrow(TypeError);
  });

  test("rejects a batch over MAX_BATCH_SIZE", () => {
    const swaps = Array.from({ length: MAX_BATCH_SIZE + 1 }, (_, i) => swap(`s${i}`, 1));
    expect(() => processBatchPartialPayments(swaps, MAX_BATCH_SIZE + 1)).toThrow(RangeError);
  });

  test("accepts a batch exactly at MAX_BATCH_SIZE", () => {
    const swaps = Array.from({ length: MAX_BATCH_SIZE }, (_, i) => swap(`s${i}`, 1));
    const result = processBatchPartialPayments(swaps, MAX_BATCH_SIZE);
    expect(result.batchSize).toBe(MAX_BATCH_SIZE);
    expect(result.completedCount).toBe(MAX_BATCH_SIZE);
  });

  test("rejects invalid payment balances", () => {
    expect(() => processBatchPartialPayments([swap("s1", 100)], -1)).toThrow(RangeError);
    expect(() => applyPartialPayment(swap("s1", 100), 0)).toThrow(RangeError);
  });
});

describe("applyPartialPayment", () => {
  test("fully applies an exact payment", () => {
    expect(applyPartialPayment(swap("exact", 100, 25), 75)).toEqual({
      swapId: "exact",
      appliedAmount: 75,
      newPaidAmount: 100,
      remaining: 0,
      status: "COMPLETED",
    });
  });

  test("leaves a swap pending for an under-payment", () => {
    expect(applyPartialPayment(swap("under", 100, 20), 30)).toEqual({
      swapId: "under",
      appliedAmount: 30,
      newPaidAmount: 50,
      remaining: 50,
      status: "PENDING",
    });
  });

  test("caps an over-payment at the amount owed", () => {
    expect(applyPartialPayment(swap("over", 100, 20), 200)).toEqual({
      swapId: "over",
      appliedAmount: 80,
      newPaidAmount: 100,
      remaining: 0,
      status: "COMPLETED",
    });
  });
});

describe("processBatchPartialPayments", () => {
  test("allocates exact, under-, and over-payment cases in order", () => {
    const result = processBatchPartialPayments(
      [swap("first", 100), swap("second", 50, 20), swap("third", 60)],
      180
    );

    expect(result.outcomes).toEqual([
      { swapId: "first", appliedAmount: 100, newPaidAmount: 100, remaining: 0, status: "COMPLETED" },
      { swapId: "second", appliedAmount: 30, newPaidAmount: 50, remaining: 0, status: "COMPLETED" },
      { swapId: "third", appliedAmount: 50, newPaidAmount: 50, remaining: 10, status: "PENDING" },
    ]);
    expect(result.totalApplied).toBe(180);
    expect(result.remainingBalance).toBe(0);
    expect(result.completedCount).toBe(2);
    expect(result.partialCount).toBe(1);
  });

  test("skips swaps after the available balance is exhausted", () => {
    const result = processBatchPartialPayments([swap("a", 100), swap("b", 100)], 100);

    expect(result.outcomes[0].status).toBe("COMPLETED");
    expect(result.outcomes[1]).toEqual({
      swapId: "b",
      appliedAmount: 0,
      newPaidAmount: 0,
      remaining: 100,
      status: "SKIPPED",
    });
    expect(result.skippedCount).toBe(1);
  });

  test("strict mode skips a swap that cannot be fully paid", () => {
    const result = processBatchPartialPayments([swap("strict", 100)], 40, { allowPartial: false });
    expect(result.outcomes[0].status).toBe("SKIPPED");
    expect(result.totalApplied).toBe(0);
    expect(result.remainingBalance).toBe(40);
  });
});

describe("#1444 — exact completion in integer minor units", () => {
  test("regression: 0.9 total paid as 0.2 then 0.7 completes (90 total, 20 then 70 minor units)", () => {
    // Float arithmetic left 1.1102230246251565e-16 owed and status PENDING.
    const first = applyPartialPayment(swap("reproduced", 90, 0), 20);
    expect(first).toMatchObject({ newPaidAmount: 20, remaining: 70, status: "PENDING" });

    const final = applyPartialPayment(swap("reproduced", 90, 20), 70);
    expect(final).toEqual({
      swapId: "reproduced",
      appliedAmount: 70,
      newPaidAmount: 90,
      remaining: 0,
      status: "COMPLETED",
    });
  });

  test("same case at 7-decimal stroop precision completes exactly", () => {
    const final = applyPartialPayment(swap("stroops", 9_000_000, 2_000_000), 7_000_000);
    expect(final.remaining).toBe(0);
    expect(final.status).toBe("COMPLETED");
  });

  test("batch run completes the reproduced case with no residual", () => {
    const result = processBatchPartialPayments([swap("reproduced", 90, 20)], 70);
    expect(result.outcomes[0]).toMatchObject({ remaining: 0, status: "COMPLETED" });
    expect(result.remainingBalance).toBe(0);
  });

  test("rejects fractional amounts instead of comparing floats", () => {
    expect(() => applyPartialPayment(swap("f", 0.9, 0.2), 0.7)).toThrow(RangeError);
    expect(() => applyPartialPayment(swap("f", 90, 0), 0.5)).toThrow(/integer in minor units/);
    expect(() => processBatchPartialPayments([swap("f", 90, 0)], 10.5)).toThrow(RangeError);
    expect(() => calculateRemainingInstallments([swap("f", 90)], 2.5)).toThrow(RangeError);
  });

  test("installment ceilings are exact for large amounts", () => {
    expect(installmentAmount(swap("big", 9_007_199_254_740_991), 2)).toBe(4_503_599_627_370_496);
  });
});

describe("partial payment helpers", () => {
  test("calculates remaining installments using ceiling arithmetic", () => {
    expect(calculateRemainingInstallments([swap("installments", 100, 15)], 30)).toEqual([
      { swapId: "installments", installmentsRemaining: 3, nextPaymentAmount: 30, owed: 85 },
    ]);
    expect(installmentAmount(swap("installment", 100), 3)).toBe(34);
  });

  test("summarizes total value, paid amount, and completion", () => {
    const result = batchPaymentSummary([swap("done", 100, 100), swap("open", 300, 75)]);

    expect(result).toMatchObject({
      batchSize: 2,
      totalValue: 400,
      totalPaid: 175,
      totalOwed: 225,
      completionPct: 43.75,
    });
    expect(result.swapSummaries).toEqual([
      expect.objectContaining({ swapId: "done", owed: 0, status: "COMPLETED" }),
      expect.objectContaining({ swapId: "open", owed: 225, status: "PENDING" }),
    ]);
    expect(remainingBalance(swap("open", 300, 75))).toBe(225);
  });
});
