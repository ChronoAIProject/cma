import { act, fireEvent, screen, within, waitFor } from '@testing-library/react';
import { renderServiceWithQueryClient as render } from '../data/services/test-support';
import { afterEach, expect, it, vi } from 'vitest';
import { EventGateway } from './EventGateway';
import type { Channel, ChannelListItem } from './channelTypes';

// Render the real graph without React's deferred Suspense reveal in jsdom.
vi.mock('./DeliveryFlow', async () => ({
  DeliveryFlow: (await import('./DeliveryFlowCanvas')).DeliveryFlowCanvas,
}));

const session = {
  authenticated: true as const,
  subject: 'owner',
  permissions: ['cma-eg:admin'],
  expires_at: 9999999999,
};
const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status });
const channel = (ready: unknown = true, version = 7): Channel => ({
  record_id: 'original-record',
  channel_id: 'original-channel',
  version,
  owner: 'owner',
  provider: { slug: 'cma_codex', level: 'l2' },
  definition: { name: 'Original', sources: [], schema_version: 1, creation: { ready } },
  endpoints: {
    custom_event_url: 'https://example.test/events',
    nyxid_callback_url: 'https://example.test/callback',
  },
});
function fixture(initial: ChannelListItem) {
  const current = { row: initial, status: 200, recovered: initial, save: false, deleteStatus: 409 };
  const fetcher = vi.fn<typeof fetch>(async (url, init) => {
    if (init?.method === 'PUT') {
      if (!current.save) throw new TypeError('Result unknown');
      return json(channel(true, 10));
    }
    if (init?.method === 'DELETE')
      return json({ error: 'Cleanup not confirmed' }, current.deleteStatus);
    if (url === '/api/event-gateway/v1/channels')
      return json({ items: [current.row] }, current.status);
    if (url === '/api/event-gateway/v1/channel-capabilities') return json({});
    return json(current.recovered);
  });
  vi.stubGlobal('fetch', fetcher);
  vi.stubGlobal('EventSource', undefined);
  const denied = vi.fn();
  const view = render(<EventGateway session={session} denied={denied} />);
  return {
    current,
    fetcher,
    view,
    denied,
    writes: () => fetcher.mock.calls.filter(([, init]) => init?.method && init.method !== 'GET'),
  };
}
async function open() {
  fireEvent.click(
    await within(screen.getByRole('tree', { name: 'Channels' })).findByRole('button', {
      name: /^Original/,
    }),
  );
  const details = within(screen.getByRole('region', { name: 'Original details' }));
  fireEvent.click(await details.findByRole('button', { name: /^Channel: Original/ }));
  return within(await screen.findByRole('complementary', { name: 'Channel settings' }));
}
async function refresh() {
  // Inject a read refresh while the modal keeps the underlying page inert.
  await act(async () => {
    fireEvent.click(screen.getByText('Refresh channel status', { selector: 'button' }));
  });
}
afterEach(() => vi.unstubAllGlobals());

it.each([false, null, 'true'])(
  'blocks actual edit/routing/test submissions when creation ready=%j',
  async (ready) => {
    const { writes } = fixture(channel(ready));
    const settings = await open();
    expect(settings.getByRole('button', { name: 'Save configuration' })).toBeDisabled();
    expect(settings.getByRole('button', { name: 'Send test event' })).toBeDisabled();
    expect(screen.queryByRole('button', { name: 'Add producer' })).not.toBeInTheDocument();
    await act(async () => {
      fireEvent.submit(
        settings.getByRole('button', { name: 'Save configuration' }).closest('form')!,
      );
      fireEvent.click(settings.getByRole('button', { name: 'Send test event' }));
      fireEvent.click(settings.getByRole('tab', { name: 'Agent & Replies' }));
      fireEvent.submit(settings.getByRole('button', { name: 'Save routing' }).closest('form')!);
    });
    expect(writes()).toHaveLength(0);
    fireEvent.click(settings.getByRole('tab', { name: 'Advanced / JSON' }));
    expect(settings.getByRole('button', { name: 'Delete channel' })).toBeEnabled();
  },
);

