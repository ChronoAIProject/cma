import { ApiError, createClient, TimeoutError, TransportError } from '@cma/client';
import { focusManager, onlineManager, QueryClientProvider } from '@tanstack/react-query';
import { act, fireEvent, render, renderHook, screen, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { unavailableClient } from '../api/client';
import { coalesceDetailReads } from '../api/detailReads';
import { AgentInventory } from '../resources/AgentInventory';
import { WIRE_AGENT } from '../test/rest';
import { createQueryClient } from './queryClient';
import { QueryAuthorityEpoch } from './queryIdentity';
import { useAgentInventoryList } from './resourceLists';
import { resourceScopeId, useResourceQuery } from './resourceQuery';
import { resourceRefusals, type ResourcePoint } from './resourceRefusal';
import { deferred } from './testing/deferred.test-support';

const auth = vi.hoisted(() => ({ subject: 'viewer' as string | undefined }));
vi.mock('../auth/context', async (original) => ({
  ...(await original<typeof import('../auth/context')>()),
  useAuthenticatedSubject: () => auth.subject,
}));

const at = '2026-12-01T00:00:00Z';
const ids = ['agent-a', 'agent-b', 'agent-c', 'agent-d', 'agent-e', 'agent-f'];
const rows = ids.map((id) => ({
  agent_id: id,
  title: `Fixture ${id}`,
  status: 'ready' as const,
  creation_origin: 'manual' as const,
  created_at: at,
  updated_at: at,
}));
const allowed = { capabilities: ['view_details'], revalidate_at: null, policy_revision: 1 };
const detail = (id = ids[0]!) => ({
  id,
  access: 'shared' as const,
  status: 'ready' as const,
  created_at: at,
  updated_at: at,
});

afterEach(() => {
  auth.subject = 'viewer';
  focusManager.setFocused(undefined);
  onlineManager.setOnline(true);
  vi.restoreAllMocks();
});

function fixture(initialRows = rows.slice(0, 1)) {
  const cache = createQueryClient();
  const fetch = vi.fn();
  const sdk = createClient({ fetch });
  const list = vi
    .spyOn(sdk.agents, 'provenanceInventory')
    .mockResolvedValue({ items: initialRows });
  const read = vi.spyOn(sdk.agents, 'readAccessible').mockImplementation(async (id) => detail(id));
  const access = vi.spyOn(sdk.resourceAccess, 'effective').mockResolvedValue(allowed);
  const visible = vi.fn(() => true);
  const scope = (epoch = 0, viewer = auth.subject ?? 'standalone', source = sdk, client = cache) =>
    resourceRefusals(client, viewer, epoch, resourceScopeId(source));
  const point = (id = ids[0]!): ResourcePoint => ['agent', id];
  const deny = (target = point(), status = 404, store = scope()) =>
    store.refuse(target, store.beginRead(), status);
  const Wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={cache}>{children}</QueryClientProvider>
  );
  const mount = (shared = false, wrapper = Wrapper) =>
    renderHook(
      ({ cursor, status }: { cursor?: string; status?: 'ready' | 'paused' }) =>
        useAgentInventoryList(sdk, { cursor, status, shared, limit: 50 }, cursor, visible),
      { wrapper, initialProps: {} },
    );
  return { cache, fetch, sdk, list, read, access, visible, scope, point, deny, Wrapper, mount };
}

function expectMasked(state: ReturnType<typeof useAgentInventoryList>['state']) {
  expect(state).toMatchObject({ status: 'ready', value: { items: [] } });
}

