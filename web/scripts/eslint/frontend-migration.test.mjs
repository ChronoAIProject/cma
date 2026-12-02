// @vitest-environment node
import { fileURLToPath } from 'node:url';
import { ESLint } from 'eslint';
import { expect, test } from 'vitest';

const eslint = new ESLint({ cwd: fileURLToPath(new URL('../../', import.meta.url)) });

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
  await expectDiagnostics('src/bots/LintExample.tsx', image, []);
});

test('checks query-key dependencies in the data layer', async () => {
  const query = `
    import { useQuery } from '@tanstack/react-query';
    export function useRecord(id: string) {
      return useQuery({ queryKey: ['record'], queryFn: async () => id });
    }
  `;
  await expectDiagnostics('src/data/nested/lintExample.ts', query, [
    '@tanstack/query/exhaustive-deps',
  ]);
  await expectDiagnostics(
    'src/data/nested/lintExample.ts',
    query.replace("['record']", "['record', id]"),
    [],
  );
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
    'src/bots/nested/lintExample.tsx',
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