it('keeps the mounted draft through readiness, failed read and malformed metadata then resumes explicitly', async () => {
  const { current, writes } = fixture(channel());
  const settings = await open();
  const input = settings.getByLabelText('Channel name');
  fireEvent.change(input, { target: { value: 'Retained draft' } });
  current.row = channel(false, 8);
  await refresh();
  expect(settings.getByLabelText('Channel name')).toBe(input);
  expect(input).toHaveValue('Retained draft');
  expect(input).toBeDisabled();
  await act(async () => {
    fireEvent.submit(input.closest('form')!);
  });
  current.status = 503;
  await refresh();
  expect(input).toBeDisabled();
  expect(screen.getAllByText(/status stale/).length).toBeGreaterThan(0);
  current.status = 200;
  current.row = { ...channel(true, 9), definition: { ...channel().definition, creation: null } };
  await refresh();
  expect(input).toBeDisabled();
  current.row = channel(true, 10);
  await refresh();
  expect(settings.getByLabelText('Channel name')).toBe(input);
  expect(input).toHaveValue('Retained draft');
  expect(input).toBeEnabled();
  expect(writes()).toHaveLength(0);
});

it.each([200, 503])('shows refresh progress until the address check returns %s', async (code) => {
  const original = channel(false);
  const { fetcher, writes } = fixture(original);
  fireEvent.click(
    await within(screen.getByRole('tree')).findByRole('button', { name: /^Original/ }),
  );
  const details = within(screen.getByRole('region', { name: 'Original details' }));
  const status = () => details.getAllByRole('status').find((node) => node.ariaLive === 'polite');
  expect(status()).toHaveTextContent('Creation incomplete');
  let resolveList!: (response: Response) => void;
  let resolveAddress!: (response: Response) => void;
  const list = new Promise<Response>((resolve) => {
    resolveList = resolve;
  });
  const address = new Promise<Response>((resolve) => {
    resolveAddress = resolve;
  });
  fetcher.mockImplementation(async (url) => {
    if (url === '/api/event-gateway/v1/channels') return list;
    if (url === '/api/event-gateway/v1/channels/original-channel') return address;
    throw new Error('Unexpected channel refresh request');
  });

  const refreshStatus = details.getByRole('button', { name: 'Refresh channel status' });
  fireEvent.click(refreshStatus);
  const pendingListStatus = status()?.textContent;
  await act(async () => {
    resolveList(json({ items: [{ ...original, endpoints: undefined }] }));
  });
  await waitFor(() =>
    expect(fetcher).toHaveBeenCalledWith(
      '/api/event-gateway/v1/channels/original-channel',
      expect.objectContaining({ signal: expect.any(AbortSignal) }),
    ),
  );
  expect(details.queryByText(/channel address unavailable/i)).not.toBeInTheDocument();
  expect(details.queryByText(/recover the original channel address/i)).not.toBeInTheDocument();
  expect(status()).toHaveTextContent('Refreshing channel status');
  expect(pendingListStatus).toContain('Refreshing channel status');
  expect(details.queryByLabelText('Original channel ID')).not.toBeInTheDocument();

  await act(async () => resolveAddress(json(original, code)));
  await waitFor(() => expect(status()).toHaveTextContent('Creation incomplete'));
  if (code === 503) expect(status()).toHaveTextContent('status stale');
  expect(status()).not.toHaveTextContent('Refreshing channel status');
  expect(details.queryByText(/channel address unavailable/i)).not.toBeInTheDocument();
  expect(details.queryByText(/recover the original channel address/i)).not.toBeInTheDocument();
  expect(details.queryByLabelText('Original channel ID')).not.toBeInTheDocument();
  expect(writes()).toHaveLength(0);
});

