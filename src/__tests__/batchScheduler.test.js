const {
  BatchScheduler,
  SCHEDULED,
  RUNNING,
  COMPLETED,
  FAILED,
  CANCELLED
} = require('../batch/batchScheduler');

describe('BatchScheduler', () => {
  const operation = {
    batchId: 'batch-1',
    operations: [{ swapId: 'swap-1' }]
  };

  test('defers execution until the operation is due', async () => {
    const scheduler = new BatchScheduler();
    const executor = jest.fn(async (items) => items.length);
    scheduler.schedule(operation, new Date('2026-01-01T00:00:10Z'), executor);

    await scheduler.runDue(new Date('2026-01-01T00:00:09Z'));
    expect(executor).not.toHaveBeenCalled();
    expect(scheduler.getStatus('batch-1').status).toBe(SCHEDULED);

    const results = await scheduler.runDue(new Date('2026-01-01T00:00:10Z'));
    expect(executor).toHaveBeenCalledWith(operation.operations);
    expect(results[0].status).toBe(COMPLETED);
    expect(results[0].result).toBe(1);
  });

  test('cancels a scheduled operation without executing it', async () => {
    const scheduler = new BatchScheduler();
    const executor = jest.fn();
    scheduler.schedule(operation, new Date('2026-01-01T00:00:10Z'), executor);

    expect(scheduler.cancel('batch-1').status).toBe(CANCELLED);
    await scheduler.runDue(new Date('2026-01-01T00:01:00Z'));
    expect(executor).not.toHaveBeenCalled();
  });

  test('records executor failures', async () => {
    const scheduler = new BatchScheduler();
    scheduler.schedule(
      operation,
      new Date('2026-01-01T00:00:00Z'),
      () => { throw new Error('worker unavailable'); }
    );

    const [result] = await scheduler.runDue(new Date('2026-01-01T00:00:01Z'));
    expect(result.status).toBe('FAILED');
    expect(result.error).toBe('worker unavailable');
  });

  test('runs each due batch once when runDue calls overlap (#1427)', async () => {
    const scheduler = new BatchScheduler();
    const executorA = jest.fn(async () => {
      await new Promise((resolve) => setTimeout(resolve, 5));
      return 'a';
    });
    const executorB = jest.fn(async () => 'b');
    const at = new Date('2026-01-01T00:00:00Z');
    scheduler.schedule({ batchId: 'batch-a', operations: [{ swapId: 'swap-a' }] }, at, executorA);
    scheduler.schedule({ batchId: 'batch-b', operations: [{ swapId: 'swap-b' }] }, at, executorB);

    const now = new Date('2026-01-01T00:00:01Z');
    const [first, second] = await Promise.all([scheduler.runDue(now), scheduler.runDue(now)]);

    expect(executorA).toHaveBeenCalledTimes(1);
    expect(executorB).toHaveBeenCalledTimes(1);
    expect(first.map((r) => r.batchId)).toEqual(['batch-a', 'batch-b']);
    expect(second).toEqual([]);
    expect(scheduler.getStatus('batch-a').status).toBe(COMPLETED);
    expect(scheduler.getStatus('batch-b').status).toBe(COMPLETED);
  });

  test('fails a batch whose executor never settles and keeps running later batches (#1428)', async () => {
    const scheduler = new BatchScheduler({ executorTimeoutMs: 20 });
    const at = new Date('2026-01-01T00:00:00Z');
    const hung = jest.fn(() => new Promise(() => {}));
    const later = jest.fn(async () => 'ok');
    scheduler.schedule({ batchId: 'batch-hung', operations: [{ swapId: 'swap-h' }] }, at, hung);
    scheduler.schedule({ batchId: 'batch-later', operations: [{ swapId: 'swap-l' }] }, at, later);

    const results = await scheduler.runDue(new Date('2026-01-01T00:00:01Z'));

    expect(results.map((r) => [r.batchId, r.status])).toEqual([
      ['batch-hung', FAILED],
      ['batch-later', COMPLETED],
    ]);
    expect(results[0].error).toMatch(/timed out after 20ms/);
    expect(later).toHaveBeenCalledTimes(1);
    expect(scheduler.getStatus('batch-hung').status).toBe(FAILED);
  });

  test('rejects a non-positive executor timeout', () => {
    expect(() => new BatchScheduler({ executorTimeoutMs: 0 })).toThrow(RangeError);
    expect(() => new BatchScheduler({ executorTimeoutMs: -5 })).toThrow(RangeError);
    expect(() => new BatchScheduler({ executorTimeoutMs: Infinity })).toThrow(RangeError);
  });

  test('marks due batches RUNNING before the first executor settles', async () => {
    const scheduler = new BatchScheduler();
    let releaseFirst;
    scheduler.schedule(
      { batchId: 'batch-a', operations: [{ swapId: 'swap-a' }] },
      new Date('2026-01-01T00:00:00Z'),
      () => new Promise((resolve) => { releaseFirst = resolve; })
    );
    scheduler.schedule(
      { batchId: 'batch-b', operations: [{ swapId: 'swap-b' }] },
      new Date('2026-01-01T00:00:00Z'),
      jest.fn()
    );

    const now = new Date('2026-01-01T00:00:01Z');
    const running = scheduler.runDue(now);
    await new Promise((resolve) => setImmediate(resolve));

    expect(scheduler.getStatus('batch-b').status).toBe(RUNNING);
    expect(scheduler.cancel.bind(scheduler, 'batch-b')).toThrow(/cannot be cancelled/);

    releaseFirst('done');
    await running;
  });
});

