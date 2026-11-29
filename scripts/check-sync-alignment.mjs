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

function consumeColumns(line, state, needed) {
  const targetCol = state.col + needed;
  while (state.col < targetCol) {
    if (state.virtualSpaces === 0) {
      const char = line[state.pos];
      if (char !== ' ' && char !== '\t') break;
      state.virtualSpaces = char === '\t' ? 4 - (state.col % 4) : 1;
      state.pos++;
    }
    const width = Math.min(state.virtualSpaces, targetCol - state.col);
    state.virtualSpaces -= width;
    state.col += width;
  }
}

function peekIndent(line, state) {
  const indent = { ...state };
  consumeColumns(line, indent, Infinity);
  return { col: indent.col, pos: indent.pos, blank: indent.pos === line.length };
}

function parseFenceOpener(rest) {
  const match = /^(`{3,}|~{3,})(.*)$/.exec(rest);
  if (!match || (match[1][0] === '`' && match[2].includes('`'))) return null;
  const fence = match[1];
  return { type: 'fence', marker: fence[0], length: fence.length };
}

function parseHtmlBlockOpener(rest, inParagraph) {
  if (/^<(?:pre|script|style|textarea)(?:[ \t>]|$)/i.test(rest)) return { type: 'html', end: /<\/(?:pre|script|style|textarea)>/i };
  if (rest.startsWith('<!--')) return { type: 'html', end: /-->/ };
  if (rest.startsWith('<?')) return { type: 'html', end: /\?>/ };
  if (/^<![A-Za-z]/.test(rest)) return { type: 'html', end: />/ };
  if (rest.startsWith('<![CDATA[')) return { type: 'html', end: /\]\]>/ };
  if (/^<\/?(?:address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|dd|details|dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|frame|frameset|h[1-6]|head|header|hr|html|iframe|legend|li|link|main|menu|menuitem|nav|noframes|ol|optgroup|option|p|param|search|section|summary|table|tbody|td|tfoot|th|thead|title|tr|track|ul)(?:[ \t>]|\/?>|$)/i.test(rest)) {
    return { type: 'html', end: null };
  }
  if (!inParagraph && /^<(?:[a-z][a-z0-9-]*(?:[ \t]+[a-z_:][a-z0-9_.:-]*(?:[ \t]*=[ \t]*(?:[^\s"'=<>`]+|'[^']*'|"[^"]*"))?)*[ \t]*\/?|\/[a-z][a-z0-9-]*[ \t]*)>[ \t]*$/i.test(rest)) {
    return { type: 'html', end: null };
  }
  return null;
}

function isThematicBreak(rest) {
  return /^([-*_])(?:[ \t]*\1){2,}[ \t]*$/.test(rest);
}

function isAtxHeading(rest) {
  return /^#{1,6}(?:[ \t]|$)/.test(rest);
}

function parseListMarker(line, pos, startCol) {
  const match = /^((?:[-+*]|(\d{1,9})[.)]))(?:([ \t]+)|$)/.exec(line.slice(pos));
  if (!match) return null;
  const markerLen = match[1].length;
  const markerEndCol = startCol + markerLen;
  const { col: afterWsCol, blank: empty } = peekIndent(line, {
    col: markerEndCol, pos: pos + markerLen, virtualSpaces: 0,
  });
  const gapCols = afterWsCol - markerEndCol;
  const contentIndent = markerLen + (gapCols >= 5 || empty ? 1 : gapCols);
  return { isBullet: !match[2], order: match[2], markerLen, contentIndent, empty };
}

function consumeQuoteMarker(line, state, { pos, col }) {
  state.pos = pos + 1;
  state.col = col + 1;
  state.virtualSpaces = 0;
  consumeColumns(line, state, 1);
}

