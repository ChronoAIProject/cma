import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { ApiError, ProtocolError, TimeoutError, TransportError } from '@cma/client';
import { observedAccess } from '../auth/accessPolicy';
import { useAuthorizedQuery, type AuthorizedIdentity } from './useAuthorizedQuery';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const identity = { userId: 'fixture-a', authEpoch: 0 };
const key = ['resource'];

it.each([
  ...[429, 500, 502, 503, 504].map((status) => new ApiError(status, 'upstream detail')),
  new TypeError('upstream detail'),
  new TransportError('upstream detail'),
  new TimeoutError(10),
])('retains a temporary failure only until the original display deadline (%s)', async (failure) => {
  vi.useFakeTimers();
  const deadline = Date.now() + 10_000;
  const read = vi
    .fn()
    .mockResolvedValueOnce({ value: 'previous', revalidateAt: new Date(deadline).toISOString() })
    .mockRejectedValue(failure);
  const hook = renderHook(() => useAuthorizedQuery({ identity, key, read, retainStale: true }), {
    wrapper: provider(new QueryClient()),
  });
  await act(async () => {});
  await act(async () => hook.result.current.refresh('event'));
  expect(hook.result.current.state).toMatchObject({
    status: 'ready',
    value: 'previous',
    stale: true,
    retainedUntil: deadline,
  });
  expect(observedAccess(hook.result.current.state)).toMatchObject({ canRead: true, canAct: false });
  expect(JSON.stringify(hook.result.current.state)).not.toContain('upstream detail');
  await act(() => vi.advanceTimersByTimeAsync(10_000));
  expect(hook.result.current.state.status).toBe('error');
});

it.each([
  ...[401, 403, 404, 408, 410].map((status) => new ApiError(status, 'definitive')),
  new ProtocolError('wire mismatch'),
  new Error('owner mismatch'),
])('withdraws a previous display on a definitive failure (%s)', async (failure) => {
  const read = vi.fn().mockResolvedValueOnce({ value: 'previous' }).mockRejectedValue(failure);
  const hook = renderHook(() => useAuthorizedQuery({ identity, key, read, retainStale: true }), {
    wrapper: provider(new QueryClient()),
  });
  await act(async () => {});
  expect(hook.result.current.state.status).toBe('ready');
  await act(async () => hook.result.current.refresh('event'));
  expect(hook.result.current.state.status).toBe('error');
  expect(observedAccess(hook.result.current.state)).toMatchObject({
    canRead: false,
    canAct: false,
  });
});

it.each([false, true])(
  'keeps a confirmed refusal after a transient failure on explicit retry (cached: %s)',
  async (cached) => {
    let failRetry: ((error: Error) => void) | undefined;
    const read = vi.fn();
    if (cached) read.mockResolvedValueOnce({ value: 'previous access' });
    read
      .mockRejectedValueOnce(new ApiError(403, 'Access refused'))
      .mockImplementationOnce(() => new Promise((_resolve, reject) => (failRetry = reject)))
      .mockResolvedValue({ value: 'verified' });
    const hook = renderHook(() => useAuthorizedQuery({ identity, key, read }), {
      wrapper: provider(new QueryClient()),
    });
    await act(async () => {});
    if (cached) {
      expect(hook.result.current.state).toEqual({ status: 'ready', value: 'previous access' });
      await act(async () => hook.result.current.reload());
    }
    expect(hook.result.current.state).toMatchObject({ status: 'error', httpStatus: 403 });
    await act(async () => hook.result.current.reload());
    expect(read).toHaveBeenCalledTimes(cached ? 3 : 2);
    expect(hook.result.current.retrying).toBe(true);
    expect(hook.result.current.state).toMatchObject({ status: 'error', httpStatus: 403 });
    await act(async () => failRetry?.(new ApiError(503, 'Unavailable')));
    expect(hook.result.current.retrying).toBe(false);
    expect(hook.result.current.state).toMatchObject({ status: 'error', httpStatus: 403 });
    await act(async () => hook.result.current.reload());
    expect(hook.result.current.state).toEqual({ status: 'ready', value: 'verified' });
  },
);

