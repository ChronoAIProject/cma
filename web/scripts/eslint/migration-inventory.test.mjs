// @vitest-environment node
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { afterEach, beforeEach, expect, test } from 'vitest';
import { ESLint } from 'eslint';
import tseslint from 'typescript-eslint';
import { browserCoordinates, guardConfig, loadInventory } from '../ui-contracts/inventory.mjs';
import { loadMigrationCoverage, loadUiContracts } from '../ui-contracts/load.mjs';
import noLocalFocusRecovery from './no-local-focus-recovery.mjs';
import requireActionHandle from './require-action-handle.mjs';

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

test('a migration descriptor can register every case in an existing browser matrix', () => {
  const spec = 'migration/s2b-01.check.ts';
  write(`e2e/${spec}`, '');
  write('scripts/ui-contracts/s2b-01.json', [
    {
      issue: 1,
      source: 'src/bots/Example.ts',
      primitive: 'data',
      status: 'migrated',
      scenario: 'Refresh remains available',
      browserSpec: spec,
      cases: 'viewport-in-color',
    },
  ]);
  const data = loadInventory(web, {
    version: 2,
    entries: [],
    exceptions: [],
    dimensions: { width: [390, 1600], theme: ['light', 'dark'] },
    matrices: { 'viewport-in-color': ' at {width}px in {theme}' },
  });
  expect(
    [...browserCoordinates('e2e/ui-primitives.config.ts', data).keys()].map(
      (key) => JSON.parse(key)[3],
    ),
  ).toEqual([
    'Refresh remains available at 390px in light',
    'Refresh remains available at 390px in dark',
    'Refresh remains available at 1600px in light',
    'Refresh remains available at 1600px in dark',
  ]);
});

test('registers and requires the partition advice and recovery browser cases', () => {
  const config = 'e2e/ui-primitives.config.ts';
  const spec = 'e2e/migration/s2b-08.check.ts';
  const adviceOwners = [
    'slice-src-services-usechannelprofilerevision-ts-data',
    'slice-src-services-partitioncomparison-tsx-data',
  ];
  const recoveryOwners = [
    'slice-src-services-channelpartitionrecovery-tsx-data',
    'slice-src-services-channelpartitionrecovery-tsx-state',
  ];
  const coordinates = browserCoordinates(config);
  for (const [width, theme] of [
    [390, 'light'],
    [390, 'dark'],
    [1600, 'light'],
    [1600, 'dark'],
  ]) {
    const advice = `LOCAL future partition scope and keyboard recovery at ${width}px in ${theme}`;
    const recovery = `LOCAL partition recovery ${width}px ${theme}`;
    expect(coordinates.get(JSON.stringify([config, 'chromium', spec, advice]))).toEqual(
      new Set(adviceOwners),
    );
    expect(coordinates.get(JSON.stringify([config, 'chromium', spec, recovery]))).toEqual(
      new Set(recoveryOwners),
    );
  }
  const uncertainReset =
    'LOCAL partition recovery after a lost response retries the original request';
  expect(coordinates.get(JSON.stringify([config, 'chromium', spec, uncertainReset]))).toEqual(
    new Set(recoveryOwners),
  );
});

test('action and focus descriptors reach the active lint guards and the primitive browser runner', async () => {
  const source = 'src/bots/Example.tsx';
  const browserSpec = 'migration/s2b-01.check.ts';
  const descriptor = 'scripts/ui-contracts/s2b-01.json';
  const contract = {
    issue: 1,
    source,
    browserSpec,
    scenario: 'The list refreshes',
    status: 'migrated',
  };
  const central = { version: 2, entries: [], exceptions: [] };
  write(source, '');
  write(`e2e/${browserSpec}`, '');
  write(descriptor, [{ ...contract, primitive: 'useAsyncAction' }]);
  expect(() => loadInventory(web, central)).toThrow('Invalid UI contract');

  const action = { ...contract, primitive: 'useAsyncAction', entry: 'Refresh' };
  const focus = { ...contract, primitive: 'useFocusRecovery' };
  write(descriptor, [action, focus]);
  expect(() => loadInventory(web, central)).toThrow('Missing migration focus coverage');
  write('scripts/migration-slices/s2b-01.json', [{ source, rules: ['focus'] }]);
  const data = loadInventory(web, central);
  expect(browserCoordinates('e2e/ui-primitives.config.ts', data).size).toBe(1);
  expect(browserCoordinates('e2e/usage.config.ts', data).size).toBe(0);
  const eslint = new ESLint({
    cwd: root,
    overrideConfigFile: true,
    overrideConfig: [
      ...guardConfig('action', data),
      ...guardConfig('focus', data),
      {
        files: [source],
        languageOptions: {
          parser: tseslint.parser,
          parserOptions: { projectService: false },
          globals: { document: 'readonly' },
        },
        plugins: {
          'ui-contracts': {
            rules: {
              'require-action-handle': requireActionHandle,
              'no-local-focus-recovery': noLocalFocusRecovery,
            },
          },
        },
      },
    ],
  });
  const implementation = `
    import { ActionButton } from '../ui/actions/ActionButton';
    import { useAsyncAction } from '../ui/actions/useAsyncAction';
    import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
    export function Refresh({ read }) {
      useFocusRecovery({});
      const handle = useAsyncAction({ execute: () => read() });
      return <ActionButton action={handle} />;
    }
  `;
  async function diagnostics(candidate) {
    const [result] = await eslint.lintText(candidate, { filePath: source });
    expect(result.fatalErrorCount).toBe(0);
    return result.messages.map(({ messageId }) => messageId);
  }
  expect(await diagnostics(implementation)).toEqual([]);
  expect(
    await diagnostics(
      implementation.replace('<ActionButton action={handle} />', '<button onClick={read} />'),
    ),
  ).toEqual(expect.arrayContaining(['bypass', 'missing']));
  expect(
    await diagnostics(
      implementation.replace('useFocusRecovery({});', 'document.getElementById("field")?.focus();'),
    ),
  ).toEqual(['focus']);
});