describe('BatchScheduler — AbortSignal (#1561)', () => {
  test('returns empty results when signal is already aborted before runDue', async () => {
    const controller = new AbortController();
    controller.abort();

    const scheduler = new BatchScheduler();
    const executor = jest.fn(async () => 'done');
    const at = new Date('2026-01-01T00:00:00Z');
    scheduler.schedule({ batchId: 'batch-1', operations: [{ swapId: 'swap-1' }] }, at, executor);

    const results = await scheduler.runDue(new Date('2026-01-01T00:00:01Z'), { signal: controller.signal });

    expect(executor).not.toHaveBeenCalled();
    expect(results.length).toBe(0);
    expect(results.completedCount).toBe(0);
    expect(scheduler.getStatus('batch-1').status).toBe(SCHEDULED);
  });

  test('stops mid-run when signal aborts and reports completed count', async () => {
    const controller = new AbortController();
    const scheduler = new BatchScheduler();
    const at = new Date('2026-01-01T00:00:00Z');
    const executorA = jest.fn(async () => {
      controller.abort();
      return 'a';
    });
    const executorB = jest.fn(async () => 'b');
    scheduler.schedule({ batchId: 'batch-a', operations: [{ swapId: 'swap-a' }] }, at, executorA);
    scheduler.schedule({ batchId: 'batch-b', operations: [{ swapId: 'swap-b' }] }, at, executorB);

    const results = await scheduler.runDue(new Date('2026-01-01T00:00:01Z'), { signal: controller.signal });

    expect(executorA).toHaveBeenCalledTimes(1);
    expect(executorB).not.toHaveBeenCalled();
    expect(results.length).toBe(1);
    expect(results.completedCount).toBe(1);
    expect(results[0].batchId).toBe('batch-a');
    expect(results[0].status).toBe(COMPLETED);
    expect(scheduler.getStatus('batch-b').status).toBe(SCHEDULED);
  });

  test('processes all batches when signal is never aborted', async () => {
    const controller = new AbortController();
    const scheduler = new BatchScheduler();
    const at = new Date('2026-01-01T00:00:00Z');
    scheduler.schedule({ batchId: 'batch-a', operations: [{ swapId: 'swap-a' }] }, at, jest.fn(async () => 'a'));
    scheduler.schedule({ batchId: 'batch-b', operations: [{ swapId: 'swap-b' }] }, at, jest.fn(async () => 'b'));

    const results = await scheduler.runDue(new Date('2026-01-01T00:00:01Z'), { signal: controller.signal });

    expect(results.length).toBe(2);
    expect(results.completedCount).toBe(2);
  });
});
