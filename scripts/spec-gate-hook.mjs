// Pre-write hook payload analyzer: extracts target paths, resolves symlinks,
// tracks shell cd/pushd directories, and enforces write-intent fail-closed rules.

import { existsSync, realpathSync, statSync } from 'node:fs';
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

const WRITE_TOOL_NAME_RE = /(?:write|edit|mutat|modif|creat|delet|remov|mov|renam|replac|insert|patch|apply|updat|set|put|exec|run|shell|file|fs)/i;
const PATH_STRING_KEYS = new Set([
  'Path', 'path', 'TargetFile', 'targetFile', 'file_path', 'filePath', 'relative_path',
  'relativePath', 'FilePath', 'filename', 'file', 'old_path', 'new_path', 'oldPath',
  'newPath', 'source', 'destination', 'src', 'dst', 'from', 'to', 'target', 'dir', 'directory',
]);
const PATH_ARRAY_KEYS = new Set(['paths', 'files', 'file_paths', 'target_files']);
const COMMAND_STRING_KEYS = new Set(['command', 'CommandLine', 'cmd', 'script']);

// Put client2 before cli and enforce a strict trailing boundary so apps/client2/... never truncates to apps/cli.
export const EMBEDDED_REPO_PATH_RE = /(?:^|[\s"'`(:=,+/-])((?:apps\/(?:core|runtime|client2|cli)(?=$|\/|[\s"'`<>|;,)])(?:\/[^\s"'`<>|;,)]+)?|(?:openspec|contracts|prototypes|test-cases\/fixtures\/(?:db|crypto))\/[^\s"'`<>|;,)]+))/g;

const SHELL_WRITE_SHAPE_RE = new RegExp([
  '(?<![-=!<>])[0-9]*>>?(?!&|=)',
  '\\b(?:tee|cp|mv|rm|rmdir|touch|mkdir|install|dd|truncate|ln|chmod|chown|patch|sponge|tar|unzip)\\b',
  '\\bsed\\b[^\\n;|&]*\\s-[a-zA-Z]*i',
  '\\bperl\\b[^\\n;|&]*\\s-[a-zA-Z]*i',
  '\\bawk\\b[^\\n;|&]*\\s-i\\s+inplace\\b',
  '\\bgit\\s+(?:apply|checkout\\s+--|restore|reset|clean|rm|mv|revert|cherry-pick)\\b',
  '\\b(?:node|python|python3|ruby|perl|php)\\b[^\\n;|&]*\\s-(?:e|c|p)\\b',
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
      try {
        return path.join(realpathSync(cur), ...tail);
      } catch {
        // continue walking up to nearest existing ancestor
      }
    }
  }
}

function stripQuotes(token) {
  const trimmed = String(token || '').trim();
  if ((trimmed.startsWith('"') && trimmed.endsWith('"')) || (trimmed.startsWith("'") && trimmed.endsWith("'"))) {
    return trimmed.slice(1, -1);
  }
  return trimmed;
}

function collectEmbeddedPaths(str, out) {
  const normalized = str.replaceAll('\\', '/');
  for (const match of normalized.matchAll(EMBEDDED_REPO_PATH_RE)) {
    const candidate = match[1].replace(/[.,;:!?'"`]+$/, '');
    if (candidate) out.push(candidate);
  }
}

function walkArgumentPaths(value, out, state, depth = 0) {
  if (value == null) return;
  if (depth > MAX_WALK_DEPTH) {
    state.truncated = true;
    return;
  }
  if (typeof value === 'string') {
    state.strings.push(value);
    collectEmbeddedPaths(value, out);
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) walkArgumentPaths(item, out, state, depth + 1);
    return;
  }
  if (typeof value === 'object') {
    const dirKey = typeof value.path === 'string' ? 'path'
      : (typeof value.dir === 'string' ? 'dir'
        : (typeof value.directory === 'string' ? 'directory' : null));
    const childKey = typeof value.name === 'string' ? 'name'
      : (typeof value.filename === 'string' ? 'filename' : null);
    const joinedFromSplit = Boolean(dirKey && childKey && value[dirKey].trim() && value[childKey].trim() && !path.isAbsolute(value[childKey].trim()));
    if (joinedFromSplit) {
      out.push(`${value[dirKey].trim().replace(/[/\\]+$/, '')}/${value[childKey].trim()}`);
    }
    for (const [key, val] of Object.entries(value)) {
      if (joinedFromSplit && (key === dirKey || key === childKey)) continue;
      if (COMMAND_STRING_KEYS.has(key) && typeof val === 'string' && val.trim()) {
        state.commands.push(val);
      }
      if (PATH_STRING_KEYS.has(key) && typeof val === 'string' && val.trim()) {
        out.push(val.trim());
      } else if (PATH_ARRAY_KEYS.has(key) && Array.isArray(val)) {
        for (const item of val) {
          if (typeof item === 'string' && item.trim()) out.push(item.trim());
        }
      }
      walkArgumentPaths(val, out, state, depth + 1);
    }
  }
}

function isRealAppDirectory(raw, rel, realAbs) {
  const norm = normalizePath(rel).replace(/\/+$/, '');
  if (!/^apps\/(?:core|runtime|cli|client2)(?:\/|$)/.test(norm)) return false;
  if (/[\\/]$/.test(String(raw || ''))) return true;
  if (existsSync(realAbs)) {
    try {
      return statSync(realAbs).isDirectory();
    } catch {
      return true;
    }
  }
  return false;
}

function tokenizeStage(stage) {
  const tokens = [];
  const re = /"[^"]*"|'[^']*'|[^\s]+/g;
  for (const m of stage.matchAll(re)) tokens.push(stripQuotes(m[0]));
  return tokens;
}

