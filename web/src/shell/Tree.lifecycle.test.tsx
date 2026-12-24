import '../test/connectedAccounts';
import { useState } from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import type { SandboxDetail } from '../api/types';
import { AgentSurface } from '../agent/AgentSurface';
import { useAgentController } from '../agent/controller';
import { olderProtocol } from '../agent/olderProtocol.fixture';
import type { AppRoute } from '../routing/routes';
import { agentClient } from '../test/agent';
import { expandTreeFixtures, sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { Tree } from './Tree';

beforeEach(() => sessionStorage.clear());
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it.each(['minimum', 'maximum', 'changing'] as const)(
  'opens retained history during pause and preserves its route and draft through resume without sending early with %s jitter',
  async (jitter) => {
    vi.useFakeTimers();
    const random = vi.spyOn(Math, 'random').mockReturnValue(jitter === 'minimum' ? 0 : 0.999);
    if (jitter === 'changing')
      random.mockReturnValueOnce(0).mockReturnValueOnce(0).mockReturnValueOnce(0);
    const transition = (
      status: 'pausing' | 'reviving' | 'active',
      opKind: 'pause_sandbox' | 'revive_sandbox',
    ): SandboxDetail => ({
      ...sandboxFixture(status),
      lifecycle: {
        pause: { allowed: false, reason: 'work_in_progress' },
        revive: { allowed: false, reason: 'work_in_progress' },
        operation: { opId: opKind, opKind, phase: 'executing' },
      },
    });
    let sandbox = transition('pausing', 'pause_sandbox');
    const runAgent = vi.fn().mockResolvedValue(undefined);
    const readSandbox = vi.fn(async () => sandbox);
    const client = agentClient({ ...olderProtocol(), readSandbox, runAgent });
    const readHistory = vi.spyOn(client, 'readAgentTranscript');
    const observeNext = async (withinMs: number) => {
      const previous = readSandbox.mock.calls.length;
      for (
        let elapsed = 0;
        elapsed < withinMs && readSandbox.mock.calls.length === previous;
        elapsed += 100
      )
        await act(() => vi.advanceTimersByTimeAsync(100));
      expect(readSandbox.mock.calls.length).toBeGreaterThan(previous);
    };
    function App({ current }: { readonly current: SandboxDetail }) {
      const [route, navigate] = useState<AppRoute>({ kind: 'home' });
      const controller = useAgentController(
        client,
        route.kind === 'agent' ? route.agentId : undefined,
        { viewerId: 'alice' },
      );
      return (
        <>
          <Tree
            viewerId="lifecycle-viewer"
            items={[{ sandbox: current, workspaces: [workspaceFixture()] }]}
            route={route}
            permissions={{
              createWorkspace: false,
              createAgent: false,
              pauseSandbox: false,
              deleteSandbox: false,
              removeWorkspace: false,
              stopAgent: false,
              deleteAgent: false,
              exportHistory: false,
            }}
            onNavigate={navigate}
            onAction={vi.fn()}
          />
          {route.kind === 'agent' ? (
            <AgentSurface
              agentId={route.agentId}
              controller={controller}

              onNavigate={navigate}
            />
          ) : null}
        </>
      );
    }
    const draw = () => (
      <CmaClientProvider client={client}>
        <App current={sandbox} />
      </CmaClientProvider>
    );
    expandTreeFixtures('lifecycle-viewer', ['group:paused', 'sandbox:sbx_1']);
    const view = render(draw());
    const link = screen.getByRole('link', { name: /Agent one/ });
    expect(link).toHaveAttribute('href', '/agents/agt_1');
    expect(link).toHaveTextContent('Pausing');
    fireEvent.click(link);
    await act(() => vi.advanceTimersByTimeAsync(0));
    const draft = screen.getByRole('textbox', { name: 'Message' });
    fireEvent.change(draft, { target: { value: 'Keep this draft until resume finishes' } });

    for (const next of [
      sandbox,
      sandboxFixture('paused'),
      transition('reviving', 'revive_sandbox'),
      transition('active', 'revive_sandbox'),
    ]) {
      // The last accepted sample owns the deadline until the next observation.
      await act(() => vi.advanceTimersByTimeAsync(15000));
      const withinMs = sandbox.lifecycle?.operation ? 15000 : 60000;
      sandbox = next;
      view.rerender(draw());
      await observeNext(withinMs);
      expect(screen.getByRole('link', { name: /Agent one/ })).toHaveAttribute(
        'aria-current',
        'page',
      );
      expect(screen.getAllByText('The repository is ready.')).toHaveLength(1);
      expect(draft).toHaveValue('Keep this draft until resume finishes');
      expect(screen.queryByRole('region', { name: 'Sandbox progress' })).not.toBeInTheDocument();
      if (sandbox.lifecycle?.operation) {
        expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
        fireEvent.keyDown(draft, { key: 'Enter' });
        fireEvent.submit(screen.getByRole('form', { name: 'Message Agent' }));
        expect(runAgent).not.toHaveBeenCalled();
      }
    }
    sandbox = sandboxFixture('active');
    view.rerender(draw());
    await observeNext(15000);
    expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
    expect(readHistory).toHaveBeenCalledOnce();
    expect(runAgent).not.toHaveBeenCalled();
  },
);