it('retains the exact uncertain request while readiness blocks retry and never replays on refresh', async () => {
  const { current, writes } = fixture(channel());
  const settings = await open();
  fireEvent.change(settings.getByLabelText('Channel name'), {
    target: { value: 'Retained request' },
  });
  await act(async () => {
    fireEvent.click(settings.getByRole('button', { name: 'Save configuration' }));
  });
  const first = writes()[0];
  expect(first).toBeDefined();
  current.row = channel(false, 8);
  await refresh();
  const retry = settings.getByRole('button', { name: 'Retry same request' });
  expect(retry).toBeDisabled();
  await act(async () => {
    fireEvent.click(retry);
    fireEvent.submit(settings.getByLabelText('Channel name').closest('form')!);
  });
  expect(writes()).toHaveLength(1);
  current.row = channel(true, 9);
  await refresh();
  expect(retry).toBeEnabled();
  expect(writes()).toHaveLength(1);
  current.save = true;
  await act(async () => {
    fireEvent.click(retry);
  });
  expect(writes()).toHaveLength(2);
  expect(writes()[1]?.[0]).toBe(first?.[0]);
  expect(writes()[1]?.[1]).toMatchObject({
    method: first?.[1]?.method,
    body: first?.[1]?.body,
    headers: first?.[1]?.headers,
  });
  expect(JSON.parse(String(first?.[1]?.body))).toMatchObject({
    expected_version: 7,
    name: 'Retained request',
  });
});

it('quarantines a contradictory same-version refresh until another authoritative read', async () => {
  const { current, writes } = fixture(channel(false));
  const settings = await open();
  current.row = channel(true);
  await refresh();
  expect(settings.getByRole('button', { name: 'Save configuration' })).toBeDisabled();
  expect(screen.getAllByText(/Creation status unconfirmed/).length).toBeGreaterThan(0);
  await refresh();
  expect(settings.getByRole('button', { name: 'Save configuration' })).toBeEnabled();
  expect(writes()).toHaveLength(0);
});

it.each([
  { ready: false, channel_id: undefined, path: '/v1/channel-records/original-record' },
  { ready: true, channel_id: undefined, path: '/v1/channel-records/original-record' },
  { ready: false, channel_id: 'original-channel', path: '/v1/channels/original-channel' },
])(
  'automatic address recovery for readiness=$ready and channel ID=$channel_id',
  async ({ ready, channel_id, path }) => {
    const initial = { ...channel(ready), channel_id, endpoints: undefined };
    const { current, fetcher, writes } = fixture(initial);
    current.recovered = channel(ready);
    const settings = await open();
    expect(fetcher.mock.calls.some(([url]) => url === `/api/event-gateway${path}`)).toBe(true);
    expect(settings.getByRole('button', { name: 'Save configuration' })).toHaveProperty(
      'disabled',
      !ready,
    );
    fireEvent.click(settings.getByRole('tab', { name: 'Advanced / JSON' }));
    expect(settings.getByRole('button', { name: 'Delete channel' })).toBeEnabled();
    const tree = within(screen.getByLabelText('Channels', { selector: '[role="tree"]' }));
    const row = tree.getByRole('button', { name: /^Original/, hidden: true });
    expect(row).toHaveTextContent(ready ? 'Setup complete' : 'Creation incomplete');
    expect(writes()).toHaveLength(0);
  },
);

it.each([403, 409, 503])(
  'retains the original row/version after delete refusal or uncertainty %s',
  async (status) => {
    const { current, writes } = fixture(channel(false));
    current.deleteStatus = status;
    const settings = await open();
    fireEvent.click(settings.getByRole('tab', { name: 'Advanced / JSON' }));
    fireEvent.click(settings.getByRole('button', { name: 'Delete channel' }));
    await act(async () => {
      fireEvent.click(settings.getByRole('button', { name: 'Confirm delete' }));
    });
    expect(settings.getByRole('alert')).toBeVisible();
    expect(
      within(screen.getByLabelText('Original details')).getByText('Original', { selector: 'h1' }),
    ).toBeVisible();
    expect(writes()).toHaveLength(1);
    expect(writes()[0]?.[0]).toBe(
      '/api/event-gateway/v1/channels/original-channel?expected_version=7',
    );
    fireEvent.click(settings.getByRole('tab', { name: 'Connection' }));
    expect(settings.getByRole('button', { name: 'Save configuration' })).toBeDisabled();
  },
);

