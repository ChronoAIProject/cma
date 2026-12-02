// @vitest-environment node
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { ESLint } from 'eslint';
import { expect, test } from 'vitest';

const cwd = fileURLToPath(new URL('../../', import.meta.url));
const eslint = new ESLint({ cwd });

async function expectDiagnostics(filePath, source, ruleIds) {
  const [result] = await eslint.lintText(source, { filePath });
  expect(result.fatalErrorCount).toBe(0);
  expect(result.warningCount).toBe(0);
  expect(result.messages.map(({ ruleId }) => ruleId)).toEqual(ruleIds);
}

test('enforces alt text in directories that opt in to the accessibility rules', async () => {
  const image = 'export const Image = () => <img src="/icon.svg" />;';
  await expectDiagnostics('src/ui/actions/LintExample.tsx', image, ['jsx-a11y/alt-text']);
  await expectDiagnostics(
    'src/ui/actions/LintExample.tsx',
    image.replace('<img', '<img alt="Example"'),
    [],
  );
  // Use an untyped control so this opt-in check does not start the TypeScript project service.
  await expectDiagnostics('src/usage/metrics/UsageReceiptPanel.tsx', image, []);
});

test('checks query-key dependencies in the data layer', { timeout: 20_000 }, async () => {
  const query = `
      import { useQuery } from '@tanstack/react-query';
      export function useRecord(id: string) {
        return useQuery({ queryKey: ['record'], queryFn: async () => id });
      }
    `;
  await expectDiagnostics('src/data/bots.ts', query, ['@tanstack/query/exhaustive-deps']);
  await expectDiagnostics('src/data/bots.ts', query.replace("['record']", "['record', id]"), []);
});

test.each([
  ['react-aria-components', 'Button'],
  ['react-aria-components/locale', 'Button'],
  ['@react-aria/live-announcer', 'announce'],
  ['react-hook-form', 'useForm'],
  ['zustand', 'create'],
  ['zustand/middleware', 'persist'],
  ['@tanstack/react-query', 'useQuery'],
])('blocks page imports of %s %s', async (source, name) => {
  await expectDiagnostics(
    'src/bots/BotDetail.tsx',
    `export { ${name} as example } from '${source}';`,
    ['no-restricted-imports'],
  );
});

test('restricts Query outside its layer and permits provider wiring only at its entry points', async () => {
  await expectDiagnostics(
    'src/routing/lintExample.ts',
    "import { useQuery as read } from '@tanstack/react-query'; export { read };",
    ['no-restricted-imports'],
  );
  await expectDiagnostics(
    'src/routing/lintExample.ts',
    "import { QueryClient } from '@tanstack/react-query'; export { QueryClient };",
    ['no-restricted-imports'],
  );
  await expectDiagnostics(
    'src/App.tsx',
    "export { QueryClientProvider } from '@tanstack/react-query';",
    [],
  );
  await expectDiagnostics('src/App.tsx', "export { QueryClient } from '@tanstack/react-query';", [
    'no-restricted-imports',
  ]);
});

test('allows each component and state library at its implementation boundary', async () => {
  await expectDiagnostics(
    'src/ui/lintExample.ts',
    "export { Button } from 'react-aria-components';",
    [],
  );
  await expectDiagnostics(
    'src/state/lintExample.ts',
    "export { create } from 'zustand'; export { persist } from 'zustand/middleware';",
    [],
  );
});

