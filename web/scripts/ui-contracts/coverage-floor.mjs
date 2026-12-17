import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, sep } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import {
  browserConfigs,
  browserCoordinates,
  contracts,
  loadInventory,
  migrated,
  validateInventory,
} from './inventory.mjs';
import { loadUiDescriptors } from './load.mjs';

const catalogueConfig = 'e2e/component-catalogue.config.ts';
const asyncStatusTitle = 'AsyncStatus announces the sample only after the demo action';
const originalAsyncStatusCase = JSON.stringify([
  catalogueConfig,
  '',
  'e2e/component-catalogue.check.ts',
  asyncStatusTitle,
]);
const movedAsyncStatusCase = JSON.stringify([
  catalogueConfig,
  '',
  'e2e/component-catalogue-feedback.check.ts',
  asyncStatusTitle,
]);

export function loadCoverageBaseline(
  revision,
  cwd = fileURLToPath(new URL('../../../', import.meta.url)),
) {
  assert.match(revision, /^[a-f0-9]{40}$/);
  const central = JSON.parse(
    execFileSync('git', ['show', `${revision}:web/scripts/ui-contract-inventory.json`], {
      cwd,
      encoding: 'utf8',
    }),
  );
  // Historical descriptors reference sources, lint coverage, and browser cases
  // from their own revision. Validate them together in a temporary snapshot.
  const directory = mkdtempSync(join(tmpdir(), 'cma-ui-coverage-'));
  try {
    const archive = join(directory, 'web.tar');
    execFileSync(
      'git',
      ['archive', '--output', archive, revision, 'web/scripts', 'web/src', 'web/e2e'],
      { cwd },
    );
    execFileSync('tar', ['-xf', archive, '-C', directory]);
    const web = pathToFileURL(join(directory, 'web') + sep);
    if (Array.isArray(central)) {
      const descriptors = loadUiDescriptors(web, central).map((row) => ({
        ...row,
        browserConfig: 'e2e/ui-primitives.config.ts',
        cases: row.cases ?? [{ project: 'chromium', suffix: '' }],
      }));
      return [...central, ...descriptors];
    }
    return loadInventory(web, central);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

export function verifyCoverageFloor(base, current = contracts) {
  if (Array.isArray(base)) {
    // Legacy central entries match by source and scenario. Slice descriptors
    // also register the browser config and individual matrix cases.
    for (const old of base.filter(({ status }) => status === 'migrated')) {
      const matches = migrated(current).flatMap((entry) =>
        entry.issue === old.issue &&
        entry.source === old.source &&
        entry.primitive === old.primitive
          ? entry.browser.filter(
              (ref) =>
                ref.spec === `e2e/${old.browserSpec}` &&
                ref.title === old.scenario &&
                (old.browserConfig === undefined || ref.config === old.browserConfig),
            )
          : [],
      );
      assert.ok(matches.length, `Removed original contract for ${old.issue} in ${old.source}`);
      assert.ok(
        matches.some((ref) =>
          (old.cases ?? []).every(({ project, suffix }) =>
            ref.cases.some((next) => next.project === project && next.suffix === suffix),
          ),
        ),
        `Removed browser matrix case for ${old.issue} in ${old.source}`,
      );
    }
    return;
  }
  const previous = validateInventory(base);
  const newer = new Map(migrated(current).map((entry) => [entry.id, entry]));
  for (const entry of migrated(previous)) {
    const retained = newer.get(entry.id);
    assert.ok(retained, `Removed or demoted migrated contract ${entry.id}`);
    for (const field of ['source', 'entry', 'primitive', 'owner', 'issue'])
      assert.equal(retained[field], entry[field], `Changed ${field} of ${entry.id}`);
    for (const check of entry.checks)
      assert.ok(retained.checks.includes(check), `Removed check ${check} from ${entry.id}`);
    for (const ref of entry.browser) {
      const match = retained.browser.find(
        (next) => next.config === ref.config && next.spec === ref.spec && next.title === ref.title,
      );
      assert.ok(match, `Removed browser scenario from ${entry.id}`);
      for (const cell of ref.cases) {
        assert.ok(
          match.cases.some((next) => next.project === cell.project && next.suffix === cell.suffix),
          `Removed browser matrix case from ${entry.id}`,
        );
      }
    }
  }
  for (const config of browserConfigs(previous)) {
    const currentCases = browserCoordinates(config, current);
    for (const key of browserCoordinates(config, previous).keys())
      // c1a0e5acf5 moved this exact case before its registration was updated.
      assert.ok(
        currentCases.has(key) ||
          (key === originalAsyncStatusCase && currentCases.has(movedAsyncStatusCase)),
        `Removed required browser case: ${key}`,
      );
  }
  const allowances = new Map(previous.exceptions.map((entry) => [entry.id, entry]));
  for (const entry of current.exceptions) {
    const old = allowances.get(entry.id);
    assert.ok(
      old && old.rule === entry.rule && old.source === entry.source && old.entry === entry.entry,
      `New exception scope requires an explicit baseline change: ${entry.id}`,
    );
    for (const { symbol, count } of entry.sites)
      assert.ok(
        old.sites.some((site) => site.symbol === symbol && site.count >= count),
        `Expanded guard exception ${entry.id}`,
      );
  }
}
