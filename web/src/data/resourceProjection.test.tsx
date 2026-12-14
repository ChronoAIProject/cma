import { ApiError } from '@cma/client';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import { createQueryClient } from './queryClient';
import { useResourceQuery } from './resourceQuery';
import { deferred } from './testing/deferred.test-support';

const source = {};

it.each([
  ['sandbox-detail', 'sandboxes', { id: 'target', name: 'Sandbox name' }, { id: 'sibling' }],
  [
    'agent-detail',
    'agent-inventory',
    { agent_id: 'target', title: 'Agent name' },
    { agent_id: 'sibling' },
  ],
] as const)(
  'masks cached and in-flight rows after %s refusal, through remount and Retry',
  async (family, list, target, sibling) => {
    const client = createQueryClient();
    const wrapper = ({ children }: PropsWithChildren) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    type Page = { value: { items: readonly (typeof target | typeof sibling)[] } };
    const stale = { value: { items: [target, sibling] } };
    let finish!: (value: Page) => void;
    const hold = new Promise<Page>((resolve) => {
      finish = resolve;
    });
    const readList = vi
      .fn()
      .mockResolvedValueOnce(stale)
      .mockReturnValueOnce(hold)
      .mockResolvedValue(stale);
    const pointValue = family === 'sandbox-detail' ? { detail: { workspaces: [] } } : target;
    const readPoint = vi
      .fn()
      .mockResolvedValueOnce({ value: pointValue })
      .mockRejectedValueOnce(new ApiError(404, 'resource gone'))
      .mockRejectedValueOnce(new ApiError(503, 'temporary'))
      .mockResolvedValue({ value: pointValue });
    const usePoint = () => useResourceQuery(source, { key: [family, 'target'], read: readPoint });
    const projection = renderHook(
      () => [
        useResourceQuery(source, { key: [list], read: readList, retainStale: true }),
        useResourceQuery(source, { key: [list], read: readList, retainStale: true }),
      ],
      { wrapper },
    );
    const point = renderHook(usePoint, { wrapper });
    await waitFor(() => {
      expect(projection.result.current[0]?.state).toMatchObject({ status: 'ready', ...stale });
      expect(point.result.current.state.status).toBe('ready');
    });
    act(() => projection.result.current[0]?.refresh('event'));
    await waitFor(() => expect(readList).toHaveBeenCalledTimes(2));
    act(() => point.result.current.reload());
    await waitFor(() => {
      expect(point.result.current.state).toMatchObject({ status: 'error', httpStatus: 404 });
      for (const observer of projection.result.current)
        expect(observer.state).toMatchObject({ status: 'ready', value: { items: [sibling] } });
    });
    await act(async () => finish(stale));
    await waitFor(() => expect(readList).toHaveBeenCalledTimes(3));
    expect(projection.result.current[0]?.state).toMatchObject({ value: { items: [sibling] } });
    point.unmount();
    const reopened = renderHook(usePoint, { wrapper });
    act(() => reopened.result.current.refresh('foreground'));
    expect(readPoint).toHaveBeenCalledTimes(2);
    await waitFor(() => expect(reopened.result.current.state).toMatchObject({ httpStatus: 404 }));
    act(() => reopened.result.current.reload());
    await waitFor(() => expect(readPoint).toHaveBeenCalledTimes(3));
    expect(reopened.result.current.state).toMatchObject({ httpStatus: 404 });
    expect(projection.result.current[1]?.state).toMatchObject({ value: { items: [sibling] } });
    await waitFor(() => expect(reopened.result.current.retrying).toBe(false));
    act(() => reopened.result.current.reload());
    await waitFor(() => expect(reopened.result.current.state.status).toBe('ready'));
    expect(readPoint).toHaveBeenCalledTimes(4);
  },
);