test('typed query analysis rejects void and undefined returns on disk', async () => {
  const directory = await mkdtemp(join(cwd, 'src/data/query-lint-'));
  try {
    const filePath = join(directory, 'example.ts');
    const source = (body) =>
      `import { useQuery } from '@tanstack/react-query';
       export function useExample() {
         return useQuery({ queryKey: ['example'], queryFn: async () => ${body} });
       }`;
    for (const [body, expected] of [
      ['{ console.debug("read"); }', ['@tanstack/query/no-void-query-fn']],
      ['undefined', ['@tanstack/query/no-void-query-fn']],
      ['({ count: 4 })', []],
    ]) {
      await writeFile(filePath, source(body));
      const [result] = await new ESLint({ cwd }).lintFiles([filePath]);
      expect(result.fatalErrorCount).toBe(0);
      expect(result.messages.map(({ ruleId }) => ruleId)).toEqual(expected);
    }
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
});

test.each([
  ['react-aria-components', 'src/ui/example.ts'],
  ['@react-aria/live-announcer', 'src/ui/example.ts'],
  ['zustand', 'src/state/example.ts'],
  ['zustand/middleware', 'src/state/example.ts'],
  ['@tanstack/react-query', 'src/data/bots.ts'],
  ['react-hook-form', 'src/ui/forms/example.ts'],
])('enforces the %s boundary on dynamic imports', async (library, owner) => {
  const code = `export const load = () => import('${library}');`;
  await expectDiagnostics('src/bots/model.ts', code, [
    'ui-contracts/no-restricted-dynamic-imports',
  ]);
  await expectDiagnostics(owner, code, []);
});

test('permits only the named Query provider at the application root', async () => {
  await expectDiagnostics(
    'src/App.tsx',
    "export const load = async () => (await import('@tanstack/react-query')).QueryClientProvider;",
    [],
  );
  await expectDiagnostics(
    'src/App.tsx',
    "export const load = async () => (await import(`@tanstack/react-query`))['useQuery'];",
    ['ui-contracts/no-restricted-dynamic-imports'],
  );
  await expectDiagnostics(
    'src/App.tsx',
    "export const load = () => import('@tanstack/react-query');",
    ['ui-contracts/no-restricted-dynamic-imports'],
  );
});

test.each([
  ['no-local-focus-recovery', 'export const show = (button: HTMLButtonElement) => button.focus();'],
  ['no-local-status-role', 'export const Status = () => <p role="status">Ready</p>;'],
  ['no-local-abort-controller', 'export const cancel = () => new AbortController();'],
  [
    'no-local-visibility-change',
    "export const watch = (read: () => void) => document.addEventListener('visibilitychange', read);",
  ],
  [
    'no-direct-browser-storage',
    "export const read = () => window.sessionStorage.getItem('draft');",
  ],
])('rejects %s regressions in a completed directory', async (rule, source) => {
  await expectDiagnostics('src/documents/DocumentTitle.tsx', source, [`ui-contracts/${rule}`]);
});

test('locks completed patterns in directories that still have other migration work', async () => {
  await expectDiagnostics(
    'src/services/nested/example.ts',
    "export const read = () => sessionStorage.getItem('draft');",
    ['ui-contracts/no-direct-browser-storage'],
  );
  await expectDiagnostics(
    'src/connections/ConnectionWizard.tsx',
    'export const cancel = () => new AbortController();',
    [],
  );
});

test.each(['src/operator/PlatformSettings.tsx', 'src/usage/metrics/UsageReceiptPanel.tsx'])(
  'uses the shared data and state rules in %s',
  async (filePath) => {
    await expectDiagnostics(filePath, 'export const cancel = () => new window.AbortController();', [
      'ui-contracts/no-local-abort-controller',
    ]);
    await expectDiagnostics(filePath, 'export const cancel = () => new AbortController();', [
      'ui-contracts/no-local-abort-controller',
    ]);
    await expectDiagnostics(
      filePath,
      `const eventName = 'visibilitychange';
       export const watch = (listener: () => void) => document.addEventListener(eventName, listener);`,
      ['ui-contracts/no-local-visibility-change'],
    );
    await expectDiagnostics(
      filePath,
      "export const read = () => window.localStorage.getItem('draft');",
      ['ui-contracts/no-direct-browser-storage'],
    );
  },
);

test.each(['src/operator/PlatformSettings.tsx', 'src/usage/metrics/UsageReceiptPanel.tsx'])(
  'allows unrelated values and local bindings in %s',
  async (filePath) => {
    await expectDiagnostics(
      filePath,
      `export const describe = (label: (value: string) => string) => label('visibilitychange');
       export const read = (localStorage: { draft: string }) => localStorage.draft;
       export const create = (AbortController: new () => object) => new AbortController();`,
      [],
    );
  },
);

test('preserves the transport, storage adapter, and fixture boundaries', async () => {
  const read = "export const read = () => sessionStorage.getItem('draft');";
  await expectDiagnostics('src/agent/transport/example.ts', read, []);
  await expectDiagnostics('src/state/example.ts', read, []);
  await expectDiagnostics('src/documents/Example.test.tsx', read, []);
});