function parseParagraphs(prBody) {
  const containers = [];
  const paragraphs = [];
  let leaf = null;

  function closeLeaf() {
    if (leaf?.type === 'paragraph') paragraphs.push(leaf);
    leaf = null;
  }

  for (const rawLine of prBody.replace(/\r\n?/g, '\n').split('\n')) {
    const state = { pos: 0, col: 0, virtualSpaces: 0 };
    let matched = 0;
    for (const container of containers) {
      const indent = peekIndent(rawLine, state);
      const relCol = indent.col - state.col;
      if (container.type === 'quote') {
        if (indent.blank || relCol > 3 || rawLine[indent.pos] !== '>') break;
        consumeQuoteMarker(rawLine, state, indent);
      } else {
        if (!indent.blank && relCol < container.indent) break;
        consumeColumns(rawLine, state, container.indent);
      }
      matched++;
    }

    let indent = peekIndent(rawLine, state);
    if (leaf && leaf.type !== 'paragraph') {
      if (matched < containers.length) {
        containers.length = matched;
        closeLeaf();
      } else if (leaf.type === 'fence') {
        const rest = rawLine.slice(indent.pos).replace(/[ \t]+$/, '');
        if (!indent.blank && indent.col - state.col <= 3
          && rest.length >= leaf.length && !rest.replaceAll(leaf.marker, '')) closeLeaf();
        continue;
      } else if (leaf.type === 'html') {
        if (leaf.end === null) {
          if (!indent.blank) continue;
        } else {
          if (leaf.end.test(rawLine.slice(state.pos))) closeLeaf();
          continue;
        }
      } else if (indent.blank || indent.col - state.col >= 4) {
        continue;
      } else {
        closeLeaf();
      }
    }

    if (indent.blank) {
      closeLeaf();
      containers.length = matched;
      continue;
    }

    let consumedLine = false;
    while (!indent.blank) {
      const relCol = indent.col - state.col;
      const rest = rawLine.slice(indent.pos);
      const inParagraph = leaf?.type === 'paragraph';
      if (relCol >= 4) {
        if (inParagraph) break;
        containers.length = matched;
        leaf = { type: 'indented' };
        consumedLine = true;
        break;
      }
      if (rest.startsWith('>')) {
        closeLeaf();
        containers.length = matched;
        consumeQuoteMarker(rawLine, state, indent);
        matched = containers.push({ type: 'quote' });
        indent = peekIndent(rawLine, state);
        continue;
      }
      if (isThematicBreak(rest)
        || (inParagraph && matched === containers.length && /^=+[ \t]*$/.test(rest))
        || isAtxHeading(rest)) {
        closeLeaf();
        containers.length = matched;
        consumedLine = true;
        break;
      }
      const fence = parseFenceOpener(rest);
      const html = !fence && parseHtmlBlockOpener(rest, inParagraph);
      if (fence || html) {
        closeLeaf();
        containers.length = matched;
        leaf = fence ?? (html.end?.test(rest) ? null : html);
        consumedLine = true;
        break;
      }
      const marker = parseListMarker(rawLine, indent.pos, indent.col);
      if (!marker || (inParagraph && (marker.empty || (!marker.isBullet && marker.order !== '1')))) break;

      closeLeaf();
      containers.length = matched;
      if (marker.empty) {
        consumedLine = true;
        break;
      }
      state.pos = indent.pos + marker.markerLen;
      state.col = indent.col + marker.markerLen;
      state.virtualSpaces = 0;
      consumeColumns(rawLine, state, marker.contentIndent - marker.markerLen);
      matched = containers.push({ type: 'list', indent: relCol + marker.contentIndent });
      indent = peekIndent(rawLine, state);
    }

    if (consumedLine || indent.blank) continue;
    if (!leaf) {
      containers.length = matched;
      leaf = { type: 'paragraph', inQuote: containers.some((container) => container.type === 'quote'), lines: [] };
    }
    leaf.lines.push({
      prefix: rawLine.slice(0, state.pos),
      content: ' '.repeat(state.virtualSpaces) + rawLine.slice(state.pos),
    });
  }
  closeLeaf();
  return paragraphs;
}

