import { screen, within } from '@testing-library/react';
import type { AgentEnvironment } from '@cma/client';
import { vi } from 'vitest';
import { AgentSidePanel, type AgentPanel } from './AgentSidePanel';
import { CmaClientProvider } from '../api/context';
import type { ReadOptions } from '../api/client';
import { agentClient, AGENT_DETAIL } from '../test/agent';
import { ArtifactPublicationScope } from '../resources/artifactRecovery';
import { AgentComputerObservation } from './environment/observation';

export const unavailable = {
  state: 'unsupported' as const,
  writable: false,
  reason: 'unsupported',
  scope: 'agent',
};
export const environment: AgentEnvironment = {
  agent_id: 'agt_1',
  policy_revision: 1,
  revalidate_at: null,
  runtime_incarnation: null,
  replay: unavailable,
  files: unavailable,
  browser: unavailable,
  control: unavailable,
  operation_output: unavailable,
};
export const available = { ...unavailable, state: 'available' as const, writable: true };
export function files(read: (agentId: string, options?: ReadOptions) => Promise<AgentEnvironment>) {
  return {
    environment: vi.fn(read),
    list: vi.fn(async () => []),
    read: vi.fn(),
    download: vi.fn(),
    write: vi.fn(),
    remove: vi.fn(),
  };
}
export function panel(
  client: ReturnType<typeof agentClient>,
  tab: AgentPanel = 'files',
  shared = false,
  { viewerId = 'owner-a', agentId = 'agt_1', runtimeVersion = 'runtime-a' } = {},
) {
  const observation = new AgentComputerObservation({
    client,
    subject: viewerId,
    agentId,
  });
  observation.publish([
    {
      id: 'command',
      runId: '1',
      title: 'printf capability-proof',
      kind: 'execute',
      status: 'completed',
      output: { text: 'capability-proof', truncated: false },
    },
  ]);
  return (
    <CmaClientProvider client={client}>
      <AgentSidePanel
        agentId={agentId}
        shared={shared}
        viewerId={viewerId}
        observation={observation}
        panel={tab}
        detail={{ ...AGENT_DETAIL, id: agentId, desktop: false }}
        resourceAvailability={{ state: 'live', runtimeVersion }}
        onClose={vi.fn()}
        onAccessChanged={vi.fn()}
        publicationScope={new ArtifactPublicationScope()}
      />
    </CmaClientProvider>
  );
}
export const currentTab = () => within(screen.getByRole('tabpanel'));
