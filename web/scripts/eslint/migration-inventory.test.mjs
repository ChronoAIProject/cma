// @vitest-environment node
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { afterEach, beforeEach, expect, test } from 'vitest';
import { loadMigrationCoverage, loadUiContracts } from '../ui-contracts/load.mjs';

let root;
let web;

function write(path, content) {
  const file = join(root, path);
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, JSON.stringify(content));
}

beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), 'migration-inventory-'));
  web = pathToFileURL(`${root}/`);
  write('scripts/ui-contract-inventory.json', []);
  write('src/bots/Example.ts', '');
});

afterEach(() => {
  rmSync(root, { recursive: true, force: true });
});

test('loads exact and directory coverage with scoped exception reasons', () => {
  write('scripts/migration-slices/s2b-01.json', [
    {
      source: 'src/bots/',
      rules: ['accessibility', 'data'],
      exceptions: { data: 'The existing subscription owns refresh until its adapter lands.' },
    },
  ]);
  expect(loadMigrationCoverage(web)).toEqual([
    { source: 'src/bots/', files: ['src/bots/**/*.{ts,tsx}'], rules: ['accessibility'] },
  ]);
  write('scripts/migration-slices/s3f-04.json', [
    { source: 'src/bots/Example.ts', rules: ['focus'] },
  ]);
  expect(() => loadMigrationCoverage(web)).toThrow('Overlapping migration coverage');
});

test('rejects missing sources and unreasoned exceptions', () => {
  write('scripts/migration-slices/s2b-01.json', [
    { source: 'src/bots/Missing.ts', rules: ['data'] },
  ]);
  expect(() => loadMigrationCoverage(web)).toThrow('Missing migration source');
  write('scripts/migration-slices/s2b-01.json', [
    { source: 'src/bots/Example.ts', rules: ['data'], exceptions: { data: '' } },
  ]);
  expect(() => loadMigrationCoverage(web)).toThrow('Invalid migration exceptions');
});

test('requires an existing browser check and rejects duplicate contract ownership', () => {
  const entry = {
    source: 'src/bots/Example.ts',
    primitive: 'data',
    status: 'migrated',
    scenario: 'The list refreshes',
    browserSpec: 'migration/s2b-01.check.ts',
  };
  write('scripts/ui-contracts/s2b-01.json', [entry]);
  expect(() => loadUiContracts(web)).toThrow('Missing migration browser check');
  write('e2e/migration/s2b-01.check.ts', '');
  expect(loadUiContracts(web)).toEqual([entry]);
  write('scripts/ui-contract-inventory.json', [entry]);
  expect(() => loadUiContracts(web)).toThrow('Duplicate UI contract');
});