it('withdraws channel details and write controls after an authorization read refusal', async () => {
  const { current, denied, writes } = fixture(channel());
  const settings = await open();
  const input = settings.getByLabelText('Channel name');
  fireEvent.change(input, { target: { value: 'Retained after refusal' } });
  current.status = 403;
  await refresh();
  expect(denied).toHaveBeenCalledWith(403);
  expect(input).not.toBeInTheDocument();
  expect(screen.queryByText('Original', { selector: 'h1' })).not.toBeInTheDocument();
  expect(screen.queryByText('Delete channel', { selector: 'button' })).not.toBeInTheDocument();
  expect(writes()).toHaveLength(0);
});

it('ignores an automatic address response after switching the signed-in owner', async () => {
  let release!: (value: Response) => void;
  const deferred = new Promise<Response>((resolve) => {
    release = resolve;
  });
  const initial = { ...channel(false), channel_id: undefined, endpoints: undefined };
  const { fetcher, view, writes } = fixture(initial);
  fetcher.mockImplementation(async (url) =>
    url === '/api/event-gateway/v1/channels'
      ? json({ items: [initial] })
      : url === '/api/event-gateway/v1/channel-capabilities'
        ? json({})
        : deferred,
  );
  fireEvent.click(
    await within(screen.getByRole('tree', { name: 'Channels' })).findByRole('button', {
      name: /^Original/,
    }),
  );
  await waitFor(() =>
    expect(fetcher.mock.calls.some(([url]) => String(url).includes('channel-records'))).toBe(true),
  );
  fetcher.mockImplementation(async () => json({ items: [] }));
  view.rerender(<EventGateway session={{ ...session, subject: 'other' }} denied={vi.fn()} />);
  await act(async () => {
    release(json(channel(true, 9)));
  });
  expect(screen.queryByLabelText('Channel name')).not.toBeInTheDocument();
  expect(screen.queryByRole('heading', { name: 'Original' })).not.toBeInTheDocument();
  expect(writes()).toHaveLength(0);
});

it.each([false, true])(
  'manual original-address recovery still checks readiness=%s',
  async (ready) => {
    const initial = { ...channel(ready), channel_id: undefined, endpoints: undefined };
    const { fetcher, writes } = fixture(initial);
    fetcher.mockImplementation(async (url) => {
      if (url === '/api/event-gateway/v1/channels') return json({ items: [initial] });
      if (url === '/api/event-gateway/v1/channel-capabilities') return json({});
      if (url === '/api/event-gateway/v1/channels/original-channel') return json(channel(ready));
      return json({}, 404);
    });
    fireEvent.click(
      await within(screen.getByRole('tree')).findByRole('button', { name: /^Original/ }),
    );
    const input = await screen.findByLabelText('Original channel ID');
    expect(screen.getByText(/recover the original channel address/i)).toBeVisible();
    fireEvent.change(input, { target: { value: 'original-channel' } });
    await act(async () => {
      fireEvent.submit(input.closest('form')!);
    });
    fireEvent.click(await screen.findByRole('button', { name: /^Channel: Original/ }));
    expect(screen.getByRole('button', { name: 'Save configuration' })).toHaveProperty(
      'disabled',
      !ready,
    );
    expect(writes()).toHaveLength(0);
  },
);

