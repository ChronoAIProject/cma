import { createClient, ApiError } from '@cma/client';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import { createQueryClient } from './queryClient';
import { useSandboxList, useSharedAgentList } from './resourceLists';
import { useResourceQuery } from './resourceQuery';

it('keeps an empty inventory distinct from a permanent denial and a pending scope', async () => {
  const sdk = createClient({ fetch: vi.fn() });
  const list = vi
    .spyOn(sdk.sandboxes, 'listAccessible')
    .mockRejectedValueOnce(new ApiError(503, 'Try again'))
    .mockResolvedValueOnce({ items: [] })
    .mockRejectedValueOnce(new ApiError(403, 'Denied'));
  const hook = renderHook(({ organization }) => useSandboxList(sdk, organization, true, 'next'), {
    initialProps: { organization: 'former' },
  });
  expect(hook.result.current.state).toEqual({ status: 'loading' });
  await waitFor(() =>
    expect(hook.result.current.state).toMatchObject({ status: 'error', httpStatus: 503 }),
  );
  act(() => hook.result.current.reload());
  await waitFor(() =>
    expect(hook.result.current.state).toEqual({ status: 'ready', value: { items: [] } }),
  );
  hook.rerender({ organization: 'current' });
  expect(hook.result.current.state).toEqual({ status: 'loading' });
  await waitFor(() =>
    expect(hook.result.current.state).toMatchObject({ status: 'error', httpStatus: 403 }),
  );
  expect(list.mock.calls.map(([options]) => [options?.organization, options?.cursor])).toEqual([
    ['former', 'next'],
    ['former', 'next'],
    ['current', 'next'],
  ]);
});

it('removes a denied Agent from the shared page and its title map without reading that Agent again', async () => {
  const cache = createQueryClient();
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={cache}>{children}</QueryClientProvider>
  );
  const at = '2026-12-01T00:00:00Z';
  const target = { id: 'agt_a', title: 'Withdrawn Agent' };
  const sibling = { id: 'agt_b', title: 'Still shared' };
  const sdk = createClient({ fetch: vi.fn() });
  const inventory = vi.spyOn(sdk.agents, 'provenanceInventory').mockResolvedValue({
    items: [target, sibling].map((item) => ({
      agent_id: item.id,
      title: item.title,
      status: 'ready',
      created_at: at,
      updated_at: at,
      creation_origin: 'manual',
    })),
  });
  const titles = vi.spyOn(sdk.agents, 'readAccessible').mockImplementation(async (id) => ({
    ...(id === target.id ? target : sibling),
    access: 'shared',
    status: 'ready',
    created_at: at,
    updated_at: at,
  }));
  const point = vi
    .fn()
    .mockResolvedValueOnce({ value: target })
    .mockRejectedValue(new ApiError(404, 'Access removed'));
  const { result } = renderHook(
    () => ({
      page: useSharedAgentList(sdk, undefined, undefined, true, ''),
      point: useResourceQuery(sdk, { key: ['agent-detail', target.id], read: point }),
    }),
    { wrapper },
  );
  await waitFor(() => {
    expect(result.current.page.state).toMatchObject({
      value: {
        titles: new Map([
          [target.id, target.title],
          [sibling.id, sibling.title],
        ]),
      },
    });
    expect(result.current.point.state.status).toBe('ready');
  });
  act(() => result.current.point.reload());
  await waitFor(() => {
    expect(result.current.page.state).toMatchObject({
      value: {
        items: [{ agent_id: sibling.id }],
        titles: new Map([[sibling.id, sibling.title]]),
      },
    });
    expect(inventory).toHaveBeenCalledTimes(2);
  });
  expect(titles.mock.calls.filter(([id]) => id === target.id)).toHaveLength(1);
});