it('restores a re-granted Agent through the real Inventory control and SDK', async () => {
  const cache = createQueryClient();
  const target = rows[0]!;
  const available = rows[1]!;
  const held = deferred<Response>();
  const readDetail = vi.fn(() => held.promise);
  const fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    expect(init?.method ?? 'GET').toBe('GET');
    const path = new URL(String(input)).pathname;
    if (path.endsWith('/organizations')) return Response.json({ items: [] });
    if (path.endsWith('/agents/provenance')) return Response.json({ items: [target, available] });
    if (
      path.endsWith(`/resource-access/agent/${target.agent_id}`) ||
      path.endsWith(`/resource-access/agent/${available.agent_id}`)
    )
      return Response.json(allowed);
    if (path.endsWith(`/agents/${target.agent_id}`)) return readDetail();
    throw new Error('Unexpected fixture endpoint.');
  });
  const client = createClient({ baseUrl: 'https://fixture.invalid', fetch });
  const scope = resourceRefusals(cache, 'viewer', 0, resourceScopeId(client));
  scope.refuse(['agent', target.agent_id], scope.beginRead(), 404);
  render(
    <QueryClientProvider client={cache}>
      <AgentInventory client={client} onNavigate={vi.fn()} />
    </QueryClientProvider>,
  );
  await screen.findByRole('link', { name: available.title });
  expect(readDetail).not.toHaveBeenCalled();
  const refresh = screen.getByRole('button', { name: 'Refresh' });
  refresh.focus();
  fireEvent.click(refresh);
  await waitFor(() => expect(readDetail).toHaveBeenCalledOnce());
  expect(document.body).not.toHaveTextContent(target.title);
  expect(refresh).toHaveFocus();
  await act(async () =>
    held.resolve(Response.json({ ...WIRE_AGENT, id: target.agent_id, title: target.title })),
  );
  await screen.findByRole('link', { name: target.title });
  expect(refresh).toHaveFocus();
});

it('uses only an explicit fresh page, waits for shared proof and refreshes the masked projection', async () => {
  const f = fixture();
  f.deny();
  const proof = deferred<typeof allowed>();
  f.access.mockReturnValueOnce(proof.promise);
  const automatic = f.mount();
  await waitFor(() => expectMasked(automatic.result.current.state));
  act(() => automatic.result.current.reload());
  await waitFor(() => expect(f.list).toHaveBeenCalledTimes(2));
  automatic.unmount();
  const view = f.mount();
  await waitFor(() => expectMasked(view.result.current.state));
  expect(f.read).not.toHaveBeenCalled();
  const count = f.list.mock.calls.length;
  act(() => {
    expect(view.result.current.refreshExplicitly()).toBe(true);
    expect(view.result.current.refreshExplicitly()).toBe(false);
  });
  await waitFor(() => expect(f.access).toHaveBeenCalledOnce());
  expect(f.list).toHaveBeenCalledTimes(count + 1);
  expect(f.read).toHaveBeenCalledOnce();
  expectMasked(view.result.current.state);
  expect(view.result.current.refreshMessage).not.toContain(ids[0]);
  await act(async () => proof.resolve(allowed));
  await waitFor(() =>
    expect(view.result.current.state).toMatchObject({ value: { items: rows.slice(0, 1) } }),
  );
  expect(f.list).toHaveBeenCalledTimes(count + 2);
  expect(f.access).toHaveBeenCalledWith('agent', ids[0], expect.anything());
  expect(f.fetch).not.toHaveBeenCalled();
});

it('ignores an old held page, a denial newer than activation, and refused Agents outside the fresh page', async () => {
  const f = fixture();
  const old = deferred<{ items: typeof rows }>();
  const fresh = deferred<{ items: typeof rows }>();
  f.list.mockReturnValueOnce(old.promise).mockReturnValueOnce(fresh.promise);
  f.deny();
  f.deny(f.point(ids[2]));
  const view = f.mount();
  await waitFor(() => expect(f.list).toHaveBeenCalledOnce());
  act(() => {
    view.result.current.refreshExplicitly();
  });
  await act(async () => old.resolve({ items: [rows[0]!] }));
  await waitFor(() => expect(f.list).toHaveBeenCalledTimes(2));
  expect(f.read).not.toHaveBeenCalled();
  act(() => f.deny(f.point(ids[1])));
  await act(async () => fresh.resolve({ items: [rows[1]!] }));
  await waitFor(() =>
    expect(view.result.current.refreshMessage).toBe('Agent inventory refreshed.'),
  );
  expect(f.read).not.toHaveBeenCalled();
  expectMasked(view.result.current.state);
});

