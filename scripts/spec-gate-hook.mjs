// Pre-write hook payload analyzer: extracts target paths, resolves symlinks,
// tracks shell cd/pushd directories, and enforces write-intent fail-closed rules.

import { existsSync, realpathSync, statSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { classifyProductFile, isExemptAppPath, normalizePath } from './sync-surfaces.mjs';

export const MAX_WALK_DEPTH = 16;

const READ_ONLY_TOOLS = new Set([
  'find_symbol', 'find_referencing_symbols', 'find_implementations', 'find_declaration',
  'get_symbols_overview', 'get_diagnostics_for_file', 'read_memory', 'list_memories',
  'get_current_config', 'initial_instructions', 'onboarding', 'activate_project',
  'read_file', 'read_resource', 'list_resources', 'search_web', 'web_fetch', 'WebFetch',
  'WebSearch', 'Task', 'Glob', 'Grep', 'Read', 'LS', 'whoami', 'docs', 'search',
]);
const DIRECT_FILE_TOOLS = new Set([
  'write_file', 'edit_file', 'write_to_file', 'replace_file_content',
  'multi_replace_file_content', 'Write', 'Edit', 'MultiEdit', 'NotebookEdit',
  'create_text_file', 'replace_content', 'replace_in_files', 'replace_symbol_body',
  'insert_after_symbol', 'insert_before_symbol', 'rename_symbol', 'safe_delete_symbol',
  'move_file', 'delete_file', 'apply_patch',
]);
const SHELL_TOOLS = new Set([
  'Bash', 'bash', 'sh', 'shell', 'run_command', 'execute_shell_command',
  'execute_command', 'run_shell_command', 'terminal', 'exec', 'powershell', 'pwsh',
]);
const READ_ONLY_SHELL_VERBS = new Set([
  'cat', 'head', 'tail', 'less', 'more', 'grep', 'egrep', 'fgrep', 'rg', 'ag',
  'ls', 'll', 'dir', 'stat', 'file', 'wc', 'diff', 'cmp', 'md5sum', 'sha256sum',
  'shasum', 'pwd', 'which', 'where', 'type', 'echo', 'printf', 'true', 'false',
  'test', '[', 'readlink', 'realpath', 'basename', 'dirname', 'nl', 'od',
  'hexdump', 'xxd', 'strings', 'tree', 'du', 'df', 'env', 'printenv', 'uname',
  'whoami', 'id', 'date',
]);
const READ_ONLY_GIT_SUBCOMMANDS = new Set([
  'status', 'log', 'diff', 'show', 'blame', 'grep', 'ls-files', 'rev-parse',
  'rev-list', 'cat-file', 'branch', 'tag', 'describe', 'shortlog', 'for-each-ref',
  'merge-base', 'check-ignore', 'config', 'remote', 'add', 'commit', 'push', 'fetch',
]);
const WRITE_TOOL_NAME_RE = /(?:write|edit|mutat|modif|creat|delet|remov|mov|renam|replac|insert|patch|apply|updat|set|put|exec|run|shell|file|fs)/i;
const PATH_STRING_KEYS = new Set([
  'Path', 'path', 'TargetFile', 'targetFile', 'file_path', 'filePath', 'relative_path',
  'relativePath', 'FilePath', 'filename', 'file', 'old_path', 'new_path', 'oldPath',
  'newPath', 'source', 'destination', 'src', 'dst', 'from', 'to', 'target', 'dir', 'directory',
]);
const PATH_ARRAY_KEYS = new Set(['paths', 'files', 'file_paths', 'target_files']);
const COMMAND_STRING_KEYS = new Set(['command', 'CommandLine', 'cmd', 'script']);
const DIRECT_FILE_BODY_KEYS = new Set([
  'Content', 'content', 'Target', 'Replacement', 'TargetContent', 'ReplacementContent',
  'old_string', 'new_string', 'old_str', 'new_str', 'CodeContent', 'body', 'text',
]);

export const EMBEDDED_REPO_PATH_RE = /(?:^|[\s"'`(:=,+/-])((?:apps\/(?:core|runtime|client2|cli)(?=$|\/|[\s"'`<>|;,)])(?:\/[^\s"'`<>|;,)]+)?|(?:openspec|contracts|prototypes|test-cases\/fixtures\/(?:db|crypto))\/[^\s"'`<>|;,)]+))/g;

