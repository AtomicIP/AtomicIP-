const {
  summarizeSwapMetrics,
  buildSwapPerformanceReport,
} = require('../metrics/swapMetrics');

describe('summarizeSwapMetrics', () => {
  test('computes metrics from fixed event array', () => {
    const events = [
      { success: true, latencyMs: 100, price: 10, value: 1000 },
      { success: true, latencyMs: 200, price: 20, value: 2000 },
      { success: false, latencyMs: 300, price: 30, value: 3000 },
      { success: true, latencyMs: 400, price: 40, value: 4000 },
    ];

    const result = summarizeSwapMetrics(events);

    expect(result.successfulSwaps).toBe(3);
    expect(result.failedSwaps).toBe(1);
    expect(result.totalSwaps).toBe(4);
    expect(result.averageLatencyMs).toBe(250);
    expect(result.averagePrice).toBe(25);
    // Failed swap (price 30) is excluded from value.
    expect(result.totalValue).toBe(70);
  });

  test('computes metrics for all-success events', () => {
    const events = [
      { success: true, latencyMs: 50, price: 5, value: 500 },
      { success: true, latencyMs: 150, price: 15, value: 1500 },
    ];

    const result = summarizeSwapMetrics(events);

    expect(result.successfulSwaps).toBe(2);
    expect(result.failedSwaps).toBe(0);
    expect(result.totalSwaps).toBe(2);
    expect(result.averageLatencyMs).toBe(100);
    expect(result.averagePrice).toBe(10);
    expect(result.totalValue).toBe(20);
  });

  test('computes metrics for all-failure events', () => {
    const events = [
      { success: false, latencyMs: 10, price: 1, value: 100 },
      { success: false, latencyMs: 30, price: 3, value: 300 },
    ];

    const result = summarizeSwapMetrics(events);

    expect(result.successfulSwaps).toBe(0);
    expect(result.failedSwaps).toBe(2);
    expect(result.totalSwaps).toBe(2);
    expect(result.averageLatencyMs).toBe(20);
    expect(result.averagePrice).toBe(2);
    expect(result.totalValue).toBe(0);
  });

  test('returns zeroed metrics for empty input array', () => {
    const result = summarizeSwapMetrics([]);

    expect(result.successfulSwaps).toBe(0);
    expect(result.failedSwaps).toBe(0);
    expect(result.totalSwaps).toBe(0);
    expect(result.averageLatencyMs).toBe(0);
    expect(result.averagePrice).toBe(0);
    expect(result.totalValue).toBe(0);
  });

  test('throws TypeError for non-array input', () => {
    expect(() => summarizeSwapMetrics(null)).toThrow(TypeError);
    expect(() => summarizeSwapMetrics(undefined)).toThrow(TypeError);
    expect(() => summarizeSwapMetrics({})).toThrow(TypeError);
    expect(() => summarizeSwapMetrics('not-an-array')).toThrow(TypeError);
    expect(() => summarizeSwapMetrics(42)).toThrow(TypeError);
  });

  describe('mixed successful and failed events (#1459)', () => {
    // Failures carry high prices so any leak into the average is obvious.
    const mixed = [
      { success: true, latencyMs: 10, price: 100 },
      { success: false, latencyMs: 10, price: 900 },
      { success: true, latencyMs: 10, price: 300 },
      { success: false, latencyMs: 10, price: 1100 },
    ];

    test('averagePrice divides the priced-event sum by the priced-event count', () => {
      const result = summarizeSwapMetrics(mixed);
      // (100 + 900 + 300 + 1100) / 4
      expect(result.averagePrice).toBe(600);
    });

    test('totalValue counts only successful swaps', () => {
      const result = summarizeSwapMetrics(mixed);
      expect(result.totalValue).toBe(400);
    });

    test('averagePrice keeps sub-unit precision', () => {
      const result = summarizeSwapMetrics([
        { success: true, latencyMs: 0, price: 0.25 },
        { success: true, latencyMs: 0, price: 0.5 },
      ]);
      expect(result.averagePrice).toBeCloseTo(0.375, 10);
    });

    test('events without a finite price do not dilute averagePrice', () => {
      const result = summarizeSwapMetrics([
        { success: true, latencyMs: 0, price: 10 },
        { success: false, latencyMs: 0 },
        { success: true, latencyMs: 0, price: NaN },
      ]);
      expect(result.averagePrice).toBe(10);
      expect(result.totalValue).toBe(10);
    });
  });

  describe('well-formed event counting (#1459)', () => {
    test('null and primitive entries are not counted in totalSwaps', () => {
      const result = summarizeSwapMetrics([
        null,
        { success: true, latencyMs: 40, price: 4 },
        undefined,
        'junk',
        { success: false, latencyMs: 60, price: 6 },
      ]);

      expect(result.totalSwaps).toBe(2);
      expect(result.successfulSwaps).toBe(1);
      expect(result.failedSwaps).toBe(1);
      expect(result.averageLatencyMs).toBe(50);
    });

    test('objects without a boolean success flag are skipped', () => {
      const result = summarizeSwapMetrics([
        { latencyMs: 999, price: 999 },
        { success: 'yes', latencyMs: 999, price: 999 },
        { success: true, latencyMs: 10, price: 5 },
      ]);

      expect(result.totalSwaps).toBe(1);
      expect(result.averagePrice).toBe(5);
      expect(result.averageLatencyMs).toBe(10);
    });
  });
});

describe('buildSwapPerformanceReport', () => {
  test('includes successRate (percent) and reportAt', () => {
    const events = [
      { success: true, latencyMs: 100, price: 10, value: 1000 },
      { success: false, latencyMs: 300, price: 30, value: 3000 },
    ];

    const report = buildSwapPerformanceReport(events);

    expect(report.successRate).toBe(50);
    expect(report).toHaveProperty('reportAt');
    expect(report.reportAt).toBeDefined();
  });

  test('includes computed metrics from events', () => {
    const events = [
      { success: true, latencyMs: 100, price: 10, value: 1000 },
      { success: true, latencyMs: 200, price: 20, value: 2000 },
      { success: false, latencyMs: 300, price: 30, value: 3000 },
      { success: true, latencyMs: 400, price: 40, value: 4000 },
    ];

    const report = buildSwapPerformanceReport(events);

    expect(report.successfulSwaps).toBe(3);
    expect(report.failedSwaps).toBe(1);
    expect(report.totalSwaps).toBe(4);
    expect(report.averageLatencyMs).toBe(250);
    expect(report.averagePrice).toBe(25);
    expect(report.totalValue).toBe(70);
    expect(report.successRate).toBeCloseTo(75, 10);
  });

  test('handles empty input array', () => {
    const report = buildSwapPerformanceReport([]);

    expect(report.successfulSwaps).toBe(0);
    expect(report.failedSwaps).toBe(0);
    expect(report.totalSwaps).toBe(0);
    expect(report.averageLatencyMs).toBe(0);
    expect(report.averagePrice).toBe(0);
    expect(report.totalValue).toBe(0);
    expect(report.successRate).toBe(0);
    expect(report).toHaveProperty('reportAt');
  });

  test('throws TypeError for non-array input', () => {
    expect(() => buildSwapPerformanceReport(null)).toThrow(TypeError);
    expect(() => buildSwapPerformanceReport(undefined)).toThrow(TypeError);
    expect(() => buildSwapPerformanceReport({})).toThrow(TypeError);
  });
});
