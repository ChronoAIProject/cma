import { expect, it, vi } from 'vitest';
import { focusManager } from '@tanstack/react-query';
import { currentTransportUser, watchCurrentAccount } from '../auth/retryMetadata';
import type { AuthProvider, AuthState } from '../auth/types';
import { watchRead, type ReadClass } from './readScheduler';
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

it('starts exactly 60 idle reads in 600 seconds and revalidates the account once on return', async () => {
  vi.useFakeTimers();
  focusManager.setFocused(true);
  const runtime = createReadRuntime();
  const starts: { operation: string; at: number }[] = [];
  const record = (operation: string) => starts.push({ operation, at: Date.now() });
  const owner = { id: 'owner', handle: 'Fixture', visitor: false, capabilities: [] };
  const current = vi.fn<AuthProvider['current']>(async () => {
    record('account');
    return { status: 'authenticated', user: owner };
  });
  const provider: AuthProvider = { current, signIn: vi.fn(), signOut: vi.fn() };
  bindAuthRuntime(provider, runtime);
  const release = registerReadAuthority(runtime, {
    viewer: owner.id,
    epoch: 1,
    canRead: () => true,
  });
  const account = watchCurrentAccount(runtime, provider, vi.fn());
  const watch = (operation: ReadClass) =>
    watchRead(
      runtime,
      {
        identity: [owner.id, 1, 'manager', 'agent', 'fixture', operation],
        resourceClass: operation,
        activity: 'idle',
        enabled: true,
        read: async () => {
          record(operation);
          return { value: 'settled' };
        },
      },
      vi.fn(),
    );
  const resources = [watch('authority'), watch('lifecycle'), watch('accessRequests')];
  try {
    await vi.advanceTimersByTimeAsync(1500);
    const start = Date.now();
    await vi.advanceTimersByTimeAsync(600_000);
    const idle = starts.filter(({ at }) => at >= start && at < start + 600_000);
    expect(idle).toHaveLength(60);
    for (const [operation, count] of Object.entries({
      account: 20,
      authority: 20,
      lifecycle: 10,
      accessRequests: 10,
    }))
      expect(idle.filter((request) => request.operation === operation)).toHaveLength(count);

    focusManager.setFocused(false);
    const hidden = starts.length;
    await vi.advanceTimersByTimeAsync(65_000);
    expect(starts).toHaveLength(hidden);
    const accountBeforeReturn = current.mock.calls.length;
    focusManager.setFocused(true);
    const resume = currentTransportUser(provider, foregroundAccount(runtime).after);
    await expect(resume()).resolves.toBe(owner.id);
    await vi.advanceTimersByTimeAsync(1500);
    expect(current).toHaveBeenCalledTimes(accountBeforeReturn + 1);
  } finally {
    for (const resource of resources) resource.dispose();
    account.dispose();
    release();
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
