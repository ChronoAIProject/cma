import { useRef, useState } from 'react';
import { fireEvent, screen, waitFor } from '@testing-library/react';
import { renderServiceWithQueryClient as render } from '../../data/services/test-support';
import { afterEach, expect, it, vi } from 'vitest';
import { RelayCapabilitiesContext } from '../RelayCapabilities';
import { useConnectionFacts } from '../studio/ConnectionPanel';
import { ConnectFields } from '../studio/ConnectPanel';
import { reconcileEntities } from '../studio/fieldRegistry';
import { SourceRequestSchema } from '@cma/client';
import { channelRequest, type Fields } from './model';
import { chooseConnection, listPath, ready, response } from './managedConnection.test-support';

afterEach(() => vi.unstubAllGlobals());
const manual = {
  sources: [
    {
      type: 'nyxid_relay',
      platform: 'telegram',
      issuer: 'fixture',
      key_id: 'fixture',
      admission: { type: 'all' },
      route_ids: ['retained'],
    },
  ],
};
function Editor({
  inspect,
  denied,
}: {
  inspect: (value: Fields) => void;
  denied: (status?: number) => void;
}) {
  const [value, setValue] = useState<Fields>(manual);
  return (
    <RelayCapabilitiesContext value={{ status: 'legacy', managedTelegramSetup: true }}>
      <ConnectionTest
        value={value}
        denied={denied}
        onChange={(next) => {
          inspect(next);
          setValue(next);
        }}
      />
    </RelayCapabilitiesContext>
  );
}

function ConnectionTest({
  value,
  onChange,
  denied,
}: {
  value: Fields;
  onChange: (next: Fields) => void;
  denied: (status?: number) => void;
}) {
  const [index, select] = useState(0);
  const remembered = useRef(new Map<number, Map<string, Fields>>());
  const facts = useConnectionFacts(value, true, denied);
  const entities = reconcileEntities({ draft: value, credentials: {}, routing: {} });
  const source = SourceRequestSchema(manual.sources[0]);
  return (
    <ConnectFields
      value={value}
      onChange={onChange}
      facts={facts}
      index={index}
      select={select}
      remembered={remembered}
      entity={entities['']!}
      credentials={{ value: {}, onChange: vi.fn() }}
      sources={
        value.connection_ref === undefined
          ? [{ kind: 'manual', entity: entities['/sources/0']!, source }]
          : [
              {
                kind: 'managed_telegram',
                entity: entities['']!,
                connectionRef: String(value.connection_ref),
              },
            ]
      }
    />
  );
}
it('loads only owned connections on demand, keeps admission closed and restores the exact manual draft', async () => {
  const fetcher = vi.fn().mockImplementation(
    async () =>
      new Response(
        JSON.stringify({
          items: [
            { connection_ref: 'ready-owned', status: 'ready', label: 'My Telegram bot' },
            {
              connection_ref: 'pending-owned',
              status: 'awaiting_platform',
              label: 'Unfinished bot',
            },
          ],
          next_after: null,
        }),
      ),
  );
  vi.stubGlobal('fetch', fetcher);
  const inspect = vi.fn();
  render(<Editor inspect={inspect} denied={vi.fn()} />);
  expect(fetcher).not.toHaveBeenCalled();
  await chooseConnection('Managed');
  await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
  expect(inspect.mock.lastCall?.[0]).toMatchObject({
    sources: [],
    connection_admission: { type: 'allowlist', sender_ids: [] },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Saved Telegram connection' }));
  expect(await screen.findByRole('option', { name: /Unfinished bot/ })).toHaveAttribute(
    'aria-disabled',
    'true',
  );
  fireEvent.click(screen.getByRole('option', { name: 'My Telegram bot' }));
  expect(inspect.mock.lastCall?.[0]).toMatchObject({ connection_ref: 'ready-owned', sources: [] });
  await chooseConnection('Relay');
  expect(inspect.mock.lastCall?.[0]).toMatchObject(manual);
  await chooseConnection('Managed');
  expect(inspect.mock.lastCall?.[0]).toMatchObject({ connection_ref: 'ready-owned', sources: [] });
  expect(fetcher).toHaveBeenCalledOnce();
  expect(fetcher.mock.calls[0]?.[0]).toBe('/api/event-gateway/v1/channel-connections');
});
it('omits manual platform credentials only from the managed create request, retaining them in the draft', () => {
  const credentials = {
    agent_key: 'provider-fixture',
    channel_key: 'relay-fixture',
    telegram_bot_token: 'manual-fixture',
    telegram_webhook_secret: 'webhook-fixture',
  };
  const request = channelRequest(
    { sources: [], connection_ref: 'ready-owned' },
    credentials,
    undefined,
    'record',
  );
  expect(request.credentials).toEqual({ agent_key: 'provider-fixture' });
  expect(credentials.telegram_bot_token).toBe('manual-fixture');
  expect(() => channelRequest({ sources: [], connection_ref: '' }, credentials)).toThrow(
    /Choose a ready/,
  );
});
it.each([401, 403])(
  'routes HTTP %i through access handling without showing empty or retry options',
  async (status) => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(response({}, status)));
    const denied = vi.fn();
    render(<Editor inspect={vi.fn()} denied={denied} />);
    await chooseConnection('Managed');
    await waitFor(() => expect(denied).toHaveBeenCalledWith(status));
    expect(screen.queryByText(/No eligible managed connections/)).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Retry' })).not.toBeInTheDocument();
  },
);

