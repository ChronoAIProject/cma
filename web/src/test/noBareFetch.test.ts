// @vitest-environment node
import { Linter, type Rule } from 'eslint';
import tseslint from 'typescript-eslint';
import { describe, expect, it } from 'vitest';
import { fileURLToPath } from 'node:url';

const rule: { default: Rule.RuleModule } = await import(
  new URL('../../scripts/eslint/no-bare-fetch.mjs', import.meta.url).href
);
const repo = new URL('../../../', import.meta.url);

function lint(source: string, path: string) {
  return new Linter({ cwd: fileURLToPath(repo) }).verify(
    source,
    {
      files: ['web/src/**/*.ts'],
      languageOptions: { parser: tseslint.parser },
      plugins: { cma: { rules: { 'no-bare-fetch': rule.default } } },
      rules: { 'cma/no-bare-fetch': 'error' },
    },
    fileURLToPath(new URL(path, repo)),
  );
}

function check(source: string, path = 'web/src/guard-fixture.ts') {
  return lint(source, path).map((message) => message.messageId ?? message.message);
}

describe('native fetch guard', () => {
  it.each([
    'fetch("/api/v1/example")',
    'window.fetch("/api/v1/example")',
    'const method = "fetch"; globalThis[method]("/api/v1/example")',
    'function run(host = window) { host.fetch("/fixture") }; run()',
    'const { self: host = window } = {}; host.fetch("/fixture")',
    'const host = flag ? window : self; host.fetch("/fixture")',
    'const host = (0, window); host.fetch("/fixture")',
    'const host = window.top; host.fetch("/fixture")',
    'let host = window; const call = () => host.fetch("/fixture"); call(); host = { fetch() {} };',
    'const host = globalThis.window; host.fetch("/fixture")',
    'const { self: host } = globalThis; host.fetch("/fixture")',
    'const host = window satisfies Window; host.fetch("/fixture")',
    'const { window: { self: host } } = globalThis; host.fetch("/fixture")',
    'let host; ({ self: host } = window); host.fetch("/fixture")',
    'const { window: { fetch: send } } = globalThis; send("/fixture")',
    'let host = { fetch() {} }; host = window; host.fetch("/fixture")',
    'let host = window; if (flag) host = local; host.fetch("/fixture")',
    'const send = globalThis.fetch; send("/api/v1/example")',
    'const send = fetch; send("/api/v1/example")',
    'const { ["fetch"]: send } = window; send("/api/v1/example")',
    'const root = globalThis; const { fetch: send } = root; send("/api/v1/example")',
    'let send; ({ fetch: send } = window); send("/api/v1/example")',
    'let host; host = window; host.fetch("/api/v1/example")',
    'let host; host = self; const { fetch: send } = host; send("/api/v1/example")',
  ])('rejects %s in a new source file', (source) => {
    expect(check(source)).toEqual(['nativeFetch']);
  });

  it('resolves shadowed and unrelated business functions lexically', () => {
    expect(check('function test(fetch, window) { fetch(); window.fetch() }')).toEqual([]);
    expect(check('const fetch = () => {}; fetch(); model.fetch()')).toEqual([]);
    expect(check('const mock: typeof fetch = () => {}; window.fetch = mock')).toEqual([]);
    expect(check('let host = window; { host = { fetch() {} }; } host.fetch()')).toEqual([]);
    expect(
      check('let host = window; const call = () => host.fetch(); host = { fetch() {} }; call();'),
    ).toEqual([]);
    expect(check('let host; host = { fetch() {} }; host.fetch()')).toEqual([]);
    expect(check('let host = window; host = { fetch() {} }; host.fetch()')).toEqual([]);
    expect(check('let host = { fetch() {} }; host.fetch(); host = window;')).toEqual([]);
    expect(
      check('const globalThis = { window: { fetch() {} } }; globalThis.window.fetch()'),
    ).toEqual([]);
    expect(check('const { app } = window; app.fetch()')).toEqual([]);
  });

  it('permits the exact platform exception and rejects duplicates and stale exceptions', () => {
    const known = 'const implementation = globalThis.fetch;';
    const platform = (body: string) =>
      `const platformFetch: typeof globalThis.fetch = () => { ${body} };`;
    const path = 'web/src/api-client/config.ts';
    expect(check(platform(known), path)).toEqual([]);
    expect(check(platform(`{ ${known} } { ${known} }`), path)).toEqual(['nativeFetch']);
    expect(check(platform(''), path)).toEqual(['stale']);
  });

  it('reports the enclosing symbol and occurrence counts without showing the request', () => {
    const path = 'web/src/guard-fixture.ts';
    const messages = lint('function load() { fetch("/api/v1/private-fixture"); }', path);
    expect(messages.map(({ message }) => message)).toEqual([
      'Use the shared API client. Native fetch in load exceeds the baseline (1 found, 0 allowed).',
    ]);
  });
});
