const REFUND_STATUSES = Object.freeze({
  PENDING: 'PENDING',
  PROCESSING: 'PROCESSING',
  COMPLETED: 'COMPLETED',
  FAILED: 'FAILED'
});

function createRefundRecord({ swapId, amount, policy, now = Date.now() }) {
  if (!swapId) {throw new TypeError('swapId is required.');}
  if (typeof amount !== 'number' || amount < 0)
  {throw new RangeError('refund amount must be non-negative.');}
  if (!policy) {throw new TypeError('refund policy is required.');}

  return {
    refundId: `refund-${swapId}-${now}`,
    swapId,
    amount,
    policy,
    status: REFUND_STATUSES.PENDING,
    createdAt: new Date(now).toISOString(),
    updatedAt: new Date(now).toISOString()
  };
}

function updateRefundStatus(refund, status, options = {}) {
  if (!refund || typeof refund !== 'object')
  {throw new TypeError('refund must be an object.');}
  if (!Object.values(REFUND_STATUSES).includes(status))
  {throw new TypeError(`Invalid refund status '${status}'.`);}
  if (status === REFUND_STATUSES.FAILED && !options.reason)
  {throw new TypeError('A failure reason is required.');}

  const now = options.now ?? Date.now();
  return {
    ...refund,
    status,
    updatedAt: new Date(now).toISOString(),
    ...(status === REFUND_STATUSES.COMPLETED ? { completedAt: new Date(now).toISOString() } : {}),
    ...(status === REFUND_STATUSES.FAILED ? { failureReason: options.reason } : {}),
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
    if (!Object.prototype.hasOwnProperty.call(byStatus, refund.status))
    {throw new TypeError(`Unknown refund status '${refund.status}'.`);}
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
