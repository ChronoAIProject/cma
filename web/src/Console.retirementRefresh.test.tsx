import { ApiError, createClient, TimeoutError, TransportError } from '@cma/client';
import { act, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from './api/context';
import { agent as parseAgent } from './api-client/agents/types';
import { agentDetail } from './api/rest/hierarchy';
import { Console } from './Console';
import type { ConsoleProps } from './ConsoleTypes';
import { harness } from './agent/transport/controller.fixture';
import { AGENT_TRANSCRIPT } from './test/agent';
import { sandboxFixture } from './test/hierarchy';
import { renderWithQueryClient } from './test/query';
import { renderAgentRoute } from './test/renderAgentRoute';
import { WIRE_AGENT } from './test/rest';

const props: ConsoleProps = {
  user: { id: 'alice', handle: 'Owner', visitor: false, capabilities: ['use_own_sandboxes'] },
  route: { kind: 'agent', agentId: 'agt_1' },
  authEpoch: 7,
  onNavigate: vi.fn(),
  onSignOut: vi.fn(),
};
const notice = "This agent's cloud computer was deleted. The conversation is kept read-only.";
const history = 'The repository is ready.';
const tick = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

afterEach(() => vi.useRealTimers());

async function show() {
  vi.useFakeTimers();
  const h = harness();
  const personal = parseAgent({
    ...WIRE_AGENT,
    id: 'agt_1',
    workspace: { ...WIRE_AGENT.workspace, id: 'wsp_1' },
    sandbox: { ...WIRE_AGENT.sandbox, id: 'sbx_1', status: 'retired' },
  });
  const sdk = createClient({ fetch: async () => Response.json({ items: [] }) });
  vi.spyOn(sdk.resourceAccess, 'effective').mockResolvedValue({
    capabilities: ['view_details', 'view_history'],
    owner: { kind: 'person', is_current_person: true },
    revalidate_at: null,
    policy_revision: 1,
  });
  const readAccessible = vi.spyOn(sdk.agents, 'readAccessible').mockResolvedValue(personal);
  const readSandbox = vi.fn(async () => ({ ...sandboxFixture('retired'), owner: 'alice' }));
  const readAgentTranscript = vi.fn(async () => AGENT_TRANSCRIPT);
  const client = {
    ...h.client,
    resourceViews: sdk,
    listSandboxes: async () => ({ items: [] }),
    readAgent: vi.fn(async () => agentDetail(personal)),
    readAgentTranscript,
    readSandbox,
  };
  const prepare = vi.spyOn(client.agentTransport!, 'prepareOpening');
  const assertNoRuntime = () => {
    for (const call of [
      prepare,
      h.eligibility,
      h.snapshot,
      h.head,
      h.listQueued,
      h.post,
      client.replayAgent,
      client.runAgent,
    ])
      expect(call).not.toHaveBeenCalled();
    expect(screen.queryByRole('textbox', { name: 'Message' })).toBeNull();
    expect(screen.queryByRole('button', { name: /^(Stop|Approve|Reject)/ })).toBeNull();
  };
  const draw = (route = props.route) => (
    <CmaClientProvider client={client}>
      <Console {...props} route={route} />
    </CmaClientProvider>
  );
  const view = await renderAgentRoute(() => renderWithQueryClient(draw()));
  await act(async () => {});
  return {
    ...view,
    draw,
    readAccessible,
    personal,
    readSandbox,
    readAgentTranscript,
    assertNoRuntime,
  };
}

function expectRetired() {
  expect(screen.getByRole('group', { name: 'Retired' })).toBeVisible();
  expect(screen.getByText(notice)).toBeVisible();
  expect(screen.getByText(history)).toBeVisible();
}

function expectWithdrawn() {
  expect(screen.queryByRole('group', { name: 'Retired' })).toBeNull();
  expect(screen.queryByText(notice)).toBeNull();
  expect(screen.queryByText(history)).toBeNull();
}

it.each([
  new ApiError(503, 'Unavailable'),
  new TransportError('Disconnected'),
  new TimeoutError(15_000),
])('keeps the Console retirement read-only within its existing proof after %s', async (failure) => {
  const h = await show();
  expectRetired();
  expect(h.readSandbox).toHaveBeenCalledOnce();
  h.readSandbox.mockRejectedValueOnce(failure);
  await tick(30_000);
  expect(h.readSandbox).toHaveBeenCalledTimes(2);
  expectRetired();
  expect(h.readAgentTranscript).toHaveBeenCalledOnce();
  h.assertNoRuntime();
  await tick(24_999);
  expectRetired();
  await tick(1);
  expectWithdrawn();
  h.assertNoRuntime();
  await tick(5000);
  expect(h.readSandbox).toHaveBeenCalledTimes(3);
  expectRetired();
  h.assertNoRuntime();
});

it.each([
  new ApiError(401, 'Refused'),
  new ApiError(403, 'Refused'),
  new ApiError(404, 'Refused'),
  new ApiError(410, 'Gone'),
])('withdraws the retired row and host on %s without reopening the runtime', async (failure) => {
  const h = await show();
  expectRetired();
  h.readSandbox.mockRejectedValueOnce(failure);
  await tick(30_000);
  expect(h.readSandbox).toHaveBeenCalledTimes(2);
  expectWithdrawn();
  expect(h.readAgentTranscript).toHaveBeenCalledOnce();
  h.assertNoRuntime();
});

it('loads a separate retired history for the next Agent in the same Sandbox', async () => {
  const h = await show();
  expectRetired();
  const nextId = 'agt_next';
  h.readAccessible.mockImplementation(async (id) =>
    id === nextId
      ? {
          ...h.personal,
          id: nextId,
          title: 'Next retired Agent',
          worktree: { ...h.personal.worktree, id: 'wkt_next', agent_id: nextId },
        }
      : h.personal,
  );
  h.readAgentTranscript.mockResolvedValueOnce({ ...AGENT_TRANSCRIPT, agentId: nextId, turns: [] });
  h.rerender(h.draw({ kind: 'agent', agentId: nextId }));
  expect(screen.queryByText(history)).toBeNull();
  await act(async () => {});
  expect(screen.getByRole('group', { name: 'Retired' })).toBeVisible();
  expect(screen.getByRole('heading', { name: 'Next retired Agent' })).toBeVisible();
  expect(screen.queryByText(history)).toBeNull();
  expect(h.readAgentTranscript).toHaveBeenLastCalledWith(
    nextId,
    expect.objectContaining({ cache: 'no-store' }),
  );
  h.assertNoRuntime();
});
