const { randomUUID } = require('crypto');

const REFUND_STATUSES = Object.freeze({
  PENDING: 'PENDING',
  PROCESSING: 'PROCESSING',
  COMPLETED: 'COMPLETED',
  FAILED: 'FAILED'
});

// A swap may have only one refund that is still open or already paid. A FAILED
// refund does not block a new one.
const BLOCKING_REFUND_STATUSES = Object.freeze([
  REFUND_STATUSES.PENDING,
  REFUND_STATUSES.PROCESSING,
  REFUND_STATUSES.COMPLETED
]);

function createRefundRecord({
  swapId,
  amount,
  policy,
  now = Date.now(),
  existingRefunds = []
}) {
  if (!swapId) {
    throw new TypeError('swapId is required.');
  }
  if (typeof amount !== 'number' || amount < 0) {
    throw new RangeError('refund amount must be non-negative.');
  }
  if (!policy) {
    throw new TypeError('refund policy is required.');
  }
  if (!Array.isArray(existingRefunds)) {
    throw new TypeError('existingRefunds must be an array.');
  }

  const blocking = existingRefunds.find(
    (refund) =>
      refund &&
      refund.swapId === swapId &&
      BLOCKING_REFUND_STATUSES.includes(refund.status)
  );
  if (blocking) {
    throw new Error(
      `Swap ${swapId} already has a ${blocking.status} refund (${blocking.refundId}).`
    );
  }

  return {
    // A random UUID keeps IDs unique even for calls in the same millisecond.
    refundId: `refund-${swapId}-${randomUUID()}`,
    swapId,
    amount,
    policy,
    status: REFUND_STATUSES.PENDING,
    createdAt: new Date(now).toISOString(),
    updatedAt: new Date(now).toISOString()
  };
}

// COMPLETED is terminal. FAILED may be retried by returning to PENDING.
const ALLOWED_REFUND_TRANSITIONS = Object.freeze({
  [REFUND_STATUSES.PENDING]: [
    REFUND_STATUSES.PROCESSING,
    REFUND_STATUSES.FAILED
  ],
  [REFUND_STATUSES.PROCESSING]: [
    REFUND_STATUSES.COMPLETED,
    REFUND_STATUSES.FAILED
  ],
  [REFUND_STATUSES.FAILED]: [REFUND_STATUSES.PENDING],
  [REFUND_STATUSES.COMPLETED]: []
});

function updateRefundStatus(refund, status, options = {}) {
  if (!refund || typeof refund !== 'object') {
    throw new TypeError('refund must be an object.');
  }
  if (!Object.values(REFUND_STATUSES).includes(status)) {
    throw new TypeError(`Invalid refund status '${status}'.`);
  }
  const allowed = ALLOWED_REFUND_TRANSITIONS[refund.status];
  if (!allowed) {
    throw new TypeError(`Unknown refund status '${refund.status}'.`);
  }
  if (!allowed.includes(status)) {
    throw new Error(
      `Invalid refund transition from ${refund.status} to ${status}.`
    );
  }
  if (status === REFUND_STATUSES.FAILED && !options.reason) {
    throw new TypeError('A failure reason is required.');
  }
  if (
    status === REFUND_STATUSES.COMPLETED &&
    (typeof options.transactionId !== 'string' ||
      options.transactionId.trim() === '')
  ) {
    throw new TypeError('A transactionId is required to complete a refund.');
  }

  const now = options.now ?? Date.now();
  return {
    ...refund,
    status,
    updatedAt: new Date(now).toISOString(),
    ...(status === REFUND_STATUSES.COMPLETED
      ? { completedAt: new Date(now).toISOString() }
      : {}),
    ...(status === REFUND_STATUSES.FAILED
      ? { failureReason: options.reason }
      : {}),
    ...(options.transactionId ? { transactionId: options.transactionId } : {})
  };
}

// Stellar amounts have at most 7 decimal places (stroops), so amounts are
// carried as integer stroops while summing. Binary floats cannot represent
// most decimal amounts exactly (0.1 + 0.2 = 0.30000000000000004).
const AMOUNT_MINOR_UNIT_SCALE = 10_000_000;

function toMinorUnits(amount) {
  if (typeof amount !== 'number' || !Number.isFinite(amount) || amount < 0)
  {throw new RangeError('refund amount must be a non-negative finite number.');}
  return Math.round(amount * AMOUNT_MINOR_UNIT_SCALE);
}

function summarizeRefunds(refunds) {
  if (!Array.isArray(refunds)) {throw new TypeError('refunds must be an array.');}
  const byStatus = Object.fromEntries(Object.values(REFUND_STATUSES).map((status) => [status, 0]));
  let totalMinor = 0;
  for (const refund of refunds) {
    if (!Object.prototype.hasOwnProperty.call(byStatus, refund.status)) {
      throw new TypeError(`Unknown refund status '${refund.status}'.`);
    }
    byStatus[refund.status] += 1;
    totalMinor += toMinorUnits(refund.amount);
    if (!Number.isSafeInteger(totalMinor))
    {throw new RangeError('refund total exceeds the safe integer range.');}
  }
  return {
    count: refunds.length,
    totalAmount: totalMinor / AMOUNT_MINOR_UNIT_SCALE,
    byStatus
  };
}

module.exports = {
  REFUND_STATUSES,
  createRefundRecord,
  updateRefundStatus,
  summarizeRefunds
};
