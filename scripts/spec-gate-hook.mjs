// Pre-write hook payload analyzer for structured, path-addressable file-edit tools.
// Built-in read-only tools allow immediately; all shell and unenumerated tools fail closed unconditionally.
// Git pre-commit, pre-push, and CI enforce Mode A deterministically on all disk changes.

import { existsSync, lstatSync, readlinkSync, realpathSync, statSync } from 'node:fs';
import path from 'node:path';
import { isExemptAppPath, normalizePath } from './sync-surfaces.mjs';

export const MAX_WALK_DEPTH = 16;
export const MAX_HOOK_TARGETS = 512;
export const MAX_RAW_HOOK_ITEMS = 16384;
export const MAX_PATH_COMPONENTS = 256;
const IS_WIN = process.platform === 'win32';
const ROOT_RE = IS_WIN ? /^(?:[a-zA-Z]:[\\/]|[\\/]{2}[^\\/]+[\\/]+[^\\/]+[\\/]?|[\\/])/ : /^\//;
const SEP_RE = IS_WIN ? /[\\/]+/ : /\/+/;
const TRAIL_SEP_RE = IS_WIN ? /[\\/]$/ : /\/$/;
const MAX_SYMLINK_HOPS = 40;
const GLOB_META_RE = /[*?[\]{}]/;
const BARE_CONTAINER_OR_ANCESTOR_RE = /^(?:\.\.?|\/|[a-zA-Z]:\/?|apps(?:\/[^\s]*)?)$/i;

const GIT_PATH_ESCAPES = new Map([
  ['\\', 92], ['"', 34], ['/', 47], ['a', 7], ['b', 8],
  ['t', 9], ['n', 10], ['v', 11], ['f', 12], ['r', 13],
]);

const READ_ONLY_BUILTIN_TOOLS = new Set([
  'read_file', 'read_resource', 'list_resources', 'search_web', 'web_fetch',
  'WebFetch', 'WebSearch', 'Glob', 'Grep', 'Read', 'LS',
]);
const DIRECT_FILE_TOOLS = new Set([
  'write_file', 'edit_file', 'write_to_file', 'replace_file_content',
  'multi_replace_file_content', 'Write', 'Edit', 'MultiEdit', 'NotebookEdit',
  'create_text_file', 'replace_content', 'replace_in_files', 'replace_symbol_body',
  'insert_after_symbol', 'insert_before_symbol', 'rename_symbol', 'safe_delete_symbol',
  'move_file', 'delete_file', 'apply_patch',
]);
const SHELL_TOOLS = new Set([
  'Bash', 'bash', 'sh', 'shell', 'zsh', 'dash', 'ksh', 'run_command', 'execute_shell_command',
  'execute_command', 'run_shell_command', 'terminal', 'exec', 'powershell', 'pwsh',
  'subprocess', 'spawn',
]);
const PATH_STRING_KEYS = new Set([
  'Path', 'path', 'TargetFile', 'targetFile', 'file_path', 'filePath', 'relative_path',
  'relativePath', 'FilePath', 'filename', 'file', 'old_path', 'new_path', 'oldPath',
  'newPath', 'source', 'destination', 'src', 'dst', 'from', 'to', 'target', 'dir', 'directory',
]);
const PATH_ARRAY_KEYS = new Set(['paths', 'files', 'file_paths', 'target_files']);
const DIRECT_FILE_BODY_KEYS = new Set([
  'Content', 'content', 'Target', 'Replacement', 'TargetContent', 'ReplacementContent',
  'old_string', 'new_string', 'old_str', 'new_str', 'CodeContent', 'body', 'text',
]);

// Put client2 before cli and require a strict trailing boundary so apps/client2/... never truncates to apps/cli.
export const EMBEDDED_REPO_PATH_RE = /(?:^|[\s"'`(:=,+/-])((?:apps\/(?:core|runtime|client2|cli)(?=$|\/|[\s"'`<>|;,)])(?:\/[^\s"'`<>|;,)]+)?|(?:openspec|contracts|prototypes|test-cases\/fixtures\/(?:db|crypto))\/[^\s"'`<>|;,)]+))/gi;

