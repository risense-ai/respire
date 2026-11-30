#!/usr/bin/env node
// Feature inventory parity checker and anti-feature-loss ratchet.

import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const INVENTORY_REL = 'openspec/feature-inventory.json';
const REQ_HEADING_RE = /^#{2,4}\s+Requirement:\s+\[(REQ-[A-Z]+-\d{3})\]/gm;
const REQ_ID_RE = /^REQ-[A-Z]+-\d{3}$/;
const HTTP_METHOD_RE = /^(?:get|post|put|patch|delete|head|options)$/i;

export function countOpenApiRoutes(yamlText) {
  const lines = yamlText.split(/\r?\n/);
  let inPaths = false;
  let pathsIndent = -1;
  let pathKeyIndent = -1;
  let currentPathIndent = -1;
  let count = 0;

  for (const rawLine of lines) {
    const trimmed = rawLine.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;
    const indent = rawLine.length - rawLine.trimStart().length;

    if (!inPaths) {
      if (/^paths\s*:\s*(?:#.*)?$/.test(trimmed)) {
        inPaths = true;
        pathsIndent = indent;
        pathKeyIndent = -1;
        currentPathIndent = -1;
      }
      continue;
    }

    if (indent <= pathsIndent) {
      inPaths = false;
      currentPathIndent = -1;
      continue;
    }

    const keyMatch = trimmed.match(/^(['"]?)(\/[^'"\s:]*)\1\s*:\s*(?:#.*)?$/);
    if (keyMatch && (pathKeyIndent === -1 || indent === pathKeyIndent)) {
      pathKeyIndent = indent;
      currentPathIndent = indent;
      continue;
    }

    if (currentPathIndent !== -1 && indent <= currentPathIndent) {
      currentPathIndent = -1;
      continue;
    }

    if (currentPathIndent !== -1) {
      const methodMatch = trimmed.match(/^([A-Za-z]+)\s*:\s*(?:#.*)?$/);
      if (methodMatch && HTTP_METHOD_RE.test(methodMatch[1])) {
        count += 1;
      }
    }
  }
  return count;
}

function collectSpecReqIds(root) {
  const specsRoot = path.join(root, 'openspec', 'specs');
  const found = new Map();
  if (!existsSync(specsRoot)) return found;
  for (const entry of readdirSync(specsRoot, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    const rel = `openspec/specs/${entry.name}/spec.md`;
    const full = path.join(root, rel);
    if (!existsSync(full)) continue;
    const text = readFileSync(full, 'utf8');
    for (const match of text.matchAll(REQ_HEADING_RE)) {
      const id = match[1];
      if (!found.has(id)) found.set(id, new Set());
      found.get(id).add(rel);
    }
  }
  return found;
}

function collectRemovedRequirementText(root, changedSpecFiles = null) {
  const chunks = [];
  const readRemovedSections = (specFile) => {
    if (!existsSync(specFile)) return;
    const text = readFileSync(specFile, 'utf8');
    const sections = text.split(/^#{2,3}\s+/m);
    for (const section of sections) {
      if (/^REMOVED\s+Requirements\b/i.test(section)) chunks.push(section);
    }
  };

  if (Array.isArray(changedSpecFiles)) {
    for (const rel of changedSpecFiles) {
      if (/^openspec\/changes\/(?!archive\/)[^/]+\/specs\/[^/]+\/spec\.md$/.test(rel)) {
        readRemovedSections(path.join(root, rel));
      }
    }
    return chunks.join('\n');
  }

  const changesDir = path.join(root, 'openspec', 'changes');
  if (existsSync(changesDir)) {
    for (const entry of readdirSync(changesDir, { withFileTypes: true })) {
      if (!entry.isDirectory() || entry.name === 'archive') continue;
      const specsDir = path.join(changesDir, entry.name, 'specs');
      if (!existsSync(specsDir)) continue;
      for (const domain of readdirSync(specsDir, { withFileTypes: true })) {
        if (!domain.isDirectory()) continue;
        readRemovedSections(path.join(specsDir, domain.name, 'spec.md'));
      }
    }
  }
  return chunks.join('\n');
}

function escapeRegex(text) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function hasTokenMatch(text, token) {
  if (!text || !token) return false;
  const re = new RegExp(`(?:^|[^A-Za-z0-9_./-])${escapeRegex(token)}(?=$|[^A-Za-z0-9_./-])`);
  return re.test(text);
}

export function checkFeatureInventory(root, { baseInventory = null, changedSpecFiles = null } = {}) {
  const errors = [];
  const invPath = path.join(root, INVENTORY_REL);
  if (!existsSync(invPath)) {
    return { ok: false, errors: [`Missing feature inventory manifest: ${INVENTORY_REL}`], stats: null };
  }

  let inv;
  try {
    inv = JSON.parse(readFileSync(invPath, 'utf8'));
  } catch (error) {
    return { ok: false, errors: [`Invalid JSON in ${INVENTORY_REL}: ${error.message}`], stats: null };
  }

  if (inv?.schema !== 1 || !inv.requirements || !inv.client2_views || !Array.isArray(inv.core_scenarios)) {
    return { ok: false, errors: [`${INVENTORY_REL} is missing required schema fields.`], stats: null };
  }

  // 1. OpenAPI route count floor & zero reviewed route gaps
  const openApiPath = path.join(root, inv.openapi_contract || 'contracts/runtime-api/openapi.yaml');
  let routeCount = 0;
  if (!existsSync(openApiPath)) {
    errors.push(`Missing OpenAPI contract: ${inv.openapi_contract}`);
  } else {
    routeCount = countOpenApiRoutes(readFileSync(openApiPath, 'utf8'));
    if (routeCount < Number(inv.min_openapi_routes || 0)) {
      errors.push(`OpenAPI v1 route count dropped to ${routeCount} (minimum ${inv.min_openapi_routes}).`);
    }
  }

  const gapsPath = path.join(root, inv.reviewed_route_gaps || 'apps/runtime/scripts/v1-reviewed-route-gaps.json');
  if (!existsSync(gapsPath)) {
    errors.push(`Missing reviewed route gap file: ${inv.reviewed_route_gaps}`);
  } else {
    const gaps = JSON.parse(readFileSync(gapsPath, 'utf8'));
    if (!Array.isArray(gaps) || gaps.length > 0) {
      errors.push(`${inv.reviewed_route_gaps} must remain [] (found ${Array.isArray(gaps) ? gaps.length : 'non-array'}).`);
    }
  }

  // 2. CLI help inventory baseline
  const cliInvPath = path.join(root, inv.cli_help_inventory || 'test-cases/cli-e2e/legacy-help-inventory.json');
  let cliTopCount = 0;
  if (!existsSync(cliInvPath)) {
    errors.push(`Missing CLI help inventory: ${inv.cli_help_inventory}`);
  } else {
    const cliInv = JSON.parse(readFileSync(cliInvPath, 'utf8'));
    cliTopCount = Array.isArray(cliInv?.top) ? cliInv.top.length : 0;
    if (cliTopCount < Number(inv.min_cli_top_commands || 0)) {
      errors.push(`CLI top-level command inventory dropped to ${cliTopCount} (minimum ${inv.min_cli_top_commands}).`);
    }
  }

  // 3. Client2 views parity (prototype HTML + Client2 JS entry module)
  const viewEntries = Object.entries(inv.client2_views);
  for (const [view, cfg] of viewEntries) {
    if (!cfg?.prototype || !existsSync(path.join(root, cfg.prototype))) {
      errors.push(`Missing prototype for Client2 view '${view}': ${cfg?.prototype}`);
    }
    if (!cfg?.module || !existsSync(path.join(root, cfg.module))) {
      errors.push(`Missing frontend module for Client2 view '${view}': ${cfg?.module}`);
    }
  }

  // 4. Core black-box scenarios
  for (const scenario of inv.core_scenarios) {
    if (!existsSync(path.join(root, scenario))) {
      errors.push(`Missing core scenario: ${scenario}`);
    }
  }

  // 5. Bidirectional REQ-* parity across openspec/specs/*/spec.md and feature-inventory.json
  const specReqIds = collectSpecReqIds(root);
  const invReqIds = new Set(Object.keys(inv.requirements));
  for (const [reqId, entry] of Object.entries(inv.requirements)) {
    if (!REQ_ID_RE.test(reqId)) {
      errors.push(`Invalid requirement ID format in ${INVENTORY_REL}: ${reqId}`);
      continue;
    }
    const specLocations = specReqIds.get(reqId) || new Set();
    if (!entry?.spec || !existsSync(path.join(root, entry.spec))) {
      errors.push(`Requirement ${reqId} references missing spec file: ${entry?.spec}`);
    } else if (!specLocations.has(entry.spec)) {
      errors.push(`Requirement ${reqId} is missing heading tag [${reqId}] in ${entry.spec}`);
    }
    if (!Array.isArray(entry.proofs) || entry.proofs.length === 0) {
      errors.push(`Requirement ${reqId} must list at least one verification proof path.`);
    } else {
      for (const proof of entry.proofs) {
        if (!existsSync(path.join(root, proof))) {
          errors.push(`Requirement ${reqId} references missing proof path: ${proof}`);
        }
      }
    }
  }
  for (const [reqId, filesSet] of specReqIds.entries()) {
    const files = [...filesSet];
    if (files.length > 1) {
      errors.push(`Duplicate requirement tag [${reqId}] defined in multiple specs: ${files.join(', ')}`);
    }
    if (!invReqIds.has(reqId)) {
      errors.push(`Canonical requirement [${reqId}] in ${files[0]} is not registered in ${INVENTORY_REL}.`);
    }
  }

  // 6. Monotonic removal ratchet against base commit
  if (baseInventory && baseInventory.schema === 1) {
    const removedDocs = collectRemovedRequirementText(root, changedSpecFiles);
    const hasApprovedRemoval = (token) => hasTokenMatch(removedDocs, token);

    for (const prevReq of Object.keys(baseInventory.requirements || {})) {
      if (!invReqIds.has(prevReq) && !hasApprovedRemoval(prevReq)) {
        errors.push(`Feature loss blocked: requirement ${prevReq} was removed from ${INVENTORY_REL} without a matching ## REMOVED Requirements OpenSpec delta.`);
      }
    }
    for (const prevView of Object.keys(baseInventory.client2_views || {})) {
      if (!Object.prototype.hasOwnProperty.call(inv.client2_views, prevView) && !hasApprovedRemoval(prevView)) {
        errors.push(`Feature loss blocked: Client2 view '${prevView}' was removed from ${INVENTORY_REL} without a matching ## REMOVED Requirements OpenSpec delta.`);
      }
    }
    for (const prevScenario of baseInventory.core_scenarios || []) {
      if (!inv.core_scenarios.includes(prevScenario) && !hasApprovedRemoval(prevScenario)) {
        errors.push(`Feature loss blocked: core scenario '${prevScenario}' was removed from ${INVENTORY_REL} without a matching ## REMOVED Requirements OpenSpec delta.`);
      }
    }
    if (Number(inv.min_openapi_routes || 0) < Number(baseInventory.min_openapi_routes || 0)
      && !hasApprovedRemoval('min_openapi_routes')) {
      errors.push(`Feature loss blocked: min_openapi_routes decreased from ${baseInventory.min_openapi_routes} to ${inv.min_openapi_routes} without a ## REMOVED Requirements OpenSpec delta.`);
    }
    if (Number(inv.min_cli_top_commands || 0) < Number(baseInventory.min_cli_top_commands || 0)
      && !hasApprovedRemoval('min_cli_top_commands')) {
      errors.push(`Feature loss blocked: min_cli_top_commands decreased from ${baseInventory.min_cli_top_commands} to ${inv.min_cli_top_commands} without a ## REMOVED Requirements OpenSpec delta.`);
    }
  }

  return {
    ok: errors.length === 0,
    errors,
    stats: {
      requirements: invReqIds.size,
      client2Views: viewEntries.length,
      coreScenarios: inv.core_scenarios.length,
      openApiRoutes: routeCount,
      cliTopCommands: cliTopCount,
    },
  };
}

export function loadBaseInventory(root, baseSha, { requireBaseFile = false } = {}) {
  let raw;
  try {
    raw = execFileSync('git', ['show', `${baseSha}:${INVENTORY_REL}`], {
      cwd: root, encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'],
    });
  } catch (error) {
    const errText = String(error.stderr || error.message || '').trim();
    if (/(?:exists on disk, but not in|does not exist in)\b/.test(errText)) {
      let objType = '';
      try {
        objType = execFileSync('git', ['cat-file', '-t', baseSha], {
          cwd: root, encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'],
        }).trim();
      } catch (catErr) {
        throw new Error(`Cannot read base commit ${baseSha}: ${String(catErr.stderr || catErr.message || '').trim()}`);
      }
      if (objType !== 'commit') {
        throw new Error(`Base reference ${baseSha} is '${objType}', expected a commit.`);
      }
      if (requireBaseFile) {
        throw new Error(`Base commit ${baseSha} does not contain ${INVENTORY_REL} (--require-base-file enabled).`);
      }
      return null;
    }
    throw new Error(`Cannot read base commit ${baseSha} (unfetched commit or shallow clone): ${errText}`);
  }

  let parsed;
  try {
    parsed = JSON.parse(raw);
  } catch (error) {
    throw new Error(`Malformed ${INVENTORY_REL} at base commit ${baseSha}: ${error.message}`);
  }
  if (parsed?.schema !== 1) {
    throw new Error(`Unsupported ${INVENTORY_REL} schema at base commit ${baseSha}.`);
  }
  return parsed;
}

function listChangedChangeSpecs(root, baseSha) {
  const raw = execFileSync('git', ['diff', '--name-only', '-z', '--no-renames', baseSha, '--', 'openspec/changes'], {
    cwd: root, encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'],
  });
  return raw.split('\0').map((s) => s.replaceAll('\\', '/')).filter(Boolean);
}

function main(args) {
  const root = process.cwd();
  let baseSha = null;
  let requireBaseFile = false;
  for (let i = 0; i < args.length; i += 1) {
    if (args[i] === '--base') {
      baseSha = args[i + 1];
      i += 1;
    } else if (args[i] === '--require-base-file') {
      requireBaseFile = true;
    } else {
      throw new Error('Usage: node scripts/check-feature-inventory.mjs [--base <40-hex-sha>] [--require-base-file]');
    }
  }
  if (baseSha && !/^[a-f\d]{40}$/i.test(baseSha)) {
    throw new Error('Invalid --base SHA; expected 40-hex commit SHA.');
  }

  const baseInventory = baseSha ? loadBaseInventory(root, baseSha, { requireBaseFile }) : null;
  const changedSpecFiles = baseInventory ? listChangedChangeSpecs(root, baseSha) : null;
  const result = checkFeatureInventory(root, { baseInventory, changedSpecFiles });
  if (!result.ok) {
    console.error('Feature inventory parity check failed:');
    for (const err of result.errors) console.error(`  - ${err}`);
    return 1;
  }
  const s = result.stats;
  if (baseSha && !baseInventory) {
    console.log(`[INFO] Base commit ${baseSha.slice(0, 12)} predates ${INVENTORY_REL}; removal ratchet skipped until baseline lands on main.`);
  }
  const baseNote = baseSha
    ? (baseInventory ? ', ratchet verified against base' : ', no prior inventory at base commit')
    : '';
  console.log(
    `Feature inventory parity passed (${s.requirements} REQ-* specs, ${s.client2Views} Client2 views, ${s.coreScenarios} core scenarios, ${s.openApiRoutes} OpenAPI v1 routes, ${s.cliTopCommands} CLI commands${baseNote}).`,
  );
  return 0;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  try {
    process.exitCode = main(process.argv.slice(2));
  } catch (error) {
    console.error(`Feature inventory parity failed: ${error.message}`);
    process.exitCode = 1;
  }
}
