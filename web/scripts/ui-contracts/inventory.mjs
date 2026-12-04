import assert from 'node:assert/strict';
import { URL } from 'node:url';
import { existsSync, readFileSync } from 'node:fs';
import { loadUiDescriptors } from './load.mjs';
import inventory from '../ui-contract-inventory.json' with { type: 'json' };

export const guardRules = {
  focus: ['no-local-focus-recovery', 'error'],
  action: ['require-action-handle', 'error'],
  live: ['no-ad-hoc-live-region', 'warn'],
};
const primitives = {
  useFocusRecovery: 'focus',
  useAsyncAction: 'action',
  AsyncStatus: 'live',
  FormField: 'field',
  publicVocabulary: 'copy',
  'Modal/usePlateFocus': 'plate',
  useRovingCollection: 'collection',
  RouteBoundary: 'route',
  data: 'data',
  state: 'state',
  form: 'form',
  useOperatorRecords: 'data',
  useUsageSandboxPage: 'data',
};

const text = (value) => typeof value === 'string' && value.trim() !== '';
const identifier = (value) => typeof value === 'string' && /^[\w$]+$/.test(value);
const positive = (value) => Number.isSafeInteger(value) && value > 0;
const path = (value, root) =>
  typeof value === 'string' &&
  value.startsWith(root + '/') &&
  value.split('/').every((part) => /^[\w-]+(?:\.[\w-]+)*$/.test(part));

function unique(items, key, message) {
  const keys = items.map(key);
  assert.equal(new Set(keys).size, keys.length, message);
}

function validateCases(cases) {
  assert.ok(Array.isArray(cases) && cases.length > 0, 'Missing browser matrix');
  for (const { project, suffix } of cases)
    assert.ok(identifier(project) && typeof suffix === 'string', 'Invalid browser matrix case');
  unique(cases, (item) => JSON.stringify([item.project, item.suffix]), 'Duplicate browser case');
}

function expandMatrix(matrix, dimensions) {
  // Named string matrices use the default browser. Objects can name another project.
  const { project = 'chromium', suffix } = typeof matrix === 'string' ? { suffix: matrix } : matrix;
  assert.ok(identifier(project) && text(suffix), 'Invalid named browser matrix');
  const axes = new Set(Array.from(suffix.matchAll(/\{(\w+)\}/g), ([, axis]) => axis));
  const expanded = [...axes].reduce(
    (labels, axis) => {
      const token = `{${axis}}`;
      const values = dimensions[axis];
      assert.ok(Array.isArray(values) && values.length > 0, 'Empty browser matrix axis');
      return labels.flatMap((label) =>
        values.map((value) => label.replaceAll(token, String(value))),
      );
    },
    [suffix],
  );
  const cases = expanded.map((label) => ({ project, suffix: label }));
  assert.ok(
    expanded.every((label) => !/[{}]/.test(label)),
    'Unresolved browser matrix axis',
  );
  validateCases(cases);
  return cases;
}

function validateBrowserSuites(suites) {
  assert.ok(Array.isArray(suites), 'Invalid required browser suites');
  unique(suites, ({ config, spec }) => JSON.stringify([config, spec]), 'Duplicate browser suite');
  for (const { config, spec, projects, titles } of suites) {
    assert.ok(path(config, 'e2e') && config.endsWith('.config.ts'), 'Invalid browser config');
    assert.ok(path(spec, 'e2e') && spec.endsWith('.check.ts'), 'Invalid browser spec');
    assert.ok(Array.isArray(projects) && projects.length, 'Missing browser projects');
    assert.ok(projects.every((project) => typeof project === 'string' && /^[\w-]*$/.test(project)));
    unique(projects, (project) => project, 'Duplicate browser project');
    assert.ok(
      Array.isArray(titles) && titles.length && titles.every(text),
      'Missing browser cases',
    );
    unique(titles, (title) => title, 'Duplicate browser title');
  }
  return suites;
}