const SHELL_WRITE_SHAPE_RE = new RegExp([
  '(?<![-=!<>])[0-9]*>>?(?!&|=)',
  '\\b(?:tee|cp|mv|rm|rmdir|touch|mkdir|install|dd|truncate|ln|patch|sponge|rsync|scp|chmod|chown|tar|unzip)\\b',
  '\\bcurl\\b[^\\n;|&]*(?:\\s-(?:o|O)\\b|\\s--(?:output|remote-name)(?:\\s|=|$))',
  '\\bwget\\b[^\\n;|&]*(?:\\s-O\\b|\\s--output-document(?:\\s|=|$)|\\shttps?:\\/\\/)',
  '\\bsed\\b[^\\n;|&]*(?:\\s-[a-zA-Z]*i|\\s--in-place\\b)',
  '\\bperl\\b[^\\n;|&]*\\s-[a-zA-Z]*i',
  '\\bawk\\b[^\\n;|&]*\\s-i\\s+inplace\\b',
  '\\bfind\\b[^\\n;|&]*\\s-(?:delete|exec|execdir)\\b',
  '\\bgit\\s+(?:apply|restore|clean|rm|mv|revert|cherry-pick|merge|pull)\\b',
  '\\bgit\\s+checkout\\s+(?:--(?:\\s|$)|[^\\n;|&]*\\s--(?:\\s|$)|[^\\n;|&]*\\s-(?:f|p)\\b|[^\\n;|&]*--force\\b)',
  '\\bgit\\s+reset\\b[^\\n;|&]*--(?:hard|merge|keep)\\b',
  '\\bgit\\s+stash\\s+(?:pop|apply)\\b',
  '\\b(?:node|bun|deno)\\b[^\\n;|&]*(?:\\s-(?:e|p)\\b|\\s--(?:eval|print)(?:\\s|=|$))',
  '\\b(?:python|python3|ruby|perl|php)\\b[^\\n;|&]*\\s-(?:e|c|p)\\b',
  '\\b(?:Set-Content|Add-Content|Out-File|Copy-Item|Move-Item|Remove-Item|New-Item|Clear-Content)\\b',
].join('|'), 'i');

const DYNAMIC_SHELL_TOKEN_RE = /(?:\$|\$\(|`|\*|\?)/;

export function resolveRealPath(absPath) {
  const resolved = path.resolve(absPath);
  try {
    return realpathSync(resolved);
  } catch {
    let cur = resolved;
    const tail = [];
    while (true) {
      const parent = path.dirname(cur);
      if (parent === cur) return resolved;
      tail.unshift(path.basename(cur));
      cur = parent;
      try { return path.join(realpathSync(cur), ...tail); } catch { /* keep walking up */ }
    }
  }
}

export function normalizeShellPathText(str) {
  return String(str || '').replace(/\\([/._ -])/g, '$1').replaceAll('\\', '/').replace(/(?<![:/])\/\/+/g, '/');
}

function stripQuotes(token) {
  const trimmed = String(token || '').trim();
  if ((trimmed.startsWith('"') && trimmed.endsWith('"')) || (trimmed.startsWith("'") && trimmed.endsWith("'"))) {
    return trimmed.slice(1, -1);
  }
  return trimmed;
}

function scanUnquotedShell(text) {
  let inSingle = false;
  let inDouble = false;
  let unquoted = '';
  const redirects = [];

  for (let i = 0; i < text.length; i += 1) {
    const ch = text[i];
    if (!inSingle && ch === '\\' && i + 1 < text.length) {
      unquoted += inDouble ? ' ' : text.slice(i, i + 2);
      i += 1;
      continue;
    }
    if (!inDouble && ch === "'") { inSingle = !inSingle; unquoted += "'"; continue; }
    if (!inSingle && ch === '"') { inDouble = !inDouble; unquoted += '"'; continue; }
    if (inSingle || inDouble) { unquoted += ' '; continue; }
    unquoted += ch;
    if (ch === '>') {
      const prev = i > 0 ? text[i - 1] : '';
      const isAppend = text[i + 1] === '>';
      const afterIdx = isAppend ? i + 2 : i + 1;
      const next = text[afterIdx] || '';
      if (!/[-=!<>]/.test(prev) && next !== '&' && next !== '=') {
        let j = afterIdx;
        while (j < text.length && /\s/.test(text[j])) j += 1;
        let tok = '';
        let q = '';
        while (j < text.length) {
          const c = text[j];
          if (!q && /[\s;&|<>]/.test(c)) break;
          if (!q && (c === '"' || c === "'")) { q = c; j += 1; continue; }
          if (q && c === q) { q = ''; j += 1; continue; }
          if (q !== "'" && c === '\\' && j + 1 < text.length) { tok += text[j + 1]; j += 2; continue; }
          tok += c;
          j += 1;
        }
        if (tok) redirects.push(tok);
        if (isAppend) { unquoted += '>'; i += 1; }
      }
    }
  }
  return { unquoted, redirects };
}

function collectEmbeddedPaths(str, out) {
  const normalized = normalizeShellPathText(str);
  for (const match of normalized.matchAll(EMBEDDED_REPO_PATH_RE)) {
    const candidate = match[1].replace(/[.,;:!?'"`]+$/, '');
    if (candidate) out.push(candidate);
  }
}