export function isReadOnlyToolPayload(payload, { readOnlyMcpTools = null } = {}) {
  const toolCall = payload?.toolCall || payload?.tool_call || {};
  const toolName = String(toolCall.name || payload?.tool_name || payload?.toolName || '');
  if (!toolName) return false;
  if (toolName === 'call_mcp_tool') {
    if (!readOnlyMcpTools) return false;
    const args = toolCall.args || toolCall.arguments || toolCall.input
      || payload?.tool_input || payload?.args || payload?.arguments || payload?.input || {};
    const server = String(args.ServerName || args.server_name || args.server || '').toLowerCase();
    const mcpTool = String(args.ToolName || args.tool_name || args.tool || '');
    const allowedSet = server ? readOnlyMcpTools[server] : null;
    return Boolean(allowedSet && allowedSet.has(mcpTool));
  }
  return READ_ONLY_BUILTIN_TOOLS.has(toolName);
}

export function resolveRealPath(inputPath, baseDir = null, cache = null) {
  let components = 0;
  let symlinkHops = 0;
  const walk = (raw, relativeBase) => {
    const text = String(raw);
    const root = text.match(ROOT_RE);
    let base = relativeBase;
    if (root) {
      base = root[0];
      try { base = realpathSync(base); } catch { /* filesystem root */ }
    } else if (!base) {
      base = realpathSync(process.cwd());
    }
    for (const segment of text.slice(root?.[0].length || 0).split(SEP_RE)) {
      if (++components > MAX_PATH_COMPONENTS) {
        throw new Error(`path depth exceeded limit (${MAX_PATH_COMPONENTS})`);
      }
      if (!segment || segment === '.') continue;
      if (segment === '..') { base = path.dirname(base); continue; }
      const cacheKey = `${base}\0${segment}`;
      if (cache?.has(cacheKey)) { base = cache.get(cacheKey); continue; }
      const candidate = path.join(base, segment);
      let entry;
      try { entry = lstatSync(candidate); } catch (error) {
        if (error?.code !== 'ENOENT') throw error;
      }
      let resolved = candidate;
      if (entry?.isSymbolicLink()) {
        if (++symlinkHops > MAX_SYMLINK_HOPS) {
          throw new Error(`symlink hop count exceeded limit (${MAX_SYMLINK_HOPS})`);
        }
        const linkTarget = readlinkSync(candidate);
        const target = IS_WIN ? linkTarget.replace(/^\\\\\?\\UNC\\/i, '\\\\').replace(/^\\\\\?\\/, '') : linkTarget;
        resolved = walk(target, path.dirname(candidate));
      }
      if (cache) cache.set(cacheKey, resolved);
      base = resolved;
    }
    return base;
  };
  return walk(inputPath, baseDir === null ? null : resolveRealPath(baseDir, null, cache));
}

