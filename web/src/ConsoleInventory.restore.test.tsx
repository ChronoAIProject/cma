import { createClient } from '@cma/client';
import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { ConsoleInventory } from './ConsoleInventory';
import { CmaClientProvider } from './api/context';
import { AuthContextProvider } from './auth/context';
import type { AuthProvider } from './auth/types';
import { useResourceAuthority, useResourceRefusals } from './data/resourceQuery';
import { useSharedAgentList } from './data/resourceLists';
import { deferred } from './data/testing/deferred.test-support';
import { RouteNavigation } from './routing/RouteNavigation';
import { registerNavigationGuard, type NavigationConfirmation } from './routing/navigationGuard';
import { useAppRouter } from './routing/routes';
import { agentClient } from './test/agent';
import { renderWithQueryClient } from './test/query';
import * as downloads from './agent/saveDelivery';

const date = '2026-01-01T00:00:00Z';
const row = {
  agent_id: 'agent-c',
  title: 'Synthetic review',
  status: 'ready',
  creation_origin: 'manual',
  created_at: date,
  updated_at: date,
};

const selected = {
  status: 'ready',
  origin: 'manual',
  channel: 'active',
  cursors: ['agent-a', 'agent-b'],
};

function visit(path: string, extra: object = {}) {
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

function open(path = '/agents', state: object | null = visit(path)) {
  window.history.replaceState(state, '', path);
}

function mount({ viewer = 'viewer-a', sidebar = false } = {}) {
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

  function Router() {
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
        <button onClick={() => refusals.refuse(['agent', row.agent_id], refusals.beginRead(), 403)}>
          Withdraw fixture access
        </button>
        {sidebar ? <Sidebar /> : null}
        {active?.kind === 'inventory' ? (
          <ConsoleInventory
            client={client}
            route={active}
            onNavigate={navigate}
            onScope={scopeChange}
          />
        ) : null}
      </RouteNavigation>
    );
  }

  const mounted = renderWithQueryClient(
    <AuthContextProvider provider={auth}>
      <CmaClientProvider client={web}>
        <Router />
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

const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }));
async function pick(name: string, item: string) {
  click(name);
  fireEvent.click(await screen.findByRole('option', { name: item }));
}

const activeRead = {
  status: 'ready',
  creation_origin: 'manual',
  channel_active: 'true',
  cursor: 'agent-b',
  limit: '50',
};

