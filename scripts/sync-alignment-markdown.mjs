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

export function extractVisibleWaiverBody(prBody = '') {
  const refLabels = new Set();
  const paragraphs = parseParagraphs(prBody ?? '').map((paragraph) => {
    const content = paragraph.lines.map((line) => line.content).join('\n');
    let masked = '';
    let cursor = 0;
    for (let definition; (definition = matchLinkReferenceDef(content, cursor));) {
      refLabels.add(definition.label);
      masked += content.slice(cursor, definition.end).split('\n').map(() => ' \0').join('\n');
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
    const tokens = /<!--|`+|<\?[\s\S]*?\?>|<!\[CDATA\[[\s\S]*?\]\]>|<![A-Za-z][\s\S]*?>|(<[A-Za-z][A-Za-z0-9+.-]{1,31}:[^\x00-\x20<>]*>|<[a-zA-Z0-9.!#$%&'*+\/=?^_`{|}~-]+@[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*>)|<\/[A-Za-z][A-Za-z0-9-]*[ \t\n]*>|<[A-Za-z][A-Za-z0-9-]*(?:[ \t\n]+[A-Za-z_:][A-Za-z0-9_.:-]*(?:[ \t\n]*=[ \t\n]*(?:[^\s"'=<>`]+|'[^']*'|"[^"]*"))?)*[ \t\n]*\/?>|\]\(|\[|\]/g;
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
        ticks.lastIndex = tokens.lastIndex;
        let run;
        do {
          run = ticks.exec(content);
        } while (run && run[0].length !== token[0].length);
        if (!run) continue;
        end = ticks.lastIndex;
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
      masked += content.slice(cursor, token.index) + span.split('\n').map(() => ' \0').join('\n');
      cursor = end;
      tokens.lastIndex = end;
    }
    const maskedLines = (masked + content.slice(cursor)).split('\n');
    visible.push(paragraph.lines.map((line, index) => `${line.prefix}${maskedLines[index]}`).join('\n'));
  }
  return visible.join('\n');
}