export function normalizePathText(str) {
  const text = String(str || '');
  if (/^[a-zA-Z]:\\/.test(text)) return text.replaceAll('\\', '/').replace(/(?<![:/])\/\/+/g, '/');
  return text.replace(/\\\//g, '/').replaceAll('\\', '/').replace(/(?<![:/])\/\/+/g, '/');
}

function unquotePatchToken(raw) {
  let trimmed = String(raw || '').trim();
  let quote = null;
  for (let i = 0; i < trimmed.length; i += 1) {
    const char = trimmed[i];
    if (char === '\\') { i += 1; continue; }
    if (quote) {
      if (char === quote) quote = null;
    } else if (char === '"' || char === "'") {
      quote = char;
    } else if (char === '\t') {
      trimmed = trimmed.slice(0, i).trim();
      break;
    }
  }
  if (!trimmed) return '';
  if (trimmed.startsWith('"')) {
    if (trimmed.length < 2 || !trimmed.endsWith('"')) return '';
    const token = trimmed.slice(1, -1);
    const bytes = [];
    for (const [part] of token.matchAll(/[^\\]+|\\(?:[0-3][0-7]{2}|.)?/gs)) {
      if (!part.startsWith('\\')) {
        for (const byte of Buffer.from(part, 'utf8')) bytes.push(byte);
      } else if (part.length === 4) {
        bytes.push(parseInt(part.slice(1), 8));
      } else {
        const byte = GIT_PATH_ESCAPES.get(part[1]);
        if (byte === undefined) return '';
        bytes.push(byte);
      }
    }
    try {
      return new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(Uint8Array.from(bytes));
    } catch {
      return '';
    }
  }
  if (trimmed.length >= 2 && trimmed[0] === "'" && trimmed[trimmed.length - 1] === "'") {
    return trimmed.slice(1, -1).replace(/\\([\\'/])/g, '$1');
  }
  return trimmed;
}

function isSafeRelativePatchPath(p) {
  return Boolean(p) && p !== '/dev/null' && !p.startsWith('/') && !p.startsWith('\\') && !path.isAbsolute(p);
}

function parseUnifiedDiffPath(raw, expectedPrefix) {
  const token = unquotePatchToken(raw);
  if (!token) return { valid: false, path: null };
  if (token === '/dev/null') return { valid: true, path: null };
  // Preserve repeated slashes until the stripped path has been checked.
  const norm = IS_WIN ? token.replace(/\\\//g, '/').replaceAll('\\', '/') : token;
  if (norm.startsWith(`${expectedPrefix}/`)) {
    const stripped = norm.slice(expectedPrefix.length + 1);
    return isSafeRelativePatchPath(stripped) ? { valid: true, path: stripped } : { valid: false, path: null };
  }
  return { valid: false, path: null };
}

function collectPatchHeaderPaths(str, addPath, state) {
  const rawStr = String(str || '');
  const lines = rawStr.split(/\r?\n/);
  if (/\r?\n$/.test(rawStr)) lines.pop();
  let sectionMode = 'none';
  let sawV4a = false;
  let sawUnified = false;
  let inHunk = false;
  let oldRemaining = 0;
  let newRemaining = 0;
  let hunkCounted = false;
  function finishCountedHunk() {
    if (inHunk && hunkCounted && (oldRemaining !== 0 || newRemaining !== 0)) {
      state.unparseablePatch = true;
    }
    inHunk = false;
    hunkCounted = false;
  }
  function markUnified() {
    sawUnified = true;
    if (sawV4a) state.unparseablePatch = true;
  }
  for (let i = 0; i < lines.length && !state.tooManyRaw && !state.tooManyUnique; i += 1) {
    const line = lines[i];
    const patchMarker = /^\*\*\* (?:Begin Patch|End Patch|End of File)\b/.test(line);
    const patchFileMatch = line.match(/^\*\*\* (?:Update File|Add File|Delete File|Move to):(?:[ \t]*(.*)$)?/);
    if (patchMarker || patchFileMatch) {
      finishCountedHunk();
      sawV4a = true;
      if (sawUnified) {
        state.unparseablePatch = true;
      } else if (patchFileMatch) {
        sectionMode = 'v4a';
        const cleaned = unquotePatchToken(patchFileMatch[1]);
        if (!cleaned || cleaned === '/dev/null') state.unparseablePatch = true;
        else addPath(cleaned);
      } else if (line.startsWith('*** Begin Patch')) {
        sectionMode = 'v4a';
      } else if (line.startsWith('*** End Patch')) {
        sectionMode = 'none';
      }
      continue;
    }
    if (sectionMode === 'v4a') {
      if (line === '') continue;
      if (line.startsWith('@@')) {
        if (/^@@ -\d/.test(line) || !/^@@(?:$|[ \t])/.test(line)) state.unparseablePatch = true;
        continue;
      }
      if (line.startsWith('\\') || line.startsWith(' ')) continue;
      if (line.startsWith('-') || line.startsWith('+')) {
        const nextLine = lines[i + 1] ?? '';
        if (/^---[ \t]/.test(line) && /^\+\+\+[ \t]/.test(nextLine)) {
          const oldToken = unquotePatchToken(line.slice(4));
          const newToken = unquotePatchToken(nextLine.slice(4));
          const afterNext = lines[i + 2] ?? '';
          if (oldToken === '/dev/null' || /^[ab]\//i.test(normalizePathText(oldToken))
            || newToken === '/dev/null' || /^[ab]\//i.test(normalizePathText(newToken))
            || /^@@ -\d/.test(afterNext)) {
            state.unparseablePatch = true;
          }
        }
        continue;
      }
      state.unparseablePatch = true;
      continue;
    }
    if (/^diff --git /.test(line)) {
      markUnified();
      finishCountedHunk();
      sectionMode = 'unified';
      const gitDiffMatch = line.match(/^diff --git[ \t]+(?:"a\/((?:[^"\\]|\\.)+)"|a\/(.+?))[ \t]+(?:"b\/((?:[^"\\]|\\.)+)"|b\/(.+))$/);
      if (!gitDiffMatch) state.unparseablePatch = true;
      else {
        const left = unquotePatchToken(gitDiffMatch[1] ? '"' + gitDiffMatch[1] + '"' : gitDiffMatch[2]);
        const right = unquotePatchToken(gitDiffMatch[3] ? '"' + gitDiffMatch[3] + '"' : gitDiffMatch[4]);
        if (isSafeRelativePatchPath(left) && isSafeRelativePatchPath(right)) { addPath(left); addPath(right); }
        else state.unparseablePatch = true;
      }
      continue;
    }
    const renameMatch = line.match(/^(?:rename|copy) (?:from|to)[ \t]*(.*)$/);
    if (renameMatch) {
      markUnified();
      finishCountedHunk();
      sectionMode = 'unified';
      const cleaned = unquotePatchToken(renameMatch[1]);
      if (!cleaned || cleaned === '/dev/null') state.unparseablePatch = true;
      else addPath(cleaned);
      continue;
    }
    const binaryMatch = line.match(/^Binary files[ \t]+(.+?)[ \t]+and[ \t]+(.+?)[ \t]+differ$/);
    if (binaryMatch) {
      markUnified();
      finishCountedHunk();
      sectionMode = 'unified';
      const left = parseUnifiedDiffPath(binaryMatch[1], 'a');
      const right = parseUnifiedDiffPath(binaryMatch[2], 'b');
      if (!left.valid || !right.valid || (!left.path && !right.path)) state.unparseablePatch = true;
      else {
        if (left.path) addPath(left.path);
        if (right.path) addPath(right.path);
      }
      continue;
    }
    if (/^GIT binary patch$/.test(line)) {
      markUnified();
      finishCountedHunk();
      sectionMode = 'unified';
      continue;
    }
    const hunk = line.match(/^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/);
    if (hunk) {
      markUnified();
      finishCountedHunk();
      sectionMode = 'counted-hunk';
      oldRemaining = Number(hunk[2] ?? 1);
      newRemaining = Number(hunk[4] ?? 1);
      inHunk = oldRemaining > 0 || newRemaining > 0;
      hunkCounted = inHunk;
      continue;
    }
    if (/^@@(?:$|[ \t])/.test(line)) {
      markUnified();
      finishCountedHunk();
      if (line.startsWith('@@ -')) state.unparseablePatch = true;
      sectionMode = 'unified';
      inHunk = true;
      continue;
    }
    if (line.startsWith('--- ') || line.startsWith('---\t')) {
      const nextLine = i + 1 < lines.length ? lines[i + 1] : '';
      const afterNext = i + 2 < lines.length ? lines[i + 2] : '';
      if (/^\+\+\+[ \t]/.test(nextLine) && (!inHunk || /^@@ -\d/.test(afterNext))) {
        markUnified();
        finishCountedHunk();
        const oldParsed = parseUnifiedDiffPath(line.slice(4), 'a');
        const newParsed = parseUnifiedDiffPath(nextLine.slice(4), 'b');
        if (!oldParsed.valid || !newParsed.valid || (!oldParsed.path && !newParsed.path)) {
          state.unparseablePatch = true;
        } else {
          sectionMode = 'unified';
          if (oldParsed.path) addPath(oldParsed.path);
          if (newParsed.path) addPath(newParsed.path);
        }
        i += 1;
        continue;
      }
    }
    if (inHunk && hunkCounted) {
      const marker = line[0] ?? ' ';
      if (marker === '\\') continue;
      if (marker === ' ' || marker === '-') oldRemaining -= 1;
      if (marker === ' ' || marker === '+') newRemaining -= 1;
      if (!' -+'.includes(marker) || oldRemaining < 0 || newRemaining < 0) {
        state.unparseablePatch = true;
        finishCountedHunk();
      } else if (oldRemaining === 0 && newRemaining === 0) {
        finishCountedHunk();
      }
    } else if (sectionMode === 'counted-hunk' && /^[ +\-]/.test(line) && line !== '-- ') {
      state.unparseablePatch = true;
    }
  }
  finishCountedHunk();
}

function collectEmbeddedPaths(str, addPath, state) {
  const trimmed = String(str || '').trim();
  if (!trimmed) return;
  if (trimmed.includes('\0')) {
    addPath(trimmed);
    return;
  }
  const normTrimmed = normalizePathText(trimmed).replace(/^\.\//, '');
  if (
    BARE_CONTAINER_OR_ANCESTOR_RE.test(normTrimmed)
    || (!/\s/.test(normTrimmed) && GLOB_META_RE.test(normTrimmed) && /(?:apps|\.\.|\/|\*\*)/i.test(normTrimmed))
  ) {
    addPath(trimmed);
    return;
  }
  const normalized = normalizePathText(str);
  for (const match of normalized.matchAll(EMBEDDED_REPO_PATH_RE)) {
    if (state.tooManyRaw || state.tooManyUnique) return;
    const candidate = match[1].replace(/[.,;:!?'"`]+$/, '');
    if (candidate) addPath(candidate);
  }
}

function walkArgumentPaths(value, addPath, state, depth = 0, { skipBodyKeys = false, isPatchTool = false } = {}) {
  if (value == null || state.truncated || state.tooManyRaw || state.tooManyUnique) return;
  if (depth > MAX_WALK_DEPTH) { state.truncated = true; return; }
  if (typeof value === 'string') {
    if (isPatchTool) collectPatchHeaderPaths(value, addPath, state);
    else collectEmbeddedPaths(value, addPath, state);
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) {
      if (state.truncated || state.tooManyRaw || state.tooManyUnique) return;
      walkArgumentPaths(item, addPath, state, depth + 1, { skipBodyKeys, isPatchTool });
    }
    return;
  }
  if (typeof value === 'object') {
    const dirKey = typeof value.path === 'string' ? 'path'
      : (typeof value.dir === 'string' ? 'dir' : (typeof value.directory === 'string' ? 'directory' : null));
    const childKey = typeof value.name === 'string' ? 'name'
      : (typeof value.filename === 'string' ? 'filename' : null);
    const joined = Boolean(dirKey && childKey && value[dirKey].trim() && value[childKey].trim() && !path.isAbsolute(value[childKey].trim()));
    if (joined) {
      state.hasStructuredPath = true;
      addPath(`${value[dirKey].trim().replace(IS_WIN ? /[/\\]+$/ : /\/+$/, '')}/${value[childKey].trim()}`);
    }
    for (const [key, val] of Object.entries(value)) {
      if (state.truncated || state.tooManyRaw || state.tooManyUnique) return;
      if (joined && (key === dirKey || key === childKey)) continue;
      if (PATH_STRING_KEYS.has(key) && typeof val === 'string' && val.trim()) {
        state.hasStructuredPath = true;
        addPath(val.trim());
        continue;
      }
      if (PATH_ARRAY_KEYS.has(key) && Array.isArray(val)) {
        for (const item of val) {
          if (state.truncated || state.tooManyRaw || state.tooManyUnique) return;
          if (typeof item === 'string') {
            if (item.trim()) {
              state.hasStructuredPath = true;
              addPath(item.trim());
            }
          } else if (item != null) {
            walkArgumentPaths(item, addPath, state, depth + 1, { skipBodyKeys, isPatchTool });
          }
        }
        continue;
      }
      if (skipBodyKeys && DIRECT_FILE_BODY_KEYS.has(key)) continue;
      walkArgumentPaths(val, addPath, state, depth + 1, { skipBodyKeys, isPatchTool });
    }
  }
}

function isRealAppDirectory(raw, rel, realAbs) {
  const norm = normalizePath(rel).replace(/\/+$/, '');
  if (!/^apps(?:\/|$)/i.test(norm)) return false;
  if (norm.toLowerCase() === 'apps' || (/^apps\/[^/]+$/i.test(norm) && !path.extname(norm))) return true;
  if (TRAIL_SEP_RE.test(String(raw || ''))) return true;
  if (existsSync(realAbs)) {
    try { return statSync(realAbs).isDirectory(); } catch { return true; }
  }
  return false;
}

export function extractHookTargetInfo(payload, repoRoot, { launchCwd = repoRoot, readOnlyMcpTools = null } = {}) {
  const toolCall = payload?.toolCall || payload?.tool_call || {};
  const toolName = String(toolCall.name || payload?.tool_name || payload?.toolName || '');
  const args = toolCall.args || toolCall.arguments || toolCall.input
    || payload?.tool_input || payload?.args || payload?.arguments || payload?.input || {};
  const isMcp = toolName === 'call_mcp_tool';
  const effectiveTool = isMcp ? String(args.ToolName || args.tool_name || args.tool || 'call_mcp_tool') : (toolName || 'unknown_tool');

  if (isReadOnlyToolPayload(payload, { readOnlyMcpTools })) return { targets: [], unverifiableReason: null };

  // Strict allowlist policy: only built-in read-only tools or enumerated DIRECT_FILE_TOOLS are accepted;
  // all shell tools, Task/subagent runners, and unenumerated top-level or MCP tools fail closed.
  if (SHELL_TOOLS.has(effectiveTool) || !DIRECT_FILE_TOOLS.has(effectiveTool)) {
    return {
      targets: [],
      unverifiableReason: `Spec gate failed closed: tool '${effectiveTool}' cannot be statically verified in pre-write hook mode. Scope pre-write matchers to path-addressable file tools; git pre-commit, pre-push, and CI enforce Mode A on all resulting file changes.`,
    };
  }

  const realCache = new Map();
  let repoReal;
  let cwd;
  let cwdReal;
  try {
    repoReal = resolveRealPath(repoRoot, null, realCache);
    const launchCwdReal = resolveRealPath(launchCwd, null, realCache);
    cwd = payload?.cwd ? String(payload.cwd) : String(launchCwd);
    cwdReal = payload?.cwd ? resolveRealPath(cwd, launchCwdReal, realCache) : launchCwdReal;
  } catch (error) {
    return { targets: [], unverifiableReason: `Spec gate failed closed: could not resolve repository path for '${effectiveTool}': ${error.message}.` };
  }
  const relCwd = path.relative(repoReal, cwdReal);
  const cwdOutsideRepo = relCwd.startsWith('..') || path.isAbsolute(relCwd);

  const uniqueRawPaths = new Set();
  const walkState = { truncated: false, tooManyRaw: false, tooManyUnique: false, rawCount: 0, hasStructuredPath: false };
  const addPath = (raw) => {
    walkState.rawCount += 1;
    if (walkState.rawCount > MAX_RAW_HOOK_ITEMS) { walkState.tooManyRaw = true; return; }
    const rawStr = String(raw || '');
    if (rawStr.includes('\0')) { walkState.nulByte = true; return; }
    const trimmed = rawStr.trim();
    if (!trimmed) return;
    if (GLOB_META_RE.test(trimmed)) { walkState.globTarget = trimmed; return; }
    const cleaned = IS_WIN ? normalizePathText(trimmed) : trimmed.replace(/(?<![:/])\/\/+/g, '/');
    if (!cleaned) return;
    uniqueRawPaths.add(cleaned);
    if (uniqueRawPaths.size > MAX_HOOK_TARGETS) walkState.tooManyUnique = true;
  };
  const scanRoot = isMcp ? (args.Arguments || args.arguments || args.input || args) : args;
  const isPatchTool = effectiveTool === 'apply_patch';
  const skipBodyKeys = !isPatchTool;
  walkArgumentPaths(scanRoot, addPath, walkState, 0, { skipBodyKeys, isPatchTool });

  if (walkState.nulByte) {
    return { targets: [], unverifiableReason: `Spec gate failed closed: NUL byte in target path for '${effectiveTool}'.` };
  }
  if (walkState.globTarget) {
    return { targets: [], unverifiableReason: `Spec gate failed closed: glob pattern target ('${walkState.globTarget}') cannot be statically verified for '${effectiveTool}'.` };
  }
  if (walkState.unparseablePatch) {
    return { targets: [], unverifiableReason: `Spec gate failed closed: unparseable patch header for '${effectiveTool}'.` };
  }

  if (walkState.truncated) {
    return { targets: [], unverifiableReason: `Spec gate failed closed: argument nesting exceeded depth limit (${MAX_WALK_DEPTH}) for '${effectiveTool}'.` };
  }
  if (walkState.tooManyUnique) {
    return { targets: [], unverifiableReason: `Spec gate failed closed: unique target count exceeded limit (${MAX_HOOK_TARGETS}) for '${effectiveTool}'.` };
  }
  if (walkState.tooManyRaw) {
    return { targets: [], unverifiableReason: `Spec gate failed closed: raw path item count exceeded work budget (${MAX_RAW_HOOK_ITEMS}; ${uniqueRawPaths.size} unique) for '${effectiveTool}'.` };
  }
  const dedupedRaw = [...uniqueRawPaths];
  if (cwdOutsideRepo) {
    const allAbsolute = dedupedRaw.length > 0 && dedupedRaw.every((item) => path.isAbsolute(item));
    if (!allAbsolute) {
      return { targets: [], unverifiableReason: `Spec gate failed closed: payload cwd '${cwd}' is outside repository root '${repoRoot}'.` };
    }
  }

  const relPaths = [];
  let hasExternalFile = false;
  let ambiguousDir = null;
  for (const cleaned of dedupedRaw) {
    let realAbs;
    try {
      realAbs = resolveRealPath(cleaned, cwdReal, realCache);
    } catch (error) {
      return { targets: [], unverifiableReason: `Spec gate failed closed: could not resolve target path for '${effectiveTool}': ${error.message}.` };
    }
    const rel = path.relative(repoReal, realAbs);
    if (rel === '') { ambiguousDir = '.'; continue; }
    const toRepo = path.relative(realAbs, repoReal);
    if (toRepo === '' || (!toRepo.startsWith('..') && !path.isAbsolute(toRepo))) {
      ambiguousDir = cleaned;
      continue;
    }
    if (rel.startsWith('..') || path.isAbsolute(rel)) {
      if (!TRAIL_SEP_RE.test(cleaned) && !(existsSync(realAbs) && statSync(realAbs).isDirectory())) hasExternalFile = true;
      continue;
    }
    const norm = normalizePath(rel);
    if (isRealAppDirectory(cleaned, norm, realAbs) && !isExemptAppPath(norm)) ambiguousDir = norm;
    relPaths.push(norm);
  }

  const targets = [...new Set(relPaths)];
  if (ambiguousDir) {
    return { targets, unverifiableReason: `Spec gate failed closed: directory or ambiguous write target under apps/ ('${ambiguousDir}') for '${effectiveTool}'.` };
  }
  if (targets.length === 0) {
    if (hasExternalFile) return { targets: [], unverifiableReason: null };
    return {
      targets: [],
      unverifiableReason: `Spec gate failed closed: unverifiable write target for '${effectiveTool}'. Pass explicit repo file paths or use a path-addressable file tool.`,
    };
  }
  return { targets, unverifiableReason: null };
}

export function extractHookTargetPaths(payload, repoRoot, opts) {
  return extractHookTargetInfo(payload, repoRoot, opts).targets;
}
