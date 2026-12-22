'use strict';

const {
  executeBulkSwap,
  bulkProcessSwaps,
  validateSwapOperation,
} = require('../batch/bulkSwapOperations');

describe('bulkSwapOperations', () => {
  describe('validateSwapOperation', () => {
    it('rejects a swap missing swapId', () => {
      const result = validateSwapOperation({ action: 'swap' });
      expect(result.valid).toBe(false);
      expect(result.error).toMatch(/swapId/i);
    });

    it('rejects a swap missing action', () => {
      const result = validateSwapOperation({ swapId: 'swap-1' });
      expect(result.valid).toBe(false);
      expect(result.error).toMatch(/action/i);
    });

    it('accepts a valid swap operation', () => {
      const result = validateSwapOperation({ swapId: 'swap-1', action: 'swap' });
      expect(result.valid).toBe(true);
    });
  });

  describe('executeBulkSwap', () => {
    it('reports all-success batch with successCount equal to batchSize and empty errors', async () => {
      const swaps = [
        { swapId: 'swap-1', action: 'swap' },
        { swapId: 'swap-2', action: 'swap' },
        { swapId: 'swap-3', action: 'swap' },
      ];
      const executor = jest.fn().mockResolvedValue({ ok: true });

      const result = await executeBulkSwap(swaps, executor);

      expect(executor).toHaveBeenCalledTimes(swaps.length);
      expect(result.successCount).toBe(swaps.length);
      expect(result.batchSize).toBe(swaps.length);
      expect(result.errors).toEqual([]);
      expect(result.results).toHaveLength(swaps.length);
      result.results.forEach((r, i) => {
        expect(r.swapId).toBe(swaps[i].swapId);
        expect(r.status).toBe('success');
      });
    });

    it('reports partial-failure batch with per-item errors and successful results', async () => {
      const swaps = [
        { swapId: 'swap-1', action: 'swap' },
        { swapId: 'swap-2', action: 'swap' },
        { swapId: 'swap-3', action: 'swap' },
        { swapId: 'swap-4', action: 'swap' },
      ];
      const failingIds = new Set(['swap-2', 'swap-4']);
      const executor = jest.fn().mockImplementation(async (swap) => {
        if (failingIds.has(swap.swapId)) {
          throw new Error(`execution failed for ${swap.swapId}`);
        }
        return { ok: true };
      });

      const result = await executeBulkSwap(swaps, executor);

      expect(result.batchSize).toBe(swaps.length);
      expect(result.successCount).toBe(2);
      expect(result.errors).toHaveLength(2);

      const errorBySwapId = result.errors.reduce((acc, e) => {
        acc[e.swapId] = e;
        return acc;
      }, {});

      expect(errorBySwapId['swap-2']).toBeDefined();
      expect(errorBySwapId['swap-2'].index).toBe(1);
      expect(errorBySwapId['swap-2'].status).toBe('failed');
      expect(errorBySwapId['swap-2'].error).toBe(
        'execution failed for swap-2'
      );

      expect(errorBySwapId['swap-4']).toBeDefined();
      expect(errorBySwapId['swap-4'].index).toBe(3);
      expect(errorBySwapId['swap-4'].status).toBe('failed');
      expect(errorBySwapId['swap-4'].error).toBe(
        'execution failed for swap-4'
      );

      const successfulIds = result.results.map((r) => r.swapId);
      expect(successfulIds).toEqual(['swap-1', 'swap-3']);
      result.results.forEach((r) => expect(r.status).toBe('success'));
    });

    it('reports all-failure batch with every item in errors', async () => {
      const swaps = [
        { swapId: 'swap-1', action: 'swap' },
        { swapId: 'swap-2', action: 'swap' },
        { swapId: 'swap-3', action: 'swap' },
      ];
      const executor = jest.fn().mockImplementation(async (swap) => {
        throw new Error(`boom ${swap.swapId}`);
      });

      const result = await executeBulkSwap(swaps, executor);

      expect(result.batchSize).toBe(swaps.length);
      expect(result.successCount).toBe(0);
      expect(result.errors).toHaveLength(swaps.length);
      expect(result.results).toEqual([]);

      swaps.forEach((swap, i) => {
        const err = result.errors.find((e) => e.swapId === swap.swapId);
        expect(err).toBeDefined();
        expect(err.index).toBe(i);
        expect(err.status).toBe('failed');
        expect(err.error).toBe(`boom ${swap.swapId}`);
      });
    });

    it('throws a validation error when swaps is not an array', async () => {
      const executor = jest.fn();
      await expect(executeBulkSwap('not-an-array', executor)).rejects.toThrow(
        /array/i
      );
      expect(executor).not.toHaveBeenCalled();
    });

    it('throws a validation error when executor is not a function', async () => {
      const swaps = [{ swapId: 'swap-1', action: 'swap' }];
      await expect(executeBulkSwap(swaps, 'not-a-function')).rejects.toThrow(
        /function/i
      );
    });
  });
});

