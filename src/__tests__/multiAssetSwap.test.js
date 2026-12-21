const {
  MAX_ASSETS_PER_SWAP,
  SUPPORTED_TOKENS,
  validateAssetBundle,
  calculateBundleValue,
  createMultiAssetSwap,
  getAssetAllocation,
} = require('../swap/multiAssetSwap');

const assets = [
  { assetId: 'patent-1', price: 1000, title: 'Method A' },
  { assetId: 'trademark-1', price: 500, title: 'Brand B' },
];

describe('multi-asset swaps', () => {
  test('creates a bundled swap and calculates its value', () => {
    const swap = createMultiAssetSwap({
      swapId: 'bundle-1',
      seller: 'seller-1',
      buyer: 'buyer-1',
      assets,
      totalPrice: 1400,
    });

    expect(calculateBundleValue(assets)).toBe(1500);
    expect(swap.assetCount).toBe(2);
    expect(swap.bundleValue).toBe(1500);
    expect(swap.discount).toBe(100);
    expect(swap.status).toBe('PENDING');
  });

  test('allocates a bundle price proportionally for accounting', () => {
    const allocation = getAssetAllocation(createMultiAssetSwap({
      swapId: 'bundle-2',
      seller: 'seller-1',
      buyer: 'buyer-1',
      assets,
      totalPrice: 1200,
    }));

    expect(allocation.map((item) => item.allocatedPrice)).toEqual([800, 400]);
  });

  test('rejects duplicate assets and oversized bundles', () => {
    expect(() => validateAssetBundle([assets[0], assets[0]])).toThrow(/more than once/);
    expect(() => validateAssetBundle(
      Array.from({ length: MAX_ASSETS_PER_SWAP + 1 }, (_, index) => ({
        assetId: `asset-${index}`,
        price: 1,
      })),
    )).toThrow(/at most/);
  });
});

describe('multi-asset swap totalPrice bounds (#1457)', () => {
  const base = { swapId: 'bundle-3', seller: 'seller-1', buyer: 'buyer-1', assets };

  test('accepts a modest surcharge and reports it without a negative discount', () => {
    const swap = createMultiAssetSwap({ ...base, totalPrice: 1600 });

    expect(swap.totalPrice).toBe(1600);
    expect(swap.surcharge).toBe(100);
    expect(swap.discount).toBe(0);
  });

  test('rejects a total far above the bundle value', () => {
    expect(() => createMultiAssetSwap({ ...base, totalPrice: 5000 }))
      .toThrow(RangeError);
  });

  test('rejects a total far below the bundle value', () => {
    expect(() => createMultiAssetSwap({ ...base, totalPrice: 100 }))
      .toThrow(RangeError);
  });

  test('accepts a total at the boundaries of the documented range', () => {
    expect(() => createMultiAssetSwap({ ...base, totalPrice: 750 })).not.toThrow();
    expect(() => createMultiAssetSwap({ ...base, totalPrice: 1650 })).not.toThrow();
  });

  test('computes a discount as a non-negative amount', () => {
    const swap = createMultiAssetSwap({ ...base, totalPrice: 1200 });
    expect(swap.discount).toBe(300);
    expect(swap.surcharge).toBe(0);
  });
});

describe('multi-asset swap token validation (#1457)', () => {
  const base = { swapId: 'bundle-4', seller: 'seller-1', buyer: 'buyer-1', assets };

  test('accepts each supported settlement token', () => {
    for (const token of SUPPORTED_TOKENS) {
      expect(createMultiAssetSwap({ ...base, token }).token).toBe(token);
    }
  });

  test('rejects a token that is not in the supported list', () => {
    expect(() => createMultiAssetSwap({ ...base, token: 'NOT-A-TOKEN' }))
      .toThrow(/token must be one of/);
  });

  test('defaults the token to null when none is given', () => {
    expect(createMultiAssetSwap(base).token).toBeNull();
  });
});