it('leaves a newer denial and independent refusals in place after an older eligible success', async () => {
  const f = fixture();
  const held = deferred<ReturnType<typeof detail>>();
  f.read.mockReturnValueOnce(held.promise);
  f.deny();
  f.deny(f.point(ids[1]));
  f.deny(['workspace', 'parent']);
  f.deny(['sandbox', 'sandbox']);
  const view = f.mount();
  await waitFor(() => expectMasked(view.result.current.state));
  act(() => {
    view.result.current.refreshExplicitly();
  });
  await waitFor(() => expect(f.read).toHaveBeenCalledOnce());
  act(() => f.deny(f.point(), 403));
  const newest = f.scope().current(f.point());
  await act(async () => held.resolve(detail()));
  await waitFor(() =>
    expect(view.result.current.refreshMessage).toBe('Agent inventory refreshed.'),
  );
  expect(f.scope().current(f.point())).toBe(newest);
  expectMasked(view.result.current.state);
  for (const point of [
    f.point(ids[1]),
    ['workspace', 'parent'],
    ['sandbox', 'sandbox'],
  ] as ResourcePoint[])
    expect(f.scope().current(point)?.withdrawn).toBe(true);
  expect(f.access).not.toHaveBeenCalled();
});

it('rejects held Inventory success after a newer effective-access denial', async () => {
  const f = fixture();
  const held = deferred<ReturnType<typeof detail>>();
  f.read.mockReturnValueOnce(held.promise);
  f.deny();
  const view = f.mount();
  const effective = vi.fn().mockRejectedValue(new ApiError(403, 'private access error'));
  const access = renderHook(
    () =>
      useResourceQuery(f.sdk, {
        key: ['effective-access', 'agent', ids[0]!],
        read: effective,
      }),
    { wrapper: f.Wrapper },
  );
  await waitFor(() => expectMasked(view.result.current.state));
  act(() => {
    view.result.current.refreshExplicitly();
  });
  await waitFor(() => expect(f.read).toHaveBeenCalledOnce());
  act(() => access.result.current.reload());
  await waitFor(() => expect(f.scope().current(f.point())?.status).toBe(403));
  const newest = f.scope().current(f.point());
  await act(async () => held.resolve(detail()));
  await waitFor(() =>
    expect(view.result.current.refreshMessage).toBe('Agent inventory refreshed.'),
  );
  expect(f.scope().current(f.point())).toBe(newest);
  expectMasked(view.result.current.state);
});

it('requires a fresh point response even with an older successful detail read in flight', async () => {
  const f = fixture();
  const earlier = deferred<ReturnType<typeof detail>>();
  const fresh = deferred<ReturnType<typeof detail>>();
  f.read.mockReturnValueOnce(earlier.promise).mockReturnValueOnce(fresh.promise);
  const point = renderHook(
    () =>
      useResourceQuery(f.sdk, {
        key: ['agent-detail', ids[0]!],
        read: async (signal) => ({ value: await f.sdk.agents.readAccessible(ids[0]!, { signal }) }),
      }),
    { wrapper: f.Wrapper },
  );
  await waitFor(() => expect(f.read).toHaveBeenCalledOnce());
  act(() => f.deny());
  const view = f.mount();
  await waitFor(() => expectMasked(view.result.current.state));
  act(() => {
    view.result.current.refreshExplicitly();
  });
  await waitFor(() => expect(f.read).toHaveBeenCalledTimes(2));
  await act(async () => earlier.resolve(detail()));
  expectMasked(view.result.current.state);
  expect(point.result.current.state.status).toBe('error');
  await act(async () => fresh.resolve(detail()));
  await waitFor(() =>
    expect(view.result.current.state).toMatchObject({ value: { items: [rows[0]] } }),
  );
});

