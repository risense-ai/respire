#!/usr/bin/env node
// Validate local documentation links and concrete subsystem source references.
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const ROOT_DOCS = ['AGENTS.md', 'CLAUDE.md', 'README.md', 'CONTRIBUTING.md', 'LESSONS.md'];
const DOC_DIRS = ['docs', 'contracts', 'prototypes', 'test-cases'];
const SOURCE_PREFIX = /^(?:apps|packages|contracts|docs|prototypes|test-cases|scripts|\.github|\.agents)\//;
const LINK = /\[[^\]\r\n]*\]\(\s*(?:<([^>\r\n]+)>|((?:[^\s()]|\([^()\r\n]*\))+))(?:[ \t]+(?:"[^"\r\n]*"|'[^'\r\n]*'|\([^()\r\n]*\)))?\s*\)/g;
const REFERENCE = /^ {0,3}\[[^\]\r\n]+\]:\s*(?:<([^>\r\n]+)>|([^\s\r\n]+))/gm;

function markdownFiles(dir) {
  if (!existsSync(dir)) return [];
  return readdirSync(dir, { withFileTypes: true }).flatMap(entry => {
    if (['.git', 'node_modules', 'target', '.worktrees'].includes(entry.name)) return [];
    const file = path.join(dir, entry.name);
    return entry.isDirectory() ? markdownFiles(file) : entry.isFile() && /\.md$/i.test(entry.name) ? [file] : [];
  });
}

function stripFences(text) {
  return text.replace(/^ {0,3}((`|~)\2{2,})(?!\2)[^\r\n]*\r?\n[\s\S]*?(?:^ {0,3}\1\2*[ \t]*\r?$|(?![\s\S]))/gm, '\n');
}

export function checkDocs(root) {
  const errors = [];
  const files = [
    ...ROOT_DOCS.map(name => path.join(root, name)).filter(existsSync),
    ...DOC_DIRS.flatMap(dir => markdownFiles(path.join(root, dir))),
  ];
  for (const file of files) {
    const rel = path.relative(root, file).replaceAll('\\', '/');
    const body = stripFences(readFileSync(file, 'utf8'));
    const prose = body.replace(/(?<!`)(`+)(?!`)[\s\S]*?(?<!`)\1(?!`)/g, ' ');
    for (const match of [...prose.matchAll(LINK), ...prose.matchAll(REFERENCE)]) {
      const raw = match[1] ?? match[2];
      if (/^(?:[a-z][a-z\d+.-]*:|\/\/)/i.test(raw)) continue;
      const target = raw.split(/[?#]/, 1)[0];
      if (!target) continue;
      let resolved;
      try {
        const decoded = decodeURIComponent(target);
        resolved = decoded.startsWith('/') ? path.resolve(root, `.${decoded}`) : path.resolve(path.dirname(file), decoded);
      } catch (error) {
        if (!(error instanceof URIError)) throw error;
      }
      if (!resolved || !existsSync(resolved)) errors.push(`Broken Markdown link in ${rel}: (${raw})`);
    }
    if (!/^docs\/subsystems\/[^/]+\.md$/.test(rel)) continue;
    if (/:L\d+(?:-L?\d+)?\b|#L\d+(?:-L?\d+)?\b|\.[a-z]+:\d+(?:-\d+)?\b/i.test(body)) {
      errors.push(`Use symbols or sections instead of line-number anchors in ${rel}`);
    }
    for (const match of body.matchAll(/`([^`\r\n]+)`/g)) {
      const token = match[1].trim();
      if (!SOURCE_PREFIX.test(token) || /[<>*{}$"'\s:]|\.\.\./.test(token)) continue;
      const target = token.split(/[?#]/, 1)[0];
      if (!existsSync(path.resolve(root, target))) errors.push(`Stale source path in ${rel}: ${token}`);
    }
  }
  return { ok: errors.length === 0, errors, files: files.length };
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const result = checkDocs(process.cwd());
  if (!result.ok) {
    console.error('Documentation checks failed:');
    for (const error of result.errors) console.error(`  - ${error}`);
    process.exitCode = 1;
  } else {
    console.log(`Documentation checks passed (${result.files} Markdown files).`);
  }
}
