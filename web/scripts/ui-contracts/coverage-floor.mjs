import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { contracts, inventoryFromDescriptors, migrated, validateInventory } from './inventory.mjs';
import { loadUiDescriptors } from './load.mjs';

export function verifyBaseCoverage(base, cwd, current = contracts) {
  assert.match(base, /^[a-f0-9]{40}$/);
  const git = (...args) => execFileSync('git', args, { cwd, encoding: 'utf8' });
  const listed = git('ls-tree', '-rtz', '--full-tree', base, '--', 'web');
  const tree = new Map(
    listed
      .split('\0')
      .filter(Boolean)
      .map((record) => {
        const separator = record.indexOf('\t');
        const [, type] = record.slice(0, separator).split(' ');
        return [record.slice(separator + 1 + 'web/'.length), type];
      }),
  );
  const files = {
    list: (directory) =>
      [...tree.keys()]
        .filter((path) => path.startsWith(directory))
        .map((path) => path.slice(directory.length))
        .filter((name) => !name.includes('/')),
    read: (path) => JSON.parse(git('show', `${base}:web/${path}`)),
    type: (path) => tree.get(path.replace(/\/$/, '')),
  };
  const central = files.read('scripts/ui-contract-inventory.json');
  const legacy = Array.isArray(central);
  const descriptors = loadUiDescriptors(undefined, legacy ? central : central.entries, files);
  if (legacy) {
    verifyCoverageFloor(central, current);
    if (descriptors.length)
      verifyCoverageFloor(
        inventoryFromDescriptors({ version: 2, entries: [], exceptions: [] }, descriptors),
        { ...current, exceptions: [] },
      );
    return;
  }
  verifyCoverageFloor(inventoryFromDescriptors(central, descriptors), current);
}

export function verifyCoverageFloor(base, current = contracts) {
  if (Array.isArray(base)) {
    // Bootstrap from the pre-versioned inventory. Runtime and ESLint consume v2 exclusively.
    for (const old of base.filter(({ status }) => status === 'migrated')) {
      assert.ok(
        migrated(current).some(
          (entry) =>
            entry.issue === old.issue &&
            entry.source === old.source &&
            entry.primitive === old.primitive &&
            entry.browser.some(
              (ref) => ref.spec === `e2e/${old.browserSpec}` && ref.title === old.scenario,
            ),
        ),
        `Removed original contract for ${old.issue} in ${old.source}`,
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