export function validateInventory(data) {
  assert.equal(data?.version, 2, 'Expected UI contract inventory version 2');
  assert.ok(Array.isArray(data.entries) && data.entries.length, 'Missing contract entries');
  assert.ok(Array.isArray(data.exceptions), 'Missing guard exception list');
  const matrices = new Map(
    Object.entries(data.matrices ?? {}).map(([name, matrix]) => [
      name,
      expandMatrix(matrix, data.dimensions ?? {}),
    ]),
  );
  const entries = data.entries.map((entry) => {
    const { id, issue, source, primitive, status, checks, browser, owner } = entry;
    assert.ok(/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(id) && text(id), 'Invalid contract ID');
    assert.ok(positive(issue) && path(source, 'src') && /\.tsx?$/.test(source), id);
    assert.ok(['planned', 'migrated'].includes(status), id);
    assert.ok(Object.hasOwn(primitives, primitive), id);
    assert.ok(Array.isArray(checks) && checks.includes(primitives[primitive]), id);
    assert.ok(
      checks.every((check) => Object.values(primitives).includes(check)),
      id,
    );
    unique(checks, (check) => check, id);
    assert.ok(entry.entry === undefined || identifier(entry.entry), id);
    if (checks.includes('action')) assert.ok(identifier(entry.entry), id);
    assert.ok(Array.isArray(browser) && (status === 'planned' || browser.length), id);
    const refs = browser.map((ref) => {
      const { config, spec, title } = ref;
      assert.ok(path(config, 'e2e') && config.endsWith('.config.ts'), 'Invalid browser config');
      assert.ok(path(spec, 'e2e') && /\.check\.ts$/.test(spec), 'Invalid browser spec');
      assert.ok(text(title), 'Missing browser scenario title');
      const cases = typeof ref.cases === 'string' ? matrices.get(ref.cases) : ref.cases;
      validateCases(cases);
      return { ...ref, cases };
    });
    if (owner !== undefined) {
      const parent = data.entries.find((candidate) => candidate.id === owner);
      assert.ok(
        parent &&
          parent.owner === undefined &&
          parent.source !== source &&
          parent.primitive === primitive &&
          parent.status === status &&
          entry.entry,
        `Invalid primitive owner for ${id}`,
      );
    }
    return { ...entry, browser: refs };
  });
  unique(data.entries, ({ id }) => id, 'Duplicate contract ID');
  unique(data.exceptions, ({ id }) => id, 'Duplicate exception ID');
  unique(
    data.exceptions,
    ({ source, entry, rule }) => JSON.stringify([source, entry, rule]),
    'Duplicate exception scope',
  );
  for (const entry of data.exceptions) {
    const { id, source, rule, issue, reason, removeWhen, sites } = entry;
    assert.ok(
      text(id) && positive(issue) && identifier(entry.entry) && text(reason) && text(removeWhen),
      id,
    );
    assert.equal(rule, guardRules.focus[0], 'Unsupported exception rule');
    assert.ok(
      data.entries.some(
        (item) =>
          item.source === source && item.status === 'migrated' && item.checks.includes('focus'),
      ),
      `Unknown exception source for ${id}`,
    );
    assert.ok(Array.isArray(sites) && sites.length > 0, id);
    unique(sites, ({ symbol }) => symbol, id);
    for (const { symbol, count } of sites)
      assert.ok(
        /^(focus|addEventListener:key(?:up|down|press))$/.test(symbol) && positive(count),
        id,
      );
  }
  return { ...data, entries, browserSuites: validateBrowserSuites(data.browserSuites ?? []) };
}

export function loadInventory(web, central = inventory) {
  const migrationEntries = loadUiDescriptors(web, central.entries).map(
    ({ browserSpec, scenario, cases = [{ project: 'chromium', suffix: '' }], ...entry }) => ({
      ...entry,
      id: `slice-${entry.source.toLowerCase().replace(/[^a-z0-9]+/g, '-')}-${entry.primitive.toLowerCase()}`,
      checks: [primitives[entry.primitive]],
      browser:
        entry.status === 'migrated'
          ? [
              {
                config: 'e2e/ui-primitives.config.ts',
                spec: `e2e/${browserSpec}`,
                title: scenario,
                cases,
              },
            ]
          : [],
    }),
  );

  const suites = new URL('scripts/required-browser-suites.json', web);
  const browserSuites = existsSync(suites) ? JSON.parse(readFileSync(suites, 'utf8')) : [];
  return validateInventory({
    ...central,
    entries: [...central.entries, ...migrationEntries],
    browserSuites,
  });
}

export const contracts = loadInventory(new URL('../../', import.meta.url));
export const migrated = (data = contracts) =>
  data.entries.filter(({ status }) => status === 'migrated');

export function browserConfigs(data = contracts) {
  return [
    ...new Set([
      ...migrated(data).flatMap(({ browser }) => browser.map(({ config }) => config)),
      ...(data.browserSuites ?? []).map(({ config }) => config),
    ]),
  ];
}

export function browserCoordinates(config, data = contracts) {
  const coordinates = new Map();
  for (const { id, browser } of migrated(data)) {
    for (const ref of browser) {
      if (ref.config !== config) continue;
      for (const { project, suffix } of ref.cases) {
        const key = JSON.stringify([config, project, ref.spec, ref.title + suffix]);
        const ids = coordinates.get(key) ?? new Set();
        ids.add(id);
        coordinates.set(key, ids);
      }
    }
  }
  for (const suite of data.browserSuites ?? []) {
    if (suite.config !== config) continue;
    for (const project of suite.projects) {
      for (const title of suite.titles) {
        const key = JSON.stringify([config, project, suite.spec, title]);
        const ids = coordinates.get(key) ?? new Set();
        ids.add(suite.spec);
        coordinates.set(key, ids);
      }
    }
  }
  return coordinates;
}

export function browserSpecs(config, data = contracts) {
  return [
    ...new Set([...browserCoordinates(config, data).keys()].map((key) => JSON.parse(key)[2])),
  ];
}

export function guardConfig(check, data = contracts) {
  const [rule, severity] = guardRules[check];
  const bySource = Map.groupBy(
    data.entries.filter((entry) => entry.checks.includes(check)),
    (entry) => entry.source,
  );
  return [...bySource].map(([source, registered]) => {
    const active = registered.filter(({ status }) => status === 'migrated');
    // The original focus guard protected entire files, including delegated controls.
    const entries =
      check === 'focus' && active.length
        ? [null]
        : [...new Set(active.map(({ entry }) => entry ?? null))];
    const options =
      check === 'focus'
        ? { entries, exceptions: data.exceptions.filter((entry) => entry.source === source) }
        : entries;
    return {
      files: [source],
      ...(active.length && {
        linterOptions: { noInlineConfig: true },
        ...(check !== 'live' && { languageOptions: { parserOptions: { projectService: true } } }),
      }),
      rules: { [`ui-contracts/${rule}`]: [severity, options] },
    };
  });
}
