import { readFileSync, readdirSync, statSync } from 'node:fs';

const sliceName = /^[a-z][a-z0-9]*(?:-[a-z0-9]+)+\.json$/;
const sourcePath = /^src\/(?:[\w-]+\/)*(?:[\w.-]+\.tsx?)?$/;
const browserPath = /^migration\/[\w-]+\.check\.ts$/;
const coverageRules = new Set(['accessibility', 'focus', 'data', 'state', 'status']);

function readJson(url) {
  return JSON.parse(readFileSync(url, 'utf8'));
}

function workingTree(web) {
  return {
    list: (directory) => {
      const url = new URL(directory, web);
      return statSync(url, { throwIfNoEntry: false }) ? readdirSync(url) : [];
    },
    read: (path) => readJson(new URL(path, web)),
    type: (path) => {
      const stat = statSync(new URL(path, web), { throwIfNoEntry: false });
      return stat?.isDirectory() ? 'tree' : stat?.isFile() ? 'blob' : undefined;
    },
  };
}

function descriptors(files, directory) {
  const root = `scripts/${directory}/`;
  return files
    .list(root)
    .filter((name) => name.endsWith('.json'))
    .sort()
    .map((name) => {
      if (!sliceName.test(name)) throw new Error(`Invalid migration slice name: ${name}`);
      return [name, files.read(root + name)];
    });
}

function contains(scope, file) {
  return scope === file || (scope.endsWith('/') && file.startsWith(scope));
}

export function loadMigrationCoverage(web, files = workingTree(web)) {
  const coverage = [];
  for (const [slice, entries] of descriptors(files, 'migration-slices')) {
    if (!Array.isArray(entries) || !entries.length)
      throw new Error(`Missing migration coverage: ${slice}`);
    for (const { source, rules, exceptions = {} } of entries) {
      const directory = typeof source === 'string' && source.endsWith('/');
      if (typeof source !== 'string' || source === 'src/' || !sourcePath.test(source))
        throw new Error(`Invalid migration source: ${slice}`);
      if (files.type(source) !== (directory ? 'tree' : 'blob'))
        throw new Error(`Missing migration source: ${source}`);
      if (
        !Array.isArray(rules) ||
        !rules.length ||
        new Set(rules).size !== rules.length ||
        rules.some((rule) => !coverageRules.has(rule))
      )
        throw new Error(`Invalid migration rules: ${source}`);
      if (
        !exceptions ||
        typeof exceptions !== 'object' ||
        Array.isArray(exceptions) ||
        Object.entries(exceptions).some(
          ([rule, reason]) => !rules.includes(rule) || typeof reason !== 'string' || !reason.trim(),
        )
      )
        throw new Error(`Invalid migration exceptions: ${source}`);
      const overlap = coverage.find(
        (entry) => contains(entry.source, source) || contains(source, entry.source),
      );
      if (overlap) throw new Error(`Overlapping migration coverage: ${overlap.source}, ${source}`);
      coverage.push({
        source,
        files: [directory ? `${source}**/*.{ts,tsx}` : source],
        rules: rules.filter((rule) => !Object.hasOwn(exceptions, rule)),
      });
    }
  }
  return coverage;
}

export function loadUiContracts(web) {
  const legacy = readJson(new URL('scripts/ui-contract-inventory.json', web));
  const entries = Array.isArray(legacy)
    ? [...legacy]
    : legacy.entries.flatMap((entry) =>
        entry.browser.length
          ? entry.browser.map(({ config, spec, title }) => ({
              ...entry,
              browserConfig: config,
              browserSpec: spec.slice('e2e/'.length),
              scenario: title,
            }))
          : [entry],
      );
  return [...entries, ...loadUiDescriptors(web, entries)];
}

export function loadUiDescriptors(web, baseline = [], files = workingTree(web)) {
  const entries = [];
  const coverage = loadMigrationCoverage(web, files);
  const identities = new Set(baseline.map(({ source, primitive }) => `${source}:${primitive}`));
  for (const [slice, rows] of descriptors(files, 'ui-contracts')) {
    if (!Array.isArray(rows) || !rows.length) throw new Error(`Missing UI contracts: ${slice}`);
    for (const row of rows) {
      const { source, primitive, status, scenario, browserSpec } = row;
      if (
        typeof source !== 'string' ||
        !sourcePath.test(source) ||
        source.endsWith('/') ||
        files.type(source) !== 'blob' ||
        !['data', 'state', 'form', 'useFocusRecovery', 'useAsyncAction'].includes(primitive) ||
        !['planned', 'migrated'].includes(status) ||
        typeof scenario !== 'string' ||
        !scenario.trim() ||
        (primitive === 'useAsyncAction' &&
          status === 'migrated' &&
          (typeof row.entry !== 'string' || !/^[$A-Z_a-z][$\w]*$/.test(row.entry)))
      )
        throw new Error(`Invalid UI contract in ${slice}`);
      if (
        status === 'migrated' &&
        (typeof browserSpec !== 'string' ||
          !browserPath.test(browserSpec) ||
          files.type(`e2e/${browserSpec}`) !== 'blob')
      )
        throw new Error(`Missing migration browser check for ${source}`);
      if (
        status === 'migrated' &&
        primitive === 'useFocusRecovery' &&
        !coverage.some((scope) => contains(scope.source, source) && scope.rules.includes('focus'))
      )
        throw new Error(`Missing migration focus coverage for ${source}`);
      const identity = `${source}:${primitive}`;
      if (identities.has(identity)) throw new Error(`Duplicate UI contract: ${identity}`);
      identities.add(identity);
      entries.push(row);
    }
  }
  return entries;
}
