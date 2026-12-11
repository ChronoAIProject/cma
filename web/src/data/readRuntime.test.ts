import { expect, it, vi } from 'vitest';
import { focusManager } from '@tanstack/react-query';
import { currentTransportUser, watchCurrentAccount } from '../auth/retryMetadata';
import type { AuthProvider, AuthState } from '../auth/types';
import {
  authReadRuntime,
  bindAuthRuntime,
  createReadRuntime,
  foregroundAccount,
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

it('shares the pending and completed foreground account read with passive resume', async () => {
  vi.useFakeTimers();
  focusManager.setFocused(true);
  const verified: AuthState = {
    status: 'authenticated',
    user: { id: 'owner', handle: 'Fixture', visitor: false, capabilities: [] },
  };
  let publish!: (state: AuthState) => void;
  const provider = {
    current: vi
      .fn<AuthProvider['current']>()
      .mockResolvedValueOnce(verified)
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            publish = resolve;
          }),
      )
      .mockResolvedValue(verified),
    signIn: vi.fn(),
    signOut: vi.fn(),
  };
  const runtime = createReadRuntime();
  bindAuthRuntime(provider, runtime);
  const account = watchCurrentAccount(runtime, provider, vi.fn());
  try {
    await vi.advanceTimersByTimeAsync(0);
    focusManager.setFocused(false);
    await vi.advanceTimersByTimeAsync(65_000);
    focusManager.setFocused(true);
    const resume = currentTransportUser(provider, foregroundAccount(runtime).after);
    const inFlight = resume();
    await vi.advanceTimersByTimeAsync(0);
    expect(provider.current).toHaveBeenCalledTimes(2);
    publish(verified);
    await expect(inFlight).resolves.toBe('owner');
    await expect(resume()).resolves.toBe('owner');
    expect(provider.current).toHaveBeenCalledTimes(2);
    await expect(currentTransportUser(provider)()).resolves.toBe('owner');
    expect(provider.current).toHaveBeenCalledTimes(3);
  } finally {
    account.dispose();
    runtime.queryClient.clear();
    focusManager.setFocused(undefined);
    vi.useRealTimers();
  }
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
