// Targeted git history, commit-ref file cache, spec-anchor verification,
// worktree unlock receipt validation, and per-surface Mode A ordering helpers.

import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs';
import path from 'node:path';
import {
  APP_PATHSPECS,
  RESOURCE_PATHSPECS,
  SPEC_ANCHOR_RE,
  classifyProductFile,
  isChangeDeclarationDoc,
  isModeAResourceFile,
  normalizePath,
  parseDeclaredSurfaces,
  ruleSatisfiedBy,
  triggeredRulesForFiles,
} from './sync-surfaces.mjs';

const PLACEHOLDER_RE = /<[^<>]*>|\b(?:todo|tbd|placeholder)\b/i;
const FULL_SHA_RE = /^[0-9a-f]{40}$/i;
const MAX_CACHE_ENTRIES = 128;

const inventoryReqCache = new Map();
const gitFileCache = new Map();

function boundedSet(map, key, value, limit = MAX_CACHE_ENTRIES) {
  if (map.size >= limit && !map.has(key)) map.delete(map.keys().next().value);
  map.set(key, value);
}

export function resolveGitDirFast(cwd) {
  const dotGit = path.join(cwd, '.git');
  try {
    const st = statSync(dotGit);
    if (st.isDirectory()) return dotGit;
    if (st.isFile()) {
      const m = readFileSync(dotGit, 'utf8').trim().match(/^gitdir:\s*(.+)$/i);
      if (m) return path.resolve(cwd, m[1].trim());
    }
  } catch {
    return null;
  }
  return null;
}

export function gitRunChecked(cwd, args, opts = {}) {
  try {
    return execFileSync('git', args, {
      cwd, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024, stdio: ['pipe', 'pipe', 'pipe'], ...opts,
    });
  } catch (error) {
    if (error?.code === 'ENOBUFS') {
      throw new Error('branch history too large to inspect in memory (git output exceeded buffer limit); rebase onto latest main or split the branch');
    }
    throw error;
  }
}

export function readFileAtGitRef(repoRoot, gitRef, relPath) {
  const cacheable = FULL_SHA_RE.test(String(gitRef || ''));
  const key = cacheable ? `${path.resolve(repoRoot)}\0${gitRef}\0${relPath}` : null;
  if (cacheable && gitFileCache.has(key)) return gitFileCache.get(key);
  try {
    const content = gitRunChecked(repoRoot, ['show', `${gitRef}:${relPath}`]);
    if (cacheable) boundedSet(gitFileCache, key, content);
    return content;
  } catch (error) {
    const errText = String(error.stderr || error.message || '').trim();
    if (/(?:exists on disk, but not in|does not exist in)\b/.test(errText)) {
      try {
        gitRunChecked(repoRoot, ['cat-file', '-e', `${gitRef}^{commit}`]);
        if (cacheable) boundedSet(gitFileCache, key, null);
        return null;
      } catch {
        throw new Error(`git show ${gitRef}:${relPath} failed: invalid or unfetched git ref '${gitRef}'`);
      }
    }
    throw new Error(`git show ${gitRef}:${relPath} failed: ${errText}`);
  }
}

export function collectDeclaredSurfaces(repoRoot, files, { gitRef = null } = {}) {
  const declared = new Set();
  if (!repoRoot || !Array.isArray(files) || files.length === 0) return declared;
  for (const file of files) {
    const rel = normalizePath(file);
    if (!isChangeDeclarationDoc(rel)) continue;
    let text = null;
    if (gitRef) {
      try {
        text = readFileAtGitRef(repoRoot, gitRef, rel);
      } catch {
        text = null;
      }
    } else {
      const full = path.join(repoRoot, rel);
      if (existsSync(full)) {
        try { text = readFileSync(full, 'utf8'); } catch { text = null; }
      }
    }
    if (text) {
      for (const surface of parseDeclaredSurfaces(text)) declared.add(surface);
    }
  }
  return declared;
}