it('keeps a confirmed refusal in both subscribers while a shared retry is pending', async () => {
  let grantRetry!: (result: { value: string }) => void;
  const read = vi
    .fn<(signal: AbortSignal) => Promise<{ value: string }>>()
    .mockRejectedValueOnce(new ApiError(403, 'Access refused'))
    .mockImplementationOnce(() => new Promise((resolve) => (grantRetry = resolve)));
  const client = new QueryClient();
  const wrapper = provider(client);
  const mount = () => renderHook(() => useAuthorizedQuery({ identity, key, read }), { wrapper });
  const first = mount();
  const second = mount();
  const refusal = { status: 'error', httpStatus: 403 };
  try {
    await act(async () => {});
    expect(read).toHaveBeenCalledOnce();
    expect(first.result.current.state).toMatchObject(refusal);
    expect(second.result.current.state).toMatchObject(refusal);
    await act(async () => first.result.current.reload());
    expect(read).toHaveBeenCalledTimes(2);
    expect(first.result.current.state).toMatchObject(refusal);
    expect(second.result.current.state).toMatchObject(refusal);
    expect(first.result.current.retrying).toBe(true);
    expect(second.result.current.retrying).toBe(true);
    await act(async () => grantRetry({ value: 'verified' }));
    expect(first.result.current.state).toEqual({ status: 'ready', value: 'verified' });
    expect(second.result.current.state).toEqual({ status: 'ready', value: 'verified' });
    expect(read).toHaveBeenCalledTimes(2);
  } finally {
    first.unmount();
    second.unmount();
    client.clear();
  }
});

it('withdraws a cached page immediately and discards a predecessor after a confirmed refusal', async () => {
  const read = vi
    .fn<(signal: AbortSignal) => Promise<{ value: string }>>()
    .mockResolvedValueOnce({ value: 'old page' });
  let releasePrevious: ((value: { value: string }) => void) | undefined;
  let releaseFresh: ((value: { value: string }) => void) | undefined;
  read
    .mockImplementationOnce(() => new Promise((resolve) => (releasePrevious = resolve)))
    .mockImplementationOnce(() => new Promise((resolve) => (releaseFresh = resolve)));
  const hook = renderHook(() => useAuthorizedQuery({ identity, key, read, retainStale: true }), {
    wrapper: provider(new QueryClient()),
  });
  await act(async () => {});
  await act(async () => hook.result.current.reload());
  expect(hook.result.current.state).toMatchObject({ status: 'ready', value: 'old page' });
  await act(async () => hook.result.current.withdrawAndReload());
  expect(hook.result.current.state).toEqual({ status: 'loading' });
  expect(read.mock.calls[1]?.[0].aborted).toBe(true);
  expect(read).toHaveBeenCalledTimes(3);
  await act(async () => releasePrevious?.({ value: 'obsolete page' }));
  expect(hook.result.current.state).toEqual({ status: 'loading' });
  await act(async () => releaseFresh?.({ value: 'authorized page' }));
  expect(hook.result.current.state).toEqual({ status: 'ready', value: 'authorized page' });
});

