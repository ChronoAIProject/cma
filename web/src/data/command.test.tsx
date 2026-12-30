import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook } from '@testing-library/react';
import { useEffect, useState, type ReactNode } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { useSessionMutation, useConcurrentCommands } from './command';
import { QueryAuthorityEpoch, QueryIdentityReady } from './queryIdentity';
import { deferred } from './testing/deferred.test-support';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('deduplicates concurrent submission and reuses the intent key only for retries', async () => {
  vi.useFakeTimers();
  const queryClient = new QueryClient();
  const invalidate = vi.spyOn(queryClient, 'invalidateQueries');
  const issued: string[] = [];
  const send = vi.fn(async (_input: string, { idempotencyKey }: { idempotencyKey: string }) => {
    issued.push(idempotencyKey);
    if (issued.length === 1) throw new Error('Fixture response lost');
    return 'confirmed';
  });
  const filter = { queryKey: ['fixture-resource'] };
  const hook = renderHook(
    () => useSessionMutation({ send, retry: (failures) => failures === 0, invalidate: [filter] }),
    {
      wrapper: ({ children }) => (
        <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
      ),
    },
  );

  await act(async () => {
    const promise = hook.result.current.run('fixture');
    await expect(hook.result.current.run('duplicate')).rejects.toThrow('already pending');
    expect(invalidate).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(2000);
    await expect(promise).resolves.toBe('confirmed');
  });
  expect(send).toHaveBeenCalledTimes(2);
  expect(issued[0]).toBeTruthy();
  expect(issued[1]).toBe(issued[0]);
  expect(invalidate).toHaveBeenCalledExactlyOnceWith(filter);
  await act(async () => {
    await hook.result.current.run('next intent');
  });
  expect(issued[2]).not.toBe(issued[0]);
});

it('discards a late mutation reply when its authority changes', async () => {
  const queryClient = new QueryClient();
  const invalidate = vi.spyOn(queryClient, 'invalidateQueries');
  let updateEpoch: ((epoch: number) => void) | undefined;
  let reply: (() => void) | undefined;
  let signal: AbortSignal | undefined;
  const send = vi.fn((_input: string, context: { signal: AbortSignal }) => {
    signal = context.signal;
    return new Promise<void>((resolve) => {
      reply = resolve;
    });
  });

  function Wrapper({ children }: { children: ReactNode }) {
    const [epoch, setEpoch] = useState(0);
    useEffect(() => {
      updateEpoch = setEpoch;
    }, []);
    return (
      <QueryClientProvider client={queryClient}>
        <QueryAuthorityEpoch value={epoch}>{children}</QueryAuthorityEpoch>
      </QueryClientProvider>
    );
  }
  const hook = renderHook(
    () => useSessionMutation({ send, invalidate: [{ queryKey: ['fixture-resource'] }] }),
    { wrapper: Wrapper },
  );
  const before = hook.result.current.run('fixture').catch((error: unknown) => error);
  await act(async () => {});
  act(() => updateEpoch?.(1));
  expect(signal?.aborted).toBe(true);
  await act(async () => reply?.());
  expect(await before).toMatchObject({ name: 'AbortError' });
  expect(invalidate).not.toHaveBeenCalled();
});

it('surfaces a command refusal without retrying or invalidating, then runs a new intent', async () => {
  const queryClient = new QueryClient();
  const invalidate = vi.spyOn(queryClient, 'invalidateQueries');
  const refused = Object.assign(new Error('Fixture forbidden'), { status: 403 });
  const send = vi
    .fn<(input: string) => Promise<void>>(async () => undefined)
    .mockRejectedValueOnce(refused);
  const filter = { queryKey: ['fixture-resource'] };
  const hook = renderHook(() => useSessionMutation({ send, invalidate: [filter] }), {
    wrapper: ({ children }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    ),
  });

  expect(hook.result.current.isPending).toBe(false);
  await act(async () => {
    await expect(hook.result.current.run('initial')).rejects.toBe(refused);
  });
  expect(send).toHaveBeenCalledTimes(1);
  expect(invalidate).not.toHaveBeenCalled();
  await act(async () => {
    await expect(hook.result.current.run('replacement')).resolves.toBeUndefined();
  });
  expect(invalidate).toHaveBeenCalledExactlyOnceWith(filter);
});

it('runs commands independently and discards a late result after unmount', async () => {
  const hook = renderHook(() => useConcurrentCommands());
  let respond!: (value: string) => void;
  const pending = new Promise<string>((resolve) => {
    respond = resolve;
  });
  const slow = hook.result.current(() => pending);
  const completed = hook.result.current(async () => 'fixture result');
  const cancelled = expect(slow.result).rejects.toMatchObject({ name: 'AbortError' });

  await expect(completed.result).resolves.toBe('fixture result');
  expect(slow.signal.aborted).toBe(false);
  hook.unmount();
  expect(slow.signal.aborted).toBe(true);
  await act(async () => respond('late fixture result'));
  await cancelled;
});

it.each([false, true])(
  'applies read recheck cancellation according to the admitted-write option %s',
  async (preserve) => {
    const pending = deferred<string>();
    let ready = true;
    const submitted = vi.fn(() => pending.promise);
    function Wrapper({ children }: { children: ReactNode }) {
      return <QueryIdentityReady value={ready}>{children}</QueryIdentityReady>;
    }

    const hook = renderHook(
      () => useConcurrentCommands(undefined, { finishAdmittedOnReadRefresh: preserve }),
      { wrapper: Wrapper },
    );
    const first = hook.result.current(submitted);
    const result = preserve
      ? expect(first.result).resolves.toBe('fixture receipt')
      : expect(first.result).rejects.toMatchObject({ name: 'AbortError' });
    await act(async () => {});
    expect(submitted).toHaveBeenCalledTimes(1);

    ready = false;
    hook.rerender();
    expect(first.signal.aborted).toBe(!preserve);
    const duringRecheck = vi.fn(async () => 'unverified');
    await expect(hook.result.current(duringRecheck).result).rejects.toMatchObject({
      name: 'AbortError',
    });
    expect(duringRecheck).not.toHaveBeenCalled();

    await act(async () => pending.resolve('fixture receipt'));
    await result;
    ready = true;
    hook.rerender();
    await expect(hook.result.current(async () => 'verified').result).resolves.toBe('verified');
  },
);

it('cancels a preserved write on an account epoch change and ignores its late receipt', async () => {
  let epoch = 1;
  const pending = deferred<string>();
  const submitted = vi.fn(() => pending.promise);
  function Wrapper({ children }: { children: ReactNode }) {
    return <QueryAuthorityEpoch value={epoch}>{children}</QueryAuthorityEpoch>;
  }

  const hook = renderHook(
    () => useConcurrentCommands(undefined, { finishAdmittedOnReadRefresh: true }),
    { wrapper: Wrapper },
  );
  const first = hook.result.current(submitted);
  const rejected = expect(first.result).rejects.toMatchObject({ name: 'AbortError' });
  await act(async () => {});
  expect(submitted).toHaveBeenCalledTimes(1);
  epoch += 1;
  hook.rerender();

  expect(first.signal.aborted).toBe(true);
  await act(async () => pending.resolve('earlier receipt'));
  await rejected;
  await expect(hook.result.current(async () => 'current receipt').result).resolves.toBe(
    'current receipt',
  );
});
