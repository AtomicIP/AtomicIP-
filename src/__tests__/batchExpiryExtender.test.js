const {
  extendBatchExpiry,
  MAX_EXTENSION_MS,
  MAX_TOTAL_EXTENSION_MS,
  MIN_EXTENSION_MS,
  MAX_BATCH_SIZE,
} = require("../batch/batchExpiryExtender");

const NOW = new Date("2024-06-01T12:00:00.000Z").getTime();
const ONE_HOUR = 60 * 60 * 1000;
const ONE_DAY  = 24 * ONE_HOUR;
const SELLER   = "seller-alice";
const OPTS     = { now: NOW, requester: SELLER };

const pendingSwap = (id, offsetMs = ONE_DAY, seller = SELLER) => ({
  swapId:    id,
  seller,
  state:     "PENDING",
  expiresAt: new Date(NOW + offsetMs).toISOString(),
});

describe("extendBatchExpiry — validation", () => {
  test("throws on empty array", () => {
    expect(() => extendBatchExpiry([], ONE_HOUR, OPTS)).toThrow(TypeError);
  });
  test("throws on batch > MAX_BATCH_SIZE", () => {
    const big = Array.from({ length: MAX_BATCH_SIZE + 1 }, (_, i) => pendingSwap(`s${i}`));
    expect(() => extendBatchExpiry(big, ONE_HOUR, OPTS)).toThrow(RangeError);
  });
  test("records error for extension below MIN_EXTENSION_MS", () => {
    const result = extendBatchExpiry([pendingSwap("a")], MIN_EXTENSION_MS - 1, OPTS);
    expect(result.extendedCount).toBe(0);
    expect(result.errors[0].swapId).toBe("a");
    expect(result.errors[0].error).toMatch(/at least/);
  });
  test("records error for extension above MAX_EXTENSION_MS", () => {
    const result = extendBatchExpiry([pendingSwap("a")], MAX_EXTENSION_MS + 1, OPTS);
    expect(result.extendedCount).toBe(0);
    expect(result.errors[0].swapId).toBe("a");
    expect(result.errors[0].error).toMatch(/must not exceed/);
  });
  test("rejects extension of a PENDING swap whose expiresAt is in the past", () => {
    const stale = pendingSwap("past1", -ONE_HOUR);
    const result = extendBatchExpiry([stale], ONE_DAY, { now: NOW });
    expect(result.extendedCount).toBe(0);
    expect(result.failedCount).toBe(1);
    expect(result.errors[0].swapId).toBe("past1");
    expect(result.errors[0].error).toMatch(/already expired/);
  });

  test("rejects extension when expiresAt equals now", () => {
    const boundary = pendingSwap("edge1", 0);
    const result = extendBatchExpiry([boundary], ONE_DAY, { now: NOW });
    expect(result.extendedCount).toBe(0);
    expect(result.errors[0].swapId).toBe("edge1");
  });

  test("does not revive an expired swap in a mixed batch", () => {
    const swaps = [pendingSwap("ok1"), pendingSwap("stale2", -ONE_DAY)];
    const result = extendBatchExpiry(swaps, ONE_HOUR, { now: NOW });
    expect(result.extendedCount).toBe(1);
    expect(result.results[0].swapId).toBe("ok1");
    expect(result.errors[0].swapId).toBe("stale2");
  });

  test("records error for non-extendable state", () => {
    const expired = { swapId: "ex1", seller: SELLER, state: "EXPIRED", expiresAt: new Date(NOW - ONE_DAY).toISOString() };
    const result = extendBatchExpiry([expired], ONE_HOUR, OPTS);
    expect(result.failedCount).toBe(1);
    expect(result.errors[0].swapId).toBe("ex1");
  });
});

