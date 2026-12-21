/**
 * In-memory batch lifecycle and progress tracking.
 *
 * The tracker is storage-agnostic so callers can persist snapshots or expose
 * getStatus/listStatuses through their monitoring endpoint.
 */

const STATES = Object.freeze([
  'QUEUED',
  'RUNNING',
  'COMPLETED',
  'FAILED',
  'CANCELLED'
]);

// Operation lifecycle. Terminal states cannot be left, and same-state updates are rejected.
const OPERATION_TRANSITIONS = Object.freeze({
  QUEUED: Object.freeze(['RUNNING', 'COMPLETED', 'FAILED', 'CANCELLED']),
  RUNNING: Object.freeze(['COMPLETED', 'FAILED', 'CANCELLED']),
  COMPLETED: Object.freeze([]),
  FAILED: Object.freeze([]),
  CANCELLED: Object.freeze([])
});

// Only these caller-supplied fields are copied onto an operation. Anything else,
// including `state` and `id`, is ignored.
const OPERATION_DETAIL_FIELDS = Object.freeze([
  'durationMs',
  'error',
  'startedAt',
  'finishedAt'
]);

const TERMINAL_BATCH_STATES = Object.freeze([
  'COMPLETED',
  'FAILED',
  'CANCELLED'
]);
const DEFAULT_MAX_BATCHES = 1000;
const DEFAULT_PAGE_SIZE = 100;
const MAX_PAGE_SIZE = 500;

class BatchStatusTracker {
  /**
   * @param {object} [options]
   * @param {number} [options.maxBatches] Retention limit. When a new batch would
   *   exceed it, the oldest terminal batches are evicted. Active batches are never
   *   evicted.
   * @param {() => number} [options.now] Injectable clock returning epoch ms.
   */
  constructor({ maxBatches = DEFAULT_MAX_BATCHES, now = Date.now } = {}) {
    if (!Number.isInteger(maxBatches) || maxBatches < 1) {
      throw new RangeError('maxBatches must be a positive integer.');
    }
    this.maxBatches = maxBatches;
    this.batches = new Map();
    this.now = now; // injectable clock: returns epoch ms
  }

  create(batchId, operationIds) {
    if (typeof batchId !== 'string' || !batchId) {
      throw new TypeError('batchId must be a non-empty string.');
    }
    if (!Array.isArray(operationIds) || operationIds.length === 0) {
      throw new TypeError('operationIds must be a non-empty array.');
    }
    if (this.batches.has(batchId)) {
      throw new Error(`Batch ${batchId} already exists.`);
    }
    if (this.batches.size >= this.maxBatches) {
      this.#evictTerminal(this.batches.size - this.maxBatches + 1);
      if (this.batches.size >= this.maxBatches) {
        throw new Error(
          'Batch retention limit reached: all tracked batches are still active.'
        );
      }
    }

    const status = {
      batchId,
      state: 'QUEUED',
      total: operationIds.length,
      completed: 0,
      failed: 0,
      cancelled: 0,
      operations: operationIds.map((id) => ({ id, state: 'QUEUED' })),
      createdAt: new Date(this.now()).toISOString(),
      updatedAt: new Date(this.now()).toISOString()
    };
    this.batches.set(batchId, status);
    return this.getStatus(batchId);
  }

  update(batchId, operationId, state, details = {}) {
    if (!STATES.includes(state)) {
      throw new TypeError(`Invalid batch state '${state}'.`);
    }
    const batch = this.batches.get(batchId);
    if (!batch) {
      throw new Error(`Batch ${batchId} was not found.`);
    }
    const operation = batch.operations.find(({ id }) => id === operationId);
    if (!operation) {
      throw new Error(
        `Operation ${operationId} was not found in batch ${batchId}.`
      );
    }

    if (!OPERATION_TRANSITIONS[operation.state].includes(state)) {
      throw new Error(
        `Invalid transition for operation ${operationId}: ${operation.state} -> ${state}.`
      );
    }
    if (details === null || typeof details !== 'object') {
      throw new TypeError('details must be an object.');
    }

    for (const field of OPERATION_DETAIL_FIELDS) {
      if (Object.prototype.hasOwnProperty.call(details, field)) {
        operation[field] = details[field];
      }
    }
    operation.state = state;
    batch.state = state === 'RUNNING' ? 'RUNNING' : batch.state;
    batch.completed = batch.operations.filter(
      (item) => item.state === 'COMPLETED'
    ).length;
    batch.failed = batch.operations.filter(
      (item) => item.state === 'FAILED'
    ).length;
    batch.cancelled = batch.operations.filter(
      (item) => item.state === 'CANCELLED'
    ).length;
    if (batch.completed + batch.failed + batch.cancelled === batch.total) {
      batch.state =
        batch.failed > 0
          ? 'FAILED'
          : batch.cancelled === batch.total
            ? 'CANCELLED'
            : 'COMPLETED';
    }
    batch.updatedAt = new Date(this.now()).toISOString();
    return this.getStatus(batchId);
  }

  getStatus(batchId) {
    const status = this.batches.get(batchId);
    return status ? structuredClone(status) : null;
  }

  /**
   * Returns one page of batch statuses in creation order. Only the requested
   * page is cloned.
   */
  listStatuses({ offset = 0, limit = DEFAULT_PAGE_SIZE } = {}) {
    if (!Number.isInteger(offset) || offset < 0) {
      throw new RangeError('offset must be a non-negative integer.');
    }
    if (!Number.isInteger(limit) || limit < 1 || limit > MAX_PAGE_SIZE) {
      throw new RangeError(
        `limit must be an integer between 1 and ${MAX_PAGE_SIZE}.`
      );
    }

    return [...this.batches.values()]
      .slice(offset, offset + limit)
      .map((status) => structuredClone(status));
  }

  /**
   * Removes terminal batches last updated before `beforeTimestamp` (epoch ms).
   * Active batches are kept regardless of age. Returns the number removed.
   */
  prune(beforeTimestamp) {
    if (!Number.isFinite(beforeTimestamp)) {
      throw new TypeError(
        'beforeTimestamp must be a finite epoch-millisecond value.'
      );
    }
    let removed = 0;
    for (const [batchId, batch] of this.batches) {
      if (
        this.#isTerminal(batch) &&
        Date.parse(batch.updatedAt) < beforeTimestamp
      ) {
        this.batches.delete(batchId);
        removed += 1;
      }
    }
    return removed;
  }

  #isTerminal(batch) {
    return TERMINAL_BATCH_STATES.includes(batch.state);
  }

  #evictTerminal(count) {
    let remaining = count;
    for (const [batchId, batch] of this.batches) {
      if (remaining <= 0) {
        break;
      }
      if (this.#isTerminal(batch)) {
        this.batches.delete(batchId);
        remaining -= 1;
      }
    }
  }
}

module.exports = { BatchStatusTracker, STATES };
