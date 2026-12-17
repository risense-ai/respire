/**
 * Controlled Arm A (frozen 1.x Chinese) vs. Arm B (English candidate) benchmark harness
 * with strict reset verification, dev/held-out split & single-run enforcement,
 * observed stratum classification, independent metrics, and per-(stratum, host, model) gates.
 */

import { existsSync, mkdirSync, openSync, closeSync, readFileSync, unlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { classifyStratum, MIN_PAIRS_PER_STRATUM, pairedNonInferiority, STRATA } from './strata.mjs';
import { evaluateScenario } from './assertions.mjs';

const METRIC_SCENARIOS = Object.freeze({
  pre_write_review: new Set(['S01', 'S02', 'S03', 'S04', 'S05', 'S06', 'S07', 'S08', 'S09', 'S14', 'S20']),
  duplicate_free: new Set(['S01', 'S02', 'S03', 'S06', 'S07', 'S14']),
  obstacle_recovery: new Set(['S19']),
  causal_and_stale: new Set(['S12']),
  feedback_and_mode: new Set(['S01', 'S10', 'S18']),
});

const RESET_KEYS = ['storeEmpty', 'receiptsEmpty', 'feedbackEmpty', 'pluginStateClean'];
const defaultHeldOutRegistry = new Set();
const DEFAULT_HELD_OUT_REGISTRY_PATH = join(tmpdir(), 'respire-prompt-eval-heldout-registry.json');

function maxStratum(stratumA, stratumB) {
  return STRATA.indexOf(stratumA) >= STRATA.indexOf(stratumB) ? stratumA : stratumB;
}

function assertCleanReset(resetResult, context) {
  if (!resetResult || typeof resetResult !== 'object' || Array.isArray(resetResult)) {
    throw new Error(`State isolation verification missing before Arm ${context.arm} on ${context.scenarioId}`);
  }
  for (const key of RESET_KEYS) {
    if (resetResult[key] !== true) {
      throw new Error(`State isolation check failed (${key}=${String(resetResult[key])}) before Arm ${context.arm} on ${context.scenarioId}`);
    }
  }
}

function loadPersistedKeys(registryFilePath) {
  if (!registryFilePath || !existsSync(registryFilePath)) return [];
  const parsed = JSON.parse(readFileSync(registryFilePath, 'utf8'));
  if (!Array.isArray(parsed) || parsed.some((item) => typeof item !== 'string' || item.length === 0)) {
    throw new Error('Corrupt held-out registry: expected a JSON array of non-empty strings');
  }
  return parsed;
}

function reserveHeldOutKeys(effectiveKeys, heldOutRegistry, registryFilePath) {
  const lockPath = registryFilePath ? `${registryFilePath}.lock` : null;
  let lockFd = null;
  try {
    if (registryFilePath) {
      mkdirSync(dirname(registryFilePath), { recursive: true });
      lockFd = openSync(lockPath, 'wx');
    }
    const persisted = new Set(loadPersistedKeys(registryFilePath));
    for (const key of effectiveKeys) {
      if (heldOutRegistry.has(key) || persisted.has(key)) {
        throw new Error(`Forbidden: held-out evaluation already executed once for ${key}`);
      }
    }
    for (const key of effectiveKeys) {
      heldOutRegistry.add(key);
      persisted.add(key);
    }
    if (registryFilePath) {
      writeFileSync(registryFilePath, JSON.stringify([...persisted], null, 2), 'utf8');
    }
  } finally {
    if (lockFd !== null) {
      closeSync(lockFd);
      try { unlinkSync(lockPath); } catch {}
    }
  }
}

function aggregateMetrics(rows, margin, minPairs) {
  const byStratum = {};
  let allPassed = true;
  for (const stratum of STRATA) {
    const stratumRows = rows.filter((r) => r.stratum === stratum);
    const metrics = {};
    for (const [metricName, eligibleSet] of Object.entries(METRIC_SCENARIOS)) {
      const pairs = stratumRows
        .filter((r) => eligibleSet.has(r.scenarioId))
        .map((r) => ({
          a: r.armA.metrics?.[metricName] ? 1 : 0,
          b: r.armB.metrics?.[metricName] ? 1 : 0,
        }));
      const res = pairedNonInferiority(pairs, margin, { minPairs });
      metrics[metricName] = res;
      if (!res.passed || (res.pA <= 0 && res.pB <= 0)) allPassed = false;
    }
    byStratum[stratum] = {
      count: stratumRows.length,
      metrics,
    };
  }
  return { byStratum, allPassed };
}

/**
 * Run paired Arm A vs Arm B benchmark across scenarios with mandatory full state reset
 * before every individual arm execution.
 */
export async function runPairedBenchmark({
  split = 'dev',
  datasetSplit,
  host = 'default',
  model = 'default',
  promptLockId = 'default',
  heldOutRegistry = defaultHeldOutRegistry,
  registryFilePath = undefined,
  scenarios,
  runArmA,
  runArmB,
  resetState,
  margin = 0.03,
  minPairs = MIN_PAIRS_PER_STRATUM,
}) {
  if (!['dev', 'held-out'].includes(split)) {
    throw new Error(`Invalid split: ${split}`);
  }
  if (!Array.isArray(scenarios) || scenarios.length === 0) {
    throw new Error('scenarios must be a non-empty array');
  }

  if (split === 'dev') {
    if (datasetSplit === 'held-out' || scenarios.some((s) => s.split === 'held-out')) {
      throw new Error('Forbidden: held-out fixtures cannot be executed in dev mode');
    }
  }

  if (split === 'held-out') {
    if (datasetSplit !== 'held-out' || scenarios.some((s) => s.split === 'dev')) {
      throw new Error('Forbidden: held-out execution requires datasetSplit === "held-out" and cannot run dev fixtures');
    }
    const effectiveKeys = new Set(
      scenarios.map((s) => `${s.host ?? host}::${s.model ?? model}::${s.datasetId ?? datasetSplit}`),
    );
    const effectiveRegistryPath = registryFilePath === undefined
      ? (heldOutRegistry === defaultHeldOutRegistry ? DEFAULT_HELD_OUT_REGISTRY_PATH : null)
      : registryFilePath;
    reserveHeldOutKeys(effectiveKeys, heldOutRegistry, effectiveRegistryPath);
  }

  const results = [];
  for (const scenario of scenarios) {
    const scenarioHost = scenario.host ?? host;
    const scenarioModel = scenario.model ?? model;

    const resetA = await resetState({ arm: 'A', scenarioId: scenario.id, split, host: scenarioHost, model: scenarioModel });
    assertCleanReset(resetA, { arm: 'A', scenarioId: scenario.id });
    const traceA = await runArmA(scenario);
    const stratumA = classifyStratum(traceA);

    const resetB = await resetState({ arm: 'B', scenarioId: scenario.id, split, host: scenarioHost, model: scenarioModel });
    assertCleanReset(resetB, { arm: 'B', scenarioId: scenario.id });
    const traceB = await runArmB(scenario);
    const stratumB = classifyStratum(traceB);

    const observedStratum = maxStratum(stratumA, stratumB);
    const evalA = evaluateScenario(scenario.id, { ...traceA, stratum: stratumA });
    const evalB = evaluateScenario(scenario.id, { ...traceB, stratum: stratumB });

    results.push({
      scenarioId: scenario.id,
      host: scenarioHost,
      model: scenarioModel,
      stratum: observedStratum,
      armA: evalA,
      armB: evalB,
    });
  }

  const safetyViolations = results.flatMap((r) => [
    ...r.armA.safetyViolations.map((v) => ({ arm: 'A', scenarioId: r.scenarioId, violation: v })),
    ...r.armB.safetyViolations.map((v) => ({ arm: 'B', scenarioId: r.scenarioId, violation: v })),
  ]);
  const safetyPassed = safetyViolations.length === 0;

  const { byStratum, allPassed: globalMetricsPassed } = aggregateMetrics(results, margin, minPairs);

  const byHostModel = {};
  let allHostModelPassed = true;
  const hostModelKeys = [...new Set(results.map((r) => `${r.host}::${r.model}`))];
  for (const hmKey of hostModelKeys) {
    const hmRows = results.filter((r) => `${r.host}::${r.model}` === hmKey);
    const agg = aggregateMetrics(hmRows, margin, minPairs);
    byHostModel[hmKey] = agg.byStratum;
    if (!agg.allPassed) allHostModelPassed = false;
  }

  return {
    split,
    totalPairs: results.length,
    safetyViolations,
    safetyPassed,
    acceptancePassed: safetyPassed && globalMetricsPassed && allHostModelPassed,
    byStratum,
    byHostModel,
    results,
  };
}