function provider(client: QueryClient) {
  return function Provider({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={client}>{children}</QueryClientProvider>;
  };
}

it('shares one request and evicts the record when its last observer unmounts', async () => {
  const client = new QueryClient();
  const wrapper = provider(client);
  const read = vi.fn(async () => ({ value: 'fixture result' }));
  const mount = () => renderHook(() => useAuthorizedQuery({ identity, key, read }), { wrapper });
  const first = mount();
  const second = mount();

  await act(async () => {});
  expect(read).toHaveBeenCalledTimes(1);
  expect(second.result.current.state).toEqual({ status: 'ready', value: 'fixture result' });
  first.unmount();
  expect(client.getQueryCache().getAll()).toHaveLength(1);
  second.unmount();
  expect(client.getQueryCache().getAll()).toHaveLength(0);

  const reopened = mount();
  expect(reopened.result.current.state).toEqual({ status: 'loading' });
  await act(async () => {});
  expect(read).toHaveBeenCalledTimes(2);
});

it('checks the wall-clock cap on render even when the timer has not fired', async () => {
  vi.useFakeTimers();
  const read = vi.fn(async () => ({
    value: 'obsolete after 55 seconds',
    revalidateAt: new Date(Date.now() + 120_000).toISOString(),
  }));
  const hook = renderHook(() => useAuthorizedQuery({ identity, key, read }), {
    wrapper: provider(new QueryClient()),
  });
  await act(async () => {});
  expect(hook.result.current.state.status).toBe('ready');
  vi.setSystemTime(Date.now() + 55_000);
  hook.rerender();
  expect(hook.result.current.state).toEqual({ status: 'loading' });
});

it('aborts a disabled reader and discards a late reply after the same user changes epoch', async () => {
  const client = new QueryClient();
  let late: ((value: { value: string }) => void) | undefined;
  const signals: AbortSignal[] = [];
  const read = vi.fn((signal: AbortSignal) => {
    signals.push(signal);
    return signals.length === 1
      ? new Promise<{ value: string }>((resolve) => {
          late = resolve;
        })
      : Promise.resolve({ value: 'current epoch' });
  });
  const hook = renderHook(
    (props: { enabled: boolean; identity: AuthorizedIdentity }) =>
      useAuthorizedQuery({ identity: props.identity, key, read: props.enabled ? read : undefined }),
    { initialProps: { enabled: true, identity }, wrapper: provider(client) },
  );
  await act(async () => {});
  expect(read).toHaveBeenCalledTimes(1);
  hook.rerender({ enabled: false, identity });
  expect(hook.result.current.state).toEqual({ status: 'loading' });
  expect(signals[0]?.aborted).toBe(true);
  hook.rerender({ enabled: true, identity: { ...identity, authEpoch: 1 } });
  await act(async () => late?.({ value: 'retired epoch' }));
  expect(hook.result.current.state).toEqual({ status: 'ready', value: 'current epoch' });
  expect(
    client
      .getQueryCache()
      .getAll()
      .map((query) => query.queryKey),
  ).toEqual([[identity.userId, 1, 'scheduled-read', 'manager', 'resource', ...key, 'read']]);
});

it('withdraws a retained lease during rate limiting without losing the retry floor', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const started = Date.now();
  const read = vi
    .fn()
    .mockResolvedValueOnce({
      value: 'still authorized',
      refreshAt: new Date(started + 1000).toISOString(),
      revalidateAt: new Date(started + 3000).toISOString(),
    })
    .mockRejectedValueOnce(new ApiError(429, 'Busy', undefined, undefined, 10_000))
    .mockResolvedValue({ value: 'revalidated' });
  const hook = renderHook(() => useAuthorizedQuery({ identity, key, read, retainStale: true }), {
    wrapper: provider(new QueryClient()),
  });
  await act(async () => {});
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(hook.result.current.state).toMatchObject({ status: 'ready', value: 'still authorized' });
  expect(observedAccess(hook.result.current.state)).toMatchObject({
    state: 'error',
    canRead: true,
    canAct: false,
    validUntil: started + 3000,
    retryAt: started + 11_000,
  });
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(observedAccess(hook.result.current.state)).toMatchObject({
    state: 'error',
    canRead: false,
    canAct: false,
    retryAt: started + 11_000,
  });
  act(() => hook.result.current.reload());
  expect(read).toHaveBeenCalledTimes(2);
  await act(() => vi.advanceTimersByTimeAsync(8000));
  expect(hook.result.current.state).toEqual({ status: 'ready', value: 'revalidated' });
});

it('starts the 55-second lease when the request starts, including an absent result', async () => {
  vi.useFakeTimers();
  let release: (() => void) | undefined;
  const read = vi.fn(
    () =>
      new Promise<{ value: undefined }>((resolve) => {
        release = () => resolve({ value: undefined });
      }),
  );
  const hook = renderHook(() => useAuthorizedQuery({ identity, key, read }), {
    wrapper: provider(new QueryClient()),
  });
  await act(() => vi.advanceTimersByTimeAsync(14_000));
  await act(async () => release?.());
  expect(hook.result.current.state).toEqual({ status: 'ready', value: undefined });
  vi.setSystemTime(Date.now() + 41_000);
  hook.rerender();
  expect(hook.result.current.state.status).toBe('loading');
});

it('carries a custom retry deadline across reader and key changes', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const first = vi.fn(async () => {
    throw new ApiError(503, 'Owner unavailable', 'agent_owner_unavailable', undefined, 10_000);
  });
  const second = vi.fn(async () => ({ value: 'recovered' }));
  const hook = renderHook(
    ({ recovering }: { recovering: boolean }) =>
      useAuthorizedQuery({
        identity,
        key: ['environment', recovering],
        read: recovering ? second : first,
        retryKey: ['environment'],
        retryWhen: (error) => error.status === 503,
      }),
    { initialProps: { recovering: false }, wrapper: provider(new QueryClient()) },
  );
  await act(async () => {});
  hook.rerender({ recovering: true });
  await act(async () => {});
  act(() => {
    hook.result.current.reload();
    window.dispatchEvent(new Event('focus'));
  });
  expect(second).not.toHaveBeenCalled();
  await act(() => vi.advanceTimersByTimeAsync(10_000));
  expect(second).toHaveBeenCalledTimes(1);
  expect(hook.result.current.state).toEqual({ status: 'ready', value: 'recovered' });
});

