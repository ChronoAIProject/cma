import { ApiError } from '@cma/client';
import { focusManager } from '@tanstack/react-query';
import { act, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { renderHookWithQueryClient as renderHook } from '../test/query';
import { QueryIdentity, type QueryAuthority } from './queryIdentity';
import { useDomainQuery, useReadVisible } from './readScope';
import { useUsageRead } from './usage/reads';

afterEach(() => focusManager.setFocused(undefined));

it('checks visibility and authorization before enabling a domain read', () => {
  let ready = true;
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryIdentity value={{ ready, epoch: 0, canRead: () => ready }}>{children}</QueryIdentity>
  );
  act(() => focusManager.setFocused(false));
  const hook = renderHook(() => useReadVisible(), { wrapper });
  expect(hook.result.current).toBe(false);
  act(() => focusManager.setFocused(true));
  expect(hook.result.current).toBe(true);
  ready = false;
  hook.rerender();
  expect(hook.result.current).toBe(false);
});

it('clears an old authority result while the new scope is refused', async () => {
  let authority: QueryAuthority = { epoch: 0, ready: true, canRead: () => true };
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryIdentity value={authority}>{children}</QueryIdentity>
  );
  const read = vi
    .fn()
    .mockResolvedValueOnce(['old'])
    .mockRejectedValueOnce(new ApiError(403, 'Access denied'))
    .mockResolvedValueOnce([]);
  const source = {};
  const hook = renderHook(
    () => useDomainQuery('usage', source, ['fixture'], read, { retry: false }),
    { wrapper },
  );
  expect(hook.result.current).toMatchObject({ isPending: true, data: undefined });
  await waitFor(() => expect(hook.result.current.data).toEqual(['old']));
  authority = { ...authority, epoch: 1 };
  hook.rerender();
  expect(hook.result.current.data).toBeUndefined();
  await waitFor(() => expect(hook.result.current.error?.message).toBe('Access denied'));
  expect(read).toHaveBeenCalledTimes(2);
  await act(async () => {
    await hook.result.current.refetch();
  });
  await waitFor(() => expect(hook.result.current.data).toEqual([]));
});

it('retains a Usage member through report replacement within the same authority', async () => {
  let authority: QueryAuthority = { epoch: 0, ready: true, canRead: () => true };
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryIdentity value={authority}>{children}</QueryIdentity>
  );
  const source = {};
  const read = vi
    .fn<(signal: AbortSignal) => Promise<string>>()
    .mockResolvedValueOnce('Confirmed member')
    .mockImplementation(() => new Promise(() => {}));
  const hook = renderHook(
    ({ sandbox, report }) =>
      useUsageRead(
        ['sandbox-detail', sandbox, false, report],
        read,
        true,
        source,
        'report-refresh',
      ),
    { wrapper, initialProps: { sandbox: 'first', report: 'original' } },
  );
  await waitFor(() => expect(hook.result.current.data).toBe('Confirmed member'));
  hook.rerender({ sandbox: 'first', report: 'replacement' });
  expect(hook.result.current).toMatchObject({ data: 'Confirmed member', revalidating: true });
  hook.rerender({ sandbox: 'second', report: 'replacement' });
  expect(hook.result.current.data).toBeUndefined();
  hook.rerender({ sandbox: 'first', report: 'replacement' });
  expect(hook.result.current.data).toBe('Confirmed member');
  authority = { ...authority, epoch: 1 };
  hook.rerender({ sandbox: 'first', report: 'replacement' });
  expect(hook.result.current.data).toBeUndefined();
});
