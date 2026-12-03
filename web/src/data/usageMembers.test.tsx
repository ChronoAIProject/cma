import { ApiError } from '@cma/client';
import { act, waitFor } from '@testing-library/react';
import { expect, it } from 'vitest';
import { renderHookWithQueryClient as renderHook } from '../test/query';
import { asOf, metricRow, metricsClient } from '../usage/metrics/testFixtures';
import { useUsageCharts, useUsageFilterOptions, useUsageSandboxPage } from './usageMembers';

it('continues an explicitly scoped filter discovery from loading to an empty page', async () => {
  const api = metricsClient();
  const { result } = renderHook(() =>
    useUsageFilterOptions(
      api,
      'sandbox',
      'fixture-owner',
      { search: 'research', cursor: 'next' },
      true,
    ),
  );
  expect(result.current).toMatchObject({ loading: true, data: undefined });
  await waitFor(() => expect(result.current.data).toEqual({ items: [], next: null }));
  expect(api.options).toHaveBeenCalledExactlyOnceWith({
    kind: 'sandbox',
    owner: 'fixture-owner',
    search: 'research',
    cursor: 'next',
    limit: 50,
    signal: expect.any(AbortSignal),
  });
});

it('retains current Sandbox rows during refresh, then clears them after a refusal', async () => {
  const api = metricsClient();
  let settle!: (value: {
    report_id: string;
    as_of: number;
    items: (typeof metricRow)[];
    next: null;
  }) => void;
  api.sandboxes
    .mockImplementationOnce(async () => ({ report_id: 'fixture', as_of: asOf, items: [metricRow] }))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          settle = resolve;
        }),
    )
    .mockRejectedValueOnce(new ApiError(403, 'Usage access denied'));
  const options = { sort: 'name', order: 'asc' } as const;
  const { result } = renderHook(() => useUsageSandboxPage(api, 'fixture', options, true));
  await waitFor(() => expect(result.current.data?.items).toEqual([metricRow]));
  act(() => result.current.retry());
  await waitFor(() => expect(result.current.revalidating).toBe(true));
  expect(result.current.data?.items).toEqual([metricRow]);
  await act(async () => settle({ report_id: 'fixture', as_of: asOf, items: [], next: null }));
  await waitFor(() => expect(result.current.data?.items).toEqual([]));
  act(() => result.current.retry());
  await waitFor(() => expect(result.current.error?.denied).toBe(true));
  expect(result.current.data).toBeUndefined();
  expect(api.sandboxes).toHaveBeenCalledTimes(3);
});

it('aborts all chart reads on unmount and cannot reuse their late results', async () => {
  const api = metricsClient();
  const release: (() => void)[] = [];
  api.series.mockImplementation(
    (_report: string, options: { signal: AbortSignal }) =>
      new Promise((resolve) => {
        expect(options.signal.aborted).toBe(false);
        release.push(() => resolve({ lines: [] }));
      }),
  );
  const first = renderHook(() => useUsageCharts(api, 'first-report', 'sandbox', undefined, true));
  await waitFor(() => expect(api.series).toHaveBeenCalledTimes(3));
  first.unmount();
  expect(api.series.mock.calls.every(([, options]) => options.signal.aborted)).toBe(true);
  await act(async () => release.forEach((finish) => finish()));
  api.series.mockResolvedValue({ lines: [] });
  const second = renderHook(() => useUsageCharts(api, 'next-report', 'sandbox', 'cpu', true));
  await waitFor(() => expect(second.result.current.data).toEqual([{ lines: [] }]));
  expect(api.series.mock.calls.map(([id, request]) => [id, request.metric])).toEqual([
    ['first-report', 'cpu'],
    ['first-report', 'memory'],
    ['first-report', 'disk'],
    ['next-report', 'cpu'],
  ]);
});
