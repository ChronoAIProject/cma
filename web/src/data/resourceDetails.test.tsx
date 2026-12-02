import {
  ApiError,
  createClient,
  type AgentChannelUsageHistory,
  type EffectiveAccess,
} from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { useAgentArtifacts, useChannelHistory } from './resourceDetails';

const agentId = 'agt_fixture';
const allowed: EffectiveAccess = {
  capabilities: ['manage_bridge', 'view_artifacts'],
  revalidate_at: null,
  policy_revision: 1,
};
const empty: AgentChannelUsageHistory = { agent_id: agentId, items: [] };

function fixture() {
  const sdk = createClient({ fetch: vi.fn() });
  const effective = vi.spyOn(sdk.resourceAccess, 'effective').mockResolvedValue(allowed);
  const channelUsageHistory = vi.spyOn(sdk.agents, 'channelUsageHistory').mockResolvedValue(empty);
  const listArtifacts = vi.spyOn(sdk.agents, 'listArtifacts').mockResolvedValue({ items: [] });
  return { sdk, effective, channelUsageHistory, listArtifacts };
}

it('does not publish history buffered across a policy revision and recovers an empty page on retry', async () => {
  const { sdk, effective, channelUsageHistory } = fixture();
  effective
    .mockResolvedValueOnce(allowed)
    .mockResolvedValueOnce({ ...allowed, policy_revision: 2 });
  const { result } = renderHook(() => useChannelHistory(sdk, agentId, '7', true));
  expect(result.current.state.status).toBe('loading');
  await waitFor(() => expect(result.current.state.status).toBe('error'));
  expect(result.current.state).not.toHaveProperty('value');
  expect(channelUsageHistory).toHaveBeenCalledWith(agentId, {
    cursor: '7',
    limit: 20,
    signal: expect.any(AbortSignal),
  });
  act(() => result.current.reload());
  await waitFor(() => expect(result.current.state).toEqual({ status: 'ready', value: empty }));
  expect(effective).toHaveBeenCalledTimes(4);
  expect(channelUsageHistory).toHaveBeenCalledTimes(2);
});

it('does not dispatch an artifact list after refusal and observes the access change', async () => {
  const { sdk, effective, listArtifacts } = fixture();
  effective.mockRejectedValueOnce(new ApiError(403, 'Artifact access denied'));
  const accessChanged = vi.fn();
  const { result } = renderHook(() =>
    useAgentArtifacts(sdk, agentId, undefined, true, accessChanged),
  );
  await waitFor(() =>
    expect(result.current.state).toMatchObject({ status: 'error', httpStatus: 403 }),
  );
  expect(listArtifacts).not.toHaveBeenCalled();
  expect(accessChanged).toHaveBeenCalledOnce();
  expect(effective).toHaveBeenCalledOnce();
});

it('cancels an in-flight artifact list and skips follow-up authority checks for a late reply', async () => {
  const { sdk, effective, listArtifacts } = fixture();
  let finish!: (page: Awaited<ReturnType<typeof listArtifacts>>) => void;
  listArtifacts.mockReturnValueOnce(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  const accessChanged = vi.fn();
  const view = renderHook(() => useAgentArtifacts(sdk, agentId, undefined, true, accessChanged));
  await waitFor(() => expect(listArtifacts).toHaveBeenCalledOnce());
  view.unmount();
  expect(listArtifacts.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
  await act(async () => finish({ items: [] }));
  expect(effective).toHaveBeenCalledOnce();
  expect(accessChanged).not.toHaveBeenCalled();
});
