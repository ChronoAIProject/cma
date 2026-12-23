import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { deferred } from './data/testing/deferred.test-support';
import { registerNavigationGuard, type NavigationConfirmation } from './routing/navigationGuard';
import {
  activeRead,
  click,
  mount,
  open,
  pick,
  row,
  visit,
} from './ConsoleInventory.restore.fixture';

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
  expect(window.history.state).not.toHaveProperty('inventoryVisit');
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
  harness.respondWith(() =>
    Response.json(
      { status: 400, code: 'invalid_instance_query', detail: 'Fixture invalid query.' },
      { status: 400 },
    ),
  );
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