function walkArgumentPaths(value, out, state, depth = 0, skipBodyKeys = false) {
  if (value == null) return;
  if (depth > MAX_WALK_DEPTH) { state.truncated = true; return; }
  if (typeof value === 'string') {
    state.strings.push(value);
    collectEmbeddedPaths(value, out);
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) walkArgumentPaths(item, out, state, depth + 1, skipBodyKeys);
    return;
  }
  if (typeof value === 'object') {
    const dirKey = typeof value.path === 'string' ? 'path'
      : (typeof value.dir === 'string' ? 'dir' : (typeof value.directory === 'string' ? 'directory' : null));
    const childKey = typeof value.name === 'string' ? 'name'
      : (typeof value.filename === 'string' ? 'filename' : null);
    const joined = Boolean(dirKey && childKey && value[dirKey].trim() && value[childKey].trim() && !path.isAbsolute(value[childKey].trim()));
    if (joined) out.push(`${value[dirKey].trim().replace(/[/\\]+$/, '')}/${value[childKey].trim()}`);
    for (const [key, val] of Object.entries(value)) {
      if (joined && (key === dirKey || key === childKey)) continue;
      if (COMMAND_STRING_KEYS.has(key) && typeof val === 'string' && val.trim()) state.commands.push(val);
      if (PATH_STRING_KEYS.has(key) && typeof val === 'string' && val.trim()) { out.push(val.trim()); continue; }
      if (PATH_ARRAY_KEYS.has(key) && Array.isArray(val)) {
        for (const item of val) if (typeof item === 'string' && item.trim()) out.push(item.trim());
        continue;
      }
      if (skipBodyKeys && DIRECT_FILE_BODY_KEYS.has(key)) continue;
      walkArgumentPaths(val, out, state, depth + 1, skipBodyKeys);
    }
  }
}

function isRealAppDirectory(raw, rel, realAbs) {
  const norm = normalizePath(rel).replace(/\/+$/, '');
  if (!/^apps\/(?:core|runtime|cli|client2)(?:\/|$)/.test(norm)) return false;
  if (/[\\/]$/.test(String(raw || ''))) return true;
  if (existsSync(realAbs)) {
    try { return statSync(realAbs).isDirectory(); } catch { return true; }
  }
  return false;
}