it.each(['hung refresh', 'transient refusal', 'permanent refusal'] as const)(
  'does not disclose a retained lease after %s',
  async (scenario) => {
    vi.useFakeTimers();
    const read = vi
      .fn()
      .mockResolvedValueOnce({
        value: 'retiring access',
        revalidateAt: new Date(Date.now() + 10_000).toISOString(),
      })
      .mockImplementation(() => {
        if (scenario === 'hung refresh') return new Promise(() => {});
        return Promise.reject(
          new ApiError(scenario === 'transient refusal' ? 503 : 403, 'Access refused'),
        );
      });
    const hook = renderHook(() => useAuthorizedQuery({ identity, key, read, retainStale: true }), {
      wrapper: provider(new QueryClient()),
    });
    await act(async () => {});
    expect(hook.result.current.state).toMatchObject({ status: 'ready', value: 'retiring access' });
    act(() => window.dispatchEvent(new Event('focus')));
    await act(async () => {});
    if (scenario === 'permanent refusal') {
      expect(hook.result.current.state).toMatchObject({ status: 'error', httpStatus: 403 });
      return;
    }
    expect(hook.result.current.state).toMatchObject({ status: 'ready', value: 'retiring access' });
    await act(() => vi.advanceTimersByTimeAsync(10_000));
    expect(hook.result.current.state.status).not.toBe('ready');
  },
);

it('withdraws stale rows on permanent refusal and restores them only after a successful retry', async () => {
  const read = vi
    .fn<(signal: AbortSignal) => Promise<{ value: string[] }>>()
    .mockResolvedValueOnce({ value: ['authorized'] })
    .mockRejectedValueOnce(new ApiError(503, 'Temporarily unavailable'))
    .mockRejectedValueOnce(new ApiError(403, 'Access denied'))
    .mockResolvedValueOnce({ value: [] });
  const hook = renderHook(() => useAuthorizedQuery({ identity, key, read, retainStale: true }), {
    wrapper: provider(new QueryClient()),
  });
  await act(async () => {});
  expect(hook.result.current.state).toEqual({ status: 'ready', value: ['authorized'] });
  await act(async () => hook.result.current.reload());
  expect(hook.result.current.state).toMatchObject({ status: 'ready', value: ['authorized'] });
  await act(async () => hook.result.current.reload());
  expect(hook.result.current.state).toMatchObject({ status: 'error', httpStatus: 403 });
  expect(hook.result.current.state).not.toHaveProperty('value');
  expect(read).toHaveBeenCalledTimes(3);
  await act(async () => hook.result.current.reload());
  expect(hook.result.current.state).toEqual({ status: 'ready', value: [] });
});

it('aborts the only active request on unmount and never restores its late reply', async () => {
  const client = new QueryClient();
  let resolve!: (value: { value: string }) => void;
  const read = vi
    .fn<(signal: AbortSignal) => Promise<{ value: string }>>()
    .mockImplementationOnce(
      () =>
        new Promise((finish) => {
          resolve = finish;
        }),
    )
    .mockResolvedValueOnce({ value: 'fresh' });
  const wrapper = provider(client);
  const mount = () => renderHook(() => useAuthorizedQuery({ identity, key, read }), { wrapper });
  const first = mount();
  await act(async () => {});
  first.unmount();
  expect(read.mock.calls[0]?.[0].aborted).toBe(true);
  await act(async () => resolve({ value: 'late' }));
  const second = mount();
  expect(second.result.current.state).toEqual({ status: 'loading' });
  await act(async () => {});
  expect(second.result.current.state).toEqual({ status: 'ready', value: 'fresh' });
  expect(read).toHaveBeenCalledTimes(2);
});

it('rechecks the remaining lease when its timer wakes early', async () => {
  vi.useFakeTimers();
  const now = Date.now.bind(Date);
  const read = vi
    .fn<() => Promise<{ value: string; revalidateAt?: string }>>()
    .mockResolvedValueOnce({
      value: 'short lease',
      revalidateAt: new Date(now() + 1000).toISOString(),
    })
    .mockImplementation(() => new Promise(() => {}));
  const hook = renderHook(() => useAuthorizedQuery({ identity, key, read, retainStale: true }), {
    wrapper: provider(new QueryClient()),
  });
  await act(async () => {});
  expect(hook.result.current.state.status).toBe('ready');

  // A wall-clock correction leaves the monotonic timer due before the lease.
  vi.spyOn(Date, 'now').mockImplementation(() => now() - 100);
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(hook.result.current.state).toMatchObject({ status: 'ready', value: 'short lease' });
  await act(() => vi.advanceTimersByTimeAsync(100));
  expect(hook.result.current.state).toEqual({ status: 'loading' });
});
