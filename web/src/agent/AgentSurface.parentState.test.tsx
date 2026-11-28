import '../test/connectedAccounts';
import { act, render, screen, waitFor, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, agentClient } from '../test/agent';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { ActiveAgentSurface } from './ActiveAgentSurface';
import { controller } from './AgentSurface.fixture';
import { AgentSurface } from './AgentSurface';
import { useAgentController } from './controller';
import { conversationFromTranscript } from './conversation';

vi.mock('@novnc/novnc', () => ({
  default: class extends EventTarget {
    disconnect() {}
  },
}));

const activeTranscript = {
  ...AGENT_TRANSCRIPT,
  turns: AGENT_TRANSCRIPT.turns.map((turn) => ({ ...turn, outcome: { type: 'active' as const } })),
};

function ownerSurfaceProps(client: ReturnType<typeof agentClient>) {
  return {
    agentId: AGENT_DETAIL.id,
    viewerId: 'owner',
    lifecycleClient: client,
    accessAuthorized: true,
    firstSendContext: { authEpoch: 1, visible: true },
    detailsOpen: false,
    onDetailsOpenChange: vi.fn(),
    onNavigate: vi.fn(),
  };
}

function parentObservation(
  status: 'active' | 'paused',
  stale = false,
  id = AGENT_DETAIL.sandbox.id,
) {
  return { sandbox: { ...sandboxFixture(status), id, owner: 'owner' }, stale };
}

it.each([
  ['missing observation', 'paused', undefined, 'Paused', false],
  ['stale active observation', 'paused', parentObservation('active', true), 'Paused', false],
  [
    'fresh observation of another Sandbox',
    'paused',
    parentObservation('active', false, 'sbx_other'),
    'Paused',
    false,
  ],
  ['fresh active observation', 'paused', parentObservation('active'), 'Ready', true],
  ['fresh paused observation', 'active', parentObservation('paused'), 'Paused', false],
  ['active detail with no observation', 'active', undefined, 'Ready', true],
  ['pausing detail with no observation', 'pausing', undefined, 'Pausing', false],
] as const)(
  'uses one parent state for the header, current-turn artwork and activity card with %s',
  async (_name, parentStatus, progressObservation, label, showArtwork) => {
    const detail = { ...AGENT_DETAIL, sandbox: { ...AGENT_DETAIL.sandbox, status: parentStatus } };
    const client = agentClient();
    const model = controller(
      {
        status: 'ready',
        detail,
        workspace: workspaceFixture(),
        conversation: conversationFromTranscript(activeTranscript),
      },
      undefined,
      { progressObservation },
    );
    const { container } = render(
      <CmaClientProvider client={client}>
        <ActiveAgentSurface {...ownerSurfaceProps(client)} controller={model} />
      </CmaClientProvider>,
    );

    const header = within(screen.getByRole('banner'));
    expect(await header.findByText(label, { exact: true })).toBeVisible();
    expect(Boolean(container.querySelector('.turn-activity .agent-mascot'))).toBe(showArtwork);
    const activity = screen.queryByRole('region', { name: 'Agent activity' });
    if (showArtwork) {
      expect(activity).toBeVisible();
    } else {
      expect(activity).not.toBeInTheDocument();
    }
    const thinking = screen.getByRole('region', { name: 'What the agent is working through' });
    expect(thinking.querySelector('.agent-mascot')).toBeNull();
    expect(within(thinking).getByText(/Still waiting for this turn to finish/)).toBeVisible();
    expect(thinking.querySelector('.thinking__elapsed')).toBeVisible();
    if (!showArtwork) expect(within(thinking).getByText('Thinking')).toBeVisible();
  },
);

it('keeps a paused Agent consistent while the first parent read is pending', async () => {
  const paused = parentObservation('paused').sandbox;
  let releaseParent: (sandbox: typeof paused) => void = () => {
    throw new Error('The first parent read did not start');
  };
  const readSandbox = vi.fn(
    () =>
      new Promise<typeof paused>((resolve) => {
        releaseParent = resolve;
      }),
  );
  const client = agentClient({
    readAgent: async () => ({
      ...AGENT_DETAIL,
      sandbox: { ...AGENT_DETAIL.sandbox, status: 'paused' },
    }),
    readAgentTranscript: async () => activeTranscript,
    readSandbox,
  });
  const surface = ownerSurfaceProps(client);
  let model: ReturnType<typeof useAgentController> | undefined;
  function Agent() {
    const current = useAgentController(client, surface.agentId, { viewerId: surface.viewerId });
    model = current;
    return <AgentSurface {...surface} controller={current} />;
  }

  const { container } = render(
    <CmaClientProvider client={client}>
      <Agent />
    </CmaClientProvider>,
  );
  expect(await screen.findByText('The repository is ready.')).toBeVisible();
  await waitFor(() => expect(readSandbox).toHaveBeenCalledWith(paused.id, expect.anything()));
  expect(model?.state).toMatchObject({ status: 'ready', conversation: { activeRunId: '1' } });
  expect(model?.progressObservation).toBeUndefined();
  const expectPaused = () => {
    expect(within(screen.getByRole('banner')).getByText('Paused', { exact: true })).toBeVisible();
    expect(container.querySelector('.turn-activity')).toBeNull();
    expect(screen.queryByRole('region', { name: 'Agent activity' })).not.toBeInTheDocument();
    const thinking = screen.getByRole('region', { name: 'What the agent is working through' });
    expect(thinking.querySelector('.agent-mascot')).toBeNull();
    expect(within(thinking).getByText(/Still waiting for this turn to finish/)).toBeVisible();
    expect(thinking.querySelector('.thinking__elapsed')).toBeVisible();
  };
  expectPaused();
  expect(model?.inputAvailability.allowed).toBe(false);

  await act(async () => releaseParent(paused));
  await waitFor(() =>
    expect(model?.progressObservation).toMatchObject({
      sandbox: { id: paused.id, status: 'paused' },
      stale: false,
    }),
  );
  expectPaused();
  expect(model?.inputAvailability.allowed).toBe(true);
  expect(screen.getByText('The repository is ready.')).toBeVisible();
});
