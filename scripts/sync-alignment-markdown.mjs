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
  const match = /^(`{3,}|~{3,})([\s\S]*)$/.exec(rest);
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

const asciiPunctuation = /^[!"#$%&'()*+,\-./:;<=>?@[\\\]^_`{|}~]$/;

function parseLinkDestination(text, pos) {
  if (text[pos] === '<') {
    for (let index = pos + 1; index < text.length; index++) {
      const char = text[index];
      if (char === '\\' && asciiPunctuation.test(text[index + 1] ?? '')) index++;
      else if (char === '\n' || char === '<') return -1;
      else if (char === '>') return index + 1;
    }
    return -1;
  }

  let parens = 0;
  let index = pos;
  for (; index < text.length; index++) {
    const char = text[index];
    if (char === '\\' && asciiPunctuation.test(text[index + 1] ?? '')) {
      index++;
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
    if (char === '\\' && asciiPunctuation.test(text[index + 1] ?? '')) index++;
    else if (opener === '(' && char === '(') return -1;
    else if (char === closer) return index + 1;
  }
  return -1;
}

export function findInlineLinkEnd(content, pos) {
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

function normalizeRefLabel(label) {
  return label.trim().replace(/[ \t\n]+/g, ' ').toUpperCase().toLowerCase();
}

function matchReferenceLabel(content, start) {
  if (content[start] !== '[') return null;
  const labelStart = start + 1;
  for (let index = labelStart; index < content.length && index - labelStart <= 999; index++) {
    const char = content[index];
    if (char === '\\' && asciiPunctuation.test(content[index + 1] ?? '')) index++;
    else if (char === '[') return null;
    else if (char === ']') return { rawLabel: content.slice(labelStart, index), nextPos: index + 1 };
  }
  return null;
}

function matchLinkReferenceDef(content, start) {
  const indent = /^ {0,3}/.exec(content.slice(start))[0].length;
  const ref = matchReferenceLabel(content, start + indent);
  if (!ref) return null;
  const label = normalizeRefLabel(ref.rawLabel);
  if (!label) return null;
  const delimiter = /^:[ \t]*(?:\n[ \t]*)?/.exec(content.slice(ref.nextPos));
  if (!delimiter) return null;
  const destStart = ref.nextPos + delimiter[0].length;
  const destEnd = parseLinkDestination(content, destStart);
  if (destEnd === -1 || (content[destStart] !== '<' && destEnd === destStart)) return null;

  const afterDest = destEnd + /^[ \t]*/.exec(content.slice(destEnd))[0].length;
  const titleStart = afterDest + /^(?:\n[ \t]*)?/.exec(content.slice(afterDest))[0].length;
  const titleEnd = titleStart > destEnd ? parseLinkTitle(content, titleStart) : -1;
  if (titleEnd !== -1) {
    const lineEnd = /^[ \t]*(?=\n|$)/.exec(content.slice(titleEnd));
    if (lineEnd) return { end: titleEnd + lineEnd[0].length, label };
  }
  return content[afterDest] === '\n' || afterDest === content.length ? { end: afterDest, label } : null;
}

function tryResolveRefLink(content, opener, closePos, refLabels) {
  const afterClose = closePos + 1;
  let nextPos = afterClose;
  if (content[afterClose] === '[') {
    const ref = matchReferenceLabel(content, afterClose);
    if (!ref) return null;
    if (ref.rawLabel) return refLabels.has(normalizeRefLabel(ref.rawLabel)) ? { nextPos: ref.nextPos } : null;
    nextPos = ref.nextPos;
  }
  const ref = matchReferenceLabel(content, opener.index);
  if (ref?.nextPos !== afterClose || !refLabels.has(normalizeRefLabel(ref.rawLabel))) return null;
  return { nextPos };
}

function deactivateOuterLinks(brackets) {
  for (const entry of brackets) if (!entry.isImage) entry.active = false;
}

function hasUnescapedBangBefore(content, index) {
  if (index === 0 || content[index - 1] !== '!') return false;
  let backslashes = 0;
  while (content[index - backslashes - 2] === '\\') backslashes++;
  return backslashes % 2 === 0;
}

const inlineHtml = /<\?[\s\S]*?\?>|<!\[CDATA\[[\s\S]*?\]\]>|<![A-Za-z][\s\S]*?>|<\/[A-Za-z][A-Za-z0-9-]*[ \t\n]*>|<[A-Za-z][A-Za-z0-9-]*(?:[ \t\n]+[A-Za-z_:][A-Za-z0-9_.:-]*(?:[ \t\n]*=[ \t\n]*(?:[^\s"'=<>`]+|'[^']*'|"[^"]*"))?)*[ \t\n]*\/?>/;
const autolink = /<[A-Za-z][A-Za-z0-9+.-]{1,31}:[^\x00-\x20<>]*>|<[a-zA-Z0-9.!#$%&'*+\/=?^_`{|}~-]+@[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*>/;

function findCodeSpanEnd(content, ticks, openerEnd, length) {
  ticks.lastIndex = openerEnd;
  for (let run; (run = ticks.exec(content));) {
    if (run[0].length === length) return ticks.lastIndex;
  }
  return -1;
}

export function extractVisibleWaiverLines(prBody = '') {
  const refLabels = new Set();
  const paragraphs = parseParagraphs(prBody ?? '').map((paragraph) => {
    const content = paragraph.lines.map((line) => line.content).join('\n');
    let masked = '';
    let cursor = 0;
    for (let definition; (definition = matchLinkReferenceDef(content, cursor));) {
      refLabels.add(definition.label);
      masked += content.slice(cursor, definition.end).split('\n').map(() => ' \x01').join('\n');
      cursor = definition.end;
      if (content[cursor] === '\n') {
        masked += '\n';
        cursor++;
      }
    }
    return { paragraph, content, cursor, masked };
  });

  const visible = [];
  for (let { paragraph, content, cursor, masked } of paragraphs) {
    if (paragraph.inQuote) continue;
    const brackets = [];
    const tokens = new RegExp(/<!--|`+/.source + `|(${autolink.source})|${inlineHtml.source}|` + /\]\(|\[|\]/.source, 'g');
    const ticks = /`+/g;
    tokens.lastIndex = cursor;
    for (let token; (token = tokens.exec(content));) {
      let backslashes = 0;
      while (content[token.index - backslashes - 1] === '\\') backslashes++;
      if (backslashes % 2 === 1) {
        tokens.lastIndex = token.index + 1;
        continue;
      }
      if (token[0] === '[') {
        brackets.push({ index: token.index, isImage: hasUnescapedBangBefore(content, token.index), active: true });
        continue;
      }
      if (token[0] === ']') {
        const opener = brackets.pop();
        if (opener?.active) {
          const ref = tryResolveRefLink(content, opener, token.index, refLabels);
          if (ref) {
            if (!opener.isImage) deactivateOuterLinks(brackets);
            const labelStart = tokens.lastIndex;
            const label = content.slice(labelStart, ref.nextPos);
            if (label.includes('\n')) {
              masked += content.slice(cursor, labelStart) + label.split('\n').map(() => ' \x01').join('\n');
              cursor = ref.nextPos;
            }
            tokens.lastIndex = ref.nextPos;
          }
        }
        continue;
      }
      let end = tokens.lastIndex;
      if (token[1]) {
        tokens.lastIndex = end;
        continue;
      } else if (token[0] === '<!--') {
        const close = content.indexOf('-->', tokens.lastIndex);
        if (close === -1) {
          tokens.lastIndex = token.index + 1;
          continue;
        }
        end = close + 3;
      } else if (token[0].startsWith('`')) {
        end = findCodeSpanEnd(content, ticks, end, token[0].length);
        if (end === -1) continue;
      } else if (token[0] === '](') {
        const opener = brackets.pop();
        if (!opener?.active) {
          tokens.lastIndex = token.index + 1;
          continue;
        }
        const linkEnd = findInlineLinkEnd(content, tokens.lastIndex);
        if (linkEnd === -1) {
          if (tryResolveRefLink(content, opener, token.index, refLabels) && !opener.isImage) {
            deactivateOuterLinks(brackets);
          }
          tokens.lastIndex = token.index + 1;
          continue;
        }
        if (!opener.isImage) deactivateOuterLinks(brackets);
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
      const mask = span.includes('\n') ? span.split('\n').map(() => ' \x01').join('\n') : ' \0';
      masked += content.slice(cursor, token.index) + mask;
      cursor = end;
      tokens.lastIndex = end;
    }
    const maskedLines = (masked + content.slice(cursor)).split('\n');
    for (const [index, { prefix, content: raw }] of paragraph.lines.entries()) {
      visible.push({ raw: prefix + raw, masked: prefix + maskedLines[index] });
    }
  }
  return { lines: visible, refLabels };
}

export function extractVisibleWaiverBody(prBody = '') {
  return extractVisibleWaiverLines(prBody).lines.map((line) => line.masked).join('\n');
}

function collectInlineSpans(content, refLabels) {
  const tokens = new RegExp(/\\|`+|<!--|\[|\]/.source + `|(${autolink.source})|${inlineHtml.source}`, 'g');
  const ticks = /`+/g;
  const brackets = [];
  const spans = new Map();
  for (let match; (match = tokens.exec(content));) {
    const [token, auto] = match;
    let start = match.index;
    let end = tokens.lastIndex;
    let visible = '';
    let label;
    if (token === '\\') {
      if (!asciiPunctuation.test(content[end] ?? '')) continue;
      visible = content[end++];
    } else if (token.startsWith('`')) {
      end = findCodeSpanEnd(content, ticks, end, token.length);
      if (end === -1) continue;
      visible = content.slice(start + token.length, end - token.length);
      if (visible.startsWith(' ') && visible.endsWith(' ') && /[^ ]/.test(visible)) visible = visible.slice(1, -1);
    } else if (token === '[') {
      brackets.push({ index: start, isImage: hasUnescapedBangBefore(content, start), active: true });
      continue;
    } else if (token === ']') {
      const opener = brackets.pop();
      if (!opener?.active) continue;
      const linkEnd = content[end] === '(' ? findInlineLinkEnd(content, end + 1) : -1;
      const nextPos = linkEnd === -1 ? tryResolveRefLink(content, opener, start, refLabels)?.nextPos : linkEnd;
      if (nextPos === undefined) continue;
      if (!opener.isImage) deactivateOuterLinks(brackets);
      label = [opener.index + 1, start];
      start = opener.index - Number(opener.isImage);
      end = nextPos;
    } else if (token === '<!--') {
      const close = content.indexOf('-->', end);
      if (close === -1) continue;
      end = close + 3;
    } else if (auto) {
      visible = auto.slice(1, -1);
    }
    spans.set(start, { end, visible, label, rawHtml: !visible && !label });
    tokens.lastIndex = end;
  }
  return spans;
}

const spaceEntities = new Set([
  '&Tab;', '&NewLine;', '&nbsp;', '&NonBreakingSpace;', '&ensp;', '&emsp;', '&emsp13;', '&emsp14;',
  '&numsp;', '&puncsp;', '&thinsp;', '&ThinSpace;', '&hairsp;', '&VeryThinSpace;', '&MediumSpace;', '&ThickSpace;',
]);
const zeroWidthEntities = new Set([
  '&shy;', '&ZeroWidthSpace;', '&NegativeVeryThinSpace;', '&NegativeThinSpace;', '&NegativeMediumSpace;', '&NegativeThickSpace;',
  '&zwnj;', '&lrm;', '&rlm;', '&NoBreak;', '&ApplyFunction;', '&af;', '&InvisibleTimes;', '&it;', '&InvisibleComma;', '&ic;',
]);
const specialEntities = new Map([['&zwj;', '\u200d'], ['&fjlig;', 'fj'], ['&lt;', '<'], ['&LT;', '<'], ['&gt;', '>'], ['&GT;', '>']]);

function renderInlineVisibleText(rawInner, refLabels) {
  const spans = collectInlineSpans(rawInner, refLabels);
  const entity = /&(?:nbsp|#([0-9]+)|#[xX]([0-9A-Fa-f]+)|[A-Za-z][A-Za-z0-9]{1,31});/y;
  const emphasis = /\*+|_+|~+/y;
  const isSpace = (char) => !char || /[\p{Zs}\t\r\n\f]/u.test(char);
  const isPunctuation = (char) => asciiPunctuation.test(char) || /[\p{P}\p{S}]/u.test(char);

  const parts = [];
  let hasRawHtml = false;
  const frames = [{ start: 0, end: rawInner.length, pos: 0, openers: [] }];
  while (frames.length > 0) {
    const frame = frames.at(-1);
    const { start, end, openers } = frame;
    let { pos } = frame;
    if (pos === end) {
      frames.pop();
      continue;
    }
    const span = spans.get(pos);
    emphasis.lastIndex = entity.lastIndex = pos;
    if (span && span.end <= end) {
      hasRawHtml ||= Boolean(span.rawHtml);
      if (span.label) {
        const [labelStart, labelEnd] = span.label;
        frames.push({ start: labelStart, end: labelEnd, pos: labelStart, openers: [] });
      } else {
        parts.push(span.visible);
      }
      pos = span.end;
    } else if (rawInner[pos] === '&') {
      const match = entity.exec(rawInner);
      if (!match || entity.lastIndex > end) {
        parts.push(rawInner[pos++]);
      } else {
        const [, decimal, hex] = match;
        const code = decimal === undefined ? Number.parseInt(hex, 16) : Number(decimal);
        const char = code > 0 && code <= 0x10ffff && !(code >= 0xd800 && code <= 0xdfff)
          ? String.fromCodePoint(code) : '\ufffd';
        parts.push(spaceEntities.has(match[0]) ? ' ' : zeroWidthEntities.has(match[0]) ? '' : specialEntities.get(match[0]) ?? (decimal || hex ? (/\s/u.test(char) ? ' ' : char) : 'x'));
        pos = entity.lastIndex;
      }
    } else if (rawInner[pos] === '*' || rawInner[pos] === '_' || rawInner[pos] === '~') {
      const run = emphasis.exec(rawInner)[0];
      const before = [...rawInner.slice(Math.max(start, pos - 2), pos)].at(-1) ?? '';
      pos = emphasis.lastIndex;
      const after = [...rawInner.slice(pos, Math.min(end, pos + 2))][0] ?? '';
      const left = !isSpace(after) && (!isPunctuation(after) || isSpace(before) || isPunctuation(before));
      const right = !isSpace(before) && (!isPunctuation(before) || isSpace(after) || isPunctuation(after));
      const marker = run[0];
      const canOpen = left && (marker === '~' ? run.length <= 2 : marker === '*' || !right || isPunctuation(before));
      const canClose = right && (marker === '~' ? run.length <= 2 : marker === '*' || !left || isPunctuation(after));
      let remaining = run.length;
      if (canClose) {
        for (let index = openers.length - 1; index >= 0 && remaining > 0; index--) {
          const opener = openers[index];
          if (opener.marker !== marker || (marker === '~' ? opener.length !== run.length : (opener.canClose || canOpen)
            && (opener.length + run.length) % 3 === 0 && (opener.length % 3 !== 0 || run.length % 3 !== 0))) continue;
          const used = Math.min(opener.remaining, remaining);
          remaining -= used;
          opener.remaining -= used;
          parts[opener.part] = marker.repeat(opener.remaining);
          openers.length = index + Number(opener.remaining > 0);
        }
      }
      if (canOpen && remaining > 0) openers.push({ marker, remaining, canClose, length: run.length, part: parts.length });
      parts.push(marker.repeat(remaining));
    } else {
      parts.push(rawInner[pos++]);
    }
    frame.pos = pos;
  }
  return { visibleText: parts.join(''), hasRawHtml };
}

export function extractWaiverReason(rawSuffix, refLabels = new Set()) {
  if (/[\r\n]/.test(rawSuffix)) return null;
  const trimmed = rawSuffix.replace(/^[ \t]+|[ \t]+$/g, '');
  if (!trimmed.startsWith('(')) return null;
  const spans = collectInlineSpans(trimmed, refLabels);
  let parenDepth = 1;
  for (let pos = 1; pos < trimmed.length;) {
    const span = spans.get(pos);
    if (span) {
      pos = span.end;
      continue;
    }
    if (trimmed[pos] === '(') parenDepth++;
    if (trimmed[pos] === ')' && --parenDepth === 0) {
      if (pos !== trimmed.length - 1) return null;
      const rawInner = trimmed.slice(1, pos);
      const { visibleText, hasRawHtml } = renderInlineVisibleText(rawInner, refLabels);
      return { rawInner, visibleText, hasRawHtml };
    }
    pos++;
  }
  return null;
}