it.each([{ items: [] }, { items: [ready] }])(
  'checks the continuation after an empty page: $items',
  async ({ items }) => {
    const fetcher = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(response({ items: [], next_after: 'next / page' }))
      .mockResolvedValueOnce(response({ items, next_after: null }));
    vi.stubGlobal('fetch', fetcher);
    const inspect = vi.fn();
    render(<Editor inspect={inspect} denied={vi.fn()} />);
    await chooseConnection('Managed');
    const more = await screen.findByRole('button', { name: 'Load more connections' });
    expect(screen.queryByText(/No eligible managed connections/)).not.toBeInTheDocument();
    expect(fetcher).toHaveBeenCalledOnce();
    fireEvent.click(more);
    if (items.length === 0) {
      expect(await screen.findByText(/No eligible managed connections/)).toBeVisible();
    } else {
      fireEvent.click(screen.getByRole('button', { name: 'Saved Telegram connection' }));
      fireEvent.click(await screen.findByRole('option', { name: 'My Telegram bot' }));
      expect(inspect.mock.lastCall?.[0]).toMatchObject({ connection_ref: ready.connection_ref });
      expect(screen.queryByText(/No eligible managed connections/)).not.toBeInTheDocument();
    }
    expect(screen.queryByRole('button', { name: 'Load more connections' })).not.toBeInTheDocument();
    expect(fetcher.mock.calls.map(([url]) => url)).toEqual([
      listPath,
      `${listPath}?after=next%20%2F%20page`,
    ]);
  },
);

it('retries only the failed page and preserves the managed selection and independent manual draft', async () => {
  const fetcher = vi
    .fn<typeof fetch>()
    .mockResolvedValueOnce(response({ items: [ready], next_after: 'second' }))
    .mockResolvedValueOnce(
      response({ code: 'provider_unavailable', detail: 'Fixture failure detail' }, 503),
    )
    .mockResolvedValueOnce(
      response({
        items: [ready, { ...ready, connection_ref: 'second', label: 'Second bot' }],
        next_after: null,
      }),
    );
  vi.stubGlobal('fetch', fetcher);
  const inspect = vi.fn();
  const denied = vi.fn();
  render(<Editor inspect={inspect} denied={denied} />);
  await chooseConnection('Managed');
  const more = await screen.findByRole('button', { name: 'Load more connections' });
  const picker = screen.getByRole('button', { name: 'Saved Telegram connection' });
  fireEvent.click(picker);
  fireEvent.click(screen.getByRole('option', { name: 'My Telegram bot' }));
  fireEvent.click(more);
  expect(await screen.findByText(/Couldn’t load connections/)).toBeVisible();
  expect(screen.queryByText('Fixture failure detail')).not.toBeInTheDocument();
  expect(screen.queryByText(/No eligible managed connections/)).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Load more connections' })).not.toBeInTheDocument();
  expect(fetcher).toHaveBeenCalledTimes(2);
  expect(denied).not.toHaveBeenCalled();

  await chooseConnection('Relay');
  expect(inspect.mock.lastCall?.[0]).toMatchObject(manual);
  await chooseConnection('Managed');
  expect(inspect.mock.lastCall?.[0]).toMatchObject({ connection_ref: ready.connection_ref });
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
  await waitFor(() => expect(screen.queryByText('Loading connections…')).not.toBeInTheDocument());
  fireEvent.click(screen.getByRole('button', { name: 'Saved Telegram connection' }));
  expect(await screen.findByRole('option', { name: 'Second bot' })).toBeVisible();
  expect(screen.getAllByRole('option', { name: 'My Telegram bot' })).toHaveLength(1);
  expect(screen.getByRole('option', { name: 'My Telegram bot' })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(fetcher.mock.calls.map(([url]) => url)).toEqual([
    listPath,
    `${listPath}?after=second`,
    `${listPath}?after=second`,
  ]);
});
