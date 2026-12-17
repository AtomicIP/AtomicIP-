'use strict';

// Regression tests for #1437: the beneficiary identifier field is `beneficiaryId`
// across the calculation, tracker and distributor. The legacy `id` is still
// accepted during migration; an entry with neither is rejected.

const {
  computeRoyaltyPayouts,
  resolveBeneficiaryId
} = require('../royalty/royaltyCalculation');
const {
  calculateRoyalty,
  recordRoyaltyEvent,
  processPayouts
} = require('../royalty/swapRoyaltyTracker');
const {
  distributeBatchRoyalties,
  recordBatchToLedger,
  settleBeneficiaryPayouts
} = require('../batch/batchRoyaltyDistributor');

const CANONICAL_CONFIG = {
  assetId: 'asset-1',
  rateBps: 500,
  beneficiaries: [{ beneficiaryId: 'creator-1', shareBps: 10_000 }]
};

const LEGACY_CONFIG = {
  assetId: 'asset-1',
  rateBps: 500,
  beneficiaries: [{ id: 'creator-1', shareBps: 10_000 }]
};

describe('#1437 — resolveBeneficiaryId', () => {
  test('returns beneficiaryId when present', () => {
    expect(resolveBeneficiaryId({ beneficiaryId: 'a', shareBps: 1 })).toBe('a');
  });

  test('accepts the legacy id field', () => {
    expect(resolveBeneficiaryId({ id: 'a', shareBps: 1 })).toBe('a');
  });

  test('accepts both fields when they agree', () => {
    expect(
      resolveBeneficiaryId({ beneficiaryId: 'a', id: 'a', shareBps: 1 })
    ).toBe('a');
  });

  test('rejects an entry with neither field', () => {
    expect(() => resolveBeneficiaryId({ shareBps: 10_000 }, 2)).toThrow(
      TypeError
    );
    expect(() => resolveBeneficiaryId({ shareBps: 10_000 }, 2)).toThrow(
      /beneficiaries\[2\]/
    );
  });

  test('rejects an empty or non-string id', () => {
    expect(() =>
      resolveBeneficiaryId({ beneficiaryId: '', shareBps: 1 })
    ).toThrow(TypeError);
    expect(() => resolveBeneficiaryId({ id: null, shareBps: 1 })).toThrow(
      TypeError
    );
    expect(() => resolveBeneficiaryId(null)).toThrow(TypeError);
  });

  test('rejects when beneficiaryId and id disagree', () => {
    expect(() =>
      resolveBeneficiaryId({ beneficiaryId: 'a', id: 'b', shareBps: 1 })
    ).toThrow(TypeError);
  });
});

describe('#1437 — calculation emits beneficiaryId for either input form', () => {
  test('the tracker config shape produces payouts that carry the beneficiary', () => {
    const { payouts } = computeRoyaltyPayouts(1_000, 500, [
      { beneficiaryId: 'creator-1', shareBps: 10_000 }
    ]);
    expect(payouts).toEqual([
      { beneficiaryId: 'creator-1', shareBps: 10_000, amount: 50 }
    ]);
  });

  test('legacy id input still produces beneficiaryId in payouts', () => {
    const { payouts } = computeRoyaltyPayouts(1_000, 500, [
      { id: 'creator-1', shareBps: 10_000 }
    ]);
    expect(payouts[0].beneficiaryId).toBe('creator-1');
  });

  test('rejects a beneficiary with neither field', () => {
    expect(() =>
      computeRoyaltyPayouts(1_000, 500, [{ shareBps: 10_000 }])
    ).toThrow(TypeError);
  });
});

describe('#1437 — swapRoyaltyTracker', () => {
  test('calculateRoyalty accepts canonical and legacy configs with the same result', () => {
    const canonical = calculateRoyalty(CANONICAL_CONFIG, 1_000);
    const legacy = calculateRoyalty(LEGACY_CONFIG, 1_000);
    expect(canonical.payouts).toEqual(legacy.payouts);
    expect(canonical.payouts[0].beneficiaryId).toBe('creator-1');
  });

  test('calculateRoyalty rejects a config whose beneficiaries have neither field', () => {
    expect(() =>
      calculateRoyalty(
        { assetId: 'a', rateBps: 500, beneficiaries: [{ shareBps: 10_000 }] },
        1_000
      )
    ).toThrow(TypeError);
  });
});

describe('#1437 — batchRoyaltyDistributor', () => {
  test('accepts the canonical field in a batch', () => {
    const result = distributeBatchRoyalties([
      { swapId: 's1', salePrice: 1_000, royaltyConfig: CANONICAL_CONFIG }
    ]);
    expect(result.failed).toBe(0);
    expect(result.distributions[0].payouts[0].beneficiaryId).toBe('creator-1');
  });

  test('rejects a beneficiary with neither field without failing the whole batch', () => {
    const result = distributeBatchRoyalties([
      {
        swapId: 'bad',
        salePrice: 1_000,
        royaltyConfig: {
          assetId: 'a',
          rateBps: 500,
          beneficiaries: [{ shareBps: 10_000 }]
        }
      },
      { swapId: 'good', salePrice: 1_000, royaltyConfig: CANONICAL_CONFIG }
    ]);
    expect(result.failed).toBe(1);
    expect(result.errors[0].swapId).toBe('bad');
    expect(result.processed).toBe(1);
  });
});

describe('#1437 — a settled royalty can be claimed by its beneficiary', () => {
  test('tracker: canonical config, record, then claim by beneficiaryId', () => {
    const ledger = [];
    recordRoyaltyEvent(
      ledger,
      'swap-1',
      calculateRoyalty(CANONICAL_CONFIG, 10_000)
    );

    const { paid, totalPaid } = processPayouts(ledger, 'creator-1');
    expect(paid).toHaveLength(1);
    expect(totalPaid).toBe(500);
    expect(ledger[0].status).toBe('PAID');
  });

  test('tracker: a legacy-id config still produces a claimable entry', () => {
    const ledger = [];
    recordRoyaltyEvent(
      ledger,
      'swap-1',
      calculateRoyalty(LEGACY_CONFIG, 10_000)
    );

    expect(processPayouts(ledger, 'creator-1').paid).toHaveLength(1);
  });

  test('distributor: batch, record to ledger, then settle by beneficiaryId', () => {
    const { distributions } = distributeBatchRoyalties([
      { swapId: 'swap-1', salePrice: 10_000, royaltyConfig: CANONICAL_CONFIG }
    ]);
    const ledger = [];
    recordBatchToLedger(ledger, distributions);

    const { paid, totalPaid } = settleBeneficiaryPayouts(ledger, 'creator-1');
    expect(paid).toHaveLength(1);
    expect(totalPaid).toBe(500);
  });

  test('a multi-beneficiary settled royalty is claimable by each beneficiary', () => {
    const config = {
      assetId: 'asset-1',
      rateBps: 1_000,
      beneficiaries: [
        { beneficiaryId: 'creator-1', shareBps: 7_000 },
        { beneficiaryId: 'agent-1', shareBps: 3_000 }
      ]
    };
    const ledger = [];
    recordRoyaltyEvent(ledger, 'swap-1', calculateRoyalty(config, 10_000));

    expect(processPayouts(ledger, 'creator-1').totalPaid).toBe(700);
    expect(processPayouts(ledger, 'agent-1').totalPaid).toBe(300);
  });
});
