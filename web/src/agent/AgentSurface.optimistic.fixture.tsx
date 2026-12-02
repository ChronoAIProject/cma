import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { connectionClient, type ConnectionReport } from '../connections/client';
import { accessRequests } from './accessRequests';
import { tabStorage } from '../state/persisted';
import { AgentSurface } from './AgentSurface';
import { useAgentController } from './controller';
import { harness } from './transport/controller.fixture';

const connected: ConnectionReport = {
  owner: 'alice',
  ready: true,
  checked_at: '2026-10-15T00:00:00Z',
  services: [],
};
export function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: Error) => void;
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}
export function optimisticSetup() {
  beforeEach(() => {
    tabStorage().clear();
    vi.spyOn(connectionClient, 'check').mockResolvedValue(connected);
    vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
  });
  afterEach(() => {
    vi.restoreAllMocks();
    tabStorage().clear();
  });
}

export async function setup() {
  const h = harness();
  function Agent({ viewer = 'alice', agent = 'agt_1' }: { viewer?: string; agent?: string }) {
    const controller = useAgentController(h.client, agent, { viewerId: viewer });
    return (
      <CmaClientProvider client={h.client}>
        <AgentSurface
          agentId={agent}
          viewerId={viewer}
          lifecycleClient={h.client}
          controller={controller}
          detailsOpen={false}
          onDetailsOpenChange={() => {}}
          onNavigate={() => {}}
        />
      </CmaClientProvider>
    );
  }
  const view = render(<Agent />);
  await waitFor(() => expect(h.streaming).toBe(true));
  const field = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(field, { target: { value: 'Immediate local message' } });
  await waitFor(() => expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled());
  return { h, view, field, Agent };
}
export const click = () =>
  fireEvent.click(screen.getByRole('button', { name: /^(Send|Queue) message$/ }));
export const bubbles = (text: string) =>
  screen
    .getAllByRole('article', { name: 'You' })
    .filter((article) => within(article).queryByText(text) !== null);