function parseLinkDestination(text, pos) {
  if (text[pos] === '<') {
    for (let index = pos + 1; index < text.length; index++) {
      const char = text[index];
      if (char === '\\') index++;
      else if (char === '\n' || char === '<') return -1;
      else if (char === '>') return index + 1;
    }
    return -1;
  }

  let parens = 0;
  let index = pos;
  for (; index < text.length; index++) {
    const char = text[index];
    if (char === '\\') {
      if (++index === text.length) return -1;
    } else if (char === '(') {
      if (++parens > 32) return -1;
    } else if (char === ')') {
      if (parens === 0) break;
      parens--;
    } else {
      const code = text.charCodeAt(index);
      if (code <= 0x20 || code === 0x7f) break;
    }
  }
  return parens === 0 ? index : -1;
}

function parseLinkTitle(text, pos) {
  const opener = text[pos];
  if (opener !== '"' && opener !== "'" && opener !== '(') return -1;
  const closer = opener === '(' ? ')' : opener;
  for (let index = pos + 1; index < text.length; index++) {
    const char = text[index];
    if (char === '\\') index++;
    else if (opener === '(' && char === '(') return -1;
    else if (char === closer) return index + 1;
  }
  return -1;
}

function findInlineLinkEnd(content, pos) {
  const destStart = pos + /^[ \t\n]*/.exec(content.slice(pos))[0].length;
  if (content[destStart] === ')') return destStart + 1;
  const destEnd = parseLinkDestination(content, destStart);
  if (destEnd === -1) return -1;
  const wsLen = /^[ \t\n]*/.exec(content.slice(destEnd))[0].length;
  const titleStart = destEnd + wsLen;
  if (content[titleStart] === ')') return titleStart + 1;
  if (wsLen > 0) {
    const titleEnd = parseLinkTitle(content, titleStart);
    if (titleEnd !== -1) {
      const close = titleEnd + /^[ \t\n]*/.exec(content.slice(titleEnd))[0].length;
      if (content[close] === ')') return close + 1;
    }
  }
  return -1;
}

function matchLinkReferenceDef(content, start) {
  const label = /^ {0,3}\[(?:\\[\s\S]|[^\]\\])+\]:[ \t]*(?:\n[ \t]*)?/.exec(content.slice(start));
  if (!label) return -1;
  const destStart = start + label[0].length;
  const destEnd = parseLinkDestination(content, destStart);
  if (destEnd === -1 || (content[destStart] !== '<' && destEnd === destStart)) return -1;

  const afterDest = destEnd + /^[ \t]*/.exec(content.slice(destEnd))[0].length;
  const titleStart = afterDest + /^(?:\n[ \t]*)?/.exec(content.slice(afterDest))[0].length;
  const titleEnd = parseLinkTitle(content, titleStart);
  if (titleEnd !== -1) {
    const lineEnd = /^[ \t]*(?=\n|$)/.exec(content.slice(titleEnd));
    if (lineEnd) return titleEnd + lineEnd[0].length;
  }
  return content[afterDest] === '\n' || afterDest === content.length ? afterDest : -1;
}

function hasUnescapedBangBefore(content, index) {
  if (index === 0 || content[index - 1] !== '!') return false;
  let backslashes = 0;
  while (content[index - backslashes - 2] === '\\') backslashes++;
  return backslashes % 2 === 0;
}