function extractStageWriteDestinations(stage) {
  const destinations = [];
  let hasOpaqueWrite = false;

  // 1. Output redirections (>, >>, 1>, 2>) excluding fd duplications like 2>&1.
  for (const m of stage.matchAll(/(?<![-=!<>])[0-9]*>>?(?!&|=)\s*([^\s;&|<>'"]+|"[^"]+"|'[^']+')/g)) {
    destinations.push(stripQuotes(m[1]));
  }
  // 2. dd of=<dest>
  for (const m of stage.matchAll(/\bof=([^\s;&|<>'"]+|"[^"]+"|'[^']+')/g)) {
    destinations.push(stripQuotes(m[1]));
  }
  // 3. Inline script interpreters or patch/git-apply cannot have destinations statically verified.
  if (/\b(?:node|python|python3|ruby|perl|php)\b[^\n;|&]*\s-(?:e|c|p)\b/i.test(stage)
    || /\b(?:patch|tar|unzip)\b/i.test(stage)
    || /\bgit\s+(?:apply|reset|clean)\b/i.test(stage)) {
    hasOpaqueWrite = true;
  }

  const withoutRedirects = stage.replace(/(?<![-=!<>])[0-9]*>>?(?!&|=)\s*(?:[^\s;&|<>'"]+|"[^"]+"|'[^']+')/g, ' ');
  const tokens = tokenizeStage(withoutRedirects);
  if (tokens.length === 0) return { destinations, hasOpaqueWrite };

  const cmd = tokens[0].toLowerCase();
  const positional = tokens.slice(1).filter((tok) => tok && !tok.startsWith('-'));
  if (cmd === 'tee' || cmd === 'touch' || cmd === 'mkdir' || cmd === 'rm' || cmd === 'rmdir' || cmd === 'truncate' || cmd === 'sponge') {
    for (const arg of positional) destinations.push(arg);
  } else if (cmd === 'cp' || cmd === 'mv' || cmd === 'ln' || cmd === 'install') {
    if (positional.length >= 2) destinations.push(positional[positional.length - 1]);
    else if (positional.length === 1) destinations.push(positional[0]);
  } else if (cmd === 'sed' && /\s-[a-zA-Z]*i/.test(stage) && positional.length >= 2) {
    for (const arg of positional.slice(1)) destinations.push(arg);
  } else if (['set-content', 'add-content', 'out-file', 'copy-item', 'move-item', 'remove-item', 'new-item', 'clear-content'].includes(cmd)) {
    for (let i = 1; i < tokens.length; i += 1) {
      if (/^-(?:path|filepath|literalpath|destination)$/i.test(tokens[i]) && tokens[i + 1]) {
        destinations.push(tokens[i + 1]);
        i += 1;
      }
    }
    if (destinations.length === 0 && positional.length > 0) destinations.push(positional[0]);
  } else if (cmd === 'git' && tokens[1] && ['checkout', 'restore', 'rm', 'mv'].includes(tokens[1].toLowerCase())) {
    const ddIdx = tokens.indexOf('--');
    const args = ddIdx >= 0 ? tokens.slice(ddIdx + 1) : tokens.slice(2).filter((t) => !t.startsWith('-'));
    for (const arg of args) destinations.push(arg);
  }

  return { destinations, hasOpaqueWrite };
}

function analyzeShellCommand(command, initialCwd, repoReal) {
  const hasWriteShape = SHELL_WRITE_SHAPE_RE.test(command);
  const targets = [];
  let effectiveCwd = resolveRealPath(initialCwd);
  const dirStack = [];
  let enteredAppsDir = null;
  let ambiguousDir = null;
  let verifiedExternalWrite = false;
  let unverifiableWrite = false;

  const recordResolved = (rawToken, baseDir) => {
    if (!rawToken) return;
    if (DYNAMIC_SHELL_TOKEN_RE.test(rawToken)) {
      unverifiableWrite = true;
      return;
    }
    const abs = path.isAbsolute(rawToken) ? path.resolve(rawToken) : path.resolve(baseDir, rawToken);
    const realAbs = resolveRealPath(abs);
    const rel = path.relative(repoReal, realAbs);
    if (!rel || rel.startsWith('..') || path.isAbsolute(rel)) {
      verifiedExternalWrite = true;
      return;
    }
    const norm = normalizePath(rel);
    if (isRealAppDirectory(rawToken, norm, realAbs)) {
      ambiguousDir = norm;
    }
    targets.push(norm);
  };

  const segments = command.split(/(?:&&|\|\||;|\r?\n)/);
  for (const rawSeg of segments) {
    const seg = rawSeg.trim();
    if (!seg) continue;

    const cdMatch = seg.match(/^(?:cd|pushd|Set-Location|sl)\s+([^\s;&|\n'"]+|"[^"]+"|'[^']+')/i);
    if (cdMatch && !seg.includes('|')) {
      const cdArg = stripQuotes(cdMatch[1]);
      if (cdArg === '-' || DYNAMIC_SHELL_TOKEN_RE.test(cdArg)) {
        unverifiableWrite = true;
      } else {
        const prevCwd = effectiveCwd;
        if (/^pushd\b/i.test(seg)) dirStack.push(prevCwd);
        effectiveCwd = resolveRealPath(path.isAbsolute(cdArg) ? path.resolve(cdArg) : path.resolve(prevCwd, cdArg));
        const relAfterCd = path.relative(repoReal, effectiveCwd);
        if (relAfterCd && !relAfterCd.startsWith('..') && !path.isAbsolute(relAfterCd)) {
          const normCd = normalizePath(relAfterCd);
          if (/^apps\/(?:core|runtime|cli|client2)(?:\/|$)/.test(normCd)) {
            enteredAppsDir = normCd;
          }
        }
      }
      continue;
    }
    if (/^popd\b/i.test(seg) && dirStack.length > 0) {
      effectiveCwd = dirStack.pop();
      continue;
    }

    const stages = seg.split(/\|/);
    for (const stage of stages) {
      const { destinations, hasOpaqueWrite } = extractStageWriteDestinations(stage.trim());
      if (hasOpaqueWrite) unverifiableWrite = true;
      for (const dest of destinations) {
        recordResolved(dest, effectiveCwd);
      }
      const embedded = [];
      collectEmbeddedPaths(stage, embedded);
      for (const emb of embedded) {
        recordResolved(emb, initialCwd);
      }
    }
  }

  return {
    hasWriteShape,
    targets: [...new Set(targets)],
    enteredAppsDir,
    ambiguousDir,
    verifiedExternalWrite,
    unverifiableWrite,
  };
}

export function extractHookTargetInfo(payload, repoRoot) {
  const toolCall = payload?.toolCall || payload?.tool_call || {};
  const toolName = String(toolCall.name || payload?.tool_name || payload?.toolName || '');
  const args = toolCall.args || toolCall.arguments || toolCall.input
    || payload?.tool_input || payload?.args || payload?.arguments || payload?.input || {};
  const cwd = payload?.cwd ? path.resolve(payload.cwd) : repoRoot;
  const repoReal = resolveRealPath(repoRoot);
  const rawPaths = [];
  const walkState = { truncated: false, commands: [], strings: [] };
  const isMcp = toolName === 'call_mcp_tool';
  const effectiveTool = isMcp ? String(args.ToolName || args.tool_name || args.tool || 'call_mcp_tool') : (toolName || 'unknown_tool');

  if (READ_ONLY_TOOLS.has(effectiveTool)) {
    return { targets: [], unverifiableReason: null };
  }

  const scanRoot = isMcp ? (args.Arguments || args.arguments || args.input || args) : args;
  walkArgumentPaths(scanRoot, rawPaths, walkState, 0);

  if (walkState.truncated) {
    return {
      targets: [],
      unverifiableReason: `Spec gate failed closed: argument nesting exceeded depth limit (${MAX_WALK_DEPTH}) for '${effectiveTool}'.`,
    };
  }

  if (SHELL_TOOLS.has(effectiveTool)) {
    const commandStrings = walkState.commands.length > 0 ? walkState.commands : walkState.strings;
    const allTargets = [];
    let anyWriteShape = false;
    let ambiguousDir = null;
    let enteredAppsDir = null;
    let verifiedExternalWrite = false;
    let unverifiableWrite = false;

    for (const cmd of commandStrings) {
      const analysis = analyzeShellCommand(cmd, cwd, repoReal);
      if (analysis.hasWriteShape) anyWriteShape = true;
      allTargets.push(...analysis.targets);
      if (analysis.ambiguousDir) ambiguousDir = analysis.ambiguousDir;
      if (analysis.enteredAppsDir) enteredAppsDir = analysis.enteredAppsDir;
      if (analysis.verifiedExternalWrite) verifiedExternalWrite = true;
      if (analysis.unverifiableWrite) unverifiableWrite = true;
    }

    if (!anyWriteShape) {
      return { targets: [], unverifiableReason: null };
    }

    const targets = [...new Set(allTargets)];
    if (targets.some((file) => Boolean(classifyProductFile(file)))) {
      return { targets, unverifiableReason: null };
    }
    if (ambiguousDir) {
      return {
        targets,
        unverifiableReason: `Spec gate failed closed: directory or ambiguous write target under apps/ ('${ambiguousDir}') for '${effectiveTool}'.`,
      };
    }
    if (unverifiableWrite) {
      if (enteredAppsDir) {
        return {
          targets,
          unverifiableReason: `Spec gate failed closed: directory or ambiguous write target under apps/ ('${enteredAppsDir}') for '${effectiveTool}'.`,
        };
      }
      return {
        targets,
        unverifiableReason: `Spec gate failed closed: unverifiable write target for '${effectiveTool}'. Pass explicit repo file paths or use a path-addressable file tool.`,
      };
    }
    if (targets.length === 0 && !verifiedExternalWrite) {
      return {
        targets: [],
        unverifiableReason: `Spec gate failed closed: unverifiable write target for '${effectiveTool}'. Pass explicit repo file paths or use a path-addressable file tool.`,
      };
    }
    return { targets, unverifiableReason: null };
  }

  const relPaths = [];
  let hasExternalFile = false;
  let ambiguousDir = null;

  for (const raw of rawPaths) {
    const abs = path.isAbsolute(raw) ? path.resolve(raw) : path.resolve(cwd, raw);
    const realAbs = resolveRealPath(abs);
    const rel = path.relative(repoReal, realAbs);
    if (!rel || rel.startsWith('..') || path.isAbsolute(rel)) {
      if (!/[\\/]$/.test(raw) && !(existsSync(realAbs) && statSync(realAbs).isDirectory())) {
        hasExternalFile = true;
      }
      continue;
    }
    const norm = normalizePath(rel);
    if (isRealAppDirectory(raw, norm, realAbs) && !isExemptAppPath(norm)) {
      ambiguousDir = norm;
    }
    relPaths.push(norm);
  }

  const targets = [...new Set(relPaths)];
  if (ambiguousDir && !targets.some((file) => Boolean(classifyProductFile(file)))) {
    return {
      targets,
      unverifiableReason: `Spec gate failed closed: directory or ambiguous write target under apps/ ('${ambiguousDir}') for '${effectiveTool}'.`,
    };
  }
  if (targets.length === 0) {
    if (hasExternalFile) {
      return { targets: [], unverifiableReason: null };
    }
    const hasWriteArgShape = walkState.strings.some((s) => SHELL_WRITE_SHAPE_RE.test(s));
    if (DIRECT_FILE_TOOLS.has(effectiveTool) || isMcp || WRITE_TOOL_NAME_RE.test(effectiveTool) || hasWriteArgShape) {
      return {
        targets: [],
        unverifiableReason: `Spec gate failed closed: unverifiable write target for '${effectiveTool}'. Pass explicit repo file paths or use a path-addressable file tool.`,
      };
    }
    return { targets: [], unverifiableReason: null };
  }
  return { targets, unverifiableReason: null };
}

export function extractHookTargetPaths(payload, repoRoot) {
  return extractHookTargetInfo(payload, repoRoot).targets;
}
