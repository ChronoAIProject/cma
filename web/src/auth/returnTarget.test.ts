import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, it } from 'vitest';
import { signInPath, silentReturnTarget } from './nyxid';
import { classifyReturnTarget } from './returnTarget';

const cases = JSON.parse(
  readFileSync(
    resolve(
      dirname(fileURLToPath(import.meta.url)),
      '../../../api/crates/layer1-public/tests/fixtures/browser-auth-return-targets.json',
    ),
    'utf8',
  ),
) as { target: string; explicit: string | null; backend: boolean; silent: string | null }[];

it.each(cases)('emits a server-supported explicit destination for $target', (item) => {
  for (const options of [undefined, { screen: 'register' as const }]) {
    if (item.explicit === null) {
      expect(() => signInPath(item.target, options)).toThrow();
      continue;
    }
    const login = new URL(signInPath(item.target, options), window.location.origin);
    const emitted = login.searchParams.get('return_to');
    expect(emitted).toBe(item.explicit);
    expect(cases.find((candidate) => candidate.target === emitted)?.backend).toBe(true);
    expect(login.searchParams.get('screen')).toBe(options?.screen ?? null);
    expect(login.searchParams.has('prompt')).toBe(false);
  }
});

it.each(cases)('keeps silent eligibility separate for $target', (item) => {
  const index = item.target.indexOf('?');
  const pathname = index < 0 ? item.target : item.target.slice(0, index);
  const search = index < 0 ? '' : item.target.slice(index);
  expect(silentReturnTarget({ pathname, search, hash: '' }) ?? null).toBe(item.silent);
});

it('preserves a canonical Task Home prefill only in login return targets', () => {
  const path = '/agent-manager';
  const search = '?prefill=Read+%2b+%2520';
  const canonical = path + '?prefill=Read%20%2B%20%2520';
  for (const options of [undefined, { screen: 'register' as const }]) {
    const login = new URL(signInPath(path + search, options), location.origin);
    expect(login.searchParams.get('return_to')).toBe(canonical);
    expect(login.searchParams.get('screen')).toBe(options?.screen ?? null);
  }
  expect(silentReturnTarget({ pathname: path, search, hash: '' })).toBe(canonical);
  expect(classifyReturnTarget(path + search)).toEqual({ kind: 'reject' });
});

it.each([
  '/agent-manager?prefill=ok&next=%2F%2Fexample.test',
  '/agent-manager?prefill=ok#fragment',
  '/agent-manager?prefill=%C0%AF',
  '//example.test/agent-manager?prefill=ok',
])('refuses invalid prefill login targets', (target) => {
  expect(() => signInPath(target)).toThrow('The sign-in destination is not a CMA page.');
});
