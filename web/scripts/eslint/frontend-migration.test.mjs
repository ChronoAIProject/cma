// @vitest-environment node
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { ESLint } from 'eslint';
import ts from 'typescript';
import { expect, test } from 'vitest';

const cwd = fileURLToPath(new URL('../../', import.meta.url));
const eslint = new ESLint({ cwd });
const syntaxLint = new ESLint({
  cwd,
  // These text probes check syntax and rule placement. The disk fixtures exercise type analysis.
  overrideConfig: {
    files: ['src/**/*.{ts,tsx}'],
    languageOptions: { parserOptions: { projectService: false } },
  },
});

async function expectDiagnostics(filePath, source, ruleIds) {
  const [result] = await syntaxLint.lintText(source, { filePath });
  expect(result.fatalErrorCount).toBe(0);
  expect(result.warningCount).toBe(0);
  expect(result.messages.map(({ ruleId }) => ruleId)).toEqual(ruleIds);
}

async function lintCapabilityProbe(filePath, source, helperPath, rules = {}) {
  const caller = resolve(cwd, filePath);
  const options = {
    jsx: ts.JsxEmit.Preserve,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    paths: { '@cma/client': [resolve(cwd, helperPath)] },
    noLib: true,
    noResolve: true,
    types: [],
  };
  const host = ts.createCompilerHost(options);
  const getSourceFile = host.getSourceFile;
  host.getSourceFile = (path, ...args) =>
    path === caller
      ? ts.createSourceFile(path, source, args[0], true)
      : getSourceFile(path, ...args);
  const program = ts.createProgram([caller, resolve(cwd, helperPath)], options, host);
  // The allowances use real source paths, but these probes only need the helper's declaration.
  const probe = new ESLint({
    cwd,
    overrideConfig: {
      files: [filePath],
      languageOptions: { parserOptions: { projectService: false, programs: [program] } },
      rules,
    },
  });
  const [result] = await probe.lintText(source, { filePath });
  expect(result.fatalErrorCount).toBe(0);
  expect(result.warningCount).toBe(0);
  return result.messages.map(({ ruleId }) => ruleId);
}