afterEach(() => {
  sessionStorage.clear();
  localStorage.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it.each([
  ['/agents', {}],
  ['/shared/agents', { shared: 'true' }],
  ['/organizations/shared/agents', { organization: 'shared' }],
] as const)('starts at the saved page on %s', async (path, scope) => {
  open(path);
  const { requests, saved } = mount();
  await screen.findByRole('link', { name: row.title });
  expect(requests).toEqual([{ ...activeRead, ...scope }]);
  expect(screen.getByText('Page 3')).toBeVisible();
  expect(saved).not.toHaveBeenCalled();
  click('Previous');
  await screen.findByText('Page 2');
  expect(screen.getByText('No matching tasks')).toBeVisible();
  click('Next');
  await screen.findByText('Page 3');
  expect(requests.at(-1)).toEqual({ ...activeRead, ...scope });
  click('Previous');
  await screen.findByText('Page 2');
  click('Previous');
  await screen.findByText('Page 1');
  expect(requests.at(-1)).toEqual({
    status: 'ready',
    creation_origin: 'manual',
    channel_active: 'true',
    limit: '50',
    ...scope,
  });
});

it('keeps the verified filters when cursor history is broken', async () => {
  open('/agents', visit('/agents', { cursors: ['agent-b', 'agent-a'] }));
  const { requests } = mount();
  await screen.findByText('Page 1');
  expect(requests).toEqual([
    { status: 'ready', creation_origin: 'manual', channel_active: 'true', limit: '50' },
  ]);
});

it('isolates two same-path visits with different selections and equal third-page counts', async () => {
  open();
  const harness = mount();
  await screen.findByText('Page 3');
  const pages = (params: URLSearchParams) => {
    const cursor = params.get('cursor');
    const trigger = params.get('creation_origin') === 'trigger';
    const id = trigger ? 'trigger' : 'agent';
    const title = trigger ? 'Triggered review' : row.title;
    const item = { ...row, title };
    if (!cursor)
      return Response.json({ items: [{ ...item, agent_id: id + '-a' }], next: id + '-a' });
    if (cursor.endsWith('-a'))
      return Response.json({ items: [{ ...item, agent_id: id + '-b' }], next: id + '-b' });
    return Response.json({ items: [{ ...item, agent_id: id + '-c' }] });
  };
  harness.respondWith(pages);
  click('Fresh Personal');
  await screen.findByText('Page 1');
  for (const [name, value] of [
    ['Task status', 'Paused'],
    ['Creation origin', 'Created by Trigger'],
    ['Channel activity', 'Previously linked, now detached'],
  ] as const) {
    await pick(name, value);
    await screen.findByText('Page 1');
  }
  click('Next');
  await screen.findByText('Page 2');
  click('Next');
  await screen.findByText('Page 3');
  const secondRead = {
    status: 'paused',
    creation_origin: 'trigger',
    channel_active: 'false',
    channel_history: 'true',
    cursor: 'trigger-b',
    limit: '50',
  };
  expect(harness.requests.at(-1)).toEqual(secondRead);
  expect(screen.getByText('Showing 1 task on this page.')).toBeInTheDocument();
  expect(screen.getByRole('link', { name: 'Triggered review' })).toBeVisible();

  const beforeBack = harness.requests.length;
  window.history.back();
  await screen.findByRole('link', { name: row.title });
  expect(screen.queryByRole('link', { name: 'Triggered review' })).toBeNull();
  expect(screen.getByText('Page 3')).toBeVisible();
  expect(harness.requests.slice(beforeBack)).toEqual([activeRead]);
  const beforeForward = harness.requests.length;
  window.history.forward();
  await screen.findByRole('link', { name: 'Triggered review' });
  expect(screen.queryByRole('link', { name: row.title })).toBeNull();
  expect(screen.getByText('Page 3')).toBeVisible();
  expect(harness.requests.slice(beforeForward)).toEqual([secondRead]);

  const pending = deferred<Response>();
  harness.respondWith((params) =>
    params.get('cursor') === 'trigger-b' ? pending.promise : pages(params),
  );
  const beforeRefresh = harness.requests.length;
  click('Refresh');
  await waitFor(() => expect(harness.requests.slice(beforeRefresh)).toEqual([secondRead]));
  const beforeInterruptedBack = harness.requests.length;
  window.history.back();
  await screen.findByRole('link', { name: row.title });
  const checkpoint: unknown = window.history.state.inventoryVisit;
  await act(async () =>
    pending.resolve(
      Response.json({
        items: [{ ...row, agent_id: 'trigger-c', title: 'Late Trigger reply' }],
      }),
    ),
  );
  expect(harness.requests.slice(beforeInterruptedBack)).toEqual([activeRead]);
  expect(screen.getByRole('link', { name: row.title })).toBeVisible();
  expect(screen.queryByRole('link', { name: 'Late Trigger reply' })).toBeNull();
  expect(window.history.state.inventoryVisit).toEqual(checkpoint);

  harness.respondWith(pages);
  const beforeReturn = harness.requests.length;
  window.history.forward();
  await screen.findByRole('link', { name: 'Triggered review' });
  expect(harness.requests.slice(beforeReturn)).toEqual([secondRead]);
  harness.unmount();
  const reloaded = mount();
  reloaded.respondWith(pages);
  await screen.findByText('Page 3');
  expect(reloaded.requests).toEqual([secondRead]);
});

it('starts a fresh Personal entry only when navigation commits', async () => {
  open();
  const { requests, scopeChange } = mount();
  await screen.findByText('Page 3');
  let confirmation: NavigationConfirmation | undefined;
  const remove = registerNavigationGuard({
    leaves: () => true,
    showConfirmation: (next) => {
      confirmation = next;
    },
  });
  const checkpoint: unknown = window.history.state;
  try {
    click('Scope');
    fireEvent.click(await screen.findByRole('option', { name: 'Shared' }));
    expect(confirmation).toBeDefined();
    act(() => confirmation?.stay());
    expect(scopeChange).not.toHaveBeenCalled();
    expect(window.location.pathname).toBe('/agents');
    expect(window.history.state).toEqual(checkpoint);
    expect(screen.getByText('Page 3')).toBeVisible();
    expect(requests).toEqual([activeRead]);
  } finally {
    remove();
  }
  click('Fresh Personal');
  await screen.findByText('Page 1');
  expect(requests.at(-1)).toEqual({ limit: '50' });
  expect(window.history.state.inventoryVisit).toBeNull();
  await pick('Scope', 'Shared');
  await screen.findByRole('heading', { name: 'Shared tasks' });
  expect(scopeChange).toHaveBeenCalledExactlyOnceWith('shared');
  expect(requests.at(-1)).toEqual({ shared: 'true', limit: '50' });
});

it.each([
  ['Task status', 'All statuses', { creation_origin: 'manual', channel_active: 'true' }],
  ['Creation origin', 'Any source', { status: 'ready', channel_active: 'true' }],
  ['Channel activity', 'Any channel', { status: 'ready', creation_origin: 'manual' }],
] as const)(
  'resets page when clearing %s and keeps the other filters',
  async (label, option, filters) => {
    open();
    const harness = mount();
    await screen.findByText('Page 3');
    harness.respondWith(() => Response.json({ items: [] }));
    await pick(label, option);
    await screen.findByText('No matching tasks');
    expect(harness.requests.slice(1)).toEqual([{ ...filters, limit: '50' }]);
    click('Clear filters');
    await screen.findByText('No tasks');
    expect(harness.requests.slice(2)).toEqual([{ limit: '50' }]);
  },
);

it.each([
  ['/agents', 'active', { channel_active: 'true' }, {}, true],
  ['/agents', 'detached', { channel_active: 'false', channel_history: 'true' }, {}, false],
  ['/shared/agents', 'active', { channel_active: 'true' }, { shared: 'true' }, false],
  [
    '/organizations/shared/agents',
    'detached',
    { channel_active: 'false', channel_history: 'true' },
    { organization: 'shared' },
    false,
  ],
] as const)(
  'keeps %s %s options on warm and document-reloaded Usage close',
  async (path, channel, flags, scope, sidebar) => {
    open(path, visit(path, { channel }));
    const first = mount({ sidebar });
    await screen.findByText('Page 3');
    const options = {
      status: 'ready',
      creation_origin: 'manual',
      cursor: 'agent-b',
      limit: '50',
      ...flags,
      ...scope,
    };
    const mainReads = (requests: typeof first.requests) =>
      sidebar ? requests.filter((r) => r.shared !== 'true') : requests;
    expect(mainReads(first.requests)).toEqual([options]);
    click('Open Usage');
    expect(window.location.pathname).toBe('/usage');
    const beforeClose = mainReads(first.requests).length;
    click('Close Usage');
    await waitFor(() => expect(window.location.pathname).toBe(path));
    expect(screen.getByText('Page 3')).toBeVisible();
    for (const read of mainReads(first.requests).slice(beforeClose)) expect(read).toEqual(options);
    click('Open Usage');
    first.unmount();
    const reloaded = mount({ sidebar });
    await screen.findByText('Verified fixture viewer');
    if (sidebar)
      await waitFor(() => expect(reloaded.requests).toEqual([{ shared: 'true', limit: '50' }]));
    expect(mainReads(reloaded.requests)).toEqual([]);
    expect(screen.queryByText('Page 3')).toBeNull();
    click('Close Usage');
    await screen.findByText('Page 3');
    expect(mainReads(reloaded.requests)).toEqual([options]);
  },
);

it('keeps the same request after a 400 until the reader explicitly retries', async () => {
  vi.useFakeTimers();
  open();
  const harness = mount();
  harness.respondWith(() => Response.json({ code: 'invalid_instance_query' }, { status: 400 }));
  await act(async () => vi.advanceTimersByTimeAsync(0));
  expect(screen.getByRole('alert')).toHaveTextContent('Couldn’t load tasks');
  expect(harness.requests).toEqual([activeRead]);
  await act(async () => vi.advanceTimersByTimeAsync(31_000));
  expect(screen.getAllByRole('alert')).toHaveLength(1);
  expect(harness.requests).toEqual([activeRead]);
  await act(async () => click('Try again'));
  expect(harness.requests).toEqual([activeRead, activeRead]);
  expect(window.history.state.inventoryVisit).toEqual(visit('/agents').inventoryVisit);
});

it.each([
  ['viewer-b', null],
  ['viewer-a', '11111111-1111-4111-8111-111111111111'],
] as const)(
  'starts clean for viewer %s with sign-out generation %s',
  async (viewer, generation) => {
    open();
    if (generation) localStorage.setItem('cma.auth.sign-out', generation);
    const { requests, saved } = mount({ viewer });
    await screen.findByText('Page 1');
    expect(requests).toEqual([{ limit: '50' }]);
    expect(saved).not.toHaveBeenCalled();
  },
);

it('does not persist local paging after the tab owner disappears', async () => {
  open('/agents', null);
  const { requests } = mount();
  await screen.findByText('Page 1');
  sessionStorage.removeItem('cma:task-viewer');
  click('Next');
  await screen.findByText('Page 2');
  expect(requests.at(-1)).toEqual({ cursor: 'agent-a', limit: '50' });
  expect(window.history.state.inventoryVisit).toBeUndefined();
});

it('shows a fresh page with a null owner and leaves controls live if history rejects a save', async () => {
  open('/agents', visit('/agents', { scope: { owner: null, signOutNotice: null } }));
  const getItem = Storage.prototype.getItem;
  const storage = vi.spyOn(Storage.prototype, 'getItem').mockImplementation(function (
    this: Storage,
    key: string,
  ) {
    return key === 'cma:task-viewer' ? null : getItem.call(this, key);
  });
  const harness = mount();
  await screen.findByText('Page 1');
  const before: unknown = window.history.state.inventoryVisit;
  click('Next');
  await screen.findByText('Page 2');
  expect(window.history.state.inventoryVisit).toEqual(before);
  expect(harness.requests).toEqual([{ limit: '50' }, { cursor: 'agent-a', limit: '50' }]);
  storage.mockRestore();
  harness.unmount();
  open('/agents', null);
  mount();
  await screen.findByText('Page 1');
  vi.spyOn(history, 'replaceState').mockImplementation(() => {
    throw new DOMException('Fixture refused the save');
  });
  const warning = vi.spyOn(console, 'warn').mockImplementation(() => {});
  click('Next');
  await screen.findByText('Page 2');
  expect(warning).toHaveBeenCalledWith('Could not save the Agent inventory visit.');
  expect(window.history.state.inventoryVisit).toBeUndefined();
});

it('keeps a withdrawn row, count and export out of a delayed result', async () => {
  open();
  const harness = mount();
  await screen.findByRole('link', { name: row.title });
  expect(screen.getByRole('button', { name: 'Export this page' })).toBeVisible();
  expect(screen.getByText('Showing 1 task on this page.')).toBeInTheDocument();
  const held = deferred<Response>();
  harness.respondWith(() => held.promise);
  click('Refresh');
  await waitFor(() => expect(harness.requests).toHaveLength(2));
  click('Withdraw fixture access');
  await act(async () => held.resolve(Response.json({ items: [row] })));
  await waitFor(() => {
    expect(screen.queryByRole('link', { name: row.title })).toBeNull();
    expect(screen.queryByText('Showing 1 task on this page.')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Export this page' })).toBeNull();
  });
  expect(harness.saved).not.toHaveBeenCalled();
});
