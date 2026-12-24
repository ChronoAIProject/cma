import { ApiError } from '@cma/client';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import { createQueryClient } from './queryClient';
import { QueryAuthorityEpoch } from './queryIdentity';
import { useResourceQuery } from './resourceQuery';

vi.mock('../auth/identity', async (original) => ({
  ...(await original<typeof import('../auth/identity')>()),
  useAuthenticatedSubject: () => 'fixture-account',
}));

const source = {};

it('shares a protected read within one source and withdraws it at the next authority epoch', async () => {
  const cache = createQueryClient();
  let epoch = 0;
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={cache}>
      <QueryAuthorityEpoch value={epoch}>{children}</QueryAuthorityEpoch>
    </QueryClientProvider>
  );
  const read = vi
    .fn<(signal: AbortSignal) => Promise<{ value: string[] }>>()
    .mockResolvedValueOnce({ value: ['former account'] })
    .mockRejectedValueOnce(new ApiError(403, 'Access denied'));
  const hook = renderHook(
    () => [
      useResourceQuery(source, { key: ['fixture'], read }),
      useResourceQuery(source, { key: ['fixture'], read }),
    ],
    { wrapper },
  );
  await waitFor(() =>
    expect(hook.result.current.map((query) => query.state)).toEqual([
      { status: 'ready', value: ['former account'] },
      { status: 'ready', value: ['former account'] },
    ]),
  );
  expect(read).toHaveBeenCalledTimes(1);
  epoch = 1;
  hook.rerender();
  expect(hook.result.current.map((query) => query.state)).toEqual([
    { status: 'loading' },
    { status: 'loading' },
  ]);
  await waitFor(() =>
    expect(hook.result.current[1]?.state).toMatchObject({ status: 'error', httpStatus: 403 }),
  );
  expect(read).toHaveBeenCalledTimes(2);
});

it('does not share an empty or failed response between distinct read clients', async () => {
  const cache = createQueryClient();
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={cache}>{children}</QueryClientProvider>
  );
  const other = {};
  const read = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(503, 'Try again'))
    .mockResolvedValueOnce({ value: [] });
  const separate = vi.fn().mockResolvedValue({ value: ['separate'] });
  const { result } = renderHook(
    () => [
      useResourceQuery(source, { key: ['list'], read }),
      useResourceQuery(other, { key: ['list'], read: separate }),
    ],
    { wrapper },
  );
  await waitFor(() =>
    expect(result.current[0]?.state).toMatchObject({ status: 'error', httpStatus: 503 }),
  );
  await waitFor(() =>
    expect(result.current[1]?.state).toEqual({ status: 'ready', value: ['separate'] }),
  );
  act(() => result.current[0]?.reload());
  await waitFor(() => expect(result.current[0]?.state).toEqual({ status: 'ready', value: [] }));
  expect(separate).toHaveBeenCalledOnce();
  expect(read).toHaveBeenCalledTimes(2);
});

it('retains a resource retry deadline when an observer is remounted', async () => {
  const cache = createQueryClient();
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={cache}>{children}</QueryClientProvider>
  );
  const read = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(429, 'Busy', undefined, undefined, 60_000))
    .mockResolvedValue({ value: 'new observation' });
  const mount = (resource: string) =>
    renderHook(
      () =>
        useResourceQuery(source, {
          key: ['environment', resource],
          retryKey: ['environment', resource],
          observerOwned: true,
          read,
        }),
      { wrapper },
    );

  const first = mount('first');
  await waitFor(() => expect(first.result.current.state).toMatchObject({ httpStatus: 429 }));
  first.unmount();

  const reopened = mount('first');
  await waitFor(() => expect(reopened.result.current.state).toMatchObject({ httpStatus: 429 }));
  expect(read).toHaveBeenCalledOnce();

  const separate = mount('second');
  await waitFor(() =>
    expect(separate.result.current.state).toEqual({ status: 'ready', value: 'new observation' }),
  );
  expect(read).toHaveBeenCalledTimes(2);
});