export function grepReqAtGitRef(repoRoot, gitRef, ref) {
  const pattern = `^#{2,4}[[:space:]]+Requirement:[[:space:]]+\\[${ref}\\]`;
  try {
    gitRunChecked(repoRoot, ['grep', '-q', '-E', pattern, gitRef, '--', 'openspec/specs']);
    return true;
  } catch (error) {
    if (error.status === 1) return false;
    const errText = String(error.stderr || error.message || '').trim();
    throw new Error(`git grep ${ref} at ${gitRef} failed: ${errText}`);
  }
}

function getInventoryReqSet(repoRoot, gitRef = null) {
  const rootKey = path.resolve(repoRoot);
  if (gitRef) {
    const cacheable = FULL_SHA_RE.test(String(gitRef));
    const cacheKey = cacheable ? `${rootKey}\0ref:${gitRef}` : null;
    if (cacheable && inventoryReqCache.has(cacheKey)) return inventoryReqCache.get(cacheKey);
    const invText = readFileAtGitRef(repoRoot, gitRef, 'openspec/feature-inventory.json');
    let result = null;
    if (invText !== null) {
      try {
        const inv = JSON.parse(invText);
        result = inv?.requirements && typeof inv.requirements === 'object'
          ? new Set(Object.keys(inv.requirements))
          : 'invalid';
      } catch {
        result = 'invalid';
      }
    }
    if (cacheable) boundedSet(inventoryReqCache, cacheKey, result, 64);
    return result;
  }

  const invPath = path.join(repoRoot, 'openspec', 'feature-inventory.json');
  if (!existsSync(invPath)) return null;
  const st = statSync(invPath);
  const cacheKey = `${rootKey}\0wt`;
  const cached = inventoryReqCache.get(cacheKey);
  if (cached && cached.mtimeMs === st.mtimeMs && cached.size === st.size) {
    return cached.value;
  }
  let value = 'invalid';
  try {
    const inv = JSON.parse(readFileSync(invPath, 'utf8'));
    value = inv?.requirements && typeof inv.requirements === 'object'
      ? new Set(Object.keys(inv.requirements))
      : 'invalid';
  } catch {
    value = 'invalid';
  }
  boundedSet(inventoryReqCache, cacheKey, { mtimeMs: st.mtimeMs, size: st.size, value }, 64);
  return value;
}

export function verifyAnySpecRefExists(repoRoot, refs, { gitRef = null } = {}) {
  if (!repoRoot || !Array.isArray(refs) || refs.length === 0) return false;
  const valid = [...new Set(refs.filter((r) => r && SPEC_ANCHOR_RE.test(r)))];
  if (valid.length === 0) return false;
  if (!gitRef) return valid.some((r) => verifySpecRefExists(repoRoot, r));

  const specPaths = valid.filter((r) => r.startsWith('openspec/specs/'));
  const lessons = valid.filter((r) => /^L-\d{3}$/.test(r));
  const reqIds = valid.filter((r) => /^REQ-[A-Z]+-\d{3}$/.test(r));

  if (specPaths.length > 0) {
    const objects = [`${gitRef}^{commit}`, ...specPaths.map((p) => `${gitRef}:${p}`)];
    let batchOut;
    try {
      batchOut = gitRunChecked(repoRoot, ['cat-file', '--batch-check=%(objecttype)'], { input: `${objects.join('\n')}\n` });
    } catch (error) {
      const errText = String(error.stderr || error.message || '').trim();
      throw new Error(`git cat-file --batch-check at ${gitRef} failed: ${errText}`);
    }
    const types = batchOut.trim().split(/\r?\n/);
    if (types[0] !== 'commit') {
      throw new Error(`git cat-file ${gitRef} failed: invalid or unfetched git ref '${gitRef}'`);
    }
    if (types.slice(1).some((t) => t === 'blob')) return true;
  }

  if (lessons.length > 0) {
    const lessonsText = readFileAtGitRef(repoRoot, gitRef, 'LESSONS.md');
    if (lessonsText !== null && lessons.some((ref) => new RegExp(`^#{2,4}\\s+${ref}\\b`, 'm').test(lessonsText))) {
      return true;
    }
  }

  if (reqIds.length > 0) {
    const reqSet = getInventoryReqSet(repoRoot, gitRef);
    if (reqSet instanceof Set && reqIds.some((r) => reqSet.has(r))) return true;
    const union = reqIds.join('|');
    const pattern = `^#{2,4}[[:space:]]+Requirement:[[:space:]]+\\[(${union})\\]`;
    try {
      gitRunChecked(repoRoot, ['grep', '-q', '-E', pattern, gitRef, '--', 'openspec/specs']);
      return true;
    } catch (error) {
      if (error.status !== 1) {
        const errText = String(error.stderr || error.message || '').trim();
        throw new Error(`git grep REQ batch at ${gitRef} failed: ${errText}`);
      }
    }
  }
  return false;
}

