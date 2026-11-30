// Pre-write hook payload analyzer for structured, path-addressable file-edit tools.
// Built-in read-only tools allow immediately; all shell and unenumerated tools fail closed unconditionally.
// Git pre-commit, pre-push, and CI enforce Mode A deterministically on all disk changes.

import { existsSync, lstatSync, realpathSync, statSync } from 'node:fs';
import path from 'node:path';
import { isExemptAppPath, normalizePath } from './sync-surfaces.mjs';

export const MAX_WALK_DEPTH = 16;
export const MAX_HOOK_TARGETS = 512;
export const MAX_RAW_HOOK_ITEMS = 4096;
export const MAX_PATH_COMPONENTS = 256;
const GLOB_META_RE = /[*?[\]{}]/;
const BARE_CONTAINER_OR_ANCESTOR_RE = /^(?:\.\.?|\/|[a-zA-Z]:\/?|apps(?:\/.*)?)$/i;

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

export function resolveRealPath(absPath, cache = null) {
  const resolved = path.resolve(absPath);
  if (cache && cache.has(resolved)) return cache.get(resolved);
  const chain = [];
  let cur = resolved;
  while (true) {
    if (cache && cache.has(cur)) break;
    chain.push(cur);
    if (chain.length > MAX_PATH_COMPONENTS) {
      throw new Error(`path depth exceeded limit (${MAX_PATH_COMPONENTS})`);
    }
    const parent = path.dirname(cur);
    if (parent === cur) break;
    cur = parent;
  }
  let base = cache && cache.has(cur) ? cache.get(cur) : null;
  for (let i = chain.length - 1; i >= 0; i -= 1) {
    const entry = chain[i];
    if (base === null) {
      let rootReal = entry;
      try { rootReal = realpathSync(entry); } catch { /* filesystem root */ }
      base = rootReal;
    } else {
      const candidate = path.join(base, path.basename(entry));
      let out = candidate;
      try {
        if (lstatSync(candidate).isSymbolicLink()) out = realpathSync(candidate);
      } catch (err) {
        if (err?.code !== 'ENOENT') throw err;
        // leaf does not exist yet; parent is already canonical
      }
      base = out;
    }
    if (cache) cache.set(entry, base);
  }
  return base;
}

