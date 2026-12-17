import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';
import {
  capabilityAnchor,
  capabilityProgram,
  capabilityResolver,
  sourcePath,
} from './migration-capabilities.mjs';
import {
  capabilitySitePaths,
  readCapabilitySites,
  siteKey,
} from './migration-capability-sites.mjs';

const webRoot = fileURLToPath(new URL('../', import.meta.url));
const baselinePath = 'scripts/migration-counts-baseline.json';
const ownerSitesPath = 'scripts/migration-counts-owner-sites.json';
const accountingVersion = 2;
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
const ownerMetrics = {
  'api-client': ['abortController'],
  data: ['abortController', 'busyState'],
  ui: ['focus', 'widgetRole'],
};
// The final migration PR targets a base that predates the reviewed owner manifest.
const initialOwnerCeilings = new Map([
  ['data/profiles/editor.ts', { abortController: 3, busyState: 1 }],
  ['ui/Menu.tsx', { focus: 6 }],
  ['ui/MenuRow.tsx', { focus: 1 }],
  ['ui/Popover.tsx', { focus: 2 }],
  ['ui/Tree.tsx', { focus: 1, widgetRole: 1 }],
  ['ui/focus/useFocusOnMount.ts', { focus: 1 }],
]);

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

function countFile(source, counts, inspect, record) {
  function visit(node) {
    for (const site of inspect(node)) if (record(node, site)) counts[site.metric]++;
    if (ts.isCallExpression(node)) {
      const method = property(node.expression);
      if (method === 'addEventListener' && literal(node.arguments[0]) === 'visibilitychange') {
        counts.visibilityListener++;
      }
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

function readOwnerSites(content) {
  const entries = JSON.parse(content);
  if (!entries || typeof entries !== 'object' || Array.isArray(entries))
    throw new Error('Owner sites must be keyed by source file.');
  const sites = new Map();
  for (const [file, entry] of Object.entries(entries)) {
    const [directory] = file.split('/');
    if (
      !Object.hasOwn(ownerMetrics, directory) ||
      !/^[\w-]+\/(?:[\w-]+\/)*[\w-]+\.tsx?$/.test(file) ||
      typeof entry?.reason !== 'string' ||
      !entry.reason.trim() ||
      !entry.counts ||
      typeof entry.counts !== 'object' ||
      Array.isArray(entry.counts) ||
      !Object.keys(entry.counts).length ||
      Object.entries(entry.counts).some(
        ([metric, count]) =>
          !ownerMetrics[directory].includes(metric) || !Number.isSafeInteger(count) || count <= 0,
      )
    )
      throw new Error(`Invalid owner contract for ${file}.`);
    sites.set(file, entry.counts);
  }
  return sites;
}

function countSource(root, ownerSites, capabilitySites, aliases, requireSites = true) {
  const directories = new Map();
  const raw = { focus: 0, abortController: 0 };
  const implementations = { focus: 0, abortController: 0 };
  const wrappers = [];
  const ownedCapabilities = new Set();
  const recorded = new Map();
  const missingSites = new Set(ownerSites.keys());
  const files = readdirSync(root, { recursive: true, withFileTypes: true })
    .filter(
      (entry) => entry.isFile() && /\.tsx?$/.test(entry.name) && !entry.name.includes('.test.'),
    )
    .map((entry) => join(entry.parentPath, entry.name))
    .filter((file) => !sourcePath(root, { fileName: file }).startsWith('test/'))
    .sort();
  const program = capabilityProgram(root, files, aliases);
  const inspect = capabilityResolver(program, root);
  for (const file of files) {
    const segments = relative(root, file).split(sep);
    const directory = segments.length === 1 ? '.' : segments[0];
    if (directory === 'test') continue;
    if (!directories.has(directory)) directories.set(directory, emptyCounts());
    const totals = directories.get(directory);
    const path = segments.join('/');
    const owned = ownerSites.get(path);
    if (owned && path === 'api-client/cancellation.ts')
      throw new Error(
        `${path} is a primitive implementation. Remove its semantic-owner allowance.`,
      );
    if (owned) missingSites.delete(path);
    const counts = emptyCounts();
    const source = program.getSourceFile(file);
    countFile(source, counts, inspect, (node, { metric, kind, primitive }) => {
      const line = source.getLineAndCharacterOfPosition(node.getStart()).line + 1;
      if (kind === 'unsupported')
        throw new Error(`${path}:${line} use a direct call or static alias for ${metric}.`);
      if (primitive) raw[metric]++;
      if (kind === 'implementation') {
        implementations[metric]++;
        return false;
      }
      if (kind === 'native') return true;
      const anchor = capabilityAnchor(node);
      const key = siteKey(path, metric, anchor);
      const contract = capabilitySites.get(key);
      wrappers.push({ path, line, metric, anchor, owner: contract?.owner ?? 'caller' });
      const seen = (recorded.get(key) ?? 0) + 1;
      recorded.set(key, seen);
      if (contract && seen > contract.count)
        throw new Error(`${path}:${line} exceeds the classified count for ${metric}.`);
      if (contract?.owner === 'infrastructure') {
        for (const test of contract.tests)
          if (!existsSync(join(root, test)))
            throw new Error(`Missing capability owner test: ${test}.`);
        ownedCapabilities.add(key);
        return false;
      }
      return true;
    });
    // Shared infrastructure is measured at its implementation. Other patterns
    // in the file still contribute to the ordinary per-directory ceiling.
    for (const metric of metrics) {
      const count = counts[metric];
      if (owned && Object.hasOwn(owned, metric)) {
        if (count !== owned[metric])
          throw new Error(
            `${path} ${metric} is ${count}, owner contract records ${owned[metric]}.`,
          );
      } else totals[metric] += count;
    }
  }
  if (missingSites.size)
    throw new Error(`Missing owner contract files: ${[...missingSites].join(', ')}.`);
  if (requireSites)
    for (const [key, site] of capabilitySites)
      if (recorded.get(key) !== site.count)
        throw new Error(`Stale capability site at ${site.path}: ${site.anchor}.`);
  const counts = Object.fromEntries(
    [...directories.entries()].sort(([a], [b]) => a.localeCompare(b)),
  );
  return { counts, raw, implementations, wrappers, ownedCapabilities };
}

function git(args, options) {
  return execFileSync('git', args, { cwd: join(webRoot, '..'), encoding: 'utf8', ...options });
}

function verifyRevision(revision) {
  if (!/^[a-f0-9]{40}$/.test(revision)) throw new Error('Expected a full Git commit SHA.');
  git(['cat-file', '-e', `${revision}^{commit}`]);
}

function readRevisionOwnerSites(revision) {
  const content = readRevisionFile(revision, ownerSitesPath);
  if (content === undefined) return;
  const sites = readOwnerSites(content);
  const oldFactory = sites.get('api-client/cancellation.ts');
  if (oldFactory?.abortController === 1) sites.delete('api-client/cancellation.ts');
  return sites;
}

function readRevisionFile(revision, path) {
  const file = `web/${path}`;
  if (git(['ls-tree', revision, '--', file]).trim()) return git(['show', `${revision}:${file}`]);
}

function aliasPaths(content) {
  return content
    ? ts.parseConfigFileTextToJson('tsconfig.json', content).config.compilerOptions?.paths
    : undefined;
}

function countRevision(revision, ownerSites, capabilitySites, requireSites) {
  const directory = mkdtempSync(join(tmpdir(), 'cma-migration-counts-'));
  try {
    const archive = git(['archive', revision, 'web/src'], {
      encoding: 'buffer',
      maxBuffer: 64 * 1024 * 1024,
    });
    execFileSync('tar', ['-xf', '-', '-C', directory], { input: archive });
    return countSource(
      join(directory, 'web/src'),
      ownerSites,
      capabilitySites,
      aliasPaths(readRevisionFile(revision, 'tsconfig.json')),
      requireSites,
    );
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

function readWorktreeOwnerSites(required = false) {
  const path = join(webRoot, ownerSitesPath);
  if (existsSync(path)) return readOwnerSites(readFileSync(path, 'utf8'));
  // Deleting the manifest would let future comparisons reuse the initial ceilings.
  if (required) throw new Error('Keep the owner sites manifest as {} when all allowances retire.');
  return new Map();
}

function parseBaseline(content) {
  const { version, counts: data } = JSON.parse(content);
  if (version !== accountingVersion)
    throw new Error(`Expected migration accounting version ${accountingVersion}.`);
  if (!data || typeof data !== 'object' || Array.isArray(data)) {
    throw new Error('Baseline counts must be keyed by source directory.');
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
      throw new Error(`Baseline has invalid metrics for ${directory}.`);
    }
  }
  return data;
}

function worktreeFile(path) {
  const file = join(webRoot, path);
  if (existsSync(file)) return readFileSync(file, 'utf8');
}

function checkCounts(actual, recorded, base, ceiling = base) {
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
      const previous = Math.min(get(base, directory, metric), get(ceiling, directory, metric));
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

function checkOwnerCeilings(sites, base) {
  const problems = [];
  for (const [file, counts] of sites) {
    for (const [metric, count] of Object.entries(counts)) {
      const previous = base.get(file)?.[metric] ?? 0;
      if (count > previous)
        problems.push(`${file} ${metric} owner allowance increased from ${previous} to ${count}.`);
    }
  }
  return problems;
}

function main(args) {
  const flag = args[0];
  const printing = ['--print', '--sites'].includes(flag);
  if ((!printing && args.length) || args.length > 2)
    throw new Error('Usage: migration-counts.mjs [--print|--sites [commit-sha]]');
  const revision = printing ? args[1] : process.env.CMA_MIGRATION_COUNTS_BASE;
  if (revision) verifyRevision(revision);
  const baseOwnerSites = revision ? readRevisionOwnerSites(revision) : undefined;
  const capabilityContent = capabilitySitePaths.map(worktreeFile);
  const baseCapabilityContent = revision
    ? capabilitySitePaths.map((path) => readRevisionFile(revision, path))
    : [];
  const hasBaseSites = baseCapabilityContent.some((content) => content !== undefined);
  if (
    !printing &&
    baseCapabilityContent.some(
      (content, index) => content !== undefined && capabilityContent[index] === undefined,
    )
  )
    throw new Error('Keep each capability sites manifest as [] when all its sites retire.');
  const sites = readCapabilitySites(capabilityContent);
  // The introducing change applies the same site classifications to the base sources.
  const baseSites = hasBaseSites ? readCapabilitySites(baseCapabilityContent) : sites;
  // Archived caller lists can be stale. Charge their actual calls, retaining only
  // the infrastructure contracts that grant credit. Audits still validate all sites.
  const measuredSites =
    !printing && hasBaseSites
      ? new Map([...baseSites].filter(([, site]) => site.owner === 'infrastructure'))
      : baseSites;
  const base =
    revision && countRevision(revision, baseOwnerSites ?? new Map(), measuredSites, hasBaseSites);
  const ownerSites = readWorktreeOwnerSites(baseOwnerSites !== undefined && !printing);
  const actual =
    printing && base
      ? base
      : countSource(
          join(webRoot, 'src'),
          ownerSites,
          sites,
          aliasPaths(worktreeFile('tsconfig.json')),
          flag !== '--sites',
        );
  if (printing) {
    const { counts, raw, implementations, wrappers } = actual;
    const output =
      flag === '--sites'
        ? { effective: counts, raw, implementations, wrappers }
        : { version: accountingVersion, counts };
    console.log(JSON.stringify(output, null, 2));
    return;
  }
  const recorded = parseBaseline(readFileSync(join(webRoot, baselinePath), 'utf8'));
  // A historical overrun cannot raise the next change's ceiling.
  const previous = hasBaseSites ? readRevisionFile(revision, baselinePath) : undefined;
  const problems = [
    ...checkOwnerCeilings(ownerSites, baseOwnerSites ?? initialOwnerCeilings),
    ...checkCounts(
      actual.counts,
      recorded,
      base ? base.counts : recorded,
      previous === undefined ? undefined : parseBaseline(previous),
    ),
  ];
  if (base) {
    for (const key of actual.ownedCapabilities)
      if (!base.ownedCapabilities.has(key) || sites.get(key).count > baseSites.get(key).count)
        problems.push(`Unreviewed infrastructure capability site: ${key}.`);
    if (hasBaseSites)
      for (const [key, site] of sites)
        if (site.lint && (!baseSites.get(key)?.lint || site.count > baseSites.get(key).count))
          problems.push(`Lint debt allowance increased for ${key}.`);
  }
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
