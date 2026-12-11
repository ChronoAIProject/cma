import { ApiError, type AccessibleAgent } from '@cma/client';
import { accessibleAgent } from '../api-client/agents/shared';
import { WIRE_AGENT } from '../test/rest';
import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { AgentDetail } from '../api/types';
import type { ResourceViewsClient } from './client';
import { useAgentAccess } from './agentAccess';
import { retainLifecycleHandoff } from './lifecycleHandoff';

const detail = {
  id: 'agt_1',
  workspace: { id: 'wsp_1' },
  sandbox: { id: 'sbx_1' },
} as AgentDetail;

afterEach(() => {
  vi.useRealTimers();
});

it('opens from the verified lifecycle handoff while access revalidation is pending', async () => {
  const readAccessible = vi.fn(
    () =>
      new Promise<AgentDetail>((resolve) => {
        setTimeout(() => resolve(detail), 50);
      }),
  );
  const resourceViews = {
    agents: { readAccessible },
  } as unknown as ResourceViewsClient;
  retainLifecycleHandoff(resourceViews, 'alice', detail);
  const context = {};
  const view = renderHook(() => useAgentAccess(resourceViews, 'agt_1', 'alice', context));

  expect(view.result.current.personalReady).toBe(true);
  expect(view.result.current.personalReadOnly).toBe(false);
  expect(view.result.current.personalLineage).toEqual({
    agentId: 'agt_1',
    workspaceId: 'wsp_1',
    sandboxId: 'sbx_1',
  });

  await waitFor(() => expect(readAccessible).toHaveBeenCalledOnce());
  await waitFor(() => expect(view.result.current.state.status).toBe('ready'));
  expect(view.result.current.personalReady).toBe(true);
  expect(view.result.current.personalReadOnly).toBe(false);
});

it('does not reuse a lifecycle handoff for a different owner or client', () => {
  const first = {} as ResourceViewsClient;
  const second = {} as ResourceViewsClient;
  retainLifecycleHandoff(first, 'alice', detail);
  const alice = renderHook(() => useAgentAccess(first, 'agt_1', 'alice'));
  const bob = renderHook(() => useAgentAccess(first, 'agt_1', 'bob'));
  const otherClient = renderHook(() => useAgentAccess(second, 'agt_1', 'alice'));
  expect(alice.result.current.personalReady).toBe(true);
  expect(bob.result.current.personalReady).toBe(false);
  expect(otherClient.result.current.personalReady).toBe(false);
});

it('drops a confirmed personal view on denial and ignores a late read after unmount', async () => {
  const agent = accessibleAgent({ ...WIRE_AGENT, id: detail.id });
  let respond!: (value: AccessibleAgent) => void;
  const readAccessible = vi
    .fn<ResourceViewsClient['agents']['readAccessible']>()
    .mockResolvedValueOnce(agent)
    .mockRejectedValueOnce(new ApiError(403, 'Fixture forbidden'))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          respond = resolve;
        }),
    );
  const client = { agents: { readAccessible } } as unknown as ResourceViewsClient;
  const hook = renderHook(({ viewer }) => useAgentAccess(client, 'agt_1', viewer), {
    initialProps: { viewer: 'account-a' },
  });
  expect(hook.result.current.state.status).toBe('loading');
  await waitFor(() => expect(hook.result.current.personalReady).toBe(true));
  act(() => hook.result.current.reload());
  await waitFor(() =>
    expect(hook.result.current.state).toMatchObject({ status: 'error', httpStatus: 403 }),
  );
  expect(hook.result.current.personalReady).toBe(false);
  hook.rerender({ viewer: 'account-b' });
  expect(hook.result.current.state.status).toBe('loading');
  await waitFor(() => expect(readAccessible).toHaveBeenCalledTimes(3));
  const signal = readAccessible.mock.calls[2]?.[1]?.signal;
  hook.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => respond(agent));
  expect(hook.result.current.personalReady).toBe(false);
});