export function verifySpecRefExists(repoRoot, ref, { gitRef = null } = {}) {
  if (!repoRoot || !ref || !SPEC_ANCHOR_RE.test(ref)) return false;
  if (ref.startsWith('openspec/specs/')) {
    if (gitRef) return readFileAtGitRef(repoRoot, gitRef, ref) !== null;
    return existsSync(path.join(repoRoot, ref));
  }
  if (/^L-\d{3}$/.test(ref)) {
    const lessons = gitRef
      ? readFileAtGitRef(repoRoot, gitRef, 'LESSONS.md')
      : (existsSync(path.join(repoRoot, 'LESSONS.md')) ? readFileSync(path.join(repoRoot, 'LESSONS.md'), 'utf8') : null);
    if (lessons === null) return false;
    return new RegExp(`^#{2,4}\\s+${ref}\\b`, 'm').test(lessons);
  }
  if (/^REQ-[A-Z]+-\d{3}$/.test(ref)) {
    const reqSet = getInventoryReqSet(repoRoot, gitRef);
    if (reqSet instanceof Set && reqSet.has(ref)) return true;
    if (gitRef) return grepReqAtGitRef(repoRoot, gitRef, ref);
    const specsDir = path.join(repoRoot, 'openspec', 'specs');
    if (existsSync(specsDir)) {
      const reqHeading = new RegExp(`^#{2,4}\\s+Requirement:\\s+\\[${ref}\\]`, 'm');
      for (const entry of readdirSync(specsDir, { withFileTypes: true })) {
        if (!entry.isDirectory()) continue;
        const specPath = path.join(specsDir, entry.name, 'spec.md');
        if (existsSync(specPath) && reqHeading.test(readFileSync(specPath, 'utf8'))) return true;
      }
    }
  }
  return false;
}

export function loadUnlockReceipt(repoRoot, branch, mergeBase, gitDir) {
  if (!gitDir || !branch || !mergeBase) return null;
  const receiptPath = path.join(gitDir, 'respire-spec-gate.json');
  if (!existsSync(receiptPath)) return null;
  try {
    const data = JSON.parse(readFileSync(receiptPath, 'utf8'));
    if (data?.schema !== 1 || data?.mode !== 'bugfix') return null;
    if (data.branch !== branch || data.merge_base !== mergeBase) return null;
    const ref = String(data.ref || '').trim();
    const reason = String(data.reason || '').trim();
    if (!SPEC_ANCHOR_RE.test(ref) || !verifySpecRefExists(repoRoot, ref, { gitRef: mergeBase })) return null;
    if (reason.replace(/\s+/g, '').length < 5 || PLACEHOLDER_RE.test(reason)) return null;
    return { ...data, ref, reason };
  } catch {
    return null;
  }
}

export function parseNameStatusZ(raw) {
  const changedFiles = [];
  const addedFiles = [];
  const deletedFiles = [];
  const tokens = raw.split('\0');
  for (let i = 0; i < tokens.length; ) {
    const status = tokens[i];
    if (!status) { i += 1; continue; }
    const kind = status[0];
    if (kind === 'R' || kind === 'C') {
      const oldPath = tokens[i + 1] || '';
      const newPath = tokens[i + 2] || '';
      if (kind === 'R' && oldPath) deletedFiles.push(normalizePath(oldPath));
      if (newPath) {
        changedFiles.push(normalizePath(newPath));
        addedFiles.push(normalizePath(newPath));
      }
      i += 3;
      continue;
    }
    const filePath = tokens[i + 1] || '';
    if (filePath) {
      const norm = normalizePath(filePath);
      if (kind === 'D') deletedFiles.push(norm);
      else {
        changedFiles.push(norm);
        if (kind === 'A') addedFiles.push(norm);
      }
    }
    i += 2;
  }
  return { changedFiles, addedFiles, deletedFiles };
}

