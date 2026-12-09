import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const NON_SERVING_FLAGS = new Set(["--version", "--runtime-internal"]);

function isNonServingFlag(flag) {
  return NON_SERVING_FLAGS.has(flag) || flag.endsWith("-internal");
}

function skipRustStringOrComment(source, index) {
  const ch = source[index];
  const next = source[index + 1];
  if (ch === "/" && next === "/") {
    const end = source.indexOf("\n", index + 2);
    return { nextIndex: end === -1 ? source.length : end, kind: "comment" };
  }
  if (ch === "/" && next === "*") {
    let depth = 1;
    let i = index + 2;
    while (i < source.length && depth > 0) {
      if (source[i] === "/" && source[i + 1] === "*") {
        depth += 1;
        i += 2;
      } else if (source[i] === "*" && source[i + 1] === "/") {
        depth -= 1;
        i += 2;
      } else {
        i += 1;
      }
    }
    return { nextIndex: i, kind: "comment" };
  }
  if (ch === "\"") {
    let i = index + 1;
    while (i < source.length) {
      if (source[i] === "\\") i += 2;
      else if (source[i] === "\"") return { nextIndex: i + 1, kind: "string" };
      else i += 1;
    }
    return { nextIndex: source.length, kind: "string" };
  }
  if (ch === "r" && (index === 0 || !/[A-Za-z0-9_]/.test(source[index - 1])) && (next === "\"" || next === "#")) {
    let hashes = 0;
    let i = index + 1;
    while (source[i] === "#") {
      hashes += 1;
      i += 1;
    }
    if (source[i] === "\"") {
      const closing = `"${"#".repeat(hashes)}`;
      const end = source.indexOf(closing, i + 1);
      return { nextIndex: end === -1 ? source.length : end + closing.length, kind: "string" };
    }
  }
  if (ch === "'") {
    // Handle char literals like '}' or '\'' while not swallowing lifetime tokens like 'a.
    if (next === "\\") {
      const end = source.indexOf("'", index + 2);
      if (end !== -1 && end - index <= 6) return { nextIndex: end + 1, kind: "char" };
    } else if (next && source[index + 2] === "'") {
      return { nextIndex: index + 3, kind: "char" };
    }
  }
  return null;
}

function stripRustComments(source) {
  let out = "";
  let i = 0;
  while (i < source.length) {
    const skipped = skipRustStringOrComment(source, i);
    if (skipped) {
      if (skipped.kind === "comment") {
        out += source.slice(i, skipped.nextIndex).replace(/[^\n]/g, " ");
      } else {
        out += source.slice(i, skipped.nextIndex);
      }
      i = skipped.nextIndex;
      continue;
    }
    out += source[i];
    i += 1;
  }
  return out;
}

function extractBracedBlock(source, anchorRegex, label) {
  const match = anchorRegex.exec(source);
  if (!match) {
    throw new Error(`Could not locate ${label}`);
  }
  const openBrace = source.indexOf("{", match.index + match[0].length - 1);
  if (openBrace === -1) {
    throw new Error(`Missing opening brace for ${label}`);
  }
  let depth = 0;
  let i = openBrace;
  while (i < source.length) {
    const skipped = skipRustStringOrComment(source, i);
    if (skipped) {
      i = skipped.nextIndex;
      continue;
    }
    const ch = source[i];
    if (ch === "{") {
      depth += 1;
    } else if (ch === "}") {
      depth -= 1;
      if (depth === 0) {
        return source.slice(openBrace, i + 1);
      }
    }
    i += 1;
  }
  throw new Error(`Unclosed brace block for ${label}`);
}

function collectFlags(text, regex) {
  const flags = new Set();
  for (const match of text.matchAll(regex)) {
    flags.add(match[1]);
  }
  return flags;
}

function splitTopLevelArms(matchBlock) {
  const inner = matchBlock.slice(1, -1);
  const arms = [];
  let start = 0;
  let brace = 0;
  let paren = 0;
  let i = 0;
  while (i < inner.length) {
    const skipped = skipRustStringOrComment(inner, i);
    if (skipped) {
      i = skipped.nextIndex;
      continue;
    }
    const ch = inner[i];
    if (ch === "{") brace += 1;
    else if (ch === "}") brace -= 1;
    else if (ch === "(") paren += 1;
    else if (ch === ")") paren -= 1;
    else if (brace === 0 && paren === 0 && ch === ",") {
      const segment = inner.slice(start, i).trim();
      if (segment) arms.push(segment);
      start = i + 1;
    }
    if (brace === 0 && paren === 0 && ch === "}" && i > start) {
      const segment = inner.slice(start, i + 1).trim();
      if (segment) arms.push(segment);
      start = i + 1;
    }
    i += 1;
  }
  const tail = inner.slice(start).trim();
  if (tail) arms.push(tail);
  return arms;
}

