import { ApiError } from '@cma/client';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import { createQueryClient } from './queryClient';
import { useResourceQuery } from './resourceQuery';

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
