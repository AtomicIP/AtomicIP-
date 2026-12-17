const { BatchStatusTracker } = require('../batch/batchStatus');

describe('BatchStatusTracker', () => {
  test('tracks progress and exposes an aggregate completion state', () => {
    const tracker = new BatchStatusTracker();
    tracker.create('batch-1', ['op-1', 'op-2']);

    tracker.update('batch-1', 'op-1', 'RUNNING');
    let status = tracker.getStatus('batch-1');
    expect(status.state).toBe('RUNNING');
    expect(status.completed).toBe(0);

    status = tracker.update('batch-1', 'op-1', 'COMPLETED', { durationMs: 12 });
    expect(status.completed).toBe(1);
    expect(status.operations[0].durationMs).toBe(12);

    status = tracker.update('batch-1', 'op-2', 'COMPLETED');
    expect(status.state).toBe('COMPLETED');
    expect(status.completed).toBe(2);
  });

  test('marks a batch failed when any operation fails', () => {
    const tracker = new BatchStatusTracker();
    tracker.create('batch-2', ['op-1', 'op-2']);
    tracker.update('batch-2', 'op-1', 'FAILED', { error: 'timeout' });
    tracker.update('batch-2', 'op-2', 'COMPLETED');

    expect(tracker.getStatus('batch-2')).toMatchObject({
      state: 'FAILED',
      failed: 1,
      completed: 1
    });
  });

  test('returns null for unknown batches and protects stored state', () => {
    const tracker = new BatchStatusTracker();
    expect(tracker.getStatus('missing')).toBeNull();
    const status = tracker.create('batch-3', ['op-1']);
    status.operations[0].state = 'FAILED';
    expect(tracker.getStatus('batch-3').operations[0].state).toBe('QUEUED');
  });

  test('rejects transitions out of a terminal state', () => {
    const tracker = new BatchStatusTracker();
    tracker.create('batch-t', ['op-1', 'op-2']);
    tracker.update('batch-t', 'op-1', 'COMPLETED');

    expect(() => tracker.update('batch-t', 'op-1', 'QUEUED')).toThrow(
      /Invalid transition/
    );
    expect(() => tracker.update('batch-t', 'op-1', 'RUNNING')).toThrow(
      /Invalid transition/
    );
    expect(() => tracker.update('batch-t', 'op-1', 'FAILED')).toThrow(
      /Invalid transition/
    );
    expect(tracker.getStatus('batch-t')).toMatchObject({
      state: 'QUEUED',
      completed: 1
    });
  });

  test('rejects same-state updates', () => {
    const tracker = new BatchStatusTracker();
    tracker.create('batch-s', ['op-1']);
    tracker.update('batch-s', 'op-1', 'RUNNING');

    expect(() => tracker.update('batch-s', 'op-1', 'RUNNING')).toThrow(
      /Invalid transition/
    );
  });

  test('ignores details fields that are not on the allowlist', () => {
    const tracker = new BatchStatusTracker();
    tracker.create('batch-d', ['op-1', 'op-2']);
    tracker.update('batch-d', 'op-1', 'RUNNING');

    const status = tracker.update('batch-d', 'op-1', 'COMPLETED', {
      id: 'hijacked',
      state: 'QUEUED',
      durationMs: 7
    });
    expect(status.operations[0]).toMatchObject({
      id: 'op-1',
      state: 'COMPLETED',
      durationMs: 7
    });
    expect(status.completed).toBe(1);
  });

  test('rejects non-object details', () => {
    const tracker = new BatchStatusTracker();
    tracker.create('batch-n', ['op-1']);

    expect(() => tracker.update('batch-n', 'op-1', 'RUNNING', 'oops')).toThrow(
      TypeError
    );
    expect(tracker.getStatus('batch-n').operations[0].state).toBe('QUEUED');
  });

  test('evicts the oldest terminal batch once the retention limit is reached', () => {
    const tracker = new BatchStatusTracker({ maxBatches: 2 });
    tracker.create('batch-a', ['op-1']);
    tracker.update('batch-a', 'op-1', 'COMPLETED');
    tracker.create('batch-b', ['op-1']);
    tracker.create('batch-c', ['op-1']);

    expect(tracker.getStatus('batch-a')).toBeNull();
    expect(tracker.getStatus('batch-b')).not.toBeNull();
    expect(tracker.getStatus('batch-c')).not.toBeNull();
  });

  test('never evicts active batches and refuses to create when all are active', () => {
    const tracker = new BatchStatusTracker({ maxBatches: 2 });
    tracker.create('batch-a', ['op-1']);
    tracker.create('batch-b', ['op-1']);

    expect(() => tracker.create('batch-c', ['op-1'])).toThrow(
      /retention limit/
    );
    expect(tracker.getStatus('batch-a')).not.toBeNull();
    expect(tracker.getStatus('batch-b')).not.toBeNull();
  });

  test('rejects an invalid retention limit', () => {
    expect(() => new BatchStatusTracker({ maxBatches: 0 })).toThrow(RangeError);
  });

  test('prune removes only terminal batches older than the cutoff', () => {
    const tracker = new BatchStatusTracker();
    tracker.create('batch-old', ['op-1']);
    tracker.update('batch-old', 'op-1', 'COMPLETED');
    tracker.create('batch-active', ['op-1']);

    const cutoff = Date.now() + 60_000;
    expect(tracker.prune(cutoff)).toBe(1);
    expect(tracker.getStatus('batch-old')).toBeNull();
    expect(tracker.getStatus('batch-active')).not.toBeNull();
    expect(tracker.prune(Date.now() - 60_000)).toBe(0);
  });

  test('listStatuses paginates in creation order', () => {
    const tracker = new BatchStatusTracker();
    for (let i = 1; i <= 5; i += 1) {
      tracker.create(`batch-${i}`, ['op-1']);
    }

    const page = tracker.listStatuses({ offset: 2, limit: 2 });
    expect(page.map((status) => status.batchId)).toEqual([
      'batch-3',
      'batch-4'
    ]);
    expect(tracker.listStatuses()).toHaveLength(5);
    expect(() => tracker.listStatuses({ limit: 0 })).toThrow(RangeError);
    expect(() => tracker.listStatuses({ offset: -1 })).toThrow(RangeError);
  });
});