function parseMainFlags(root) {
  const rel = "apps/runtime/runtime/src/main.rs";
  const file = path.join(root, rel);
  if (!fs.existsSync(file)) {
    return { errors: [`Missing Runtime CLI parser: ${rel}`] };
  }
  const source = stripRustComments(fs.readFileSync(file, "utf8"));
  let matchBlock;
  try {
    const fnBlock = extractBracedBlock(source, /\bfn\s+parse_flags\b[^{]*\{/, `${rel}: parse_flags`);
    matchBlock = extractBracedBlock(fnBlock, /\bmatch\s+arg\.as_str\(\)\s*\{/, `${rel}: match arg.as_str()`);
  } catch (error) {
    return { errors: [`${rel}: ${error.message}`] };
  }

  const boolFlags = new Set();
  const valueOptions = new Set();
  for (const arm of splitTopLevelArms(matchBlock)) {
    const arrow = arm.indexOf("=>");
    if (arrow === -1) continue;
    const pattern = arm.slice(0, arrow);
    const body = arm.slice(arrow + 2);
    const literals = [...pattern.matchAll(/"([^"]+)"/g)].map((m) => m[1]);
    if (literals.length === 0) continue;
    if (body.includes("args.next()")) {
      for (const lit of literals) {
        if (lit.startsWith("--")) valueOptions.add(lit);
      }
      continue;
    }
    for (const lit of literals) {
      if (!lit.startsWith("--") || isNonServingFlag(lit)) continue;
      boolFlags.add(lit);
    }
  }

  if (boolFlags.size === 0 || valueOptions.size === 0) {
    return { errors: [`${rel}: failed to extract Runtime serving flags and value options`] };
  }
  return { errors: [], boolFlags, valueOptions };
}

function parseWindowsSpawnAllowlist(root, rel) {
  const file = path.join(root, rel);
  if (!fs.existsSync(file)) {
    return { errors: [`Missing Windows spawn identity file: ${rel}`] };
  }
  const source = stripRustComments(fs.readFileSync(file, "utf8"));
  let whileBlock;
  try {
    const fnBlock = extractBracedBlock(source, /\bfn\s+runtime_role\b[^{]*\{/, `${rel}: runtime_role`);
    const standaloneBlock = extractBracedBlock(
      fnBlock,
      /eq_ignore_ascii_case\("rsrs-runtime\.exe"\)\s*\)\s*\{/,
      `${rel}: rsrs-runtime.exe branch`,
    );
    whileBlock = extractBracedBlock(
      standaloneBlock,
      /\bwhile\s+index\s*<\s*arguments\.count\s*\{/,
      `${rel}: standalone argument loop`,
    );
  } catch (error) {
    return { errors: [`${rel}: ${error.message}`] };
  }

  const boolMatch = /if\s+([\s\S]*?)\{\s*index\s*\+=\s*1;/.exec(whileBlock);
  const valueMatch = /else\s+if\s+([\s\S]*?)\{\s*if\s+index\s*\+\s*1\s*>=\s*arguments\.count/.exec(whileBlock);
  if (!boolMatch || !valueMatch) {
    return { errors: [`${rel}: failed to parse standalone boolean/value allowlist branches`] };
  }
  const boolFlags = collectFlags(boolMatch[1], /arguments\.is\(\s*index\s*,\s*"(--[^"]+)"\s*\)/g);
  const valueOptions = collectFlags(valueMatch[1], /arguments\.is\(\s*index\s*,\s*"(--[^"]+)"\s*\)/g);
  const allFlags = collectFlags(whileBlock, /arguments\.is\(\s*index\s*,\s*"(--[^"]+)"\s*\)/g);
  for (const flag of allFlags) {
    if (!boolFlags.has(flag) && !valueOptions.has(flag)) {
      return { errors: [`${rel}: unexpected standalone argument branch for ${flag}`] };
    }
  }
  return { errors: [], boolFlags, valueOptions };
}

function parseUnixMatchAllowlist(root, rel) {
  const file = path.join(root, rel);
  if (!fs.existsSync(file)) {
    return { errors: [`Missing Unix runtime identity file: ${rel}`] };
  }
  const source = stripRustComments(fs.readFileSync(file, "utf8"));
  let matchBlock;
  try {
    const fnBlock = extractBracedBlock(
      source,
      /\bfn\s+runtime_role_arguments\b[^{]*\{/,
      `${rel}: runtime_role_arguments`,
    );
    const standaloneBlock = extractBracedBlock(fnBlock, /\bif\s+standalone\s*\{/, `${rel}: standalone branch`);
    matchBlock = extractBracedBlock(
      standaloneBlock,
      /\bmatch\s+argument\s*\{/,
      `${rel}: standalone argument match`,
    );
  } catch (error) {
    return { errors: [`${rel}: ${error.message}`] };
  }

  const boolFlags = new Set();
  const valueOptions = new Set();
  for (const arm of splitTopLevelArms(matchBlock)) {
    const arrow = arm.indexOf("=>");
    if (arrow === -1) continue;
    const pattern = arm.slice(0, arrow);
    const body = arm.slice(arrow + 2).trim();
    if (body.startsWith("return false")) continue;
    const literals = [...pattern.matchAll(/"(--[^"]+)"/g)].map((m) => m[1]);
    if (literals.length === 0) continue;
    if (/\bif\s+args\s*\.\s*next\(\)/.test(pattern)) {
      for (const lit of literals) valueOptions.add(lit);
    } else if (body === "{}") {
      for (const lit of literals) boolFlags.add(lit);
    } else {
      return { errors: [`${rel}: unexpected match arm for ${literals.join(", ")}`] };
    }
  }
  return { errors: [], boolFlags, valueOptions };
}

function formatSet(set) {
  return [...set].sort().join(", ");
}

export function checkRuntimeIdentityFlags(root) {
  const errors = [];
  const main = parseMainFlags(root);
  errors.push(...main.errors);
  if (errors.length > 0) {
    return { errors };
  }

  const sites = [
    { rel: "apps/cli/spawn/src/process_identity.rs", parse: parseWindowsSpawnAllowlist },
    { rel: "apps/runtime/spawn/src/process_identity.rs", parse: parseWindowsSpawnAllowlist },
    { rel: "apps/cli/crates/commands/src/rpc/process.rs", parse: parseUnixMatchAllowlist },
    { rel: "apps/runtime/crates/commands/src/net_rpc/parts/wait_until_exited.rs", parse: parseUnixMatchAllowlist },
  ];

  const parsedSites = [];
  for (const site of sites) {
    const parsed = site.parse(root, site.rel);
    errors.push(...parsed.errors);
    if (parsed.errors.length === 0) {
      parsedSites.push({ rel: site.rel, ...parsed });
    }
  }
  if (errors.length > 0) {
    return { errors };
  }

  for (const site of parsedSites) {
    for (const flag of main.boolFlags) {
      if (!site.boolFlags.has(flag)) {
        errors.push(`${site.rel} is missing serving flag ${flag} from apps/runtime/runtime/src/main.rs`);
      }
    }
    for (const opt of main.valueOptions) {
      if (!site.valueOptions.has(opt)) {
        errors.push(`${site.rel} is missing serving option ${opt} from apps/runtime/runtime/src/main.rs`);
      }
    }
    for (const flag of site.boolFlags) {
      if (isNonServingFlag(flag) || !main.boolFlags.has(flag)) {
        errors.push(`${site.rel} allows flag ${flag} that is not a serving boolean flag in main.rs`);
      }
    }
    for (const opt of site.valueOptions) {
      if (isNonServingFlag(opt) || !main.valueOptions.has(opt)) {
        errors.push(`${site.rel} allows option ${opt} that is not a serving value option in main.rs`);
      }
    }
  }

  const baseline = parsedSites[0];
  const expectedBools = formatSet(baseline.boolFlags);
  const expectedOpts = formatSet(baseline.valueOptions);
  for (const site of parsedSites.slice(1)) {
    if (formatSet(site.boolFlags) !== expectedBools) {
      errors.push(
        `Runtime identity boolean flags drifted between ${baseline.rel} ([${expectedBools}]) and ${site.rel} ([${formatSet(site.boolFlags)}])`,
      );
    }
    if (formatSet(site.valueOptions) !== expectedOpts) {
      errors.push(
        `Runtime identity value options drifted between ${baseline.rel} ([${expectedOpts}]) and ${site.rel} ([${formatSet(site.valueOptions)}])`,
      );
    }
  }

  return {
    errors,
    servingBoolFlags: [...main.boolFlags].sort(),
    servingValueOptions: [...main.valueOptions].sort(),
    checkedSites: parsedSites.length,
  };
}

function run() {
  const root = process.cwd();
  const result = checkRuntimeIdentityFlags(root);
  if (result.errors.length > 0) {
    console.error("Runtime identity flag guardrail failed:");
    for (const error of result.errors) {
      console.error(`  - ${error}`);
    }
    process.exit(1);
  }
  console.log(
    `Runtime identity flags aligned across ${result.checkedSites} allowlists (flags: ${result.servingBoolFlags.join(", ")}; options: ${result.servingValueOptions.join(", ")}).`,
  );
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  run();
}