it.each([
  { version: 6 },
  { record_id: 'foreign-record' },
  { channel_id: 'wrong-address' },
  { owner: 'other' },
])('refuses recovered address evidence with an old or changed identity: %j', async (change) => {
  const initial = { ...channel(false), endpoints: undefined };
  const { current, writes } = fixture(initial);
  current.recovered = { ...channel(true, 8), ...change };
  fireEvent.click(
    await within(screen.getByRole('tree')).findByRole('button', { name: /^Original/ }),
  );
  await screen.findByLabelText('Original channel ID');
  expect(screen.queryByRole('button', { name: 'Save configuration' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Delete channel' })).not.toBeInTheDocument();
  expect(screen.getAllByText(/Creation incomplete/).length).toBeGreaterThan(0);
  expect(writes()).toHaveLength(0);
});

it('keeps a newer incomplete version when a delayed older list arrives', async () => {
  const { current, writes } = fixture(channel(false, 9));
  const settings = await open();
  current.row = channel(true, 8);
  await refresh();
  expect(settings.getByRole('button', { name: 'Save configuration' })).toBeDisabled();
  expect(screen.getAllByText(/Version 9/).some((element) => element.closest('header'))).toBe(true);
  expect(writes()).toHaveLength(0);
});

it('does not grant actions to a read-only user even with complete setup', async () => {
  const { view, writes } = fixture(channel());
  view.rerender(
    <EventGateway
      session={{ ...session, permissions: ['cma-eg:channels:read'] }}
      denied={vi.fn()}
    />,
  );
  await open();
  expect(screen.queryByRole('button', { name: 'Save configuration' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Delete channel' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Send test event' })).not.toBeInTheDocument();
  expect(writes()).toHaveLength(0);
});

it('does not use a list read begun before a contradiction to clear that contradiction', async () => {
  let resolveAddress!: (value: Response) => void;
  let resolveList!: (value: Response) => void;
  const address = new Promise<Response>((resolve) => {
    resolveAddress = resolve;
  });
  const list = new Promise<Response>((resolve) => {
    resolveList = resolve;
  });
  const initial = { ...channel(false), channel_id: undefined, endpoints: undefined };
  const { fetcher, writes } = fixture(initial);
  let reads = 0;
  fetcher.mockImplementation(async (url) => {
    if (url === '/api/event-gateway/v1/channels') {
      reads++;
      return list;
    }
    if (url === '/api/event-gateway/v1/channel-capabilities') return json({});
    return address;
  });
  fireEvent.click(
    await within(screen.getByRole('tree')).findByRole('button', { name: /^Original/ }),
  );
  fireEvent.click(screen.getByRole('button', { name: 'Refresh channel status' }));
  await waitFor(() => expect(reads).toBe(1));
  await act(async () => {
    resolveAddress(json(channel(true)));
  });
  await act(async () => {
    resolveList(json({ items: [channel(true)] }));
  });
  fireEvent.click(await screen.findByRole('button', { name: /^Channel: Original/ }));
  expect(screen.getByRole('button', { name: 'Save configuration' })).toBeDisabled();
  expect(screen.getAllByText(/Creation status unconfirmed/).length).toBeGreaterThan(0);
  expect(writes()).toHaveLength(0);
});

it.each([
  ['human', 'owner', true],
  ['organization', 'owner', false],
  ['human', 'other', false],
] as const)(
  'checks the public owner kind and subject during original-address recovery: %s/%s',
  async (kind, subject, accepted) => {
    const initial = {
      ...channel(),
      channel_id: undefined,
      endpoints: undefined,
      definition: { ...channel().definition, owner: { kind: 'human', subject: 'owner' } },
    };
    const { current, writes } = fixture(initial);
    current.recovered = {
      ...channel(),
      definition: { ...channel().definition, owner: { kind, subject } },
    };
    fireEvent.click(
      await within(screen.getByRole('tree')).findByRole('button', { name: /^Original/ }),
    );
    if (accepted) {
      fireEvent.click(await screen.findByRole('button', { name: /^Channel: Original/ }));
      expect(screen.getByRole('button', { name: 'Save configuration' })).toBeEnabled();
    } else {
      await screen.findByLabelText('Original channel ID');
      expect(screen.queryByRole('button', { name: 'Save configuration' })).not.toBeInTheDocument();
      expect(screen.queryByRole('button', { name: 'Delete channel' })).not.toBeInTheDocument();
    }
    expect(writes()).toHaveLength(0);
  },
);
