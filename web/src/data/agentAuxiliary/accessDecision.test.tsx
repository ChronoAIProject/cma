import { act, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import {
  accessRequests,
  AgentAccessError,
  type AgentAccessRequest,
} from '../../agent/accessRequests';
import { renderHookWithQueryClient } from '../../test/query';
import { useAgentAccessDecision } from './accessDecision';

const input = {
  agentId: 'agent',
  requestId: 'fixture-request',
  action: 'approve',
  services: ['fixture-service'],
} as const;
const accepted: AgentAccessRequest = {
  id: input.requestId,
  agent_id: input.agentId,
  status: 'applying',
  services: input.services,
  reason: 'Fixture request',
};
afterEach(() => vi.restoreAllMocks());

it.each([403, 503])(
  'preserves a refusal status %i and accepts a later explicit command',
  async (status) => {
    const refusal = new AgentAccessError(status, 'Fixture refusal');
    const send = vi
      .spyOn(accessRequests, 'decide')
      .mockRejectedValueOnce(refusal)
      .mockResolvedValueOnce(accepted);
    const hook = renderHookWithQueryClient(useAgentAccessDecision);
    expect(hook.result.current.isPending).toBe(false);
    await act(async () => {
      await expect(hook.result.current.run(input)).rejects.toBe(refusal);
    });
    expect(send).toHaveBeenCalledTimes(1);
    await act(async () => {
      await expect(hook.result.current.run(input, 'fixture-intent')).resolves.toEqual(accepted);
    });
    expect(send).toHaveBeenLastCalledWith(
      input.agentId,
      input.requestId,
      'approve',
      'fixture-intent',
      input.services,
      expect.any(AbortSignal),
      undefined,
    );
  },
);

it('aborts the decision signal and rejects a late acknowledgement after unmount', async () => {
  let respond!: (value: AgentAccessRequest) => void;
  const send = vi.spyOn(accessRequests, 'decide').mockImplementation(
    () =>
      new Promise((resolve) => {
        respond = resolve;
      }),
  );
  const hook = renderHookWithQueryClient(useAgentAccessDecision);
  const result = hook.result.current.run(input).catch((error: unknown) => error);
  await waitFor(() => expect(hook.result.current.isPending).toBe(true));
  const signal = send.mock.calls[0]?.[5];
  hook.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => respond(accepted));
  expect(await result).toMatchObject({ name: 'AbortError' });
});
