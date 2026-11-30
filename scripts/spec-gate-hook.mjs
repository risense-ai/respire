// Pre-write hook payload analyzer for structured, path-addressable file-edit and MCP tools.
// Read-only tools allow immediately; all non-file or shell-execution tools fail closed unconditionally.
// Git pre-commit, pre-push, and CI enforce Mode A deterministically on all disk changes.

import { existsSync, lstatSync, realpathSync, statSync } from 'node:fs';
import path from 'node:path';
import { classifyProductFile, isExemptAppPath, normalizePath } from './sync-surfaces.mjs';

export const MAX_WALK_DEPTH = 16;
export const MAX_HOOK_TARGETS = 512;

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
export const EMBEDDED_REPO_PATH_RE = /(?:^|[\s"'`(:=,+/-])((?:apps\/(?:core|runtime|client2|cli)(?=$|\/|[\s"'`<>|;,)])(?:\/[^\s"'`<>|;,)]+)?|(?:openspec|contracts|prototypes|test-cases\/fixtures\/(?:db|crypto))\/[^\s"'`<>|;,)]+))/g;
const PATCH_HEADER_RE = /^(?:\*\*\* (?:Update File|Add File|Delete File|Move to):[ \t]*(.+)|(?:---|\+\+\+)[ \t]+(?:[ab]\/)?([^\t\r\n]+?)(?:\t.*)?)$/gm;

export function isReadOnlyToolPayload(payload) {
  const toolCall = payload?.toolCall || payload?.tool_call || {};
  const toolName = String(toolCall.name || payload?.tool_name || payload?.toolName || '');
  const args = toolCall.args || toolCall.arguments || toolCall.input
    || payload?.tool_input || payload?.args || payload?.arguments || payload?.input || {};
  const effectiveTool = toolName === 'call_mcp_tool'
    ? String(args.ToolName || args.tool_name || args.tool || 'call_mcp_tool')
    : (toolName || 'unknown_tool');
  return READ_ONLY_TOOLS.has(effectiveTool);
}

export function resolveRealPath(absPath, cache = null) {
  const resolved = path.resolve(absPath);
  if (cache && cache.has(resolved)) return cache.get(resolved);
  const parent = path.dirname(resolved);
  if (parent !== resolved) {
    const realParent = resolveRealPath(parent, cache);
    const candidate = path.join(realParent, path.basename(resolved));
    let out = candidate;
    try {
      if (lstatSync(candidate).isSymbolicLink()) out = realpathSync(candidate);
    } catch {
      // leaf does not exist yet; realParent is already canonical
    }
    if (cache) cache.set(resolved, out);
    return out;
  }
  let out = resolved;
  try { out = realpathSync(resolved); } catch { /* filesystem root */ }
  if (cache) cache.set(resolved, out);
  return out;
}

