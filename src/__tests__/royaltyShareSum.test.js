'use strict';

// Regression tests for #1438: beneficiary shares must sum to exactly 10 000 bps,
// otherwise the royalty pool is overpaid.

const {
  computeRoyaltyPayouts,
  BPS_DENOM
} = require('../royalty/royaltyCalculation');
const { calculateRoyalty } = require('../royalty/swapRoyaltyTracker');
const {
  distributeBatchRoyalties
} = require('../batch/batchRoyaltyDistributor');

const OVERSHARED = [
  { id: 'ben-a', shareBps: 5000 },
  { id: 'ben-b', shareBps: 5001 }
];

describe('#1438 — shares must sum to exactly BPS_DENOM', () => {
  test('computeRoyaltyPayouts rejects shares 5000 + 5001', () => {
    expect(() => computeRoyaltyPayouts(100_000, 3000, OVERSHARED)).toThrow(
      RangeError
    );
  });

  test('computeRoyaltyPayouts rejects shares that fall short', () => {
    expect(() =>
      computeRoyaltyPayouts(100_000, 3000, [
        { id: 'ben-a', shareBps: 5000 },
        { id: 'ben-b', shareBps: 4999 }
      ])
    ).toThrow(RangeError);
  });

  test('swapRoyaltyTracker rejects shares 5000 + 5001', () => {
    expect(() =>
      calculateRoyalty(
        { assetId: 'asset-1', rateBps: 3000, beneficiaries: OVERSHARED },
        100_000
      )
    ).toThrow(RangeError);
  });

  test('batchRoyaltyDistributor rejects shares 5000 + 5001 in a batch', () => {
    const result = distributeBatchRoyalties([
      {
        swapId: 'swap-over',
        salePrice: 100_000,
        royaltyConfig: {
          assetId: 'asset-1',
          rateBps: 3000,
          beneficiaries: OVERSHARED
        }
      },
      {
        swapId: 'swap-ok',
        salePrice: 100_000,
        royaltyConfig: {
          assetId: 'asset-1',
          rateBps: 3000,
          beneficiaries: [
            { id: 'ben-a', shareBps: 5000 },
            { id: 'ben-b', shareBps: 5000 }
          ]
        }
      }
    ]);

    expect(result.failed).toBe(1);
    expect(result.errors[0].swapId).toBe('swap-over');
    expect(result.processed).toBe(1);
  });

  test('the reported case no longer overpays: 30 000 royalty is never split into 30 003', () => {
    // Exact shares summing to 10 000 must distribute exactly the royalty owed.
    const result = computeRoyaltyPayouts(100_000, 3000, [
      { id: 'ben-a', shareBps: 5000 },
      { id: 'ben-b', shareBps: 5000 }
    ]);

    expect(result.totalRoyalty).toBe(30_000);
    expect(result.payouts.reduce((s, p) => s + p.amount, 0)).toBe(30_000);
  });

  test('exact splits distribute exactly totalRoyalty across many prices and splits', () => {
    const splits = [
      [10_000],
      [5_000, 5_000],
      [3_333, 3_333, 3_334],
      [1, 9_999],
      [2_500, 2_500, 2_500, 2_500]
    ];

    for (const shares of splits) {
      const beneficiaries = shares.map((shareBps, i) => ({
        id: `ben-${i}`,
        shareBps
      }));
      for (let salePrice = 1; salePrice <= 2_000; salePrice += 37) {
        for (const rateBps of [0, 1, 333, 1000, 3000]) {
          const { totalRoyalty, payouts } = computeRoyaltyPayouts(
            salePrice,
            rateBps,
            beneficiaries
          );
          const distributed = payouts.reduce((s, p) => s + p.amount, 0);
          expect(distributed).toBe(totalRoyalty);
          expect(payouts.length).toBe(shares.length);
        }
      }
    }
    expect(BPS_DENOM).toBe(10_000);
  });
});
