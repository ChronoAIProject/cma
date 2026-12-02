import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';

const webRoot = fileURLToPath(new URL('../', import.meta.url));
const baselinePath = 'scripts/migration-counts-baseline.json';
const metrics = [
  'focus',
  'statusRole',
  'busyState',
  'abortController',
  'visibilityListener',
  'storage',
  'widgetRole',
];
const widgetRoles = new Set(['tree', 'tablist', 'tooltip', 'listbox', 'combobox']);
const storageNames = new Set(['sessionStorage', 'localStorage']);
const globalObjects = new Set(['window', 'globalThis', 'self']);
const busyNames = new Set(['busy', 'pending', 'saving']);

function emptyCounts() {
  return Object.fromEntries(metrics.map((metric) => [metric, 0]));
}

function literal(node) {
  return node && ts.isStringLiteralLike(node) ? node.text : undefined;
}

function property(node) {
  if (ts.isPropertyAccessExpression(node)) return node.name.text;
  if (ts.isElementAccessExpression(node)) return literal(node.argumentExpression);
  return undefined;
}

function globalName(node) {
  if (ts.isIdentifier(node)) return node.text;
  if (
    property(node) &&
    ts.isIdentifier(node.expression) &&
    globalObjects.has(node.expression.text)
  ) {
    return property(node);
  }
  return undefined;
}

function isBusyState(node) {
  if (
    !node.initializer ||
    !ts.isCallExpression(node.initializer) ||
    !ts.isArrayBindingPattern(node.name)
  ) {
    return false;
  }
  const callee = node.initializer.expression;
  const callName = ts.isIdentifier(callee) ? callee.text : property(callee);
  const name = node.name.elements[0]?.name;
  return (
    callName === 'useState' &&
    name &&
    ts.isIdentifier(name) &&
    name.text
      .replace(/([a-z0-9])([A-Z])/g, '$1_$2')
      .toLowerCase()
      .split('_')
      .some((part) => busyNames.has(part))
  );
}

function countFile(file, counts) {
  const source = ts.createSourceFile(
    file,
    readFileSync(file, 'utf8'),
    ts.ScriptTarget.Latest,
    false,
  );
  function visit(node) {
    if (ts.isCallExpression(node)) {
      const method = property(node.expression);
      if (method === 'focus') counts.focus++;
      if (method === 'addEventListener' && literal(node.arguments[0]) === 'visibilitychange') {
        counts.visibilityListener++;
      }
    }
    if (ts.isNewExpression(node) && globalName(node.expression) === 'AbortController') {
      counts.abortController++;
    }
    if (ts.isVariableDeclaration(node) && isBusyState(node)) counts.busyState++;
    if (
      (ts.isPropertyAccessExpression(node) || ts.isElementAccessExpression(node)) &&
      storageNames.has(globalName(node.expression))
    ) {
      counts.storage++;
    }
    if (ts.isJsxAttribute(node) && ts.isIdentifier(node.name) && node.name.text === 'role') {
      const value = node.initializer;
      const role = value && ts.isJsxExpression(value) ? literal(value.expression) : literal(value);
      for (const token of (role ?? '').split(/\s+/)) {
        if (token === 'status') counts.statusRole++;
        if (widgetRoles.has(token)) counts.widgetRole++;
      }
    }
    ts.forEachChild(node, visit);
  }
  visit(source);
}

function countSource(root) {
  const directories = new Map();
  for (const entry of readdirSync(root, { recursive: true, withFileTypes: true })) {
    if (!entry.isFile() || !/\.tsx?$/.test(entry.name) || entry.name.includes('.test.')) continue;
    const file = join(entry.parentPath, entry.name);
    const segments = relative(root, file).split(sep);
    const directory = segments.length === 1 ? '.' : segments[0];
    if (directory === 'test') continue;
    if (!directories.has(directory)) directories.set(directory, emptyCounts());
    countFile(file, directories.get(directory));
  }
  return Object.fromEntries(
    [...directories.keys()].sort().map((key) => [key, directories.get(key)]),
  );
}

function git(args, options) {
  return execFileSync('git', args, { cwd: join(webRoot, '..'), encoding: 'utf8', ...options });
}

function verifyRevision(revision) {
  if (!/^[a-f0-9]{40}$/.test(revision)) throw new Error('Expected a full Git commit SHA.');
  git(['cat-file', '-e', `${revision}^{commit}`]);
}

function countRevision(revision) {
  const directory = mkdtempSync(join(tmpdir(), 'cma-migration-counts-'));
  try {
    const archive = git(['archive', revision, 'web/src'], {
      encoding: 'buffer',
      maxBuffer: 64 * 1024 * 1024,
    });
    execFileSync('tar', ['-xf', '-', '-C', directory], { input: archive });
    return countSource(join(directory, 'web/src'));
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

function parseBaseline(content, label) {
  const data = JSON.parse(content);
  if (!data || typeof data !== 'object' || Array.isArray(data)) {
    throw new Error(`${label} must be an object keyed by source directory.`);
  }
  for (const [directory, counts] of Object.entries(data)) {
    if (
      !counts ||
      Object.keys(counts).length !== metrics.length ||
      metrics.some((key) => {
        const count = counts[key];
        return !Number.isSafeInteger(count) || count < 0;
      })
    ) {
      throw new Error(`${label} has invalid metrics for ${directory}.`);
    }
  }
  return data;
}

function readBase(revision) {
  verifyRevision(revision);
  const path = `web/${baselinePath}`;
  if (git(['ls-tree', revision, '--', path]).trim()) {
    return parseBaseline(git(['show', `${revision}:${path}`]), 'Base baseline');
  }
  // The introducing pull request compares against the base sources directly.
  return countRevision(revision);
}

function checkCounts(actual, recorded, base) {
  const problems = [];
  const get = (data, directory, metric) =>
    Object.hasOwn(data, directory) ? data[directory][metric] : 0;
  for (const directory of new Set([
    ...Object.keys(actual),
    ...Object.keys(recorded),
    ...Object.keys(base),
  ])) {
    for (const metric of metrics) {
      const now = get(actual, directory, metric);
      const expected = get(recorded, directory, metric);
      const previous = get(base, directory, metric);
      if (now > previous) {
        problems.push(
          `${directory} ${metric} increased from ${previous} to ${now}. Remove the added occurrences.`,
        );
      } else if (now !== expected) {
        problems.push(
          `${directory} ${metric} is ${now}, baseline records ${expected}. Update the baseline to ${now}.`,
        );
      }
    }
  }
  return problems;
}

function main(args) {
  if (args[0] === '--print' && args.length <= 2) {
    if (args[1]) verifyRevision(args[1]);
    const counts = args[1] ? countRevision(args[1]) : countSource(join(webRoot, 'src'));
    console.log(JSON.stringify(counts, null, 2));
    return;
  }
  if (args.length) throw new Error('Usage: migration-counts.mjs [--print [commit-sha]]');
  const recorded = parseBaseline(readFileSync(join(webRoot, baselinePath), 'utf8'), 'Baseline');
  const revision = process.env.CMA_MIGRATION_COUNTS_BASE;
  const base = revision ? readBase(revision) : recorded;
  const problems = checkCounts(countSource(join(webRoot, 'src')), recorded, base);
  if (problems.length) {
    throw new Error(problems.join('\n'));
  }
  console.log('Migration counts match the baseline.');
}

try {
  main(process.argv.slice(2));
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