export function normalizePathText(str) {
  const text = String(str || '');
  if (/^[a-zA-Z]:\\/.test(text)) return text.replaceAll('\\', '/').replace(/(?<![:/])\/\/+/g, '/');
  return text.replace(/\\\//g, '/').replaceAll('\\', '/').replace(/(?<![:/])\/\/+/g, '/');
}

function collectPatchHeaderPaths(str, out) {
  for (const match of str.matchAll(PATCH_HEADER_RE)) {
    const raw = (match[1] || match[2] || '').trim().replace(/^["']|["']$/g, '');
    if (raw && raw !== '/dev/null') out.push(raw);
  }
}

function collectEmbeddedPaths(str, out, isPatchTool = false) {
  if (isPatchTool) collectPatchHeaderPaths(str, out);
  const normalized = normalizePathText(str);
  for (const match of normalized.matchAll(EMBEDDED_REPO_PATH_RE)) {
    const candidate = match[1].replace(/[.,;:!?'"`]+$/, '');
    if (candidate) out.push(candidate);
  }
}

function walkArgumentPaths(value, out, state, depth = 0, { skipBodyKeys = false, isPatchTool = false } = {}) {
  if (value == null) return;
  if (depth > MAX_WALK_DEPTH) { state.truncated = true; return; }
  if (typeof value === 'string') {
    collectEmbeddedPaths(value, out, isPatchTool);
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) walkArgumentPaths(item, out, state, depth + 1, { skipBodyKeys, isPatchTool });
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
      if (PATH_STRING_KEYS.has(key) && typeof val === 'string' && val.trim()) {
        state.hasStructuredPath = true;
        out.push(val.trim());
        continue;
      }
      if (PATH_ARRAY_KEYS.has(key) && Array.isArray(val)) {
        for (const item of val) {
          if (typeof item === 'string' && item.trim()) {
            state.hasStructuredPath = true;
            out.push(item.trim());
          }
        }
        continue;
      }
      if (skipBodyKeys && DIRECT_FILE_BODY_KEYS.has(key)) continue;
      walkArgumentPaths(val, out, state, depth + 1, { skipBodyKeys, isPatchTool });
    }
  }
}

function isRealAppDirectory(raw, rel, realAbs) {
  const norm = normalizePath(rel).replace(/\/+$/, '');
  if (!/^apps(?:\/(?:core|runtime|cli|client2))?(?:\/|$)/.test(norm)) return false;
  if (norm === 'apps') return true;
  if (/[\\/]$/.test(String(raw || ''))) return true;
  if (existsSync(realAbs)) {
    try { return statSync(realAbs).isDirectory(); } catch { return true; }
  }
  return false;
}

export function extractHookTargetInfo(payload, repoRoot, { launchCwd = repoRoot } = {}) {
  const toolCall = payload?.toolCall || payload?.tool_call || {};
  const toolName = String(toolCall.name || payload?.tool_name || payload?.toolName || '');
  const args = toolCall.args || toolCall.arguments || toolCall.input
    || payload?.tool_input || payload?.args || payload?.arguments || payload?.input || {};
  const isMcp = toolName === 'call_mcp_tool';
  const effectiveTool = isMcp ? String(args.ToolName || args.tool_name || args.tool || 'call_mcp_tool') : (toolName || 'unknown_tool');

  if (READ_ONLY_TOOLS.has(effectiveTool)) return { targets: [], unverifiableReason: null };

  // Inverted fail-closed policy: only READ_ONLY_TOOLS, DIRECT_FILE_TOOLS, or MCP tools with explicit
  // structured path keys are accepted; all shell tools and unenumerated top-level tools fail closed.
  if (SHELL_TOOLS.has(effectiveTool) || (!DIRECT_FILE_TOOLS.has(effectiveTool) && !isMcp)) {
    return {
      targets: [],
      unverifiableReason: `Spec gate failed closed: tool '${effectiveTool}' cannot be statically verified in pre-write hook mode. Scope pre-write matchers to path-addressable file/MCP tools; git pre-commit, pre-push, and CI enforce Mode A on all resulting file changes.`,
    };
  }

  const realCache = new Map();
  const repoReal = resolveRealPath(repoRoot, realCache);
  const rawPaths = [];
  const walkState = { truncated: false, hasStructuredPath: false };
  const cwd = payload?.cwd ? path.resolve(payload.cwd) : path.resolve(launchCwd);
  const relCwd = path.relative(repoReal, resolveRealPath(cwd, realCache));
  const cwdOutsideRepo = relCwd.startsWith('..') || path.isAbsolute(relCwd);
  const scanRoot = isMcp ? (args.Arguments || args.arguments || args.input || args) : args;
  const isPatchTool = effectiveTool === 'apply_patch';
  const skipBodyKeys = DIRECT_FILE_TOOLS.has(effectiveTool) && !isPatchTool;
  walkArgumentPaths(scanRoot, rawPaths, walkState, 0, { skipBodyKeys, isPatchTool });

  if (walkState.truncated) {
    return { targets: [], unverifiableReason: `Spec gate failed closed: argument nesting exceeded depth limit (${MAX_WALK_DEPTH}) for '${effectiveTool}'.` };
  }
  const uniqueRawPaths = [...new Set(rawPaths.map(normalizePathText))];
  if (uniqueRawPaths.length > MAX_HOOK_TARGETS) {
    return { targets: [], unverifiableReason: `Spec gate failed closed: target count exceeded limit (${MAX_HOOK_TARGETS}) for '${effectiveTool}'.` };
  }
  if (!DIRECT_FILE_TOOLS.has(effectiveTool) && !walkState.hasStructuredPath) {
    return {
      targets: [],
      unverifiableReason: `Spec gate failed closed: unverifiable write target for '${effectiveTool}'. Pass explicit repo file paths or use a path-addressable file tool.`,
    };
  }
  if (cwdOutsideRepo) {
    const allAbsolute = uniqueRawPaths.length > 0 && uniqueRawPaths.every((item) => path.isAbsolute(item));
    if (!allAbsolute) {
      return { targets: [], unverifiableReason: `Spec gate failed closed: payload cwd '${cwd}' is outside repository root '${repoRoot}'.` };
    }
  }

  const relPaths = [];
  let hasExternalFile = false;
  let ambiguousDir = null;
  for (const cleaned of uniqueRawPaths) {
    const realAbs = resolveRealPath(path.isAbsolute(cleaned) ? path.resolve(cleaned) : path.resolve(cwd, cleaned), realCache);
    const rel = path.relative(repoReal, realAbs);
    if (rel === '') { ambiguousDir = '.'; continue; }
    if (rel.startsWith('..') || path.isAbsolute(rel)) {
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