export function parseCommitNameStatusZ(raw) {
  const commits = [];
  for (const record of raw.split('\x1e')) {
    if (!record) continue;
    const nl = record.indexOf('\n');
    const nul = record.indexOf('\0');
    const sep = nl >= 0 && (nul < 0 || nl < nul) ? nl : nul;
    const shaLine = (sep >= 0 ? record.slice(0, sep) : record).trim();
    if (!shaLine) continue;
    let body = sep >= 0 ? record.slice(sep + 1) : '';
    while (body.startsWith('\0') || body.startsWith('\n') || body.startsWith('\r')) body = body.slice(1);
    const { changedFiles, addedFiles, deletedFiles } = parseNameStatusZ(body);
    commits.push({ sha: shaLine.slice(0, 12), fullSha: shaLine, changedFiles, addedFiles, deletedFiles });
  }
  return commits;
}

function inspectProductEntries(cwd, shas, onProductCommit) {
  let chunkSize = 32;
  for (let offset = 0; offset < shas.length; ) {
    const chunk = shas.slice(offset, offset + chunkSize);
    offset += chunk.length;
    const diffRaw = gitRunChecked(
      cwd,
      ['diff-tree', '--stdin', '--name-status', '-z', '--no-renames', '-r', '--root', '--format=%x1e%H', '--', ...APP_PATHSPECS],
      { input: `${chunk.join('\n')}\n` },
    );
    for (const entry of parseCommitNameStatusZ(diffRaw)) {
      const productFiles = [...entry.changedFiles, ...entry.deletedFiles].filter((f) => Boolean(classifyProductFile(f)));
      if (productFiles.length === 0) continue;
      const stop = onProductCommit(entry, productFiles);
      if (stop) return stop;
    }
    chunkSize = Math.min(256, chunkSize * 2);
  }
  return null;
}