function tokenizeStage(stage) {
  const tokens = [];
  for (const m of stage.matchAll(/"[^"]*"|'[^']*'|[^\s]+/g)) tokens.push(stripQuotes(m[0]));
  return tokens;
}

function getGitSubcommand(tokens) {
  for (let i = 1; i < tokens.length; i += 1) {
    const tok = tokens[i];
    if (tok === '-C' || tok === '-c' || tok === '--git-dir' || tok === '--work-tree') { i += 1; continue; }
    if (tok.startsWith('-')) continue;
    return { sub: tok.toLowerCase(), idx: i };
  }
  return { sub: '', idx: -1 };
}

function isReadOnlyStage(stage, unquotedStage, redirects) {
  if (redirects.length > 0 || SHELL_WRITE_SHAPE_RE.test(unquotedStage)) return false;
  const tokens = tokenizeStage(stage);
  if (tokens.length === 0) return true;
  const cmd = tokens[0].toLowerCase();
  if (READ_ONLY_SHELL_VERBS.has(cmd)) return true;
  if (cmd === 'sed') return !/\s(?:-[a-zA-Z]*i|--in-place\b)/.test(unquotedStage);
  if (cmd === 'git') {
    const { sub } = getGitSubcommand(tokens);
    if (sub === 'reset') return !/--(?:hard|merge|keep)\b/i.test(unquotedStage);
    return READ_ONLY_GIT_SUBCOMMANDS.has(sub);
  }
  return false;
}

function extractFlagValues(tokens, shortFlags, longFlags) {
  const values = [];
  for (let i = 1; i < tokens.length; i += 1) {
    const tok = tokens[i];
    if (shortFlags.includes(tok) || longFlags.includes(tok)) {
      if (tokens[i + 1]) { values.push(tokens[i + 1]); i += 1; }
      continue;
    }
    for (const lf of longFlags) if (tok.startsWith(`${lf}=`)) values.push(tok.slice(lf.length + 1));
  }
  return values;
}

function extractStageWriteDestinations(stage, unquotedStage, redirects, effectiveCwd, repoReal) {
  const destinations = [...redirects];
  let hasOpaqueWrite = false;
  for (const m of stage.matchAll(/\bof=([^\s;&|<>'"]+|"[^"]+"|'[^']+')/g)) destinations.push(stripQuotes(m[1]));

  if (/\b(?:node|bun|deno)\b[^\n;|&]*(?:\s-(?:e|p)\b|\s--(?:eval|print)(?:\s|=|$))/i.test(unquotedStage)
    || /\b(?:python|python3|ruby|perl|php)\b[^\n;|&]*\s-(?:e|c|p)\b/i.test(unquotedStage)
    || /\bpatch\b/i.test(unquotedStage)
    || /\bfind\b[^\n;|&]*\s-(?:delete|exec|execdir)\b/i.test(unquotedStage)
    || /\bgit\s+(?:apply|clean|merge|pull|revert|cherry-pick)\b/i.test(unquotedStage)
    || /\bgit\s+reset\b[^\n;|&]*--(?:hard|merge|keep)\b/i.test(unquotedStage)
    || /\bgit\s+stash\s+(?:pop|apply)\b/i.test(unquotedStage)) {
    hasOpaqueWrite = true;
  }

  const tokens = tokenizeStage(stage);
  if (tokens.length === 0) return { destinations, hasOpaqueWrite };
  const cmd = tokens[0].toLowerCase();
  const positional = tokens.slice(1).filter((tok) => tok && !tok.startsWith('-') && tok !== '>' && tok !== '>>');

  if (['tee', 'touch', 'mkdir', 'rm', 'rmdir', 'truncate', 'sponge'].includes(cmd)) {
    destinations.push(...positional);
  } else if (['cp', 'mv', 'ln', 'install', 'rsync', 'scp'].includes(cmd)) {
    if (positional.length > 0) destinations.push(positional[positional.length - 1]);
  } else if (cmd === 'chmod' || cmd === 'chown') {
    destinations.push(...positional.slice(1));
  } else if (cmd === 'curl') {
    const outVals = extractFlagValues(tokens, ['-o'], ['--output']);
    destinations.push(...outVals);
    if (outVals.length === 0 && tokens.some((t) => t === '-O' || t === '--remote-name')) destinations.push(effectiveCwd);
  } else if (cmd === 'wget') {
    const outVals = extractFlagValues(tokens, ['-O'], ['--output-document']);
    for (const v of outVals) if (v !== '-') destinations.push(v);
    if (outVals.length === 0 && !tokens.includes('--spider')) destinations.push(effectiveCwd);
  } else if (cmd === 'tar' || cmd === 'unzip') {
    const candidates = [...extractFlagValues(tokens, ['-C', '-d'], ['--directory']), ...positional];
    const inApps = (p) => /^apps\/(?:core|runtime|cli|client2)(?:\/|$)/.test(
      normalizePath(path.relative(repoReal, resolveRealPath(path.isAbsolute(p) ? p : path.resolve(effectiveCwd, normalizeShellPathText(p))))),
    );
    if (candidates.some(inApps) || /^apps\/(?:core|runtime|cli|client2)(?:\/|$)/.test(normalizePath(path.relative(repoReal, effectiveCwd)))) {
      hasOpaqueWrite = true;
    } else if (candidates.length > 0) {
      destinations.push(candidates[0]);
    }
  } else if (cmd === 'sed' && /\s(?:-[a-zA-Z]*i|--in-place\b)/.test(unquotedStage) && positional.length >= 2) {
    destinations.push(...positional.slice(1));
  } else if (['set-content', 'add-content', 'out-file', 'copy-item', 'move-item', 'remove-item', 'new-item', 'clear-content'].includes(cmd)) {
    const psVals = extractFlagValues(tokens, [], ['-path', '-filepath', '-literalpath', '-destination'].concat(['-Path', '-FilePath', '-LiteralPath', '-Destination']));
    destinations.push(...(psVals.length > 0 ? psVals : positional.slice(0, 1)));
  } else if (cmd === 'git') {
    const { sub, idx } = getGitSubcommand(tokens);
    if (['checkout', 'restore', 'rm', 'mv'].includes(sub)) {
      const ddIdx = tokens.indexOf('--', idx + 1);
      destinations.push(...(ddIdx >= 0 ? tokens.slice(ddIdx + 1) : tokens.slice(idx + 1).filter((t) => !t.startsWith('-'))));
    }
  }
  return { destinations, hasOpaqueWrite };
}

function parseCdTarget(segTokens) {
  let idx = 1;
  let sawDoubleDash = false;
  while (idx < segTokens.length) {
    const tok = segTokens[idx];
    if (!sawDoubleDash && tok === '--') { sawDoubleDash = true; idx += 1; continue; }
    if (!sawDoubleDash && /^-(?:[PLen]+|Path|LiteralPath)$/i.test(tok)) { idx += 1; continue; }
    break;
  }
  let cdArg = segTokens[idx];
  if (!cdArg) return { cdArg: os.homedir(), dynamic: false };
  if (cdArg === '-') return { cdArg: null, dynamic: true };
  const home = os.homedir();
  if (cdArg === '~' || cdArg.startsWith('~/') || cdArg.startsWith('~\\')) cdArg = path.join(home, cdArg.slice(1));
  else if (/^\$(?:HOME|\{HOME\})(?:$|[\\/])/.test(cdArg)) cdArg = path.join(home, cdArg.replace(/^\$(?:HOME|\{HOME\})/, ''));
  cdArg = normalizeShellPathText(cdArg);
  return DYNAMIC_SHELL_TOKEN_RE.test(cdArg) ? { cdArg: null, dynamic: true } : { cdArg, dynamic: false };
}

function analyzeShellCommand(command, initialCwd, repoReal) {
  const hasWriteShape = SHELL_WRITE_SHAPE_RE.test(scanUnquotedShell(command).unquoted);
  const targets = [];
  let effectiveCwd = resolveRealPath(initialCwd);
  const dirStack = [];
  let enteredAppsDir = null;
  let ambiguousDir = null;
  let verifiedExternalWrite = false;
  let unverifiableWrite = false;
  let allStagesReadOnly = true;

  const recordResolved = (rawToken, baseDir) => {
    if (!rawToken) return;
    const cleaned = normalizeShellPathText(rawToken);
    if (DYNAMIC_SHELL_TOKEN_RE.test(cleaned)) { unverifiableWrite = true; return; }
    const realAbs = resolveRealPath(path.isAbsolute(cleaned) ? path.resolve(cleaned) : path.resolve(baseDir, cleaned));
    const rel = path.relative(repoReal, realAbs);
    if (!rel || rel.startsWith('..') || path.isAbsolute(rel)) { verifiedExternalWrite = true; return; }
    const norm = normalizePath(rel);
    if (isRealAppDirectory(cleaned, norm, realAbs)) ambiguousDir = norm;
    targets.push(norm);
  };

  for (const rawSeg of command.split(/(?:&&|\|\||;|\r?\n)/)) {
    const seg = rawSeg.trim();
    if (!seg) continue;
    const segTokens = tokenizeStage(seg);
    const firstVerb = (segTokens[0] || '').toLowerCase();
    if (['cd', 'pushd', 'set-location', 'sl'].includes(firstVerb) && !seg.includes('|')) {
      const { cdArg, dynamic } = parseCdTarget(segTokens);
      if (dynamic || !cdArg) { unverifiableWrite = true; continue; }
      if (firstVerb === 'pushd') dirStack.push(effectiveCwd);
      const candidateDir = resolveRealPath(path.isAbsolute(cdArg) ? path.resolve(cdArg) : path.resolve(effectiveCwd, cdArg));
      if (!existsSync(candidateDir) || !statSync(candidateDir).isDirectory()) unverifiableWrite = true;
      effectiveCwd = candidateDir;
      const relCd = path.relative(repoReal, effectiveCwd);
      if (relCd && !relCd.startsWith('..') && !path.isAbsolute(relCd)) {
        const normCd = normalizePath(relCd);
        if (/^apps\/(?:core|runtime|cli|client2)(?:\/|$)/.test(normCd)) enteredAppsDir = normCd;
      }
      continue;
    }
    if (firstVerb === 'popd' && dirStack.length > 0) { effectiveCwd = dirStack.pop(); continue; }

    for (const rawStage of seg.split(/\|/)) {
      const stage = rawStage.trim();
      if (!stage) continue;
      const { unquoted, redirects } = scanUnquotedShell(stage);
      if (!isReadOnlyStage(stage, unquoted, redirects)) allStagesReadOnly = false;
      const { destinations, hasOpaqueWrite } = extractStageWriteDestinations(stage, unquoted, redirects, effectiveCwd, repoReal);
      if (hasOpaqueWrite) unverifiableWrite = true;
      for (const dest of destinations) recordResolved(dest, effectiveCwd);
      const embedded = [];
      collectEmbeddedPaths(stage, embedded);
      for (const emb of embedded) recordResolved(emb, initialCwd);
    }
  }
  return { hasWriteShape, allStagesReadOnly, targets: [...new Set(targets)], enteredAppsDir, ambiguousDir, verifiedExternalWrite, unverifiableWrite };
}

export function extractHookTargetInfo(payload, repoRoot, { launchCwd = repoRoot } = {}) {
  const toolCall = payload?.toolCall || payload?.tool_call || {};
  const toolName = String(toolCall.name || payload?.tool_name || payload?.toolName || '');
  const args = toolCall.args || toolCall.arguments || toolCall.input
    || payload?.tool_input || payload?.args || payload?.arguments || payload?.input || {};
  const repoReal = resolveRealPath(repoRoot);
  const rawPaths = [];
  const walkState = { truncated: false, commands: [], strings: [] };
  const isMcp = toolName === 'call_mcp_tool';
  const effectiveTool = isMcp ? String(args.ToolName || args.tool_name || args.tool || 'call_mcp_tool') : (toolName || 'unknown_tool');

  if (READ_ONLY_TOOLS.has(effectiveTool)) return { targets: [], unverifiableReason: null };

  const cwd = payload?.cwd ? path.resolve(payload.cwd) : path.resolve(launchCwd);
  const relCwd = path.relative(repoReal, resolveRealPath(cwd));
  const cwdOutsideRepo = relCwd.startsWith('..') || path.isAbsolute(relCwd);
  const scanRoot = isMcp ? (args.Arguments || args.arguments || args.input || args) : args;
  const skipBodyKeys = DIRECT_FILE_TOOLS.has(effectiveTool) && effectiveTool !== 'apply_patch';
  walkArgumentPaths(scanRoot, rawPaths, walkState, 0, skipBodyKeys);

  if (walkState.truncated) {
    return { targets: [], unverifiableReason: `Spec gate failed closed: argument nesting exceeded depth limit (${MAX_WALK_DEPTH}) for '${effectiveTool}'.` };
  }
  if (cwdOutsideRepo) {
    const allAbsolute = !SHELL_TOOLS.has(effectiveTool) && rawPaths.length > 0
      && rawPaths.every((item) => path.isAbsolute(normalizeShellPathText(item)));
    if (!allAbsolute) {
      return { targets: [], unverifiableReason: `Spec gate failed closed: payload cwd '${cwd}' is outside repository root '${repoRoot}'.` };
    }
  }

  if (SHELL_TOOLS.has(effectiveTool)) {
    const cmds = walkState.commands.length > 0 ? walkState.commands : walkState.strings;
    const allTargets = [];
    let anyWriteShape = false;
    let allReadOnly = true;
    let ambiguousDir = null;
    let enteredAppsDir = null;
    let verifiedExternalWrite = false;
    let unverifiableWrite = false;

    for (const cmd of cmds) {
      const a = analyzeShellCommand(cmd, cwd, repoReal);
      if (a.hasWriteShape) anyWriteShape = true;
      if (!a.allStagesReadOnly) allReadOnly = false;
      allTargets.push(...a.targets);
      if (a.ambiguousDir) ambiguousDir = a.ambiguousDir;
      if (a.enteredAppsDir) enteredAppsDir = a.enteredAppsDir;
      if (a.verifiedExternalWrite) verifiedExternalWrite = true;
      if (a.unverifiableWrite) unverifiableWrite = true;
    }

    const targets = [...new Set(allTargets)];
    const hasGoverned = targets.some((file) => Boolean(classifyProductFile(file)));
    if (hasGoverned && !allReadOnly) return { targets, unverifiableReason: null };
    if (!anyWriteShape) return { targets: [], unverifiableReason: null };
    if (hasGoverned) return { targets, unverifiableReason: null };
    if (ambiguousDir) {
      return { targets, unverifiableReason: `Spec gate failed closed: directory or ambiguous write target under apps/ ('${ambiguousDir}') for '${effectiveTool}'.` };
    }
    if (unverifiableWrite) {
      return {
        targets,
        unverifiableReason: enteredAppsDir
          ? `Spec gate failed closed: directory or ambiguous write target under apps/ ('${enteredAppsDir}') for '${effectiveTool}'.`
          : `Spec gate failed closed: unverifiable write target for '${effectiveTool}'. Pass explicit repo file paths or use a path-addressable file tool.`,
      };
    }
    if (targets.length === 0 && !verifiedExternalWrite) {
      return { targets: [], unverifiableReason: `Spec gate failed closed: unverifiable write target for '${effectiveTool}'. Pass explicit repo file paths or use a path-addressable file tool.` };
    }
    return { targets, unverifiableReason: null };
  }

  const relPaths = [];
  let hasExternalFile = false;
  let ambiguousDir = null;
  for (const raw of rawPaths) {
    const cleaned = normalizeShellPathText(raw);
    const realAbs = resolveRealPath(path.isAbsolute(cleaned) ? path.resolve(cleaned) : path.resolve(cwd, cleaned));
    const rel = path.relative(repoReal, realAbs);
    if (!rel || rel.startsWith('..') || path.isAbsolute(rel)) {
      if (!/[\\/]$/.test(cleaned) && !(existsSync(realAbs) && statSync(realAbs).isDirectory())) hasExternalFile = true;
      continue;
    }
    const norm = normalizePath(rel);
    if (isRealAppDirectory(cleaned, norm, realAbs) && !isExemptAppPath(norm)) ambiguousDir = norm;
    relPaths.push(norm);
  }

  const targets = [...new Set(relPaths)];
  if (ambiguousDir && !targets.some((file) => Boolean(classifyProductFile(file)))) {
    return { targets, unverifiableReason: `Spec gate failed closed: directory or ambiguous write target under apps/ ('${ambiguousDir}') for '${effectiveTool}'.` };
  }
  if (targets.length === 0) {
    if (hasExternalFile) return { targets: [], unverifiableReason: null };
    const hasWriteArgShape = walkState.strings.some((s) => SHELL_WRITE_SHAPE_RE.test(scanUnquotedShell(s).unquoted));
    if (DIRECT_FILE_TOOLS.has(effectiveTool) || isMcp || WRITE_TOOL_NAME_RE.test(effectiveTool) || hasWriteArgShape) {
      return { targets: [], unverifiableReason: `Spec gate failed closed: unverifiable write target for '${effectiveTool}'. Pass explicit repo file paths or use a path-addressable file tool.` };
    }
    return { targets: [], unverifiableReason: null };
  }
  return { targets, unverifiableReason: null };
}

export function extractHookTargetPaths(payload, repoRoot, opts) {
  return extractHookTargetInfo(payload, repoRoot, opts).targets;
}
