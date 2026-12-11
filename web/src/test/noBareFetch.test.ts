// @vitest-environment node
import { Linter, type Rule } from 'eslint';
import tseslint from 'typescript-eslint';
import { describe, expect, it } from 'vitest';
import { fileURLToPath } from 'node:url';

const rule: { default: Rule.RuleModule } = await import(
  new URL('../../scripts/eslint/no-bare-fetch.mjs', import.meta.url).href
);
const repo = new URL('../../../', import.meta.url);

function check(source: string, path = 'web/src/guard-fixture.ts') {
  return new Linter({ cwd: fileURLToPath(repo) })
    .verify(
      source,
      {
        files: ['web/src/**/*.ts'],
        languageOptions: { parser: tseslint.parser },
        plugins: { cma: { rules: { 'no-bare-fetch': rule.default } } },
        rules: { 'cma/no-bare-fetch': 'error' },
      },
      fileURLToPath(new URL(path, repo)),
    )
    .map((message) => message.messageId ?? message.message);
}

describe('native fetch guard', () => {
  it.each([
    'fetch("/api/v1/example")',
    'window.fetch("/api/v1/example")',
    'const method = "fetch"; globalThis[method]("/api/v1/example")',
    'const send = globalThis.fetch; send("/api/v1/example")',
    'const send = fetch; send("/api/v1/example")',
    'const { ["fetch"]: send } = window; send("/api/v1/example")',
    'const root = globalThis; const { fetch: send } = root; send("/api/v1/example")',
    'let send; ({ fetch: send } = window); send("/api/v1/example")',
  ])('rejects %s in a new source file', (source) => {
    expect(check(source)).toEqual(['nativeFetch']);
  });

  it('resolves shadowed and unrelated business functions lexically', () => {
    expect(check('function test(fetch, window) { fetch(); window.fetch() }')).toEqual([]);
    expect(check('const fetch = () => {}; fetch(); model.fetch()')).toEqual([]);
    expect(check('const mock: typeof fetch = () => {}; window.fetch = mock')).toEqual([]);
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
});