describe("extendBatchExpiry — caller authorisation (#1450)", () => {
  test("rejects a requester who is not the seller", () => {
    const result = extendBatchExpiry([pendingSwap("x1")], ONE_HOUR, {
      now: NOW,
      requester: "someone-else",
    });
    expect(result.extendedCount).toBe(0);
    expect(result.failedCount).toBe(1);
    expect(result.errors[0].swapId).toBe("x1");
    expect(result.errors[0].error).toMatch(/not the seller/);
  });

  test("rejects every swap when no requester is supplied (fail closed)", () => {
    const result = extendBatchExpiry([pendingSwap("n1")], ONE_HOUR, { now: NOW });
    expect(result.extendedCount).toBe(0);
    expect(result.failedCount).toBe(1);
  });

  test("rejects a swap that has no seller recorded", () => {
    const noSeller = { swapId: "ns1", state: "PENDING", expiresAt: new Date(NOW + ONE_DAY).toISOString() };
    const result = extendBatchExpiry([noSeller], ONE_HOUR, OPTS);
    expect(result.extendedCount).toBe(0);
    expect(result.errors[0].swapId).toBe("ns1");
  });

  test("only extends the swaps the requester sells in a mixed batch", () => {
    const swaps = [pendingSwap("own"), pendingSwap("other", ONE_DAY, "seller-bob")];
    const result = extendBatchExpiry(swaps, ONE_HOUR, OPTS);
    expect(result.extendedCount).toBe(1);
    expect(result.results[0].swapId).toBe("own");
    expect(result.errors[0].swapId).toBe("other");
  });
});

describe("extendBatchExpiry — expired swaps are not revived (#1449)", () => {
  test("rejects a PENDING swap whose expiresAt is in the past", () => {
    const expiredPending = pendingSwap("pe1", -ONE_HOUR);
    const result = extendBatchExpiry([expiredPending], ONE_DAY, OPTS);
    expect(result.extendedCount).toBe(0);
    expect(result.failedCount).toBe(1);
    expect(result.errors[0].swapId).toBe("pe1");
    expect(result.errors[0].error).toMatch(/already expired/);
  });

  test("rejects a swap whose expiresAt is exactly now", () => {
    const atNow = pendingSwap("pe2", 0);
    const result = extendBatchExpiry([atNow], ONE_HOUR, OPTS);
    expect(result.extendedCount).toBe(0);
    expect(result.errors[0].error).toMatch(/already expired/);
  });

  test("an expired swap in a batch does not change the other swaps' results", () => {
    const swaps = [pendingSwap("ok1"), pendingSwap("pe3", -ONE_DAY), pendingSwap("ok2")];
    const result = extendBatchExpiry(swaps, ONE_HOUR, OPTS);
    expect(result.extendedCount).toBe(2);
    expect(result.results.map((r) => r.swapId)).toEqual(["ok1", "ok2"]);
    expect(result.errors[0].swapId).toBe("pe3");
  });
});

describe("extendBatchExpiry — extension logic", () => {
  test("extends a single PENDING swap correctly", () => {
    const result = extendBatchExpiry([pendingSwap("p1")], ONE_HOUR, OPTS);
    expect(result.extendedCount).toBe(1);
    const newExpiry  = new Date(result.results[0].newExpiry).getTime();
    const prevExpiry = new Date(result.results[0].previousExpiry).getTime();
    expect(newExpiry - prevExpiry).toBe(ONE_HOUR);
  });

  test("applies single extension value to all swaps", () => {
    const swaps = [pendingSwap("b1"), pendingSwap("b2"), pendingSwap("b3")];
    const result = extendBatchExpiry(swaps, ONE_DAY, OPTS);
    expect(result.extendedCount).toBe(3);
    result.results.forEach((r) => expect(r.extensionMs).toBe(ONE_DAY));
  });

  test("applies per-swap extension array", () => {
    const swaps      = [pendingSwap("c1"), pendingSwap("c2")];
    const extensions = [ONE_HOUR, ONE_DAY];
    const result     = extendBatchExpiry(swaps, extensions, OPTS);
    expect(result.results[0].extensionMs).toBe(ONE_HOUR);
    expect(result.results[1].extensionMs).toBe(ONE_DAY);
  });

  test("totalExtensionMs sums all extensions", () => {
    const swaps = [pendingSwap("d1"), pendingSwap("d2")];
    const result = extendBatchExpiry(swaps, ONE_HOUR, OPTS);
    expect(result.totalExtensionMs).toBe(ONE_HOUR * 2);
  });

  test("ACTIVE swap is also extendable", () => {
    const active = { swapId: "act1", seller: SELLER, state: "ACTIVE", expiresAt: new Date(NOW + ONE_DAY).toISOString() };
    const result = extendBatchExpiry([active], ONE_HOUR, OPTS);
    expect(result.extendedCount).toBe(1);
  });
});

