import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const rustTest = /(?:(?:^|\/)tests\/.*|(?:^|\/|_)tests?)\.rs$/;
const catalogTest = /(?:(?:^|\/)tests\/.*\.rs$|(?:^|\/|_)tests?\.rs$|_test\.go$)/;
const frontendTest = /\.test\.(?:m?js|cjs|ts)$/;
const regressionTest = /(?:^test-cases\/(?:scenarios\/[^/]+\.ya?ml$|[^/]+-e2e\/.+\.(?:m?js|cjs|ts|rs|go|py)$)|(?:^|\/)tests\/.*\.rs$|(?:^|\/|_)tests?\.rs$|_test\.go$|\.test\.(?:m?js|cjs|ts)$|(?:^|\/)test-[^/]+\.(?:cjs|mjs|js)$)/;
const waiverDeclaration = /^ {0,3}(?:[-*] {1,4})?No-Drift:[ \t]*internal-bugfix\b(.*)$/gim;
const placeholderReason = /<[^<>]*>|\b(?:todo|tbd|placeholder)\b/i;

const rules = [
  {
    id: 'runtime-http',
    source: /^apps\/runtime\/crates\/commands\/src\/runtime_http\/v1\//,
    test: rustTest,
    supporting: /^(?:contracts\/runtime-api\/(?:openapi\.yaml$|fixtures\/)|openspec\/(?:changes\/|specs\/)|test-cases\/scenarios\/)/,
    supportPaths: 'contracts/runtime-api/openapi.yaml, contracts/runtime-api/fixtures/, openspec/changes/, openspec/specs/, or test-cases/scenarios/',
  },
  {
    id: 'model-catalog',
    source: /^(?:apps\/runtime\/crates\/app\/src\/embedding\/|apps\/runtime\/crates\/core-sdk\/src\/model_probe\/|apps\/client2\/internal\/host\/models_catalog\.go$)/,
    test: catalogTest,
    supporting: /^(?:contracts\/runtime-api\/(?:openapi\.yaml$|fixtures\/)|openspec\/(?:changes\/|specs\/)|prototypes\/(?:mock-api\/|pages\/)|test-cases\/scenarios\/)/,
    supportPaths: 'contracts/runtime-api/openapi.yaml, contracts/runtime-api/fixtures/, openspec/changes/, openspec/specs/, prototypes/mock-api/, prototypes/pages/, or test-cases/scenarios/',
  },
  {
    id: 'client2-ui',
    source: /^apps\/client2\/internal\/desktop\/frontend\/(?:pages|onboarding|memory|styles|ui)\//,
    test: frontendTest,
    supporting: /^(?:prototypes\/(?:pages\/|tokens\/|mock-api\/)|openspec\/(?:changes\/|specs\/)|test-cases\/client2-e2e\/)/,
    supportPaths: 'prototypes/pages/, prototypes/tokens/, prototypes/mock-api/, openspec/changes/, openspec/specs/, or test-cases/client2-e2e/',
  },
  {
    id: 'cli-surface',
    source: /^(?:apps\/cli\/cli\/src\/(?:main\.rs$|mcp\/)|apps\/cli\/crates\/commands\/src\/rpc\/)/,
    test: rustTest,
    supporting: /^(?:contracts\/runtime-api\/(?:openapi\.yaml$|fixtures\/)|openspec\/(?:changes\/|specs\/)|test-cases\/cli-e2e\/)/,
    supportPaths: 'contracts/runtime-api/openapi.yaml, contracts/runtime-api/fixtures/, openspec/changes/, openspec/specs/, or test-cases/cli-e2e/',
  },
];

