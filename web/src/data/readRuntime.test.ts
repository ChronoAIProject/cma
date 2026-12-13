import { ApiError } from '@cma/client';
import { expect, it, vi } from 'vitest';
import { focusManager } from '@tanstack/react-query';
import { currentTransportUser, watchCurrentAccount } from '../auth/retryMetadata';
import type { AuthProvider, AuthState } from '../auth/types';
import { watchCommandReview } from '../agent/transport/commandReviews';
import { harness } from '../agent/transport/controller.fixture';
import {
  readOnce,
  watchRead,
  watchRecovery,
  type ReadClass,
  type ReadDescriptor,
} from './readScheduler';
import {
  authReadRuntime,
  bindAuthRuntime,
  createReadRuntime,
  foregroundAccount,
  queryReadRuntime,
  readAuthority,
  registerReadAuthority,
  retainReadRuntime,
} from './readRuntime';

it('keeps matching command reviews isolated across Responses clients', async () => {
  const first = await harness().client.agentTransport!.open('agt_1');
  const second = await harness().client.agentTransport!.open('agt_1');
  if (!first || !second) throw new Error('Expected two Responses clients');
  const runtime = createReadRuntime();
  const args = ['cmd_original', 'resp_original'];
  const firstRead = vi.fn(async () => 'first review');
  const secondRead = vi.fn(async () => 'second review');
  const firstAccept = vi.fn();
  const secondAccept = vi.fn();
  const reject = vi.fn();
  const stopFirst = watchCommandReview(
    runtime,
    first,
    1,
    'review',
    args,
    firstRead,
    firstAccept,
    reject,
  );
  const stopSecond = watchCommandReview(
    runtime,
    second,
    1,
    'review',
    args,
    secondRead,
    secondAccept,
    reject,
  );
  try {
    await vi.waitFor(() => {
      expect(firstAccept).toHaveBeenCalledExactlyOnceWith('first review');
      expect(secondAccept).toHaveBeenCalledExactlyOnceWith('second review');
    });
    expect(firstRead).toHaveBeenCalledOnce();
    expect(secondRead).toHaveBeenCalledOnce();
    expect(reject).not.toHaveBeenCalled();
  } finally {
    stopSecond();
    stopFirst();
    runtime.queryClient.clear();
  }
});

it('requires a new account proof for replay after a short background interval', async () => {
  vi.useFakeTimers();
  focusManager.setFocused(true);
  const user = { id: 'owner', handle: 'Fixture', visitor: false, capabilities: [] };
  const current = vi
    .fn<AuthProvider['current']>()
    .mockResolvedValueOnce({ status: 'authenticated', user })
    .mockResolvedValueOnce({ status: 'anonymous' });
  const provider: AuthProvider = { current, signIn: vi.fn(), signOut: vi.fn() };
  const runtime = createReadRuntime();
  bindAuthRuntime(provider, runtime);
  const release = retainReadRuntime(runtime);
  try {
    await expect(currentTransportUser(provider, Infinity)()).resolves.toBe(user.id);
    await vi.advanceTimersByTimeAsync(1);
    focusManager.setFocused(false);
    await vi.advanceTimersByTimeAsync(1000);
    focusManager.setFocused(true);
    const replayAccount = currentTransportUser(provider, foregroundAccount(runtime).after);
    await expect(replayAccount()).resolves.toBeUndefined();
    expect(current).toHaveBeenCalledTimes(2);
  } finally {
    release();
    runtime.queryClient.clear();
    focusManager.setFocused(undefined);
    vi.useRealTimers();
  }
});

it('rejects the cancelled account check after a rapid hide and return', async () => {
  const runtime = createReadRuntime();
  const owner = { id: 'owner', handle: 'Fixture', visitor: false, capabilities: [] };
  let interrupted: AbortSignal | undefined;
  const current = vi
    .fn<AuthProvider['current']>()
    .mockResolvedValueOnce({ status: 'authenticated', user: owner })
    .mockImplementationOnce((signal) => {
      interrupted = signal;
      return new Promise(() => {});
    });
  const provider: AuthProvider = { current, signIn: vi.fn(), signOut: vi.fn() };
  bindAuthRuntime(provider, runtime);
  focusManager.setFocused(true);
  const release = retainReadRuntime(runtime);
  try {
    const check = currentTransportUser(provider, Infinity);
    await expect(check()).resolves.toBe(owner.id);
    const pending = check();
    const cancelled = expect(pending).rejects.toBeDefined();
    await vi.waitFor(() => expect(interrupted).toBeDefined());
    focusManager.setFocused(false);
    expect(interrupted?.aborted).toBe(true);
    focusManager.setFocused(true);
    await cancelled;
    expect(current).toHaveBeenCalledTimes(2);
  } finally {
    release();
    runtime.queryClient.clear();
    focusManager.setFocused(undefined);
  }
});

