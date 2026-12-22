/**
 * Deferred batch operation scheduling.
 *
 * Scheduling is deliberately explicit: callers provide an executor and invoke
 * runDue when their worker/queue is ready to process scheduled work.
 */

const SCHEDULED = 'SCHEDULED';
const RUNNING = 'RUNNING';
const COMPLETED = 'COMPLETED';
const FAILED = 'FAILED';
const CANCELLED = 'CANCELLED';
const MAX_BATCH_SIZE = 100;
const DEFAULT_EXECUTOR_TIMEOUT_MS = 30_000;

/**
 * Race a promise against a timer. The timer is cleared once the promise
 * settles, so a fast executor leaves nothing pending.
 */
function withTimeout(promise, timeoutMs) {
  let timer;
  const timeout = new Promise((_, reject) => {
    timer = setTimeout(
      () => reject(new Error(`Executor timed out after ${timeoutMs}ms.`)),
      timeoutMs
    );
  });
  return Promise.race([promise, timeout]).finally(() => clearTimeout(timer));
}

function validateOperation(operation) {
  if (!operation || typeof operation !== 'object')
  {throw new TypeError('operation must be an object.');}
  if (!operation.batchId || typeof operation.batchId !== 'string')
  {throw new TypeError('operation.batchId must be a non-empty string.');}
  if (!Array.isArray(operation.operations) || operation.operations.length === 0)
  {throw new TypeError('operation.operations must be a non-empty array.');}
  if (operation.operations.length > MAX_BATCH_SIZE)
  {throw new RangeError(`Batch size ${operation.operations.length} exceeds maximum of ${MAX_BATCH_SIZE}.`);}
}

class BatchScheduler {
  /**
   * @param {{ executorTimeoutMs?: number, now?: () => number }} [options]
   *        executorTimeoutMs: maximum time a single executor may run before its batch is marked
   *        FAILED and the loop moves on. Defaults to 30 seconds.
   *        now: injectable clock returning epoch ms.
   */
  constructor({ executorTimeoutMs = DEFAULT_EXECUTOR_TIMEOUT_MS, now = Date.now } = {}) {
    if (!Number.isFinite(executorTimeoutMs) || executorTimeoutMs <= 0)
    {throw new RangeError('executorTimeoutMs must be a positive finite number.');}

    this.operations = new Map();
    this.runQueue = Promise.resolve();
    this.executorTimeoutMs = executorTimeoutMs;
    this.now = now; // injectable clock: returns epoch ms
  }

  schedule(operation, executeAt, executor) {
    validateOperation(operation);
    if (!(executeAt instanceof Date) || Number.isNaN(executeAt.getTime()))
    {throw new TypeError('executeAt must be a valid Date.');}
    if (typeof executor !== 'function')
    {throw new TypeError('executor must be a function.');}
    if (this.operations.has(operation.batchId))
    {throw new Error(`Batch ${operation.batchId} is already scheduled.`);}

    const record = {
      ...operation,
      executeAt: executeAt.toISOString(),
      status: SCHEDULED,
      scheduledAt: new Date(this.now()).toISOString(),
      executor
    };
    this.operations.set(operation.batchId, record);
    return this.getStatus(operation.batchId);
  }

  getStatus(batchId) {
    const record = this.operations.get(batchId);
    if (!record) {return null;}
    const status = { ...record };
    delete status.executor;
    return { ...status };
  }

  cancel(batchId) {
    const record = this.operations.get(batchId);
    if (!record) {throw new Error(`Batch ${batchId} was not found.`);}
    if (record.status !== SCHEDULED)
    {throw new Error(`Batch ${batchId} cannot be cancelled in state ${record.status}.`);}
    record.status = CANCELLED;
    record.cancelledAt = new Date(this.now()).toISOString();
    return this.getStatus(batchId);
  }

  /**
   * Run every SCHEDULED operation that is due at `now`.
   *
   * Overlapping calls are serialised: a second call waits for the first to
   * finish, so it only ever sees operations the first call has not claimed.
   * Each due record is marked RUNNING synchronously, before any executor is
   * awaited, so no record can be selected twice.
   *
   * @param {Date} [now]
   * @param {{ signal?: AbortSignal }} [options]
   * @returns {Promise<object[]>}  Status snapshots for every batch that was attempted.
   *   When a signal aborts mid-run the array contains only the batches processed before abort.
   *   Its `completedCount` property reports how many batches ran to completion or failure.
   */
  runDue(now = new Date(this.now()), options = {}) {
    const run = this.runQueue.then(() => this._runDueExclusive(now, options));
    this.runQueue = run.catch(() => {});
    return run;
  }

  async _runDueExclusive(now, { signal } = {}) {
    if (!(now instanceof Date) || Number.isNaN(now.getTime()))
    {throw new TypeError('now must be a valid Date.');}

    if (signal && signal.aborted) {
      return Object.assign([], { completedCount: 0 });
    }

    const due = [...this.operations.values()]
      .filter((record) => record.status === SCHEDULED && new Date(record.executeAt) <= now)
      .sort((a, b) => a.executeAt.localeCompare(b.executeAt));

    for (const record of due) {
      record.status = RUNNING;
      record.startedAt = now.toISOString();
    }

    const results = [];
    for (const record of due) {
      if (signal && signal.aborted) {
        record.status = SCHEDULED;
        delete record.startedAt;
        continue;
      }
      try {
        record.result = await withTimeout(
          record.executor(record.operations),
          this.executorTimeoutMs
        );
        record.status = COMPLETED;
      } catch (error) {
        record.status = FAILED;
        record.error = error instanceof Error ? error.message : String(error);
      }
      record.completedAt = now.toISOString();
      results.push(this.getStatus(record.batchId));
    }
    return Object.assign(results, { completedCount: results.length });
  }
}

module.exports = {
  BatchScheduler,
  SCHEDULED,
  RUNNING,
  COMPLETED,
  FAILED,
  CANCELLED,
  MAX_BATCH_SIZE
};