function isWaiverBlockingGovernanceFile(file) {
  if (file === 'contracts/core-abi/README.md') return true;
  if (!/^(?:contracts|openspec|prototypes)\//.test(file)) return false;
  if (!/\.md$/i.test(file)) return true;
  return /^(?:openspec\/(?:changes|specs)\/|prototypes\/UI_PREVIEW_SPEC\.md$)/.test(file);
}

function countColumns(text, start = 0, initialCol = 0) {
  let col = initialCol;
  let index = start;
  for (; text[index] === ' ' || text[index] === '\t'; index++) {
    col += text[index] === '\t' ? 4 - (col % 4) : 1;
  }
  return { col, index };
}

function parseFenceOpener(rest, minContentCol, maxCloseCol) {
  const match = /^(`{3,}|~{3,})(.*)$/.exec(rest);
  if (!match || (match[1][0] === '`' && match[2].includes('`'))) return null;
  const fence = match[1];
  return { marker: fence[0], length: fence.length, minContentCol, maxCloseCol };
}

function isFenceCloser(line, fence) {
  const { col, index } = countColumns(line);
  const rest = line.slice(index).trimEnd();
  return col >= fence.minContentCol && col <= fence.maxCloseCol
    && rest.length >= fence.length && !rest.replaceAll(fence.marker, '');
}

function parseListPrefix(line, col, index, relCol = col) {
  const match = relCol <= 3 && /^((?:[-+*]|(\d{1,9})[.)]))([ \t]+)(.*)$/.exec(line.slice(index));
  if (!match) return null;
  const markerEndCol = col + match[1].length;
  const { col: afterWsCol, index: restIdx } = countColumns(line, index + match[1].length, markerEndCol);
  const gapCols = afterWsCol - markerEndCol;
  const contentCol = gapCols >= 5 ? markerEndCol + 1 : afterWsCol;
  return { marker: match[1], order: match[2] ?? null, isBullet: !match[2], markerEndCol, afterWsCol, restIdx, gapCols, contentCol };
}

function canInterruptParagraph(list, line) {
  return Boolean(list && (list.isBullet || list.order === '1') && line.slice(list.restIdx).trim() !== '');
}

function isParagraphBoundary(line) {
  const { col, index } = countColumns(line);
  const rest = line.slice(index);
  if (!rest || rest.startsWith('<!--')) return true;
  if (col > 3) return false;
  const list = parseListPrefix(line, col, index);
  return /^#{1,6}(?:[ \t]|$)/.test(rest)
    || /^=+[ \t]*$/.test(rest)
    || rest.startsWith('>')
    || /^([-*_])(?:[ \t]*\1){2,}[ \t]*$/.test(rest)
    || Boolean(parseFenceOpener(rest, 0, 3))
    || canInterruptParagraph(list, line);
}

function countQuoteDepth(line) {
  let depth = 0;
  for (let prefix; (prefix = /^ {0,3}> ?/.exec(line)); depth++) {
    line = line.slice(prefix[0].length);
  }
  return depth;
}

function stripQuotePrefix(line, maxDepth) {
  for (let depth = 0; depth < maxDepth; depth++) {
    const prefix = /^ {0,3}> ?/.exec(line);
    if (!prefix) break;
    line = line.slice(prefix[0].length);
  }
  return line;
}

function findClosingTicks(lines, startLine, startPos, tickLen, quoteDepth) {
  const ticks = /`+/g;
  for (let lineIndex = startLine; lineIndex < lines.length; lineIndex++) {
    if (lineIndex > startLine) {
      const checkLine = quoteDepth > 0 ? stripQuotePrefix(lines[lineIndex], quoteDepth) : lines[lineIndex];
      if (isParagraphBoundary(checkLine)) break;
    }
    ticks.lastIndex = lineIndex === startLine ? startPos : 0;
    for (let run; (run = ticks.exec(lines[lineIndex]));) {
      if (run[0].length === tickLen) return { lineIndex, end: ticks.lastIndex };
    }
  }
  return null;
}

function stripHiddenMarkdown(prBody) {
  const lines = prBody.replace(/\r\n?/g, '\n').split('\n');
  const out = Array(lines.length).fill('');
  const listCols = [];
  let fence = null;
  let indentedMinCol = null;
  let prevEndedBlock = true;
  let comment = null;
  for (let lineIndex = 0; lineIndex < lines.length; lineIndex++) {
    let line = lines[lineIndex];
    if (comment && (!comment.inQuote || /^ {0,3}>/.test(line))) {
      const end = line.indexOf('-->');
      if (end === -1) continue;
      if (line.slice(end + 3).trim() === '') {
        comment = null;
        prevEndedBlock = true;
        continue;
      }
      line = ` \0${line.slice(end + 3)}`;
    }
    comment = null;
    const { col, index } = countColumns(line);
    if (fence) {
      if (index < line.length && col < fence.minContentCol) {
        while (listCols.length > 0 && listCols.at(-1) > col) listCols.pop();
        fence = null;
        prevEndedBlock = true;
      } else {
        if (isFenceCloser(line, fence)) {
          fence = null;
          prevEndedBlock = true;
        }
        continue;
      }
    }
    if (index === line.length) {
      prevEndedBlock = true;
      continue;
    }
    if (indentedMinCol !== null && col >= indentedMinCol) {
      prevEndedBlock = true;
      continue;
    }
    const exitedIndented = indentedMinCol !== null;
    indentedMinCol = null;

    while (listCols.length > 0 && listCols.at(-1) > col) listCols.pop();
    const baseCol = listCols.at(-1) ?? 0;
    const relCol = col - baseCol;
    const rest = line.slice(index);
    let list = null;
    if (!exitedIndented && prevEndedBlock && relCol >= 4) {
      indentedMinCol = baseCol + 4;
      prevEndedBlock = true;
      continue;
    } else if (relCol <= 3) {
      const rawList = parseListPrefix(line, col, index, relCol);
      list = rawList && (prevEndedBlock || canInterruptParagraph(rawList, line)) ? rawList : null;
      if (list) {
        listCols.push(list.contentCol);
        if (list.gapCols >= 5) indentedMinCol = list.contentCol + 4;
        else fence = parseFenceOpener(line.slice(list.restIdx), list.contentCol, list.contentCol + 3);
      } else {
        fence = parseFenceOpener(rest, baseCol, baseCol + 3);
      }
      if (fence !== null || indentedMinCol !== null) {
        prevEndedBlock = true;
        continue;
      }
    }
    const endsLeafBlock = relCol <= 3 && !list && (/^#{1,6}(?:[ \t]|$)/.test(rest)
      || /^([-*_])(?:[ \t]*\1){2,}[ \t]*$/.test(rest) || (!prevEndedBlock && /^=+[ \t]*$/.test(rest)));
    const startLine = lineIndex;

    const tokens = /<!--|`+/g;
    let cursor = 0;
    for (let token; (token = tokens.exec(line));) {
      let closing;
      if (token[0] === '<!--') {
        const end = line.indexOf('-->', tokens.lastIndex);
        if (end === -1) comment = { inQuote: /^ {0,3}>/.test(lines[lineIndex]) };
        closing = { lineIndex, end: end === -1 ? line.length : end + 3 };
      } else {
        const quoteDepth = countQuoteDepth(lines[lineIndex]);
        closing = findClosingTicks(lines, lineIndex, tokens.lastIndex, token[0].length, quoteDepth);
        if (!closing) continue;
      }
      out[lineIndex] += line.slice(cursor, token.index);
      if (closing.lineIndex !== lineIndex) {
        lineIndex = closing.lineIndex;
        line = lines[lineIndex];
      }
      out[lineIndex] += ' \0';
      cursor = closing.end;
      tokens.lastIndex = cursor;
    }
    out[lineIndex] += line.slice(cursor);
    prevEndedBlock = lineIndex === startLine ? endsLeafBlock : false;
  }
  return out.join('\n');
}

export function checkSyncAlignment({ changedFiles, prBody = '' }) {
  const paths = changedFiles.filter(Boolean).map((file) => file.replaceAll('\\', '/'));
  const triggered = rules.filter(({ source, test }) =>
    paths.some((file) => source.test(file) && !test.test(file))
  );
  const triggeredRules = triggered.map(({ id }) => id);
  const violations = [];
  let waived = false;

  if (triggered.length > 0) {
    const visibleBody = stripHiddenMarkdown(prBody);
    const declarations = [...visibleBody.matchAll(waiverDeclaration)];
    if (declarations.length > 0) {
      const hasReason = declarations.every(([, declaration]) => {
        const reason = declaration.replaceAll('\0', '').trim().match(/^\(([^)]*)\)$/)?.[1].trim() ?? '';
        return [...reason.replace(/\s/g, '')].length >= 5 && !placeholderReason.test(reason);
      });
      const hasRegressionTest = paths.some((file) => regressionTest.test(file));
      const hasGovernanceChanges = paths.some(isWaiverBlockingGovernanceFile);
      if (!hasReason) {
        violations.push('No-Drift: internal-bugfix requires a parenthesized reason of at least five non-whitespace characters without placeholders.');
      }
      if (!hasRegressionTest) {
        violations.push('No-Drift: internal-bugfix requires a changed fail-first regression test.');
      }
      if (hasGovernanceChanges) {
        violations.push('No-Drift: internal-bugfix cannot be used with contract, spec, or prototype governance changes.');
      }
      waived = hasReason && hasRegressionTest && !hasGovernanceChanges;
    }

    if (!waived) {
      for (const { id, supporting, supportPaths } of triggered) {
        if (!paths.some((file) => supporting.test(file))) {
          violations.push(`${id} requires a change in ${supportPaths}.`);
        }
      }
    }
  }

  return { ok: violations.length === 0, triggeredRules, violations, waived };
}

function main(args) {
  const usage = 'Usage: node scripts/check-sync-alignment.mjs --base <40-hex-sha> [--head <40-hex-sha>] [--pr-body-file <path>]';
  const options = new Map();
  for (let index = 0; index < args.length; index += 2) {
    const flag = args[index];
    const value = args[index + 1];
    if (!['--base', '--head', '--pr-body-file'].includes(flag) || options.has(flag) || !value || value.startsWith('--')) {
      throw new Error(usage);
    }
    options.set(flag, value);
  }

  const base = options.get('--base');
  const head = options.get('--head') ?? 'HEAD';
  const sha = /^[a-f\d]{40}$/i;
  if (!sha.test(base) || (options.has('--head') && !sha.test(head))) {
    throw new Error(usage);
  }

  const prBodyFile = options.get('--pr-body-file');
  const prBody = prBodyFile && existsSync(prBodyFile) ? readFileSync(prBodyFile, 'utf8') : '';
  const mergeBase = execFileSync('git', ['merge-base', base, head], { encoding: 'utf8' }).trim();
  const changedFiles = execFileSync('git', ['diff', '--name-only', '-z', '--no-renames', mergeBase, head, '--'], { encoding: 'utf8' }).split('\0');
  const result = checkSyncAlignment({ changedFiles, prBody });

  if (!result.ok) {
    for (const violation of result.violations) {
      console.error(`Sync alignment: ${violation}`);
    }
    return 1;
  }

  const surfaces = result.triggeredRules.join(', ') || 'no governed surfaces changed';
  console.log(`Sync alignment passed (${surfaces})${result.waived ? ' with an internal-bugfix waiver' : ''}.`);
  return 0;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  try {
    process.exitCode = main(process.argv.slice(2));
  } catch (error) {
    console.error(`Sync alignment: ${error.message}`);
    process.exitCode = 1;
  }
}
