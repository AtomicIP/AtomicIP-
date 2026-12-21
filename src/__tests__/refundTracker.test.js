const {
  REFUND_STATUSES,
  createRefundRecord,
  updateRefundStatus,
  summarizeRefunds
} = require('../refunds/refundTracker');

const { cancelBatchSwaps } = require('../batch/batchCanceller');

describe('summarizeRefunds exact totals (#1433)', () => {
  const refundOf = (amount, status = REFUND_STATUSES.PENDING) => ({
    ...createRefundRecord({ swapId: `swap-${amount}`, amount, policy: 'FULL', now: 1_700_000_000_000 }),
    status,
  });

  test('0.1 + 0.2 totals exactly 0.3', () => {
    const summary = summarizeRefunds([refundOf(0.1), refundOf(0.2)]);
    expect(summary.totalAmount).toBe(0.3);
  });

  test('sums many 7-decimal amounts without drift', () => {
    const refunds = Array.from({ length: 1000 }, () => refundOf(0.1));
    expect(summarizeRefunds(refunds).totalAmount).toBe(100);
  });

  test('rejects negative or non-numeric amounts', () => {
    const raw = (amount) => ({ refundId: 'r', swapId: 's', amount, status: REFUND_STATUSES.PENDING });
    expect(() => summarizeRefunds([raw(-1)])).toThrow(RangeError);
    expect(() => summarizeRefunds([raw('1')])).toThrow(RangeError);
  });
});

describe('refund tracking', () => {
  test('cancellation creates a pending refund record', () => {
    const result = cancelBatchSwaps(
      [{ swapId: 'swap-1', state: 'PENDING', amount: 100 }],
      [null],
      { now: 1_700_000_000_000 }
    );

    expect(result.refunds[0].status).toBe(REFUND_STATUSES.PENDING);
    expect(result.refundSummary.byStatus.PENDING).toBe(1);
  });

  test('tracks processing and completion metadata', () => {
    const refund = createRefundRecord({
      swapId: 'swap-2',
      amount: 250,
      policy: 'FULL',
      now: 1_700_000_000_000
    });
    const processing = updateRefundStatus(refund, REFUND_STATUSES.PROCESSING, {
      now: 1_700_000_001_000
    });
    const completed = updateRefundStatus(
      processing,
      REFUND_STATUSES.COMPLETED,
      {
        now: 1_700_000_002_000,
        transactionId: 'tx-1'
      }
    );

    expect(completed.transactionId).toBe('tx-1');
    expect(completed.completedAt).toBeDefined();
  });

  test('generates distinct refund IDs for calls in the same millisecond', () => {
    const args = {
      swapId: 'swap-4',
      amount: 10,
      policy: 'FULL',
      now: 1_700_000_000_000
    };
    const first = createRefundRecord(args);
    const second = createRefundRecord(args);

    expect(first.refundId).not.toBe(second.refundId);
  });

  test('rejects a second open or paid refund for the same swap', () => {
    const args = { swapId: 'swap-5', amount: 10, policy: 'FULL' };
    const pending = createRefundRecord(args);
    const processing = updateRefundStatus(pending, REFUND_STATUSES.PROCESSING);
    const completed = updateRefundStatus(
      processing,
      REFUND_STATUSES.COMPLETED,
      { transactionId: 'tx-9' }
    );

    expect(() =>
      createRefundRecord({ ...args, existingRefunds: [pending] })
    ).toThrow(/already has a PENDING/);
    expect(() =>
      createRefundRecord({ ...args, existingRefunds: [processing] })
    ).toThrow(/PROCESSING/);
    expect(() =>
      createRefundRecord({ ...args, existingRefunds: [completed] })
    ).toThrow(/COMPLETED/);
  });

  test('allows a new refund when prior refunds failed or belong to another swap', () => {
    const args = { swapId: 'swap-6', amount: 10, policy: 'FULL' };
    const failed = updateRefundStatus(
      createRefundRecord(args),
      REFUND_STATUSES.FAILED,
      { reason: 'network' }
    );
    const otherSwap = createRefundRecord({
      swapId: 'swap-7',
      amount: 10,
      policy: 'FULL'
    });

    expect(
      createRefundRecord({ ...args, existingRefunds: [failed, otherSwap] })
        .swapId
    ).toBe('swap-6');
  });

  test('rejects completion without a transaction ID', () => {
    const processing = updateRefundStatus(
      createRefundRecord({ swapId: 'swap-8', amount: 5, policy: 'FULL' }),
      REFUND_STATUSES.PROCESSING
    );

    expect(() =>
      updateRefundStatus(processing, REFUND_STATUSES.COMPLETED)
    ).toThrow(/transactionId/);
    expect(() =>
      updateRefundStatus(processing, REFUND_STATUSES.COMPLETED, {
        transactionId: '  '
      })
    ).toThrow(/transactionId/);
  });

  test('keeps COMPLETED terminal and blocks FAILED from completing', () => {
    const args = { swapId: 'swap-9', amount: 5, policy: 'FULL' };
    const pending = createRefundRecord(args);
    const processing = updateRefundStatus(pending, REFUND_STATUSES.PROCESSING);
    const completed = updateRefundStatus(
      processing,
      REFUND_STATUSES.COMPLETED,
      { transactionId: 'tx-2' }
    );
    const failed = updateRefundStatus(processing, REFUND_STATUSES.FAILED, {
      reason: 'rejected'
    });

    expect(() =>
      updateRefundStatus(completed, REFUND_STATUSES.PENDING)
    ).toThrow(/Invalid refund transition/);
    expect(() =>
      updateRefundStatus(completed, REFUND_STATUSES.PROCESSING)
    ).toThrow(/Invalid refund transition/);
    expect(() =>
      updateRefundStatus(completed, REFUND_STATUSES.FAILED, { reason: 'x' })
    ).toThrow(/Invalid refund transition/);
    expect(() =>
      updateRefundStatus(failed, REFUND_STATUSES.COMPLETED, {
        transactionId: 'tx-3'
      })
    ).toThrow(/Invalid refund transition/);
  });

  test('rejects skipping states and same-state updates', () => {
    const pending = createRefundRecord({
      swapId: 'swap-10',
      amount: 5,
      policy: 'FULL'
    });

    expect(() =>
      updateRefundStatus(pending, REFUND_STATUSES.COMPLETED, {
        transactionId: 'tx-4'
      })
    ).toThrow(/Invalid refund transition/);
    expect(() => updateRefundStatus(pending, REFUND_STATUSES.PENDING)).toThrow(
      /Invalid refund transition/
    );
  });

  test('allows a failed refund to be retried', () => {
    const failed = updateRefundStatus(
      createRefundRecord({ swapId: 'swap-11', amount: 5, policy: 'FULL' }),
      REFUND_STATUSES.FAILED,
      { reason: 'timeout' }
    );

    expect(updateRefundStatus(failed, REFUND_STATUSES.PENDING).status).toBe(
      REFUND_STATUSES.PENDING
    );
  });

  test('requires a reason for failed refunds and summarizes amounts', () => {
    const refund = createRefundRecord({
      swapId: 'swap-3',
      amount: 50,
      policy: 'PARTIAL'
    });
    expect(() => updateRefundStatus(refund, REFUND_STATUSES.FAILED)).toThrow(
      /reason/i
    );
    expect(summarizeRefunds([refund])).toEqual({
      count: 1,
      totalAmount: 50,
      byStatus: { PENDING: 1, PROCESSING: 0, COMPLETED: 0, FAILED: 0 }
    });
  });
});
