import { ApiError } from '@cma/client';
import { act, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import { renderHookWithQueryClient as renderHook } from '../test/query';
import { asOf, metricRow, metricsClient, reportFixture } from '../usage/metrics/testFixtures';
import {
  useUsageAgentPage,
  useUsageCharts,
  useUsageFilterOptions,
  useUsageSandboxPage,
} from './usageMembers';
import { useUsageSandboxPagination } from './usageSandboxPagination';
import { QueryIdentity } from './queryIdentity';

it.each(['cursor', 'report scope', 'Sandbox'] as const)(
  'does not reuse a retained Agent page across a different %s',
  async (boundary) => {
    const api = {
      read: vi.fn(),
      list: vi.fn().mockResolvedValue({
        items: [{ id: 'agt-1', sandboxId: 'sbx-1', name: 'Research Agent' }],
        next: 'next',
      }),
    };
    const initial = {
      sandbox: 'sbx-1',
      cursor: undefined as string | undefined,
      scope: 'report-a',
      active: true,
    };
    const { result, rerender } = renderHook(
      ({ sandbox, cursor, scope, active }) =>
        useUsageAgentPage(api, sandbox, cursor, active, scope),
      { initialProps: initial },
    );
    await waitFor(() => expect(result.current.data?.items).toHaveLength(1));
    rerender({ ...initial, active: false });
    expect(result.current.data?.items).toHaveLength(1);
    rerender({
      sandbox: boundary === 'Sandbox' ? 'sbx-2' : initial.sandbox,
      cursor: boundary === 'cursor' ? 'next' : initial.cursor,
      scope: boundary === 'report scope' ? 'report-b' : initial.scope,
      active: false,
    });
    expect(result.current.data).toBeUndefined();
    expect(api.list).toHaveBeenCalledOnce();
  },
);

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
  const first = renderHook(() =>
    useUsageCharts(api, reportFixture(false, 'first-report'), 'sandbox', undefined, true),
  );
  await waitFor(() => expect(api.series).toHaveBeenCalledTimes(3));
  first.unmount();
  expect(api.series.mock.calls.every(([, options]) => options.signal.aborted)).toBe(true);
  await act(async () => release.forEach((finish) => finish()));
  api.series.mockResolvedValue({ lines: [] });
  const second = renderHook(() =>
    useUsageCharts(api, reportFixture(false, 'next-report'), 'sandbox', 'cpu', true),
  );
  await waitFor(() => expect(second.result.current.data).toEqual([{ lines: [] }]));
  expect(api.series.mock.calls.map(([id, request]) => [id, request.metric])).toEqual([
    ['first-report', 'cpu'],
    ['first-report', 'memory'],
    ['first-report', 'disk'],
    ['next-report', 'cpu'],
  ]);
});

it('retains chart data for a replacement report only until the replacement is refused', async () => {
  const api = metricsClient();
  const report = reportFixture();
  const hook = renderHook(({ report }) => useUsageCharts(api, report, 'total', 'disk', true), {
    initialProps: { report },
  });
  await waitFor(() => expect(hook.result.current.data).toHaveLength(1));
  const previous = hook.result.current.data;
  let refuse!: (error: Error) => void;
  api.series.mockImplementationOnce(
    () =>
      new Promise((_, reject) => {
        refuse = reject;
      }),
  );
  hook.rerender({ report: { ...report, report_id: 'replacement' } });
  expect(hook.result.current).toMatchObject({ data: previous, loading: false, revalidating: true });
  await waitFor(() => expect(api.series).toHaveBeenCalledTimes(2));
  await act(async () => refuse(new ApiError(403, 'Access denied')));
  await waitFor(() => expect(hook.result.current.error?.denied).toBe(true));
  expect(hook.result.current.data).toBeUndefined();
});

it.each(['source', 'authorization'] as const)(
  'does not retain charts across a new %s',
  async (change) => {
    let api = metricsClient();
    let epoch = 0;
    const wrapper = ({ children }: PropsWithChildren) => (
      <QueryIdentity value={{ epoch, ready: true, canRead: () => true }}>{children}</QueryIdentity>
    );
    const report = reportFixture();
    const hook = renderHook(() => useUsageCharts(api, report, 'total', 'disk', true), { wrapper });
    await waitFor(() => expect(hook.result.current.data).toHaveLength(1));
    if (change === 'source') api = metricsClient();
    else epoch++;
    api.series = vi.fn().mockImplementation(() => new Promise(() => {}));
    hook.rerender();
    expect(hook.result.current.data).toBeUndefined();
    expect(hook.result.current.loading).toBe(true);
  },
);

it('drops the authorized page at expiry while its replacement is pending', async () => {
  vi.useFakeTimers();
  try {
    const api = metricsClient();
    api.sandboxes
      .mockResolvedValueOnce({
        report_id: 'report-one',
        as_of: asOf,
        items: [metricRow],
        next: null,
        total_count: 1,
      })
      .mockImplementationOnce(() => new Promise(() => {}));
    const expiresAt = Date.now() + 5000;
    const options = { sort: 'name', order: 'asc' } as const;
    const view = renderHook(
      ({ reportId, expiresAt }) => {
        const paging = useUsageSandboxPagination(api, reportId, options, undefined, {
          key: 'selection',
          expiresAt,
        });
        return paging.resolvePage(useUsageSandboxPage(api, reportId, options, true));
      },
      { initialProps: { reportId: 'report-one', expiresAt } },
    );
    await act(async () => vi.advanceTimersByTimeAsync(10));
    expect(view.result.current.data?.items).toEqual([metricRow]);

    view.rerender({ reportId: 'replacement', expiresAt: expiresAt + 60_000 });
    expect(view.result.current.data).toBeUndefined();
    expect(view.result.current.displayPage?.items).toEqual([metricRow]);
    await act(async () => vi.advanceTimersByTimeAsync(5000));
    expect(view.result.current.displayPage).toBeUndefined();
  } finally {
    vi.useRealTimers();
  }
});
