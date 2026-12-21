'use strict';

const { bulkProcessSwaps } = require('../batch/bulkSwapOperations');

describe('bulkProcessSwaps error codes', () => {
  test.each([
    [null, 'ERR_INVALID_SWAP_OPERATION'],
    [{ action: 'swap' }, 'ERR_INVALID_SWAP_OPERATION'],
    [{ swapId: 'swap-1' }, 'ERR_INVALID_SWAP_OPERATION'],
  ])('returns %s with validation code %s', (swap, errorCode) => {
    const result = bulkProcessSwaps([swap], jest.fn());

    expect(result.errors[0].errorCode).toBe(errorCode);
  });

  it('returns a stable executor error code', () => {
    const result = bulkProcessSwaps(
      [{ swapId: 'swap-1', action: 'swap' }],
      () => {
        throw new Error('executor failed');
      }
    );

    expect(result.errors[0]).toMatchObject({
      error: 'executor failed',
      errorCode: 'ERR_SWAP_EXECUTION',
    });
  });
});