it.each([
  'filter',
  'page',
  'hidden',
  'tab hidden',
  'foreground',
  'offline',
  'unmount',
  'subject',
  'epoch',
])('discards a held proof when the initiating %s changes', async (change) => {
  const f = fixture();
  let epoch = 0;
  const Wrapper = ({ children }: PropsWithChildren) => (
    <f.Wrapper>
      <QueryAuthorityEpoch value={epoch}>{children}</QueryAuthorityEpoch>
    </f.Wrapper>
  );
  f.deny();
  const held = deferred<ReturnType<typeof detail>>();
  f.read.mockReturnValueOnce(held.promise);
  const view = f.mount(false, Wrapper);
  await waitFor(() => expectMasked(view.result.current.state));
  act(() => {
    view.result.current.refreshExplicitly();
  });
  await waitFor(() => expect(f.read).toHaveBeenCalledOnce());
  const signal = f.read.mock.calls[0]?.[1]?.signal;
  if (change === 'filter') view.rerender({ status: 'paused' });
  if (change === 'page') {
    f.list.mockResolvedValue({ items: [] });
    view.rerender({ cursor: 'agent-z' });
  }
  if (change === 'hidden') f.visible.mockReturnValue(false);
  const visibility = vi.spyOn(document, 'visibilityState', 'get');
  if (change === 'tab hidden') {
    visibility.mockReturnValue('hidden');
    act(() => fireEvent(document, new Event('visibilitychange', { bubbles: true })));
    expect(view.result.current.refreshMessage).toBe('');
  }
  if (change === 'foreground') act(() => focusManager.setFocused(false));
  if (change === 'offline') act(() => onlineManager.setOnline(false));
  if (change === 'unmount') view.unmount();
  if (change === 'subject') {
    auth.subject = 'another-viewer';
    view.rerender({});
  }
  if (change === 'epoch') {
    epoch += 1;
    view.rerender({});
  }
  if (change !== 'hidden') expect(signal?.aborted).toBe(true);
  await act(async () => held.resolve(detail()));
  expect(f.scope(0, 'viewer').current(f.point())?.withdrawn).toBe(true);
  if (change === 'tab hidden') {
    visibility.mockReturnValue('visible');
    act(() => fireEvent(document, new Event('visibilitychange', { bubbles: true })));
  }
  if (change === 'foreground') act(() => focusManager.setFocused(true));
  if (change === 'offline') act(() => onlineManager.setOnline(true));
  expect(f.read).toHaveBeenCalledOnce();
  expect(f.access).not.toHaveBeenCalled();
});

it('uses the authenticated viewer and canonical source without clearing other scopes', async () => {
  const f = fixture();
  const root = { ...unavailableClient, resourceViews: f.sdk };
  const wrapped = coalesceDetailReads(root);
  const other = createClient({ fetch: vi.fn() });
  const otherCache = createQueryClient();
  const stores = [
    f.scope(0, 'fallback'),
    f.scope(1),
    f.scope(0, 'viewer', other),
    f.scope(0, 'viewer', f.sdk, otherCache),
  ];
  for (const store of stores) f.deny(f.point(), 404, store);
  f.deny();
  const Wrapper = ({ children }: PropsWithChildren) => (
    <f.Wrapper>
      <CmaClientProvider client={wrapped.client}>{children}</CmaClientProvider>
    </f.Wrapper>
  );
  const view = renderHook(
    () => ({
      inventory: useAgentInventoryList(f.sdk, { limit: 50 }, undefined, f.visible),
      point: useResourceQuery(wrapped.client.resourceViews, {
        key: ['agent-detail', ids[0]!],
        standaloneViewer: 'fallback',
        read: undefined,
      }),
    }),
    { wrapper: Wrapper },
  );
  await waitFor(() => expectMasked(view.result.current.inventory.state));
  act(() => {
    view.result.current.inventory.refreshExplicitly();
  });
  await waitFor(() =>
    expect(view.result.current.inventory.state).toMatchObject({ value: { items: [rows[0]] } }),
  );
  expect(f.scope().current(f.point())?.withdrawn).toBe(false);
  for (const store of stores) expect(store.current(f.point())?.withdrawn).toBe(true);
  expect(f.read).toHaveBeenCalledOnce();
  wrapped.dispose();
});

it.each([401, 403, 404, 410])('keeps the Agent withdrawn on a fresh HTTP %s', async (status) => {
  const f = fixture();
  f.deny();
  f.read.mockRejectedValueOnce(new ApiError(status, 'private server text'));
  const view = f.mount();
  await waitFor(() => expectMasked(view.result.current.state));
  act(() => {
    view.result.current.refreshExplicitly();
  });
  await waitFor(() =>
    expect(view.result.current.refreshMessage).toBe('Agent inventory refreshed.'),
  );
  expect(f.scope().current(f.point())).toMatchObject({ withdrawn: true, status });
  expectMasked(view.result.current.state);
  expect(f.read).toHaveBeenCalledOnce();
});