describe('bulkSwapOperations module contract (#1316)', () => {
  const bulkModule = require('../batch/bulkSwapOperations');

  it('exports executeBulkSwap as a function', () => {
    expect(typeof bulkModule.executeBulkSwap).toBe('function');
  });

  it('exports validateSwapOperation as a function', () => {
    expect(typeof bulkModule.validateSwapOperation).toBe('function');
  });

  it('exports bulkProcessSwaps as a function', () => {
    expect(typeof bulkModule.bulkProcessSwaps).toBe('function');
  });

  it('validateSwapOperation returns { valid: false, error } instead of throwing', () => {
    let result;
    expect(() => {
      result = validateSwapOperation({ action: 'swap' });
    }).not.toThrow();
    expect(result).toEqual({
      valid: false,
      error: expect.stringMatching(/swapId/i),
    });
  });
});

describe('bulkProcessSwaps concurrency (#1550)', () => {
  const makeSwaps = (n) =>
    Array.from({ length: n }, (_, i) => ({
      swapId: `swap-${i + 1}`,
      action: 'swap',
    }));

  const makeTrackingExecutor = () => {
    let inFlight = 0;
    let peak = 0;
    const executor = jest.fn().mockImplementation(async () => {
      inFlight += 1;
      peak = Math.max(peak, inFlight);
      await new Promise((resolve) => setTimeout(resolve, 5));
      inFlight -= 1;
      return { ok: true };
    });
    return { executor, getPeak: () => peak };
  };

  it('never exceeds the configured maxConcurrency', async () => {
    const swaps = makeSwaps(10);
    const { executor, getPeak } = makeTrackingExecutor();

    const result = await bulkProcessSwaps(swaps, executor, {
      maxConcurrency: 3,
    });

    expect(executor).toHaveBeenCalledTimes(swaps.length);
    expect(getPeak()).toBeLessThanOrEqual(3);
    expect(getPeak()).toBeGreaterThan(1);
    expect(result.maxConcurrency).toBe(3);
    expect(result.successCount).toBe(swaps.length);
  });

  it('uses the default concurrency when the option is omitted', async () => {
    const swaps = makeSwaps(6);
    const { executor, getPeak } = makeTrackingExecutor();

    const result = await bulkProcessSwaps(swaps, executor);

    expect(executor).toHaveBeenCalledTimes(swaps.length);
    expect(result.maxConcurrency).toBeGreaterThanOrEqual(1);
    expect(getPeak()).toBeLessThanOrEqual(result.maxConcurrency);
    expect(result.successCount).toBe(swaps.length);
  });

  it('falls back to 1 when maxConcurrency is 0 and swaps is empty', async () => {
    const executor = jest.fn();

    const result = await bulkProcessSwaps([], executor, {
      maxConcurrency: 0,
    });

    expect(executor).not.toHaveBeenCalled();
    expect(result.maxConcurrency).toBe(1);
    expect(result.successCount).toBe(0);
  });
});