async function withTypedFixtures(layer, verify) {
  const directory = await mkdtemp(join(cwd, `src/${layer}/lint-probe-`));
  try {
    // Keep the production typed rules and give the parser only the fixture project.
    await writeFile(
      join(directory, 'tsconfig.json'),
      JSON.stringify({
        compilerOptions: {
          strict: true,
          target: 'ES2022',
          module: 'ESNext',
          moduleResolution: 'bundler',
          types: [],
        },
      }),
    );
    await verify(directory);
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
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

test(
  'checks query-key dependencies and return values in the data layer',
  { timeout: 20_000 },
  async () => {
    await withTypedFixtures('data', async (directory) => {
      const query = (options) =>
        `import { useQuery } from '@tanstack/react-query';
       export function useRecord(id: string) {
         return useQuery(${options});
       }`;
      const probes = [
        [
          'missing-key',
          "{ queryKey: ['record'], queryFn: async () => id }",
          ['@tanstack/query/exhaustive-deps'],
        ],
        ['complete-key', "{ queryKey: ['record', id], queryFn: async () => id }", []],
        [
          'void-return',
          '{ queryKey: [id], queryFn: async () => {} }',
          ['@tanstack/query/no-void-query-fn'],
        ],
        [
          'undefined-return',
          '{ queryKey: [id], queryFn: async () => undefined }',
          ['@tanstack/query/no-void-query-fn'],
        ],
        ['value-return', '{ queryKey: [id], queryFn: async () => ({ count: 4 }) }', []],
      ];
      const expected = new Map();
      for (const [name, options, ruleIds] of probes) {
        const filePath = join(directory, `${name}.ts`);
        await writeFile(filePath, query(options));
        expected.set(filePath, ruleIds);
      }
      const results = await eslint.lintFiles([...expected.keys()]);
      expect(results).toHaveLength(expected.size);
      for (const result of results) {
        expect(result.fatalErrorCount).toBe(0);
        expect(result.warningCount).toBe(0);
        expect(
          result.messages.map(({ ruleId }) => ruleId),
          result.filePath,
        ).toEqual(expected.get(result.filePath));
      }
    });
  },
);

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

test('requires the CMA client alias in application modules', async () => {
  const path = 'src/bots/model.ts';
  const code = "export type { Parser } from '../api-client/schema';";
  await expectDiagnostics(path, code, ['@typescript-eslint/no-restricted-imports']);
  await expectDiagnostics(path, code.replace('../api-client/schema', '@cma/client'), []);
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

test.each(['react-aria', 'react-aria/useButton'])(
  'keeps %s imports in the UI layer',
  async (source) => {
    const probes = [
      [`import { useButton } from '${source}'; export { useButton };`, 'no-restricted-imports'],
      [`export { useButton } from '${source}';`, 'no-restricted-imports'],
      [`export * from '${source}';`, 'no-restricted-imports'],
      [
        `export const load = () => import('${source}');`,
        'ui-contracts/no-restricted-dynamic-imports',
      ],
    ];
    for (const [code, rule] of probes) {
      await expectDiagnostics('src/ui/lintExample.ts', code, []);
      await expectDiagnostics('src/bots/model.ts', code, [rule]);
    }
  },
);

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

test('rejects typed local focus recovery in a completed directory', async () => {
  await withTypedFixtures('documents', async (directory) => {
    const filePath = join(directory, 'focus.ts');
    await writeFile(filePath, 'export const show = (button: HTMLButtonElement) => button.focus();');
    const [result] = await eslint.lintFiles([filePath]);
    expect(result.fatalErrorCount).toBe(0);
    expect(result.warningCount).toBe(0);
    expect(result.messages.map(({ ruleId }) => ruleId)).toEqual([
      'ui-contracts/no-local-focus-recovery',
    ]);
  });
});

test('rejects primitive wrappers resolved through aliases and barrels in completed directories', async () => {
  await withTypedFixtures('documents', async (directory) => {
    const barrel = join(directory, 'barrel.ts');
    await writeFile(
      barrel,
      `
      export { focusTarget as handoff } from '../../ui/focus';
      export { createRequestCancellation as cancel } from '../../api-client/cancellation';
    `,
    );
    const filePath = join(directory, 'caller.ts');
    await writeFile(
      filePath,
      `
      import * as helpers from './barrel';
      import { handoff as focusTarget } from './barrel';
      export const relay = helpers.cancel;
      export function show(target: HTMLElement) {
        focusTarget?.(target);
        helpers['handoff'](target);
        relay();
      }
      export function local(focusTarget: () => void) { focusTarget(); }
    `,
    );
    const [result] = await eslint.lintFiles([filePath]);
    expect(result.fatalErrorCount).toBe(0);
    expect(result.messages.map(({ ruleId }) => ruleId)).toEqual([
      'ui-contracts/no-local-focus-recovery',
      'ui-contracts/no-local-focus-recovery',
      'ui-contracts/no-local-abort-controller',
    ]);
  });
});

test('allows the recorded focus handoff only as many times as reviewed', async () => {
  const filePath = 'src/documents/DocumentOutline.tsx';
  const helperPath = 'src/ui/focus/focusElement.ts';
  const call = 'focusElement(heading, { preventScroll: true });';
  const source = `import { focusElement } from '../ui/focus/focusElement';
    export function show(heading: HTMLElement) { ${call} }`;
  expect(await lintCapabilityProbe(filePath, source, helperPath)).toEqual([]);
  const duplicate = source.replace(call, `${call} ${call}`);
  expect(await lintCapabilityProbe(filePath, duplicate, helperPath)).toEqual([
    'ui-contracts/no-local-focus-recovery',
  ]);
});

test('permits the shared command signal at its reviewed owner site', async () => {
  const filePath = 'src/data/command.ts';
  const helperPath = 'src/api-client/cancellation.ts';
  const rules = { 'ui-contracts/no-local-abort-controller': 'error' };
  const source = `import { createRequestCancellation } from '@cma/client';
    export function request() {
      const lifetime = createRequestCancellation();
      return lifetime.signal;
    }`;
  expect(await lintCapabilityProbe(filePath, source, helperPath, rules)).toEqual([]);
  const added = source.replace('return lifetime', 'createRequestCancellation(); return lifetime');
  expect(await lintCapabilityProbe(filePath, added, helperPath, rules)).toEqual([
    'ui-contracts/no-local-abort-controller',
  ]);
});

test.each([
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

test.each([
  "window.history.replaceState(null, '', '/docs')",
  'history.back()',
  'globalThis.history.state',
  "(window as Window)['history'].length",
  'document.defaultView!.history.pushState(null, "")',
  "window.addEventListener('popstate', () => {})",
  "['hashchange'].forEach((name) => addEventListener(name, () => {}))",
  'window.onpopstate = null',
])('keeps the browser history in the router: %s', async (code) => {
  const source = `export const run = () => { return ${code}; };`;
  await expectDiagnostics('src/bots/example.ts', source, ['ui-contracts/no-direct-history']);
  await expectDiagnostics('src/routing/example.ts', source, ['ui-contracts/no-direct-history']);
  await expectDiagnostics('src/routing/history.ts', source, []);
  await expectDiagnostics('src/bots/example.test.ts', source, []);
});

test('finds the browser history behind another name, and no other history', async () => {
  await expectDiagnostics(
    'src/bots/example.ts',
    `const page = window;
     const { history: entries } = window;
     export const lengths = [page.history.length, entries.length];`,
    ['ui-contracts/no-direct-history', 'ui-contracts/no-direct-history'],
  );
  await expectDiagnostics(
    'src/bots/example.ts',
    `interface Agent { readonly history: { readonly state: string } }
     export const read = ({ history }: Agent) => history.state;
     export const view = (agent: Agent) => ({ history: agent.history.state });`,
    [],
  );
});
