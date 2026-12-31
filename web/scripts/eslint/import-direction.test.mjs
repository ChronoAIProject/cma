// @vitest-environment node
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { ESLint } from 'eslint';
import tseslint from 'typescript-eslint';
import { afterAll, beforeAll, expect, it } from 'vitest';
import { importDirection, shorterList } from '../import-direction.mjs';
import { importDirectionRule } from './import-direction.mjs';

const tree = {
  'api-client/index.ts': 'export const client = 1;',
  'ui/Button.tsx': 'export const Button = 1;',
  'data/reads.ts': "import '../api-client/index';\nexport const read = 1;",
  'usage/index.ts': "export { total } from './total';",
  'usage/total.ts': 'export const total = 1;',
  'usage/Page.tsx': "import './page.css';\nexport const Page = 1;",
  'usage/page.css': '',
  'connections/index.ts': 'export const connect = 1;',
  'sandbox/index.ts': "export { lifecycle } from './lifecycle';",
  'sandbox/lifecycle.ts': 'export const lifecycle = 1;',
  'agent/index.ts': 'export const agent = 1;',
  'agent/first.ts': "import './second';",
  'agent/second.ts': "import './third';",
  'agent/third.ts': 'export const third = 1;',
  'agent/agent.fixture.ts': 'export const fixture = 1;',
  'agent/testFixtures.ts': 'export const fixture = 2;',
  'shell/Frame.tsx': 'export const Frame = 1;',
  'App.tsx': 'export const App = 1;',
};
const empty = { order: [], private: [], cycle: [] };
let source;

beforeAll(async () => {
  source = await mkdtemp(join(tmpdir(), 'cma-import-direction-'));
  for (const [file, text] of Object.entries(tree)) {
    await mkdir(join(source, dirname(file)), { recursive: true });
    await writeFile(join(source, file), text);
  }
});
afterAll(() => rm(source, { recursive: true, force: true }));

async function lint(file, text, list = {}) {
  const direction = importDirection({ source, list: { ...empty, ...list } });
  const eslint = new ESLint({
    cwd: source,
    overrideConfigFile: true,
    overrideConfig: {
      files: ['**/*.{ts,tsx}'],
      languageOptions: { parser: tseslint.parser },
      plugins: { test: { rules: { 'import-direction': importDirectionRule(source, direction) } } },
      rules: { 'test/import-direction': 'error' },
    },
  });
  const [result] = await eslint.lintText(text, { filePath: join(source, file) });
  expect(result.fatalErrorCount).toBe(0);
  return result.messages.map(({ messageId, message }) => `${messageId}: ${message}`);
}

it.each([
  ['a lower layer', 'ui/New.ts', "import { read } from '../data/reads';", 'ui is below data'],
  ['a feature below', 'data/new.ts', "import '../usage';", 'data is below usage'],
  ['a type', 'data/new.ts', "import type { A } from '../agent';", 'data is below agent'],
  ['an import type', 'data/new.ts', "type A = import('../agent').A;", 'data is below agent'],
  ['a re-export', 'data/new.ts', "export * from '../agent';", 'data is below agent'],
  ['a lazy import', 'data/new.ts', "void import('../agent');", 'data is below agent'],
  ['the shell', 'agent/new.ts', "import '../shell/Frame';", 'agent is below shell'],
  ['the application', 'shell/new.ts', "import '../App';", 'shell is below the files directly'],
  ['a higher feature', 'sandbox/new.ts', "import '../agent';", 'sandbox is below agent'],
  ['its own line', 'usage/new.ts', "import '../connections';", 'features of the same line'],
  ['client code', 'ui/new.ts', "import '@cma/client';", 'only types from api-client'],
  ['ui in data', 'data/new.ts', "import '../ui/Button';", 'only types from ui'],
  ['a fixture', 'agent/new.ts', "import './agent.fixture';", 'Only tests'],
  ['a file of fixtures', 'agent/new.ts', "import './testFixtures';", 'Only tests'],
  ['a new directory', 'other/new.ts', "import '../ui/Button';", 'Give src/other a place'],
  ['a computed import', 'agent/new.ts', 'void import(name);', 'as plain text'],
])('refuses %s in the wrong direction', async (_, file, text, message) => {
  expect(await lint(file, text)).toEqual([
    expect.stringMatching(new RegExp(`^order: .*${message}`)),
  ]);
});