it('withdraws a Workspace branch without hiding an independently granted Agent', async () => {
  const client = createQueryClient();
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  const workspace = { id: 'directory', name: 'Private directory' };
  const sibling = { id: 'sibling', name: 'Other directory' };
  const agent = { id: 'agent', title: 'Independently shared Agent', worktree_id: 'worktree' };
  const parentRead = vi.fn().mockResolvedValue({
    value: { detail: { workspaces: [workspace, sibling] } },
  });
  const directoryRead = vi
    .fn()
    .mockResolvedValueOnce({
      value: { detail: { ...workspace, agents: [agent], worktrees: [{ id: 'worktree' }] } },
    })
    .mockRejectedValue(new ApiError(403, 'Workspace grant removed'));
  const agentRead = vi.fn().mockResolvedValue({ value: agent });
  const { result } = renderHook(
    () => ({
      environment: useResourceQuery(source, {
        key: ['sandbox-hierarchy', 'environment'],
        read: parentRead,
      }),
      directory: useResourceQuery(source, {
        key: ['workspace-hierarchy', workspace.id, 'environment'],
        read: directoryRead,
      }),
      narrowAgent: useResourceQuery(source, {
        key: ['agent-detail', agent.id],
        read: agentRead,
      }),
    }),
    { wrapper },
  );
  await waitFor(() => expect(result.current.directory.state.status).toBe('ready'));
  expect(result.current.environment.state).toMatchObject({
    value: { detail: { workspaces: [workspace, sibling] } },
  });
  act(() => result.current.directory.reload());
  await waitFor(() => {
    expect(result.current.directory.state).toMatchObject({ status: 'error', httpStatus: 403 });
    expect(result.current.environment.state).toMatchObject({
      value: { detail: { workspaces: [sibling] } },
    });
    expect(result.current.narrowAgent.state).toMatchObject({ status: 'ready', value: agent });
    expect(parentRead).toHaveBeenCalledTimes(2);
  });
  expect(agentRead).toHaveBeenCalledOnce();
});

it('withdraws on explicit loss of view_details and enforces the existing retry floor', async () => {
  const client = createQueryClient();
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  const read = vi
    .fn()
    .mockResolvedValueOnce({ value: { capabilities: [] } })
    .mockRejectedValueOnce(new ApiError(503, 'Busy', undefined, undefined, 90_000))
    .mockResolvedValueOnce({ value: { capabilities: ['view_details'] } });
  const { result } = renderHook(
    () =>
      useResourceQuery(source, {
        key: ['effective-access', 'agent', 'target'],
        read,
        retryWhen: (error) => error.status === 503,
      }),
    { wrapper },
  );
  await waitFor(() => {
    expect(result.current.state).toMatchObject({ status: 'error', httpStatus: 403 });
    expect(result.current.retrying).toBe(false);
  });
  act(() => result.current.reload());
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(result.current.retrying).toBe(false));
  act(() => {
    result.current.refresh('foreground');
    result.current.reload();
  });
  expect(read).toHaveBeenCalledTimes(2);
  expect(result.current.state).toMatchObject({ status: 'error', httpStatus: 403 });
});

it.each(['denial first', 'success first'])(
  'gives a newer authority refusal precedence over an older explicit retry (%s)',
  async (order) => {
    const client = createQueryClient();
    const source = {};
    const wrapper = ({ children }: PropsWithChildren) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    const held = deferred<{ value: { id: string } }>();
    const access = deferred<{ value: { capabilities: string[] } }>();
    const detailRead = vi
      .fn()
      .mockResolvedValueOnce({ value: { id: 'agent' } })
      .mockRejectedValueOnce(new ApiError(404, 'initial denial'))
      .mockReturnValueOnce(held.promise);
    const accessRead = vi
      .fn()
      .mockResolvedValueOnce({ value: { capabilities: ['view_details'] } })
      .mockReturnValueOnce(access.promise);
    const view = renderHook(
      () => ({
        detail: useResourceQuery(source, { key: ['agent-detail', 'agent'], read: detailRead }),
        access: useResourceQuery(source, {
          key: ['effective-access', 'agent', 'agent'],
          read: accessRead,
        }),
      }),
      { wrapper },
    );
    await waitFor(() => expect(view.result.current.detail.state.status).toBe('ready'));
    await waitFor(() => expect(view.result.current.access.state.status).toBe('ready'));
    act(() => view.result.current.detail.reload());
    await waitFor(() => expect(view.result.current.detail.state.status).toBe('error'));
    act(() => {
      view.result.current.detail.reload();
      view.result.current.access.reload();
    });
    await waitFor(() => expect(detailRead).toHaveBeenCalledTimes(3));
    await waitFor(() => expect(accessRead).toHaveBeenCalledTimes(2));
    const finishDetail = () => act(async () => held.resolve({ value: { id: 'agent' } }));
    const denyAccess = () =>
      act(async () => access.reject(new ApiError(403, 'newer authority refusal')));
    if (order === 'success first') {
      await finishDetail();
      await waitFor(() => expect(view.result.current.detail.state.status).toBe('ready'));
      await denyAccess();
    } else {
      await denyAccess();
      await finishDetail();
    }
    await waitFor(() => {
      expect(view.result.current.detail.retrying).toBe(false);
      expect(view.result.current.detail.state).toMatchObject({ status: 'error', httpStatus: 403 });
      expect(view.result.current.access.state).toMatchObject({ status: 'error', httpStatus: 403 });
    });
  },
);