export function normalizePathText(str) {
  const text = String(str || '');
  if (/^[a-zA-Z]:\\/.test(text)) return text.replaceAll('\\', '/').replace(/(?<![:/])\/\/+/g, '/');
  return text.replace(/\\\//g, '/').replaceAll('\\', '/').replace(/(?<![:/])\/\/+/g, '/');
}

function unquotePatchToken(raw) {
  const trimmed = String(raw || '').trim();
  if (!trimmed) return '';
  if (trimmed.length >= 2 && trimmed[0] === '"' && trimmed[trimmed.length - 1] === '"') {
    return trimmed.slice(1, -1).replace(/\\([\\"/])/g, '$1');
  }
  if (trimmed.length >= 2 && trimmed[0] === "'" && trimmed[trimmed.length - 1] === "'") {
    return trimmed.slice(1, -1).replace(/\\([\\'/])/g, '$1');
  }
  return trimmed.split('\t')[0].trim();
}

function parseUnifiedDiffPath(raw, expectedPrefix) {
  const token = unquotePatchToken(raw);
  if (!token) return { valid: false, path: null };
  if (token === '/dev/null') return { valid: true, path: null };
  const norm = normalizePathText(token);
  if (norm.startsWith(`${expectedPrefix}/`)) {
    const stripped = norm.slice(expectedPrefix.length + 1);
    return stripped ? { valid: true, path: stripped } : { valid: false, path: null };
  }
  return { valid: false, path: null };
}

function collectPatchHeaderPaths(str, addPath, state) {
  const lines = String(str || '').split(/\r?\n/);
  let inHunk = false;
  for (let i = 0; i < lines.length && !state.tooMany; i += 1) {
    const line = lines[i];
    if (/^\*\*\* (?:Begin Patch|End Patch|End of File)\b/.test(line)) {
      inHunk = false;
      continue;
    }
    const patchFileMatch = line.match(/^\*\*\* (?:Update File|Add File|Delete File|Move to):[ \t]*(.+)$/);
    if (patchFileMatch) {
      inHunk = false;
      const cleaned = unquotePatchToken(patchFileMatch[1]);
      if (cleaned && cleaned !== '/dev/null') addPath(cleaned);
      continue;
    }
    const gitDiffMatch = line.match(/^diff --git[ \t]+(?:"a\/((?:[^"\\]|\\.)+)"|a\/(.+?))[ \t]+(?:"b\/((?:[^"\\]|\\.)+)"|b\/(.+))$/);
    if (gitDiffMatch) {
      inHunk = false;
      const left = (gitDiffMatch[1] || gitDiffMatch[2] || '').replace(/\\([\\"/])/g, '$1');
      const right = (gitDiffMatch[3] || gitDiffMatch[4] || '').replace(/\\([\\"/])/g, '$1');
      if (left) addPath(left);
      if (right) addPath(right);
      continue;
    }
    if (/^@@(?:$|[ \t])/.test(line)) {
      inHunk = true;
      continue;
    }
    if (line.startsWith('--- ') || line.startsWith('---\t')) {
      const nextLine = i + 1 < lines.length ? lines[i + 1] : '';
      const afterNext = i + 2 < lines.length ? lines[i + 2] : '';
      if ((nextLine.startsWith('+++ ') || nextLine.startsWith('+++\t')) && (!inHunk || /^@@ -\d/.test(afterNext))) {
        const oldParsed = parseUnifiedDiffPath(line.slice(4), 'a');
        const newParsed = parseUnifiedDiffPath(nextLine.slice(4), 'b');
        if (oldParsed.valid && newParsed.valid) {
          inHunk = false;
          if (oldParsed.path) addPath(oldParsed.path);
          if (newParsed.path) addPath(newParsed.path);
          i += 1;
          continue;
        }
      }
    }
    if (inHunk) continue;
    const renameMatch = line.match(/^(?:rename|copy) (?:from|to)[ \t]+(.+)$/);
    if (renameMatch) {
      const cleaned = unquotePatchToken(renameMatch[1]);
      if (cleaned && cleaned !== '/dev/null') addPath(cleaned);
      continue;
    }
    const binaryMatch = line.match(/^Binary files[ \t]+(.+?)[ \t]+and[ \t]+(.+?)[ \t]+differ$/);
    if (binaryMatch) {
      const left = parseUnifiedDiffPath(binaryMatch[1], 'a');
      const right = parseUnifiedDiffPath(binaryMatch[2], 'b');
      if (left.path) addPath(left.path);
      if (right.path) addPath(right.path);
    }
  }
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
    if (state.tooMany) return;
    const candidate = match[1].replace(/[.,;:!?'"`]+$/, '');
    if (candidate) addPath(candidate);
  }
}

function walkArgumentPaths(value, addPath, state, depth = 0, { skipBodyKeys = false, isPatchTool = false } = {}) {
  if (value == null || state.truncated || state.tooMany) return;
  if (depth > MAX_WALK_DEPTH) { state.truncated = true; return; }
  if (typeof value === 'string') {
    if (isPatchTool) collectPatchHeaderPaths(value, addPath, state);
    else collectEmbeddedPaths(value, addPath, state);
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) {
      if (state.truncated || state.tooMany) return;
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
      addPath(`${value[dirKey].trim().replace(/[/\\]+$/, '')}/${value[childKey].trim()}`);
    }
    for (const [key, val] of Object.entries(value)) {
      if (state.truncated || state.tooMany) return;
      if (joined && (key === dirKey || key === childKey)) continue;
      if (PATH_STRING_KEYS.has(key) && typeof val === 'string' && val.trim()) {
        state.hasStructuredPath = true;
        addPath(val.trim());
        continue;
      }
      if (PATH_ARRAY_KEYS.has(key) && Array.isArray(val)) {
        for (const item of val) {
          if (state.truncated || state.tooMany) return;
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
  if (norm.toLowerCase() === 'apps' || /^apps\/[^/]+$/i.test(norm)) return true;
  if (/[\\/]$/.test(String(raw || ''))) return true;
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
    repoReal = resolveRealPath(repoRoot, realCache);
    cwd = payload?.cwd ? path.resolve(payload.cwd) : path.resolve(launchCwd);
    cwdReal = resolveRealPath(cwd, realCache);
  } catch (error) {
    return { targets: [], unverifiableReason: `Spec gate failed closed: could not resolve repository path for '${effectiveTool}': ${error.message}.` };
  }
  const relCwd = path.relative(repoReal, cwdReal);
  const cwdOutsideRepo = relCwd.startsWith('..') || path.isAbsolute(relCwd);

  const uniqueRawPaths = new Set();
  const walkState = { truncated: false, tooMany: false, rawCount: 0, hasStructuredPath: false };
  const addPath = (raw) => {
    walkState.rawCount += 1;
    if (walkState.rawCount > MAX_RAW_HOOK_ITEMS) { walkState.tooMany = true; return; }
    const rawStr = String(raw || '');
    if (rawStr.includes('\0')) { walkState.nulByte = true; return; }
    const trimmed = rawStr.trim();
    if (!trimmed) return;
    if (GLOB_META_RE.test(trimmed)) { walkState.globTarget = trimmed; return; }
    const cleaned = normalizePathText(trimmed);
    if (!cleaned) return;
    uniqueRawPaths.add(cleaned);
    if (uniqueRawPaths.size > MAX_HOOK_TARGETS) walkState.tooMany = true;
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

  if (walkState.truncated) {
    return { targets: [], unverifiableReason: `Spec gate failed closed: argument nesting exceeded depth limit (${MAX_WALK_DEPTH}) for '${effectiveTool}'.` };
  }
  if (walkState.tooMany) {
    return { targets: [], unverifiableReason: `Spec gate failed closed: target count exceeded limit (${MAX_HOOK_TARGETS} unique / ${MAX_RAW_HOOK_ITEMS} raw) for '${effectiveTool}'.` };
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
      realAbs = resolveRealPath(path.isAbsolute(cleaned) ? path.resolve(cleaned) : path.resolve(cwd, cleaned), realCache);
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
      if (!/[\\/]$/.test(cleaned) && !(existsSync(realAbs) && statSync(realAbs).isDirectory())) hasExternalFile = true;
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
