import { ApiError } from '@cma/client';
import { act, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import { renderHookWithQueryClient as renderHook } from '../test/query';
import { UsageReportOwnerContext } from '../usage/metrics/reportOwner';
import { useSelectedResourceLabel } from './selectedUsageLabel';

it('withdraws a remembered name on account switch and treats denial as a failure', async () => {
  const source = {};
  let principal = 'first';
  const wrapper = ({ children }: PropsWithChildren) => (
    <UsageReportOwnerContext value={{ principal, cacheKey: principal }}>
      {children}
    </UsageReportOwnerContext>
  );
  const load = vi
    .fn()
    .mockResolvedValueOnce('Original name')
    .mockRejectedValueOnce(new ApiError(403, 'Denied'));
  const hook = renderHook(
    () => useSelectedResourceLabel({ key: 'fixture', load, active: true, scope: source }),
    { wrapper },
  );
  expect(hook.result.current.name).toBeUndefined();
  await waitFor(() => expect(hook.result.current.name).toBe('Original name'));
  act(() => hook.result.current.remember('fixture', 'Remembered label'));
  await waitFor(() => expect(hook.result.current.name).toBe('Remembered label'));
  principal = 'second';
  hook.rerender();
  expect(hook.result.current.name).toBeUndefined();
  await waitFor(() => expect(hook.result.current.error?.denied).toBe(true));
  expect(load).toHaveBeenCalledTimes(2);
});

it('keeps the current selection when unmounted readers return late', async () => {
  const source = {};
  let resolve!: (value: string) => void;
  const load = vi
    .fn<(signal: AbortSignal) => Promise<string>>()
    .mockImplementationOnce(
      () =>
        new Promise((finish) => {
          resolve = finish;
        }),
    )
    .mockResolvedValueOnce('Current name');
  const mount = () =>
    renderHook(() =>
      useSelectedResourceLabel({ key: 'fixture', load, active: true, scope: source }),
    );
  const old = mount();
  await waitFor(() => expect(load).toHaveBeenCalledOnce());
  old.unmount();
  expect(load.mock.calls[0]?.[0].aborted).toBe(true);
  await act(async () => resolve('Late former name'));
  const next = mount();
  await waitFor(() => expect(next.result.current.name).toBe('Current name'));
  expect(load).toHaveBeenCalledTimes(2);
});