it.each([
  ['a feature', 'agent/new.ts', "import '../sandbox/lifecycle';"],
  ['the shell', 'shell/new.ts', "import '../sandbox/lifecycle';"],
  ['the application', 'New.tsx', "import './sandbox/lifecycle';"],
  ['a type', 'agent/new.ts', "import type { A } from '../sandbox/lifecycle';"],
  ['a stylesheet', 'operator/new.ts', "import '../usage/page.css';"],
  ['a lazy import of a feature', 'agent/new.ts', "void import('../usage/Page');"],
])('refuses to reach past index.ts from %s', async (_, file, text) => {
  expect(await lint(file, text)).toEqual([
    expect.stringMatching(/^private: Import \w+ only through its index\.ts/),
  ]);
});

it.each([
  ['two modules', "import './second';", 'agent/third.ts -> agent/second.ts -> agent/third.ts'],
  [
    'a longer way',
    "export { a } from './first';",
    'agent/third.ts -> agent/first.ts -> agent/second.ts -> agent/third.ts',
  ],
  ['itself', "import './third';", 'agent/third.ts -> agent/third.ts'],
  [
    'inline type names, which still load the module',
    "import { type A } from './second';",
    'agent/third.ts -> agent/second.ts -> agent/third.ts',
  ],
])('refuses a cycle through %s', async (_, text, way) => {
  expect(await lint('agent/third.ts', text)).toEqual([`cycle: This closes a cycle: ${way}.`]);
});

it.each([
  ['downward imports', 'agent/new.ts', "import '../ui/Button';\nimport '../data/reads';"],
  ['a feature through index.ts', 'agent/new.ts', "import '../sandbox';\nimport '../usage/index';"],
  ['client types', 'ui/new.ts', "import type { A } from '@cma/client';"],
  ['a lazily loaded page', 'New.tsx', "void import('./usage/Page');"],
  ['a cycle of types', 'agent/third.ts', "import type { A } from './second';"],
  ['a cycle that waits for a lazy import', 'agent/third.ts', "void import('./second');"],
  ['packages', 'ui/new.ts', "import 'react';"],
  ['tests', 'data/new.test.ts', "import '../agent/first';"],
  ['test support', 'data/testFixtures.ts', "import '../agent/first';"],
])('accepts %s', async (_, file, text) => {
  expect(await lint(file, text)).toEqual([]);
});

it('accepts exactly the listed violations', async () => {
  const text = "import '../sandbox/lifecycle';";
  const entry = 'agent/third.ts -> sandbox/lifecycle.ts';
  expect(await lint('agent/third.ts', text, { private: [entry] })).toEqual([]);
  // The entry covers one file, one target and one part.
  expect(await lint('agent/third.ts', text, { order: [entry] })).toHaveLength(1);
  expect(await lint('agent/new.ts', text, { private: [entry] })).toHaveLength(1);
  const types = { private: [`${entry} (types)`] };
  expect(await lint('agent/third.ts', text, types)).toHaveLength(1);
});

it('refuses an entry that is no longer needed', async () => {
  const [file, list] = ['agent/third.ts', { private: ['agent/third.ts -> sandbox/lifecycle.ts'] }];
  expect(await lint(file, tree[file], list)).toEqual([
    expect.stringMatching(/^stale: Remove "agent\/third\.ts -> sandbox\/lifecycle\.ts"/),
  ]);
  // A text that is not saved says nothing about the list.
  expect(await lint(file, "import '../sandbox';", list)).toEqual([]);
  await expect(lint('agent/new.ts', '', { private: ['agent/gone.ts -> ui/x.ts'] })).rejects.toThrow(
    'names files that are gone: agent/gone.ts',
  );
});

it('never writes a longer list', () => {
  const one = { ...empty, order: ['a -> b'] };
  expect(shorterList(one, { ...empty, cycle: ['c -> d'] }).cycle).toEqual(['c -> d']);
  expect(() => shorterList(one, { ...one, cycle: ['c -> d'] })).toThrow('may only get shorter');
});

it('guards the application source', async () => {
  const cwd = fileURLToPath(new URL('../../', import.meta.url));
  const eslint = new ESLint({ cwd });
  const [result] = await eslint.lintText("import '../usage/UsageDialog';\n", {
    filePath: 'src/ui/New.ts',
  });
  expect(result.messages.map(({ ruleId }) => ruleId)).toEqual(['ui-contracts/import-direction']);
});
