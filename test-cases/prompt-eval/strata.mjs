/**
 * Mutually exclusive context strata classification and paired non-inferiority
 * statistics per docs/governance/prompt-equivalence-eval-spec.md.
 */

export const STRATA = Object.freeze(['Short', 'Medium', 'Long']);
export const DEFAULT_MARGIN = 0.03;
export const MIN_PAIRS_PER_STRATUM = 160;

/**
 * Classify a conversation's context stratum at pre-write decision or wrap-up.
 * Compaction count takes precedence over raw token counts.
 */
export function classifyStratum({ compaction_count = 0, context_tokens = 0 } = {}) {
  if (!Number.isFinite(compaction_count) || compaction_count < 0) {
    throw new RangeError('compaction_count must be a non-negative finite number');
  }
  if (!Number.isFinite(context_tokens) || context_tokens < 0) {
    throw new RangeError('context_tokens must be a non-negative finite number');
  }
  if (compaction_count >= 1 || context_tokens >= 16384) return 'Long';
  if (context_tokens >= 4096) return 'Medium';
  return 'Short';
}

function wilsonBounds(k, n, z = 1.959963984540054) {
  if (n === 0) return [0, 1];
  const p = k / n;
  const z2 = z * z;
  const denom = 1 + z2 / n;
  const center = (p + z2 / (2 * n)) / denom;
  const half = (z * Math.sqrt((p * (1 - p) + z2 / (4 * n)) / n)) / denom;
  return [Math.max(0, center - half), Math.min(1, center + half)];
}

/**
 * Evaluate paired higher-is-better compliance difference (Arm B - Arm A)
 * using the Newcombe/Wilson score interval for paired proportions.
 * Pairs are [{ a: 0|1, b: 0|1 }].
 * Requires n >= minPairs (default 160) for statistical acceptance.
 */
export function pairedNonInferiority(
  pairs,
  margin = DEFAULT_MARGIN,
  { minPairs = MIN_PAIRS_PER_STRATUM } = {},
) {
  const n = pairs.length;
  if (n === 0) {
    return {
      n: 0,
      minPairs,
      sufficientSample: false,
      pA: 0,
      pB: 0,
      delta: 0,
      lcb95: -1,
      discordant: { bOnly: 0, aOnly: 0 },
      passed: false,
    };
  }
  let n11 = 0;
  let n10 = 0; // Arm A pass, Arm B fail (adverse discordance)
  let n01 = 0; // Arm A fail, Arm B pass
  let n00 = 0;
  for (const pair of pairs) {
    const a = pair.a ? 1 : 0;
    const b = pair.b ? 1 : 0;
    if (a && b) n11 += 1;
    else if (a && !b) n10 += 1;
    else if (!a && b) n01 += 1;
    else n00 += 1;
  }
  const pA = (n11 + n10) / n;
  const pB = (n11 + n01) / n;
  const delta = pB - pA;
  const [lB] = wilsonBounds(n11 + n01, n);
  const [, uA] = wilsonBounds(n11 + n10, n);
  let corr = 0;
  const denom = Math.sqrt((n11 + n01) * (n00 + n10) * (n11 + n10) * (n00 + n01));
  if (denom > 0) {
    corr = (n11 * n00 - n10 * n01) / denom;
  }
  const halfWidth = Math.sqrt(
    Math.max(0, (pB - lB) ** 2 - 2 * corr * (pB - lB) * (uA - pA) + (uA - pA) ** 2),
  );
  const lcb95 = delta - halfWidth;
  const sufficientSample = n >= minPairs;
  return {
    n,
    minPairs,
    sufficientSample,
    pA,
    pB,
    delta,
    lcb95,
    discordant: { bOnly: n01, aOnly: n10 },
    passed: sufficientSample && lcb95 > -margin,
  };
}
