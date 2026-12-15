import { afterEach, expect, it, vi } from 'vitest';
import { accessRequests, type AgentAccessRequest } from './accessRequests';

const request: AgentAccessRequest = {
  id: 'request-one',
  agent_id: 'agent-one',
  status: 'pending',
  services: ['documents'],
  reason: 'Read the selected document.',
};

afterEach(() => vi.restoreAllMocks());

it.each([
  { action: 'approve', status: 'pending' },
  { action: 'deny', status: 'applying' },
] as const)(
  'rejects a $status response to $action as an unconfirmed decision',
  async ({ action, status }) => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(Response.json({ ...request, status }));
    await expect(
      accessRequests.decide(
        request.agent_id,
        request.id,
        action,
        'same-key',
        action === 'approve' ? request.services : [],
        new AbortController().signal,
      ),
    ).rejects.toThrow('did not confirm the access decision');
  },
);

it('sends an empty denial without connection details', async () => {
  const fetch = vi
    .spyOn(globalThis, 'fetch')
    .mockResolvedValue(Response.json({ ...request, status: 'denied' }));
  await accessRequests.decide(
    request.agent_id,
    request.id,
    'deny',
    'same-key',
    [],
    new AbortController().signal,
  );
  expect(fetch).toHaveBeenCalledExactlyOnceWith(
    '/api/agent-manager/v1/agents/agent-one/access-requests/request-one/deny',
    expect.objectContaining({
      method: 'POST',
      body: '{}',
      headers: expect.objectContaining({ 'Idempotency-Key': 'same-key' }),
    }),
  );
});