function extractVisibleWaiverBody(prBody) {
  const visible = [];
  for (const paragraph of parseParagraphs(prBody)) {
    if (paragraph.inQuote) continue;
    const content = paragraph.lines.map((line) => line.content).join('\n');
    const brackets = [];
    const tokens = /<!--|`+|<\?[\s\S]*?\?>|<!\[CDATA\[[\s\S]*?\]\]>|<![A-Za-z][\s\S]*?>|<\/[A-Za-z][A-Za-z0-9-]*[ \t\n]*>|<[A-Za-z][A-Za-z0-9-]*(?:[ \t\n]+[A-Za-z_:][A-Za-z0-9_.:-]*(?:[ \t\n]*=[ \t\n]*(?:[^\s"'=<>`]+|'[^']*'|"[^"]*"))?)*[ \t\n]*\/?>|\]\(|\[|\]/g;
    const ticks = /`+/g;
    let masked = '';
    let cursor = 0;
    for (let definitionEnd; (definitionEnd = matchLinkReferenceDef(content, cursor)) !== -1;) {
      masked += content.slice(cursor, definitionEnd).split('\n').map(() => ' \0').join('\n');
      cursor = definitionEnd;
      if (content[cursor] === '\n') {
        masked += '\n';
        cursor++;
      }
    }
    tokens.lastIndex = cursor;
    for (let token; (token = tokens.exec(content));) {
      let backslashes = 0;
      while (content[token.index - backslashes - 1] === '\\') backslashes++;
      if (backslashes % 2 === 1) {
        tokens.lastIndex = token.index + 1;
        continue;
      }
      if (token[0] === '[') {
        brackets.push({ isImage: hasUnescapedBangBefore(content, token.index), active: true });
        continue;
      }
      if (token[0] === ']') {
        brackets.pop();
        continue;
      }
      let end = tokens.lastIndex;
      if (token[0] === '<!--') {
        const close = content.indexOf('-->', tokens.lastIndex);
        if (close === -1) {
          tokens.lastIndex = token.index + 1;
          continue;
        }
        end = close + 3;
      } else if (token[0].startsWith('`')) {
        ticks.lastIndex = tokens.lastIndex;
        let run;
        do {
          run = ticks.exec(content);
        } while (run && run[0].length !== token[0].length);
        if (!run) continue;
        end = ticks.lastIndex;
      } else if (token[0] === '](') {
        const opener = brackets.pop();
        if (!opener || !opener.active) {
          tokens.lastIndex = token.index + 1;
          continue;
        }
        const linkEnd = findInlineLinkEnd(content, tokens.lastIndex);
        if (linkEnd === -1) {
          tokens.lastIndex = token.index + 1;
          continue;
        }
        if (!opener.isImage) {
          for (const entry of brackets) if (!entry.isImage) entry.active = false;
        }
        end = linkEnd;
      }
      const span = content.slice(token.index, end);
      if (!span.includes('\n')) {
        if (span.startsWith('](')) {
          tokens.lastIndex = end;
          continue;
        }
        if (/^<\/?[A-Za-z]/.test(span)) {
          const lineStart = content.lastIndexOf('\n', token.index - 1) + 1;
          if (!/^ {0,3}$/.test(content.slice(lineStart, token.index))) continue;
        }
      }
      masked += content.slice(cursor, token.index) + span.split('\n').map(() => ' \0').join('\n');
      cursor = end;
      tokens.lastIndex = end;
    }
    const maskedLines = (masked + content.slice(cursor)).split('\n');
    visible.push(paragraph.lines.map((line, index) => `${line.prefix}${maskedLines[index]}`).join('\n'));
  }
  return visible.join('\n');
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
    const visibleBody = extractVisibleWaiverBody(prBody);
    const declarations = [...visibleBody.matchAll(waiverDeclaration)];
    if (declarations.length > 0) {
      const hasReason = declarations.every(([, declaration]) => {
        const wrappedReason = declaration.replaceAll('\0', '').trim();
        if (!wrappedReason.startsWith('(') || !wrappedReason.endsWith(')')) return false;
        const reason = wrappedReason.slice(1, -1);
        let openBrackets = 0;
        for (let index = 0; index < reason.length; index++) {
          if (reason[index] === '\\') {
            index++;
            continue;
          }
          if (reason[index] === ')') return false;
          if (reason[index] === '[') {
            openBrackets++;
          } else if (reason[index] === ']' && openBrackets > 0) {
            openBrackets--;
            if (reason[index + 1] === '(') {
              const linkEnd = findInlineLinkEnd(reason, index + 2);
              if (linkEnd !== -1) index = linkEnd - 1;
            }
          }
        }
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
