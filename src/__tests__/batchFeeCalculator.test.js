const {
  calculateBatchFees,
  getTierRate,
  BASE_FEE_PER_SWAP,
  MAX_BATCH_SIZE,
  MIN_OVERRIDE_FEE_BPS,
  MAX_OVERRIDE_FEE_BPS
} = require('../batch/batchFeeCalculator');

describe('getTierRate', () => {
  test('returns default 30bps for low volume', () => {
    expect(getTierRate(0)).toBe(30);
    expect(getTierRate(9999)).toBe(30);
  });
  test('returns 25bps at 10k threshold', () => {
    expect(getTierRate(10_000)).toBe(25);
  });
  test('returns 15bps at institutional threshold', () => {
    expect(getTierRate(1_000_000)).toBe(15);
  });
});

describe('calculateBatchFees — validation', () => {
  test('throws on empty array', () => {
    expect(() => calculateBatchFees([])).toThrow(TypeError);
  });
  test('throws on non-array', () => {
    expect(() => calculateBatchFees(null)).toThrow(TypeError);
  });
  test('throws on batch size > MAX_BATCH_SIZE', () => {
    const big = Array.from({ length: MAX_BATCH_SIZE + 1 }, () => ({
      amount: 1,
      value: 100
    }));
    expect(() => calculateBatchFees(big)).toThrow(RangeError);
  });
  test('throws on negative amount', () => {
    expect(() => calculateBatchFees([{ amount: -1, value: 100 }])).toThrow(
      RangeError
    );
  });
  test('throws on zero value', () => {
    expect(() => calculateBatchFees([{ amount: 1, value: 0 }])).toThrow(
      RangeError
    );
  });
  test('throws RangeError on negative overrideFeeBps (prevents protocol-funded rebates)', () => {
    const valid = [{ amount: 1, value: 1000 }];
    expect(() => calculateBatchFees(valid, { overrideFeeBps: -1 })).toThrow(
      RangeError
    );
    expect(() => calculateBatchFees(valid, { overrideFeeBps: -0.01 })).toThrow(
      RangeError
    );
    expect(() => calculateBatchFees(valid, { overrideFeeBps: -500 })).toThrow(
      RangeError
    );
  });
  test('throws RangeError on over-range overrideFeeBps (> MAX_OVERRIDE_FEE_BPS)', () => {
    const valid = [{ amount: 1, value: 1000 }];
    expect(() =>
      calculateBatchFees(valid, { overrideFeeBps: MAX_OVERRIDE_FEE_BPS + 1 })
    ).toThrow(RangeError);
    expect(() =>
      calculateBatchFees(valid, { overrideFeeBps: 10_000.01 })
    ).toThrow(RangeError);
    expect(() => calculateBatchFees(valid, { overrideFeeBps: 50_000 })).toThrow(
      RangeError
    );
  });
  test('throws TypeError on non-finite or non-numeric overrideFeeBps', () => {
    const valid = [{ amount: 1, value: 1000 }];
    expect(() => calculateBatchFees(valid, { overrideFeeBps: NaN })).toThrow(
      TypeError
    );
    expect(() =>
      calculateBatchFees(valid, { overrideFeeBps: Infinity })
    ).toThrow(TypeError);
    expect(() =>
      calculateBatchFees(valid, { overrideFeeBps: -Infinity })
    ).toThrow(TypeError);
    expect(() => calculateBatchFees(valid, { overrideFeeBps: '10' })).toThrow(
      TypeError
    );
  });
  test('accepts boundary overrideFeeBps values (0 and MAX_OVERRIDE_FEE_BPS)', () => {
    const valid = [{ amount: 1, value: 1000 }];
    const zeroRate = calculateBatchFees(valid, {
      overrideFeeBps: MIN_OVERRIDE_FEE_BPS,
      applyBatchDiscount: false
    });
    expect(zeroRate.effectiveFeeBps).toBe(0);
    expect(zeroRate.totalGrossFee).toBeCloseTo(BASE_FEE_PER_SWAP, 8);

    const maxRate = calculateBatchFees(valid, {
      overrideFeeBps: MAX_OVERRIDE_FEE_BPS,
      applyBatchDiscount: false
    });
    expect(maxRate.effectiveFeeBps).toBe(10_000);
    expect(maxRate.totalGrossFee).toBeCloseTo(1000 + BASE_FEE_PER_SWAP, 8);
  });
});

describe('calculateBatchFees — fee maths', () => {
  const swaps = [
    { id: 'a', amount: 10, value: 1000 },
    { id: 'b', amount: 5, value: 500 }
  ];

  test('returns correct batch size and total volume', () => {
    const result = calculateBatchFees(swaps);
    expect(result.batchSize).toBe(2);
    expect(result.totalVolume).toBeCloseTo(1500);
  });

  test('netFee < grossFee when batch discount applied', () => {
    const result = calculateBatchFees(swaps);
    result.swapFees.forEach((f) => {
      expect(f.netFee).toBeLessThan(f.grossFee);
    });
  });

  test('protocolFee + lpFee === netFee for each swap', () => {
    const result = calculateBatchFees(swaps);
    result.swapFees.forEach((f) => {
      expect(f.protocolFee + f.lpFee).toBeCloseTo(f.netFee, 6);
    });
  });

  test('totals match sum of individual swap fees', () => {
    const result = calculateBatchFees(swaps);
    const sumNet = result.swapFees.reduce((s, f) => s + f.netFee, 0);
    expect(result.totalNetFee).toBeCloseTo(sumNet, 6);
  });

  test('overrideFeeBps is respected', () => {
    const result = calculateBatchFees(swaps, { overrideFeeBps: 10 });
    expect(result.effectiveFeeBps).toBe(10);
  });

  test('no discount when applyBatchDiscount=false', () => {
    const result = calculateBatchFees(swaps, { applyBatchDiscount: false });
    result.swapFees.forEach((f) => expect(f.discountAmount).toBe(0));
  });

  test('uses lower tier for high-volume batch', () => {
    const bigSwaps = [{ amount: 1, value: 1_000_000 }];
    const result = calculateBatchFees(bigSwaps);
    expect(result.effectiveFeeBps).toBe(15);
  });
});