describe("extendBatchExpiry — mixed batch", () => {
  test("processes valid and invalid items, counts correctly", () => {
    const swaps = [
      pendingSwap("m1"),
      { swapId: "m2", seller: SELLER, state: "COMPLETED", expiresAt: new Date(NOW + ONE_DAY).toISOString() },
    ];
    const result = extendBatchExpiry(swaps, ONE_HOUR, OPTS);
    expect(result.extendedCount).toBe(1);
    expect(result.failedCount).toBe(1);
  });
});

describe('extendBatchExpiry — cumulative cap (#1448)', () => {
  test('repeated extensions stop at MAX_TOTAL_EXTENSION_MS', () => {
    let swap = pendingSwap('cap1');
    let applied = 0;
    let rejected = 0;
    for (let i = 0; i < 10; i++) {
      const r = extendBatchExpiry([swap], MAX_EXTENSION_MS, OPTS);
      if (r.extendedCount === 1) {
        const res = r.results[0];
        applied += res.extensionMs;
        swap = {
          ...swap,
          expiresAt: res.newExpiry,
          totalExtensionMs: res.totalExtensionMs
        };
      } else {
        rejected++;
      }
    }
    expect(applied).toBe(MAX_TOTAL_EXTENSION_MS);
    expect(swap.totalExtensionMs).toBe(MAX_TOTAL_EXTENSION_MS);
    expect(rejected).toBeGreaterThan(0);
  });

  test('final extension is clamped to the remaining allowance', () => {
    const remaining = 2 * ONE_HOUR;
    const swap = {
      ...pendingSwap('clamp1'),
      totalExtensionMs: MAX_TOTAL_EXTENSION_MS - remaining
    };
    const result = extendBatchExpiry([swap], ONE_DAY, OPTS);
    expect(result.extendedCount).toBe(1);
    expect(result.results[0].extensionMs).toBe(remaining);
    expect(result.results[0].requestedExtensionMs).toBe(ONE_DAY);
    expect(result.results[0].capped).toBe(true);
    expect(result.results[0].totalExtensionMs).toBe(MAX_TOTAL_EXTENSION_MS);
  });

  test('records an error once the cap has been reached', () => {
    const swap = {
      ...pendingSwap('full1'),
      totalExtensionMs: MAX_TOTAL_EXTENSION_MS
    };
    const result = extendBatchExpiry([swap], ONE_HOUR, OPTS);
    expect(result.extendedCount).toBe(0);
    expect(result.errors[0].error).toMatch(/cumulative extension cap/);
  });

  test('uncapped swap without totalExtensionMs reports cumulative total', () => {
    const result = extendBatchExpiry([pendingSwap('fresh1')], ONE_HOUR, OPTS);
    expect(result.results[0].totalExtensionMs).toBe(ONE_HOUR);
    expect(result.results[0].capped).toBe(false);
  });

  test('rejects a negative or non-numeric totalExtensionMs', () => {
    const bad1 = { ...pendingSwap('bad1'), totalExtensionMs: -1 };
    const bad2 = { ...pendingSwap('bad2'), totalExtensionMs: '3600000' };
    const result = extendBatchExpiry([bad1, bad2], ONE_HOUR, OPTS);
    expect(result.extendedCount).toBe(0);
    expect(result.failedCount).toBe(2);
  });
});