it('rejects a cancelled fresh read after authority is restored for the same owner', async () => {
  const runtime = createReadRuntime();
  const grant = { viewer: 'owner', epoch: 1, canRead: () => true };
  let release = registerReadAuthority(runtime, grant);
  let interrupted: AbortSignal | undefined;
  const read = vi
    .fn<ReadDescriptor<string>['read']>()
    .mockResolvedValueOnce({ value: 'cached result' })
    .mockImplementationOnce((signal) => {
      interrupted = signal;
      return new Promise(() => {});
    });
  const descriptor = {
    identity: ['owner', 1, 'manager', 'agent', 'fixture', 'detail'],
    resourceClass: 'detail',
    activity: 'idle',
    enabled: true,
    read,
  } satisfies ReadDescriptor<string>;
  focusManager.setFocused(true);
  try {
    await expect(readOnce(runtime, descriptor)).resolves.toEqual({ value: 'cached result' });
    const pending = readOnce(runtime, descriptor);
    const cancelled = expect(pending).rejects.toBeDefined();
    await vi.waitFor(() => expect(interrupted).toBeDefined());
    release();
    expect(interrupted?.aborted).toBe(true);
    release = registerReadAuthority(runtime, { ...grant });
    await cancelled;
    expect(read).toHaveBeenCalledTimes(2);
  } finally {
    release();
    runtime.queryClient.clear();
    focusManager.setFocused(undefined);
  }
});

it.each(['event', 'mutation'] as const)(
  'resumes an interrupted %s recovery once for two subscribers',
  async (reason) => {
    vi.useFakeTimers();
    focusManager.setFocused(true);
    const runtime = createReadRuntime();
    const identity = ['owner', 1, 'manager', 'agent', 'fixture', 'recovery'] as const;
    let interrupted: AbortSignal | undefined;
    const read = vi
      .fn<Parameters<typeof watchRecovery>[2]>()
      .mockResolvedValueOnce({ cooldown: 2000 })
      .mockImplementationOnce((signal) => {
        interrupted = signal;
        return new Promise(() => {});
      })
      .mockResolvedValue({ cooldown: 2000 });
    const first = watchRecovery(runtime, { identity }, read);
    const second = watchRecovery(runtime, { identity }, read);
    try {
      await vi.advanceTimersByTimeAsync(2000);
      expect(read).toHaveBeenCalledOnce();
      first.refresh(reason);
      await vi.advanceTimersByTimeAsync(0);
      expect(read).toHaveBeenCalledTimes(2);
      focusManager.setFocused(false);
      expect(interrupted?.aborted).toBe(true);
      await vi.advanceTimersByTimeAsync(65_000);
      expect(read).toHaveBeenCalledTimes(2);
      focusManager.setFocused(true);
      await vi.advanceTimersByTimeAsync(30_000);
      expect(read).toHaveBeenCalledTimes(3);
    } finally {
      first.dispose();
      second.dispose();
      runtime.queryClient.clear();
      focusManager.setFocused(undefined);
      vi.useRealTimers();
    }
  },
);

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

it('drops retained detail when its validity ends during a transient read error', async () => {
  vi.useFakeTimers();
  focusManager.setFocused(true);
  const runtime = createReadRuntime();
  const validUntil = Date.now() + 1000;
  const prior = { value: 'prior detail', validUntil };
  const read = vi
    .fn<ReadDescriptor<string>['read']>()
    .mockResolvedValueOnce(prior)
    .mockRejectedValue(new ApiError(503, 'Try again'));
  const active = watchRead(
    runtime,
    {
      identity: ['owner', 1, 'manager', 'sandbox', 'fixture', 'detail'],
      resourceClass: 'operation',
      activity: 'pending',
      enabled: true,
      read,
    },
    vi.fn(),
  );
  try {
    await vi.advanceTimersByTimeAsync(0);
    expect(active.getSnapshot()).toMatchObject({ kind: 'ready', result: prior });
    active.refresh('user');
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(999);
    expect(active.getSnapshot()).toMatchObject({
      kind: 'error',
      httpStatus: 503,
      transient: true,
      retained: prior,
    });

    await vi.advanceTimersByTimeAsync(1);
    expect(active.getSnapshot()).toMatchObject({
      kind: 'error',
      httpStatus: 503,
      retained: undefined,
    });
    expect(read).toHaveBeenCalledTimes(2);
  } finally {
    active.dispose();
    runtime.queryClient.clear();
    focusManager.setFocused(undefined);
    vi.useRealTimers();
  }
});
