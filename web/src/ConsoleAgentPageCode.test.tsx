import { act, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeAll, expect, it, vi } from 'vitest';
import { createClient } from '@cma/client';
import { CmaClientProvider } from './api/context';
import { connectionClient } from './connections/client';
import { Console } from './Console';
import { AGENT_DETAIL, agentClient } from './test/agent';
import { WIRE_AGENT } from './test/rest';

const code = vi.hoisted(() => {
  let arrive!: () => void;
  const arrived = new Promise<void>((resolve) => {
    arrive = resolve;
  });
  return { arrive, arrived, request: vi.fn() };
});
vi.mock('./agent/AgentRoutes', async (load) => {
  code.request();
  await code.arrived;
  return load();
});
// The page code is ready, so that only its arrival decides when the page appears.
beforeAll(() => vi.importActual('./agent/AgentRoutes'));
afterEach(() => vi.restoreAllMocks());

it('loads the page code with the Agent, keeps one loading state and shows the page at once', async () => {
  const sdk = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async () =>
      Response.json({
        ...WIRE_AGENT,
        id: 'agt_1',
        workspace: { ...WIRE_AGENT.workspace, id: AGENT_DETAIL.workspace.id },
        sandbox: { ...WIRE_AGENT.sandbox, id: AGENT_DETAIL.sandbox.id },
      }),
  });
  vi.spyOn(sdk.resourceAccess, 'effective').mockResolvedValue({
    capabilities: ['view_details'],
    owner: { kind: 'person', is_current_person: true },
    policy_revision: 1,
    revalidate_at: new Date(Date.now() + 50_000).toISOString(),
  });
  const personal = await sdk.agents.readAccessible('agt_1');
  let authorize!: (value: typeof personal) => void;
  vi.spyOn(sdk.agents, 'readAccessible').mockReturnValue(
    new Promise((resolve) => {
      authorize = resolve;
    }),
  );
  const events = vi.fn(async () => ({ items: [] }));
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'owner',
    ready: true,
    checked_at: '2026-10-14T00:00:00Z',
    services: [],
  });
  render(
    <CmaClientProvider client={agentClient({ resourceViews: sdk, readAgentEvents: events })}>
      <Console
        user={{
          id: 'owner',
          handle: 'Owner',
          visitor: false,
          capabilities: ['use_own_sandboxes'],
        }}
        route={{ kind: 'agent', agentId: 'agt_1' }}
        onSignOut={vi.fn()}
        onNavigate={vi.fn()}
      />
    </CmaClientProvider>,
  );
  const opening = () => screen.getByRole('heading', { name: 'Opening task' });
  expect(opening()).toBeVisible();
  // The access read is still open, and the page code is already on its way.
  await waitFor(() => expect(code.request).toHaveBeenCalledOnce());

  // The event log is the last read of the Agent, so from here on only the page code is missing.
  await act(async () => authorize(personal));
  await waitFor(() => expect(events).toHaveBeenCalled());
  await act(async () => {});
  expect.soft(screen.queryByRole('heading', { name: 'Opening task' })).toBeVisible();
  expect.soft(screen.queryByText('Loading Agent')).not.toBeInTheDocument();

  // React holds back a page that waited in Suspense until 300 ms after its loading state appeared.
  // With the clock set back by a minute, such a page would stay away for the whole test.
  const now = performance.now();
  vi.spyOn(performance, 'now').mockReturnValue(now - 60_000);
  code.arrive();
  expect(await screen.findByRole('textbox', { name: 'Message' }, { timeout: 5000 })).toBeVisible();
  expect(screen.queryByRole('heading', { name: 'Opening task' })).not.toBeInTheDocument();
});