it.each([
  'missing capability',
  'access denied',
  'expired proof',
  'invalid proof date',
  'mismatched detail',
])('fails closed on %s without briefly publishing the row', async (caseName) => {
  const f = fixture();
  f.deny();
  if (caseName === 'missing capability')
    f.access.mockResolvedValue({ ...allowed, capabilities: ['view_history'] });
  if (caseName === 'access denied') f.access.mockRejectedValue(new ApiError(403, 'private'));
  if (caseName === 'expired proof')
    f.access.mockResolvedValue({ ...allowed, revalidate_at: '2000-01-01T00:00:00Z' });
  if (caseName === 'invalid proof date')
    f.access.mockResolvedValue({ ...allowed, revalidate_at: 'invalid' });
  if (caseName === 'mismatched detail') f.read.mockResolvedValue(detail('some-other-agent'));
  const view = f.mount(true);
  await waitFor(() => expectMasked(view.result.current.state));
  act(() => {
    view.result.current.refreshExplicitly();
  });
  await waitFor(() =>
    expect(view.result.current.refreshMessage).toBe(
      caseName === 'missing capability' || caseName === 'access denied'
        ? 'Agent inventory refreshed.'
        : 'Agent access could not be checked. Try again later.',
    ),
  );
  expectMasked(view.result.current.state);
  expect(f.scope().current(f.point())?.withdrawn).toBe(true);
  expect(f.read).toHaveBeenCalledOnce();
});

it.each([new ApiError(503, 'private'), new TimeoutError(3000), new TransportError('private')])(
  'keeps the exact refusal after a %s without polling',
  async (failure) => {
    const f = fixture();
    f.deny();
    const old = f.scope().current(f.point());
    f.read.mockRejectedValueOnce(failure);
    const view = f.mount();
    await waitFor(() => expectMasked(view.result.current.state));
    act(() => {
      view.result.current.refreshExplicitly();
    });
    await waitFor(() => expect(view.result.current.refreshMessage).toMatch(/Try again later/));
    expect(f.scope().current(f.point())).toBe(old);
    act(() => view.result.current.reload());
    await waitFor(() => expect(f.list).toHaveBeenCalledTimes(3));
    expect(f.read).toHaveBeenCalledOnce();
  },
);

it('honors a 90-second server floor and waits for another explicit gesture', async () => {
  const f = fixture();
  f.deny();
  f.read.mockRejectedValueOnce(new ApiError(503, 'Busy', undefined, undefined, 90_000));
  const now = Date.now();
  const clock = vi.spyOn(Date, 'now').mockReturnValue(now);
  const view = f.mount();
  await waitFor(() => expectMasked(view.result.current.state));
  const refresh = () =>
    act(() => {
      view.result.current.refreshExplicitly();
    });
  refresh();
  await waitFor(() => expect(view.result.current.refreshMessage).toMatch(/Try again later/));
  clock.mockReturnValue(now + 89_999);
  refresh();
  await waitFor(() => expect(view.result.current.refreshMessage).toMatch(/Try again later/));
  expect(f.read).toHaveBeenCalledOnce();
  clock.mockReturnValue(now + 91_001);
  act(() => view.result.current.reload());
  await waitFor(() => expect(f.list).toHaveBeenCalledTimes(4));
  expect(f.read).toHaveBeenCalledOnce();
  refresh();
  await waitFor(() =>
    expect(view.result.current.state).toMatchObject({ value: { items: [rows[0]] } }),
  );
  expect(f.read).toHaveBeenCalledTimes(2);
});

it('limits simultaneous points to four and coalesces explicit observers for the same Agent', async () => {
  const f = fixture(rows);
  for (const id of ids) f.deny(f.point(id));
  const held = new Map<string, ReturnType<typeof deferred<ReturnType<typeof detail>>>>();
  f.read.mockImplementation((id) => {
    const gate = deferred<ReturnType<typeof detail>>();
    held.set(id, gate);
    return gate.promise;
  });
  const first = f.mount();
  const second = f.mount(true);
  await waitFor(() => {
    expectMasked(first.result.current.state);
    expectMasked(second.result.current.state);
  });
  act(() => {
    first.result.current.refreshExplicitly();
    second.result.current.refreshExplicitly();
  });
  await waitFor(() => expect(f.read).toHaveBeenCalledTimes(4));
  for (const [id, gate] of held) await act(async () => gate.resolve(detail(id)));
  await waitFor(() => expect(f.read).toHaveBeenCalledTimes(ids.length));
  for (const [id, gate] of held) await act(async () => gate.resolve(detail(id)));
  await waitFor(() => expect(first.result.current.state).toMatchObject({ value: { items: rows } }));
  expect(f.read.mock.calls.map(([id]) => id).sort()).toEqual(ids);
  expect(f.fetch).not.toHaveBeenCalled();
});
