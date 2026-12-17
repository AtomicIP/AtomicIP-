'use strict';

// Regression tests for #1439: dampening for short histories must not subtract
// the 500 base the score never had, and the score must be monotonic in history length.

const {
  calculateReputationScore,
  STARTING_SCORE,
  MAX_SCORE
} = require('../reputation/swapReputationScorer');

const NOW = Date.UTC(2026, 0, 1);
const DAY = 86_400_000;

function perfectHistory(n) {
  return Array.from({ length: n }, (_, i) => ({
    role: 'initiator',
    outcome: 'completed',
    disputed: false,
    rating: 5,
    date: new Date(NOW - (i + 1) * DAY).toISOString()
  }));
}

function scoreFor(n) {
  return calculateReputationScore(
    {
      participantId: 'p1',
      history: perfectHistory(n),
      accountCreatedAt: new Date(NOW - 730 * DAY).toISOString()
    },
    NOW
  );
}

describe('#1439 — reputation dampening', () => {
  test('score is non-decreasing in history length for a fixed perfect record', () => {
    let previous = -Infinity;
    for (let n = 1; n <= 25; n++) {
      const { score } = scoreFor(n);
      expect(score).toBeGreaterThanOrEqual(previous);
      previous = score;
    }
  });

  test('nine perfect swaps do not score below eight perfect swaps', () => {
    expect(scoreFor(9).score).toBeGreaterThanOrEqual(scoreFor(8).score);
  });

  test('dampened score blends the total toward the base with weight n/10', () => {
    const result = scoreFor(9);
    const total =
      STARTING_SCORE +
      Object.values(result.breakdown).reduce((s, v) => s + v, 0);
    const weight = 9 / 10;
    const expected = Math.round(
      Math.min(MAX_SCORE, weight * total + (1 - weight) * STARTING_SCORE)
    );

    expect(result.dampened).toBe(true);
    expect(result.score).toBe(expected);
  });

  test('the dampened score never falls below the base for a non-negative record', () => {
    for (let n = 1; n < 10; n++) {
      expect(scoreFor(n).score).toBeGreaterThanOrEqual(STARTING_SCORE);
    }
  });

  test('full-weight scores at ten or more swaps are unchanged by the dampening fix', () => {
    const result = scoreFor(10);
    const total =
      STARTING_SCORE +
      Object.values(result.breakdown).reduce((s, v) => s + v, 0);

    expect(result.dampened).toBe(false);
    expect(result.score).toBe(
      Math.round(Math.min(MAX_SCORE, Math.max(0, total)))
    );
  });
});