it.each(['stale row', 'omitted row'])(
  'revalidates only affected projections on explicit recovery (%s)',
  async (duringRefusal) => {
    const client = createQueryClient();
    const source = {};
    const wrapper = ({ children }: PropsWithChildren) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    const rows = {
      value: { items: [{ id: 'target', name: 'Restored Sandbox' }, { id: 'other' }] },
    };
    const masked = { value: { items: [{ id: 'other' }] } };
    const recovered = deferred<typeof rows>();
    const list = vi
      .fn()
      .mockResolvedValueOnce(rows)
      .mockResolvedValueOnce(duringRefusal === 'stale row' ? rows : masked)
      .mockReturnValueOnce(recovered.promise);
    const unrelated = vi.fn().mockResolvedValue(masked);
    const detail = { value: { detail: { workspaces: [] } } };
    const point = vi
      .fn()
      .mockResolvedValueOnce(detail)
      .mockRejectedValueOnce(new ApiError(404, 'gone'))
      .mockResolvedValue(detail);
    const view = renderHook(
      () => ({
        list: useResourceQuery(source, {
          key: ['sandboxes'],
          resourceClass: 'hierarchy',
          read: list,
          retainStale: true,
        }),
        unrelated: useResourceQuery(source, {
          key: ['sandboxes', 'different-scope'],
          resourceClass: 'hierarchy',
          read: unrelated,
        }),
        point: useResourceQuery(source, {
          key: ['sandbox-detail', 'target'],
          resourceClass: 'lifecycle',
          read: point,
        }),
      }),
      { wrapper },
    );
    await waitFor(() => expect(view.result.current.point.state.status).toBe('ready'));
    act(() => view.result.current.point.reload());
    await waitFor(() => expect(view.result.current.point.state.status).toBe('error'));
    await waitFor(() => {
      expect(list).toHaveBeenCalledTimes(2);
      expect(view.result.current.list.refreshing).toBe(false);
      expect(view.result.current.list.state).toMatchObject(masked);
    });
    act(() => view.result.current.point.reload());
    await waitFor(() => {
      expect(view.result.current.point.state.status).toBe('ready');
      expect(list).toHaveBeenCalledTimes(3);
    });
    expect(view.result.current.list.state).toMatchObject(masked);
    await act(async () => recovered.resolve(rows));
    await waitFor(() => expect(view.result.current.list.state).toMatchObject(rows));
    expect(point).toHaveBeenCalledTimes(3);
    expect(unrelated).toHaveBeenCalledOnce();
  },
);

it('refreshes recovered child rows when an overlapping parent Retry carries older data', async () => {
  const client = createQueryClient();
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  const old = { value: { detail: { workspaces: [{ id: 'child', name: 'Older child name' }] } } };
  const fresh = { value: { detail: { workspaces: [{ id: 'child', name: 'Fresh child name' }] } } };
  const heldParent = deferred<typeof old>();
  const parent = vi
    .fn()
    .mockResolvedValueOnce(old)
    .mockResolvedValueOnce(old)
    .mockRejectedValueOnce(new ApiError(404, 'Parent denied'))
    .mockReturnValueOnce(heldParent.promise)
    .mockResolvedValueOnce(fresh);
  const childValue = { value: { detail: { worktrees: [], agents: [] } } };
  const child = vi
    .fn()
    .mockResolvedValueOnce(childValue)
    .mockRejectedValueOnce(new ApiError(404, 'Child denied'))
    .mockResolvedValueOnce(childValue);
  const { result } = renderHook(
    () => ({
      parent: useResourceQuery(source, { key: ['sandbox-detail', 'parent'], read: parent }),
      child: useResourceQuery(source, { key: ['workspace-hierarchy', 'child'], read: child }),
    }),
    { wrapper },
  );
  await waitFor(() => {
    expect(result.current.parent.state).toMatchObject(old);
    expect(result.current.child.state.status).toBe('ready');
  });
  act(() => result.current.child.reload());
  await waitFor(() => {
    expect(parent).toHaveBeenCalledTimes(2);
    expect(result.current.parent.state).toMatchObject({ value: { detail: { workspaces: [] } } });
    expect(result.current.parent.refreshing).toBe(false);
  });
  act(() => result.current.parent.reload());
  await waitFor(() => expect(result.current.parent.state.status).toBe('error'));
  act(() => result.current.parent.reload());
  await waitFor(() => expect(parent).toHaveBeenCalledTimes(4));
  act(() => result.current.child.reload());
  await waitFor(() => expect(result.current.child.state.status).toBe('ready'));
  await act(async () => heldParent.resolve(old));
  await waitFor(() => expect(result.current.parent.state).toMatchObject(fresh));
  expect(parent).toHaveBeenCalledTimes(5);
});
