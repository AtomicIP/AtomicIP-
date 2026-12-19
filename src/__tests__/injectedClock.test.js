/**
 * Batch-layer modules take an injected clock so expiry and scheduling logic
 * can be tested with a fixed time instead of sleeping or stubbing globals (#1558).
 */

const { BatchScheduler, COMPLETED: SCHEDULER_COMPLETED } = require("../batch/batchScheduler");
const { BatchStatusTracker } = require("../batch/batchStatus");
const {
  resolveBatchDisputes,
  DISPUTE_STATES,
  RESOLUTION_TYPES,
} = require("../batch/batchDisputeResolver");
const {
  settleBeneficiaryPayouts,
  recordBatchToLedger,
} = require("../batch/batchRoyaltyDistributor");
const { issuePolicy, POLICY_TYPES } = require("../insurance/swapInsurance");

const FIXED = Date.parse("2030-01-01T00:00:00.000Z");
const iso = (ms) => new Date(ms).toISOString();

describe("BatchScheduler with an injected clock (#1558)", () => {
  const op = (batchId) => ({ batchId, operations: [{ kind: "noop" }] });

  test("scheduledAt and cancelledAt come from the injected clock", () => {
    const scheduler = new BatchScheduler({ now: () => FIXED });
    const scheduled = scheduler.schedule(op("b1"), new Date(FIXED + 60_000), async () => {});
    expect(scheduled.scheduledAt).toBe(iso(FIXED));

    const cancelled = scheduler.cancel("b1");
    expect(cancelled.cancelledAt).toBe(iso(FIXED));
  });

  test("runDue with no argument uses the injected clock", async () => {
    let t = FIXED;
    const scheduler = new BatchScheduler({ now: () => t });
    scheduler.schedule(op("b2"), new Date(FIXED + 1_000), async () => "ok");

    expect(await scheduler.runDue()).toHaveLength(0);

    t = FIXED + 2_000;
    const results = await scheduler.runDue();
    expect(results).toHaveLength(1);
    expect(results[0].status).toBe(SCHEDULER_COMPLETED);
    expect(results[0].completedAt).toBe(iso(FIXED + 2_000));
  });
});

describe("BatchStatusTracker with an injected clock (#1558)", () => {
  test("create and update stamp times from the injected clock", () => {
    let t = FIXED;
    const tracker = new BatchStatusTracker({ now: () => t });

    const created = tracker.create("b1", ["op1"]);
    expect(created.createdAt).toBe(iso(FIXED));

    t = FIXED + 5_000;
    const updated = tracker.update("b1", "op1", "COMPLETED");
    expect(updated.updatedAt).toBe(iso(FIXED + 5_000));
  });
});

describe("injected clock options in batch modules (#1558)", () => {
  test("resolveBatchDisputes stamps resolvedAt from options.now", () => {
    const result = resolveBatchDisputes(
      [{ swapId: "s1", state: DISPUTE_STATES.OPEN, amount: 500 }],
      [{ type: RESOLUTION_TYPES.REFUND }],
      { now: FIXED }
    );
    expect(result.results[0].resolvedAt).toBe(iso(FIXED));
  });

  test("settleBeneficiaryPayouts stamps paidAt from options.now", () => {
    const ledger = [{ beneficiaryId: "b1", amount: 100, status: "PENDING" }];
    const result = settleBeneficiaryPayouts(ledger, "b1", { now: FIXED });
    expect(result.paid[0].paidAt).toBe(iso(FIXED));
  });

  test("recordBatchToLedger stamps createdAt from options.now", () => {
    const entries = recordBatchToLedger(
      [],
      [{ swapId: "s1", assetId: "XLM", payouts: [{ beneficiaryId: "b1", amount: 10 }] }],
      { now: FIXED }
    );
    expect(entries[0].createdAt).toBe(iso(FIXED));
  });

  test("issuePolicy stamps issuedAt from req.now", () => {
    const policy = issuePolicy({
      swapId: "swap-clock-1",
      policyType: POLICY_TYPES.STANDARD,
      swapValue: 10_000,
      buyerId: "buyer-1",
      now: FIXED,
    });
    expect(policy.issuedAt).toBe(iso(FIXED));
  });
});