export function inspectBranchHistory(cwd, mergeBase, head = 'HEAD') {
  const emptyOrder = { ok: true, violations: [], firstResourceCommit: null, firstProductCommit: null };
  if (!mergeBase) {
    return { committedResourceFiles: [], committedDeclaredSurfaces: new Set(), order: emptyOrder };
  }

  // 1. Targeted Resource-only log (small even on 3000+ commit branches).
  const resRaw = gitRunChecked(cwd, [
    'log', '--reverse', '--no-merges', '--name-status', '-z', '--no-renames', '--format=%x1e%H',
    `${mergeBase}..${head}`, '--', ...RESOURCE_PATHSPECS,
  ]);
  const resourceCommits = parseCommitNameStatusZ(resRaw);

  // 2. SHA-only commit ordering; avoid pathspec rev-list on the common fast path.
  const allShas = gitRunChecked(cwd, ['rev-list', '--reverse', '--no-merges', `${mergeBase}..${head}`])
    .trim().split(/\r?\n/).filter(Boolean);
  const posBySha = new Map(allShas.map((sha, idx) => [sha, idx]));

  const committedResourceFiles = [];
  const committedDeclaredSurfaces = new Set();
  const resourceEvents = [];
  for (const entry of resourceCommits) {
    const files = entry.changedFiles.filter((file) => isModeAResourceFile(file));
    if (files.length === 0) continue;
    committedResourceFiles.push(...files);
    const declaredSurfaces = collectDeclaredSurfaces(cwd, files, { gitRef: entry.fullSha });
    for (const s of declaredSurfaces) committedDeclaredSurfaces.add(s);
    const pos = posBySha.get(entry.fullSha);
    if (pos !== undefined) {
      resourceEvents.push({ pos, sha: entry.sha, fullSha: entry.fullSha, files, declaredSurfaces });
    }
  }
  resourceEvents.sort((a, b) => a.pos - b.pos);
  if (allShas.length === 0) {
    return { committedResourceFiles, committedDeclaredSurfaces, order: emptyOrder };
  }

  const firstRes = resourceEvents[0] || null;
  const lastRes = resourceEvents[resourceEvents.length - 1] || null;
  const firstResourceCommit = firstRes ? firstRes.sha : null;
  const windowLimit = lastRes ? (lastRes.pos + 1) : allShas.length;

  let firstProductCommit = null;
  const checkedRules = new Set();
  const checkEntry = (entry, productFiles) => {
    if (!firstProductCommit) firstProductCommit = entry.sha;
    const pos = posBySha.get(entry.fullSha) ?? -1;
    if (!firstRes) {
      return {
        ok: false,
        violations: [`Mode A violation: commit ${entry.sha} modifies product code under apps/ with no prior Resource commit (openspec/, contracts/, prototypes/, or test-cases/fixtures/{db,crypto}/).`],
        firstResourceCommit,
        firstProductCommit,
      };
    }
    const priorResources = [];
    const priorDeclared = new Set();
    const sameCommitResources = [];
    const sameDeclared = new Set();
    for (const ev of resourceEvents) {
      if (ev.pos < pos) {
        priorResources.push(...ev.files);
        for (const s of ev.declaredSurfaces) priorDeclared.add(s);
      } else if (ev.pos === pos) {
        sameCommitResources.push(...ev.files);
        for (const s of ev.declaredSurfaces) sameDeclared.add(s);
      } else {
        break;
      }
    }
    for (const rule of triggeredRulesForFiles(productFiles)) {
      if (checkedRules.has(rule.id)) continue;
      checkedRules.add(rule.id);
      if (ruleSatisfiedBy(rule, priorResources, { declaredSurfaces: priorDeclared })) continue;
      const combinedDeclared = new Set([...priorDeclared, ...sameDeclared]);
      if (sameCommitResources.length > 0 && ruleSatisfiedBy(rule, [...priorResources, ...sameCommitResources], { declaredSurfaces: combinedDeclared })) {
        return {
          ok: false,
          violations: [`Mode A violation: commit ${entry.sha} mixes initial Resource updates for ${rule.id} with product code under apps/. Commit Resource changes BEFORE modifying apps/.`],
          firstResourceCommit,
          firstProductCommit,
        };
      }
      if (pos < firstRes.pos) {
        return {
          ok: false,
          violations: [`Mode A violation: product commit ${entry.sha} precedes first Resource commit ${firstResourceCommit}. Commit Resource updates BEFORE modifying apps/.`],
          firstResourceCommit,
          firstProductCommit,
        };
      }
      return {
        ok: false,
        violations: [`Mode A violation: commit ${entry.sha} modifies ${rule.id} product code before its required Resource update (${rule.supportPaths}) was committed in a prior commit.`],
        firstResourceCommit,
        firstProductCommit,
      };
    }
    return null;
  };

  // Only commits up to lastResourcePos can ever violate per-surface ordering (commits after lastRes have all resources strictly prior).
  const initialWindow = allShas.slice(0, Math.min(windowLimit, 32));
  let violationOrder = inspectProductEntries(cwd, initialWindow, checkEntry);
  if (!violationOrder && windowLimit > initialWindow.length) {
    const appShas = gitRunChecked(cwd, [
      'rev-list', '--reverse', '--no-merges', `${mergeBase}..${head}`, '--', ...APP_PATHSPECS,
    ]).trim().split(/\r?\n/).filter(Boolean);
    const remaining = appShas.filter((sha) => {
      const pos = posBySha.get(sha);
      return pos !== undefined && pos >= initialWindow.length && pos < windowLimit;
    });
    violationOrder = inspectProductEntries(cwd, remaining, checkEntry);
  }

  return {
    committedResourceFiles,
    committedDeclaredSurfaces,
    order: violationOrder || { ok: true, violations: [], firstResourceCommit, firstProductCommit },
  };
}
