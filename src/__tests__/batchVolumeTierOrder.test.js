'use strict';

// Regression tests for #1440: volume-tier lookup must not depend on tier order.

const {
  resolveVolumeTierDiscount,
  calculateBatchPrices,
  DEFAULT_VOLUME_TIERS
} = require('../batch/batchPricing');

const UNSORTED = [
  { minCount: 10, discountBps: 100 },
  { minCount: 1, discountBps: 0 }
];

describe('#1440 — volume tier resolution is independent of tier order', () => {
  test('unsorted custom tiers: 12 swaps get the 10-swap tier discount', () => {
    expect(resolveVolumeTierDiscount(12, UNSORTED)).toBe(100);
  });

  test('unsorted custom tiers: 5 swaps get the 1-swap tier discount', () => {
    expect(resolveVolumeTierDiscount(5, UNSORTED)).toBe(0);
  });

  test('the same tiers in ascending order give the same answer for every count', () => {
    const sorted = [...UNSORTED].sort((a, b) => a.minCount - b.minCount);
    for (let count = 1; count <= 30; count++) {
      expect(resolveVolumeTierDiscount(count, UNSORTED)).toBe(
        resolveVolumeTierDiscount(count, sorted)
      );
    }
  });

  test('a count below every tier minimum gets no discount', () => {
    expect(resolveVolumeTierDiscount(0, UNSORTED)).toBe(0);
    expect(
      resolveVolumeTierDiscount(3, [{ minCount: 5, discountBps: 50 }])
    ).toBe(0);
  });

  test('the highest reached tier wins when tiers are given in reverse order', () => {
    const reversed = [
      { minCount: 50, discountBps: 300 },
      { minCount: 25, discountBps: 200 },
      { minCount: 10, discountBps: 100 },
      { minCount: 5, discountBps: 50 },
      { minCount: 1, discountBps: 0 }
    ];
    expect(resolveVolumeTierDiscount(12, reversed)).toBe(100);
    expect(resolveVolumeTierDiscount(30, reversed)).toBe(200);
    expect(resolveVolumeTierDiscount(60, reversed)).toBe(300);
  });

  test('the default tier table still resolves as before', () => {
    expect(resolveVolumeTierDiscount(1, DEFAULT_VOLUME_TIERS)).toBe(0);
    expect(resolveVolumeTierDiscount(12, DEFAULT_VOLUME_TIERS)).toBe(100);
    expect(resolveVolumeTierDiscount(50, DEFAULT_VOLUME_TIERS)).toBe(300);
  });

  test('calculateBatchPrices applies the correct discount with unsorted custom tiers', () => {
    const swaps = Array.from({ length: 12 }, (_, i) => ({
      swapId: `s${i}`,
      basePrice: 1000
    }));
    const result = calculateBatchPrices(swaps, { volumeTiers: UNSORTED });

    expect(result.volumeDiscountBps).toBe(100);
    expect(result.prices.every((p) => p.finalPrice === 990)).toBe(true);
  });

  test("does not mutate the caller's tier table", () => {
    const tiers = [
      { minCount: 10, discountBps: 100 },
      { minCount: 1, discountBps: 0 }
    ];
    const snapshot = JSON.stringify(tiers);
    resolveVolumeTierDiscount(12, tiers);
    expect(JSON.stringify(tiers)).toBe(snapshot);
  });
});
