/**
 * Swap performance metrics — Issue: pricing optimization
 *
 * Provides a lightweight metrics surface for swap throughput, latency,
 * success rate, and realized pricing efficiency.
 *
 * Event handling (#1459):
 *  - Only well-formed events count: a non-null object with a boolean `success`.
 *    Anything else (null, primitives, missing `success`) is skipped everywhere.
 *  - `averagePrice` is the mean of every well-formed event that carries a finite
 *    price, including failed swaps. Its numerator and denominator use the same
 *    set of events, so failures cannot inflate the average.
 *  - `totalValue` sums prices of successful swaps only.
 *  - Prices are not rounded; sub-unit precision is preserved.
 */

function isWellFormedEvent(event) {
  return (
    event !== null &&
    typeof event === 'object' &&
    typeof event.success === 'boolean'
  );
}

function summarizeSwapMetrics(events) {
  if (!Array.isArray(events)) {
    throw new TypeError('events must be an array.');
  }

  const metrics = {
    totalSwaps: 0,
    successfulSwaps: 0,
    failedSwaps: 0,
    averageLatencyMs: 0,
    averagePrice: 0,
    totalValue: 0
  };

  let latencyTotal = 0;
  let priceTotal = 0;
  let pricedCount = 0;

  for (const event of events) {
    if (!isWellFormedEvent(event)) {
      continue;
    }

    metrics.totalSwaps += 1;
    if (event.success) {
      metrics.successfulSwaps += 1;
    } else {
      metrics.failedSwaps += 1;
    }

    if (
      typeof event.latencyMs === 'number' &&
      Number.isFinite(event.latencyMs)
    ) {
      latencyTotal += event.latencyMs;
    }

    if (typeof event.price === 'number' && Number.isFinite(event.price)) {
      priceTotal += event.price;
      pricedCount += 1;
      if (event.success) {
        metrics.totalValue += event.price;
      }
    }
  }

  if (metrics.totalSwaps > 0) {
    metrics.averageLatencyMs = Math.round(latencyTotal / metrics.totalSwaps);
  }
  if (pricedCount > 0) {
    metrics.averagePrice = priceTotal / pricedCount;
  }

  return metrics;
}

function buildSwapPerformanceReport(events) {
  const summary = summarizeSwapMetrics(events);
  const successRate =
    summary.totalSwaps === 0
      ? 0
      : (summary.successfulSwaps / summary.totalSwaps) * 100;

  return {
    ...summary,
    successRate,
    reportAt: new Date().toISOString()
  };
}

module.exports = {
  summarizeSwapMetrics,
  buildSwapPerformanceReport
};
