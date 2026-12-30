import { createClient } from '@cma/client';
import { fireEvent, screen } from '@testing-library/react';
import { expect, vi } from 'vitest';
import { useState } from 'react';
import { ConsoleInventory } from './ConsoleInventory';
import { CmaClientProvider } from './api/context';
import { AuthContextProvider } from './auth/context';
import { tabCleanup } from './tabCleanup';
import type { AuthProvider } from './auth/types';
import { useResourceAuthority, useResourceRefusals } from './data/resourceQuery';
import { useSharedAgentList } from './data/resourceLists';
import { RouteNavigation } from './routing/RouteNavigation';
import { QueryIdentityReady } from './data/queryIdentity';
import { QueryIdentityProvider } from './data/QueryIdentityProvider';
import { useAppRouter } from './routing/routes';
import { agentClient } from './test/agent';
import { renderWithQueryClient } from './test/query';
import * as downloads from './agent/saveDelivery';

const date = '2026-01-01T00:00:00Z';
export const row = {
  agent_id: 'agent-c',
  title: 'Synthetic review',
  status: 'ready',
  creation_origin: 'manual',
  created_at: date,
  updated_at: date,
};

export const selected = {
  status: 'ready',
  origin: 'manual',
  channel: 'active',
  cursors: ['agent-a', 'agent-b'],
};

export function visit(path: string, extra: object = {}) {
  return {
    inventoryVisit: {
      version: 1,
      path,
      scope: { owner: 'viewer-a', signOutNotice: null },
      ...selected,
      ...extra,
    },
  };
}

export function open(path = '/agents', state: object | null = visit(path)) {
  window.history.replaceState(state, '', path);
}

export function mount({ viewer = 'viewer-a', sidebar = false } = {}) {
  const requests: Record<string, string>[] = [];
  const scopeChange = vi.fn();
  const saved = vi.spyOn(downloads, 'saveAgentDownload');
  let reply = (params: URLSearchParams): Response | Promise<Response> => {
    if (params.get('cursor') === 'agent-a') return Response.json({ items: [], next: 'agent-b' });
    if (params.get('cursor') === 'agent-b') return Response.json({ items: [row] });
    return Response.json({ items: [{ ...row, agent_id: 'agent-a' }], next: 'agent-a' });
  };
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input, init) => {
      const url = new URL(String(input));
      expect(init?.method ?? 'GET').toBe('GET');
      if (url.pathname.endsWith('/agents/provenance')) {
        requests.push(Object.fromEntries(url.searchParams));
        if (sidebar && url.searchParams.get('shared') === 'true')
          return Response.json({ items: [] });
        return reply(url.searchParams);
      }
      if (url.pathname.endsWith('/organizations'))
        return Response.json({ items: [{ id: 'shared', display_name: 'Example organization' }] });
      if (url.pathname.includes('/resource-access/'))
        return Response.json({
          owner: { kind: 'person', is_current_person: true },
          capabilities: ['view_details'],
          revalidate_at: null,
          policy_revision: 1,
        });
      throw new Error('Unexpected fixture request.');
    },
  });
  const web = agentClient({ resourceViews: client });
  const auth: AuthProvider = {
    current: async () => ({
      status: 'authenticated',
      user: { id: viewer, handle: 'Example', visitor: false, capabilities: ['use_own_sandboxes'] },
    }),
    signIn: vi.fn(),
    signOut: vi.fn(),
  };

  function Sidebar() {
    useSharedAgentList(client, undefined, undefined, true, 'all');
    return null;
  }

  function Router({ consoleVersion }: { readonly consoleVersion: number }) {
    const { route, backgroundRoute, navigate, closeUsage } = useAppRouter();
    const active = route.kind === 'usage' ? backgroundRoute : route;
    const refusals = useResourceRefusals(client);
    const authority = useResourceAuthority();
    return (
      <RouteNavigation route={route} backgroundRoute={backgroundRoute}>
        {authority.enabled && <span>Verified fixture viewer</span>}
        <button onClick={() => navigate({ kind: 'inventory' })}>Fresh Personal</button>
        <button onClick={() => navigate({ kind: 'usage' })}>Open Usage</button>
        <button onClick={closeUsage}>Close Usage</button>
        <button onClick={() => navigate({ kind: 'inventory', shared: true }, { replace: true })}>
          Replace with Shared
        </button>
        <button onClick={() => navigate({ kind: 'usage' }, { replace: true })}>
          Replace with Usage
        </button>
        <button onClick={() => refusals.refuse(['agent', row.agent_id], refusals.beginRead(), 403)}>
          Withdraw fixture access
        </button>
        {sidebar ? <Sidebar /> : null}
        {active?.kind === 'inventory' ? (
          <ConsoleInventory
            key={consoleVersion}
            client={client}
            route={active}
            onNavigate={navigate}
            onScope={scopeChange}
          />
        ) : null}
      </RouteNavigation>
    );
  }

  function Fixture() {
    const [epoch, setEpoch] = useState(0);
    const [ready, setReady] = useState(true);
    const [consoleVersion, setConsoleVersion] = useState(0);
    return (
      <QueryIdentityReady value={ready}>
        <QueryIdentityProvider epoch={epoch}>
          <button onClick={() => setEpoch(epoch + 1)}>Change epoch</button>
          <button onClick={() => setConsoleVersion(consoleVersion + 1)}>Remount Console</button>
          <button onClick={() => setReady(false)}>Pause authority</button>
          <button onClick={() => setReady(true)}>Resume authority</button>
          <Router consoleVersion={consoleVersion} />
        </QueryIdentityProvider>
      </QueryIdentityReady>
    );
  }

  const mounted = renderWithQueryClient(
    <AuthContextProvider tabCleanup={tabCleanup} provider={auth}>
      <CmaClientProvider client={web}>
        <Fixture />
      </CmaClientProvider>
    </AuthContextProvider>,
  );
  return {
    ...mounted,
    requests,
    scopeChange,
    saved,
    respondWith: (next: typeof reply) => {
      reply = next;
    },
  };
}

export const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }));
export async function pick(name: string, item: string) {
  click(name);
  fireEvent.click(await screen.findByRole('option', { name: item }));
}

export const activeRead = {
  status: 'ready',
  creation_origin: 'manual',
  channel_active: 'true',
  cursor: 'agent-b',
  limit: '50',
};
