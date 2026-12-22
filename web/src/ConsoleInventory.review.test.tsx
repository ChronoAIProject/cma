import { act, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import {
  activeRead,
  click,
  mount,
  open,
  pick,
  row,
  visit,
} from './ConsoleInventory.restore.fixture';
import { deferred } from './data/testing/deferred.test-support';

afterEach(() => {
  sessionStorage.clear();
  localStorage.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const detachedPageOneRead = {
  status: activeRead.status,
  creation_origin: activeRead.creation_origin,
  channel_active: 'false',
  channel_history: 'true',
  limit: activeRead.limit,
};
const detachedRead = { ...detachedPageOneRead, cursor: activeRead.cursor };

async function editedPageThree() {
  open('/agents', null);
  const harness = mount();
  await screen.findByText('Page 1');
  for (const [name, value] of [
    ['Task status', 'Ready'],
    ['Creation origin', 'Created manually'],
    ['Channel activity', 'Previously linked, now detached'],
  ] as const) {
    await pick(name, value);
    await screen.findByText('Page 1');
  }
  click('Next');
  await screen.findByText('Page 2');
  click('Next');
  await screen.findByText('Page 3');
  expect(harness.requests.at(-1)).toEqual(detachedRead);
  return harness;
}

it.each(['Change epoch', 'Remount Console'])(
  'finding 1: preserves the edited third page when asked to %s',
  async (action) => {
    const harness = await editedPageThree();
    const checkpoint: unknown = window.history.state;
    const count = harness.requests.length;
    await act(async () => click(action));
    await waitFor(() => expect(harness.requests.length).toBeGreaterThan(count));
    expect(harness.requests.slice(count)).toEqual([detachedRead]);
    expect(screen.getByText('Page 3')).toBeVisible();
    expect(window.history.state).toEqual(checkpoint);
  },
);

it('finding 2: keeps edited conditions through a committed authority pause behind Usage', async () => {
  const harness = await editedPageThree();
  const count = harness.requests.length;
  await act(async () => click('Open Usage'));
  expect(window.location.pathname).toBe('/usage');
  await act(async () => click('Pause authority'));
  expect(screen.queryByText('Verified fixture viewer')).toBeNull();
  await act(async () => click('Resume authority'));
  expect(screen.getByText('Verified fixture viewer')).toBeInTheDocument();
  const whileOpen = harness.requests.slice(count);
  await act(async () => click('Close Usage'));
  await waitFor(() => expect(window.location.pathname).toBe('/agents'));
  await screen.findByText('Page 3');
  const throughClose = harness.requests.slice(count);
  expect({ whileOpen, afterClose: throughClose.slice(whileOpen.length) }).toEqual({
    whileOpen: [detachedRead],
    afterClose: [detachedRead],
  });
});

it('finding 3: leaves inventory fields absent from an ownerless push', async () => {
  window.history.pushState(null, '', '/agents');
  open('/agents', { unrelated: 'kept', inventoryStatus: 'paused', ...visit('/agents') });
  const harness = mount();
  await screen.findByText('Page 3');
  sessionStorage.removeItem('cma:task-viewer');
  const call = vi.spyOn(history, 'pushState');
  const length = history.length;
  const marker = history.state.cmaNavigation;
  const source: unknown = history.state;
  await act(async () => click('Fresh Personal'));
  expect(window.location.pathname).toBe('/agents');
  expect(history.length).toBe(length + 1);
  expect(call.mock.calls).toHaveLength(1);
  expect(call.mock.calls[0]?.[0]).toMatchObject({
    cmaNavigation: { session: marker.session, index: marker.index + 1 },
  });
  const destination: unknown = history.state;
  window.history.back();
  await waitFor(() => expect(history.state).toEqual(source));
  window.history.forward();
  await waitFor(() => expect(history.state).toEqual(destination));
  expect(call.mock.calls[0]?.[0]).not.toHaveProperty('inventoryVisit');
  expect(call.mock.calls[0]?.[0]).not.toHaveProperty('inventoryStatus');
  expect(history.state).not.toHaveProperty('inventoryVisit');
  expect(history.state).not.toHaveProperty('inventoryStatus');
  expect(harness.requests.at(0)).toEqual(activeRead);
});

it('finding 4: keeps Retry-After across two arrivals with the same wire request', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const path = '/agents';
  const options = { ...activeRead, cursor: 'agent-c' };
  const tick = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
  open(path, visit(path, { cursors: ['agent-a', 'agent-c'] }));
  const harness = mount();
  const success = () => Response.json({ items: [{ ...row, agent_id: 'agent-d' }] });
  harness.respondWith(success);
  await tick(0);
  expect(screen.getByText('Page 3')).toBeVisible();
  await act(async () => {
    history.pushState(visit(path, { cursors: ['agent-b', 'agent-c'] }), '', path);
    window.dispatchEvent(new PopStateEvent('popstate'));
  });
  expect(screen.getByText('Page 3')).toBeVisible();
  harness.respondWith(() =>
    Response.json(
      { status: 429, code: 'rate_limited', detail: 'Fixture rate limit.' },
      { status: 429, headers: { 'Retry-After': '90' } },
    ),
  );
  const deadline = Date.now() + 90_000;
  await act(async () => click('Refresh'));
  expect(screen.getByRole('alert')).toBeVisible();
  expect(harness.requests).toEqual([options, options, options]);
  harness.respondWith(success);
  history.back();
  await tick(10);
  expect(history.state.inventoryVisit.cursors).toEqual(['agent-a', 'agent-c']);
  expect(harness.requests).toEqual([options, options, options]);
  await tick(0);
  expect(screen.getByRole('alert')).toBeVisible();
  await act(async () => click('Try again'));
  await tick(deadline - Date.now() - 1);
  expect(harness.requests).toEqual([options, options, options]);
  await tick(2);
  expect(harness.requests).toEqual([options, options, options, options]);
  expect(screen.getByText('Page 3')).toBeVisible();
});

it.each([
  ['Replace with Shared', '/shared/agents'],
  ['Replace with Usage', '/usage'],
] as const)('finding 3: writes no inventory field for an ownerless %s', async (action, path) => {
  open('/agents', { unrelated: 'kept', inventoryStatus: 'paused', ...visit('/agents') });
  const harness = mount();
  await screen.findByText('Page 3');
  sessionStorage.removeItem('cma:task-viewer');
  const call = vi.spyOn(history, 'replaceState');
  const length = history.length;
  const marker: unknown = history.state.cmaNavigation;
  await act(async () => click(action));
  expect(window.location.pathname).toBe(path);
  expect(history.state.cmaNavigation).toBeDefined();
  expect(history.state.unrelated).toBe('kept');
  expect(history.state.cmaNavigation).toEqual(marker);
  expect(history.length).toBe(length);
  if (path === '/usage') expect(history.state.usageBackground).toBe('/agents');
  expect(call.mock.calls).toHaveLength(1);
  expect(call.mock.calls[0]?.[0]).not.toHaveProperty('inventoryVisit');
  expect(call.mock.calls[0]?.[0]).not.toHaveProperty('inventoryStatus');
  expect(history.state).not.toHaveProperty('inventoryVisit');
  expect(history.state).not.toHaveProperty('inventoryStatus');
  expect(harness.requests.at(0)).toEqual(activeRead);
});

it('finding 4: isolates a late refresh with equal wire conditions and distinct stacks', async () => {
  const path = '/agents';
  const source = visit(path, { cursors: ['agent-a', 'agent-c'] });
  open(path, source);
  const harness = mount();
  harness.respondWith((params) =>
    Response.json({
      items: [{ ...row, agent_id: 'agent-d', title: 'Original result' }],
      next: params.get('cursor') === 'agent-a' ? 'agent-c' : undefined,
    }),
  );
  await screen.findByRole('link', { name: 'Original result' });
  const announcement = screen.getByText('Showing 1 task on this page.');
  await act(async () => {
    window.history.pushState(visit(path, { cursors: ['agent-b', 'agent-c'] }), '', path);
    window.dispatchEvent(new PopStateEvent('popstate'));
  });
  await screen.findByText('Page 3');
  const held = deferred<Response>();
  let awaitingB = true;
  harness.respondWith((params) => {
    if (awaitingB) return held.promise;
    if (params.get('cursor') === 'agent-a') return Response.json({ items: [], next: 'agent-c' });
    return Response.json({ items: [{ ...row, agent_id: 'agent-d', title: 'Original result' }] });
  });
  const beforeRefresh = harness.requests.length;
  click('Refresh');
  await waitFor(() =>
    expect(harness.requests.slice(beforeRefresh)).toEqual([{ ...activeRead, cursor: 'agent-c' }]),
  );
  awaitingB = false;
  const beforeBack = harness.requests.length;
  window.history.back();
  await waitFor(() => expect(history.state.inventoryVisit.cursors).toEqual(['agent-a', 'agent-c']));
  await screen.findByText('Page 3');
  expect(history.state.inventoryVisit).toEqual(source.inventoryVisit);
  await act(async () =>
    held.resolve(
      Response.json({
        items: [
          { ...row, agent_id: 'agent-e', title: 'Late result' },
          { ...row, agent_id: 'agent-f', title: 'Second late result' },
        ],
      }),
    ),
  );
  const observation = {
    firstRead: harness.requests.slice(beforeBack),
    lateRows: screen.queryAllByRole('link', { name: /late result/i }).length,
    count: screen.queryByText('Showing 2 tasks on this page.') !== null,
    feedback: screen.queryByText('Agent inventory refreshed.') !== null,
    savedEntryChanged:
      JSON.stringify(history.state.inventoryVisit) !== JSON.stringify(source.inventoryVisit),
  };
  click('Previous');
  await screen.findByText('Page 2');
  expect(harness.requests.at(-1)).toEqual({ ...activeRead, cursor: 'agent-a' });
  expect(history.state.inventoryVisit.cursors).toEqual(['agent-a']);
  expect(observation).toEqual({
    firstRead: [{ ...activeRead, cursor: 'agent-c' }],
    lateRows: 0,
    count: false,
    feedback: false,
    savedEntryChanged: false,
  });
  expect(screen.queryByRole('link', { name: /late result/i })).toBeNull();
  expect(announcement).toBeInTheDocument();
});

it.each(['agent-b\u0085', 'x'.repeat(257)])(
  'finding 5: does not request an invalid live continuation (%j)',
  async (next) => {
    const path = '/agents';
    open(path, visit(path, { cursors: ['agent-a', 'agent-b'] }));
    const harness = mount();
    harness.respondWith(() => Response.json({ items: [row], next }));
    await screen.findByText('Page 3');
    expect(screen.getByRole('link', { name: row.title })).toBeVisible();
    const before: unknown = history.state.inventoryVisit;
    const button = screen.getByRole('button', { name: 'Next' });
    await act(async () => click('Next'));
    expect({
      requests: harness.requests,
      visit: history.state.inventoryVisit,
      pageThree: screen.queryByText('Page 3') !== null,
    }).toEqual({ requests: [activeRead], visit: before, pageThree: true });
    expect(button).toBeDisabled();
  },
);

it.each(['', 'agent-b', 'agent-a'])(
  'rejects a page with an empty or nonadvancing continuation (%j)',
  async (next) => {
    const path = '/agents';
    const entry = visit(path);
    open(path, entry);
    const harness = mount();
    harness.respondWith(() => Response.json({ items: [row], next }));
    const result = await waitFor(() => {
      const outcome =
        screen.queryByRole('alert') ?? screen.queryByRole('link', { name: row.title });
      expect(outcome).not.toBeNull();
      return outcome;
    });
    expect({
      message: result?.textContent,
      count: screen.queryByText('Showing 1 task on this page.') !== null,
      export: screen.queryByRole('button', { name: 'Export this page' }) !== null,
      next: screen.queryByRole('button', { name: 'Next' }) !== null,
      requests: harness.requests,
    }).toEqual({
      message: 'Couldn’t load tasks',
      count: false,
      export: false,
      next: false,
      requests: [activeRead],
    });
    expect(screen.queryByRole('link', { name: row.title })).toBeNull();
    await act(async () => click('Try again'));
    expect(screen.getByRole('alert')).toHaveTextContent('Couldn’t load tasks');
    expect(harness.requests).toEqual([activeRead, activeRead]);
    expect(history.state.inventoryVisit).toEqual(entry.inventoryVisit);
  },
);

it('finding 6: uses neither a saved selection nor a history write on an encoded alias', async () => {
  open('/%61gents', visit('/agents'));
  const harness = mount();
  await screen.findByRole('link', { name: row.title });
  expect(harness.requests).toEqual([{ limit: '50' }]);
  const before: unknown = history.state.inventoryVisit;
  const save = vi.spyOn(history, 'replaceState');
  await pick('Task status', 'Paused');
  await waitFor(() =>
    expect(harness.requests).toEqual([{ limit: '50' }, { status: 'paused', limit: '50' }]),
  );
  expect(history.state.inventoryVisit).toEqual(before);
  expect(save).not.toHaveBeenCalled();
  expect(window.location.pathname).toBe('/%61gents');
});

function interruptOwnerStorage() {
  const getItem = Storage.prototype.getItem;
  return vi.spyOn(Storage.prototype, 'getItem').mockImplementation(function (
    this: Storage,
    key: string,
  ) {
    if (this === sessionStorage && key === 'cma:task-viewer')
      throw new DOMException('Fixture could not access storage.', 'SecurityError');
    return getItem.call(this, key);
  });
}

it('saves a same-viewer paging action after recovery storage becomes readable', async () => {
  const harness = await editedPageThree();
  const count = harness.requests.length;
  const save = vi.spyOn(history, 'replaceState');
  vi.spyOn(console, 'warn').mockImplementation(() => {});
  const storage = interruptOwnerStorage();

  await act(async () => click('Previous'));
  expect(harness.requests.slice(count)).toEqual([{ ...detachedRead, cursor: 'agent-a' }]);
  expect(screen.getByText('Page 2')).toBeVisible();
  expect(save).not.toHaveBeenCalled();

  storage.mockRestore();
  await act(async () => click('Previous'));
  expect(screen.getByText('Page 1')).toBeVisible();
  expect(harness.requests.slice(count + 1)).toEqual([detachedPageOneRead]);
  const afterAction = { writes: save.mock.calls.length, visit: history.state.inventoryVisit };

  const beforeRemount = harness.requests.length;
  await act(async () => click('Remount Console'));
  await waitFor(() => expect(harness.requests.length).toBeGreaterThan(beforeRemount));
  expect({ afterAction, remountRequests: harness.requests.slice(beforeRemount) }).toEqual({
    afterAction: {
      writes: 1,
      visit: visit('/agents', { channel: 'detached', cursors: [] }).inventoryVisit,
    },
    remountRequests: [detachedPageOneRead],
  });
  expect(save).toHaveBeenCalledTimes(1);
  expect(screen.getByText('Page 1')).toBeVisible();
});

it.each([
  ['viewer', () => sessionStorage.setItem('cma:task-viewer', 'viewer-b')],
  [
    'sign-out generation',
    () => localStorage.setItem('cma.auth.sign-out', '11111111-1111-4111-8111-111111111111'),
  ],
] as const)(
  'keeps a paging edit local until recovery storage confirms a different %s',
  async (_change, confirmChange) => {
    const harness = await editedPageThree();
    const count = harness.requests.length;
    const checkpoint: unknown = history.state;
    const save = vi.spyOn(history, 'replaceState');
    const warning = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const storage = interruptOwnerStorage();

    await act(async () => click('Previous'));
    expect(harness.requests.slice(count)).toEqual([{ ...detachedRead, cursor: 'agent-a' }]);
    expect(screen.getByText('Page 2')).toBeVisible();
    expect(warning).toHaveBeenCalledWith('Could not verify the tab recovery scope.');
    expect(save).not.toHaveBeenCalled();
    expect(history.state).toEqual(checkpoint);

    storage.mockRestore();
    confirmChange();
    await act(async () => click('Next'));
    expect(harness.requests.slice(count + 1)).toEqual([{ limit: '50' }]);
    expect(screen.getByText('Page 1')).toBeVisible();
    expect(save).not.toHaveBeenCalled();
    expect(history.state).toEqual(checkpoint);
  },
);
