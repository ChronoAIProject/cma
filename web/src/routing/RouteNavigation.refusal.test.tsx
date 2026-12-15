import { createClient, ApiError } from '@cma/client';
import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { useState } from 'react';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider, CmaReadScope, useCmaClient } from '../api/context';
import { coalesceDetailReads } from '../api/detailReads';
import { useResourceQuery } from '../data/resourceQuery';
import { agentClient } from '../test/agent';
import { renderWithQueryClient } from '../test/query';
import { RouteBoundary } from './RouteBoundary';
import { RouteNavigation } from './RouteNavigation';
import type { AppRoute } from './routes';

it.each([
  ['sandbox-detail', { kind: 'sandbox', sandboxId: 'point' }, 404],
  ['workspace-hierarchy', { kind: 'workspace', workspaceId: 'point' }, 403],
  ['agent-detail', { kind: 'agent', agentId: 'point' }, 410],
] as const)(
  'withdraws the active title and live announcement for %s',
  async (family, destination, status) => {
    const sdk = createClient({ baseUrl: 'https://fixture.invalid' });
    const client = agentClient({ resourceViews: sdk });
    const wrapped = coalesceDetailReads(
      agentClient({ resourceViews: new Proxy(sdk, {}) }),
      undefined,
      client,
    ).client;
    const name = 'Protected fixture name';
    const value = { detail: { workspaces: [], worktrees: [], agents: [] } };
    const read = vi
      .fn()
      .mockResolvedValueOnce({ value })
      .mockRejectedValue(new ApiError(status, 'Access lost'));
    const Reader = () => {
      const resource = useResourceQuery(useCmaClient().resourceViews, {
        key: [family, 'point'],
        read,
      });
      return (
        <>
          <button onClick={resource.reload}>Check access</button>
          {resource.state.status !== 'loading' && (
            <h1>{resource.state.status === 'ready' ? name : 'Access unavailable'}</h1>
          )}
        </>
      );
    };
    const Fixture = () => {
      const [route, setRoute] = useState<AppRoute>({ kind: 'agent_manager' });
      return (
        <CmaClientProvider client={client}>
          <RouteNavigation route={route}>
            <button onClick={() => setRoute(destination)}>Open resource</button>
            <main>
              <CmaReadScope client={wrapped}>
                <RouteBoundary route={route}>
                  {route.kind === 'agent_manager' ? <h1>Overview</h1> : <Reader />}
                </RouteBoundary>
              </CmaReadScope>
            </main>
          </RouteNavigation>
        </CmaClientProvider>
      );
    };
    const { container } = renderWithQueryClient(<Fixture />);
    fireEvent.click(screen.getByRole('button', { name: 'Open resource' }));
    const heading = await screen.findByRole('heading', { name });
    const announcement = container.querySelector('[data-route-announcement]');
    await waitFor(() => expect(announcement).toHaveTextContent(name));
    expect(document.title).toContain(name);
    expect(heading).toHaveFocus();
    const retry = screen.getByRole('button', { name: 'Check access' });
    act(() => retry.focus());
    fireEvent.click(retry);
    await screen.findByRole('heading', { name: 'Access unavailable' });
    expect(announcement).toBeEmptyDOMElement();
    expect(container.innerHTML).not.toContain(name);
    expect(document.title).not.toContain(name);
    expect(retry).toHaveFocus();
  },
);
