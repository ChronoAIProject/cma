import { expect, it } from 'vitest';
import type { AuthProvider } from '../auth/types';
import {
  authReadRuntime,
  bindAuthRuntime,
  createReadRuntime,
  queryReadRuntime,
  readAuthority,
  registerReadAuthority,
} from './readRuntime';

it('keeps one runtime and one client per bound auth provider', () => {
  const provider = {} as AuthProvider;
  const other = {} as AuthProvider;
  const first = createReadRuntime();
  const second = createReadRuntime();
  expect(queryReadRuntime(first.queryClient)).toBe(first);
  expect(() => authReadRuntime(provider)).toThrow();
  bindAuthRuntime(provider, first);
  bindAuthRuntime(provider, first);
  expect(authReadRuntime(provider)).toBe(first);
  expect(() => bindAuthRuntime(provider, second)).toThrow();
  expect(() => bindAuthRuntime(other, first)).toThrow();
});

it('fails closed for protected reads with no authority and admits bootstrap', () => {
  const runtime = createReadRuntime();
  bindAuthRuntime({} as AuthProvider, runtime);
  const identity = ['owner', 1, 'agent-manager', 'sandbox', 'fixture', 'detail'] as const;
  const canRead = readAuthority(runtime, identity);
  expect(canRead.canRead()).toBeFalsy();
  expect(readAuthority(runtime, [null, 1, 'auth', 'account', 'current', 'read']).canRead()).toBe(
    true,
  );
  const controller = new AbortController();
  const release = registerReadAuthority(runtime, {
    viewer: 'owner',
    epoch: 1,
    signal: controller.signal,
    canRead: () => true,
  });
  expect(canRead.canRead()).toBe(true);
  expect(
    readAuthority(runtime, ['other', 1, 'agent-manager', 'sandbox', 'fixture', 'detail']).canRead(),
  ).toBe(false);
  controller.abort();
  expect(canRead.canRead()).toBe(false);
  release();
});
