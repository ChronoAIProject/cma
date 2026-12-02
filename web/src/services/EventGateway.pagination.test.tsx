import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { EventGateway } from './EventGateway';
import { channelIsWritable, channelResponseMatches, mergeChannelEvidence } from './channelEvidence';
import type { Channel } from './channelTypes';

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
const record = (id: string, name: string): Channel => ({
  record_id: id,
  channel_id: `${id}-address`,
  version: 7,
  provider: { slug: 'cma_codex', level: 'l2' },
  definition: {
    name,
    sources: [],
    schema_version: 1,
    creation: { ready: true },
    owner: { kind: 'human', subject: 'owner' },
  },
  endpoints: {
    custom_event_url: 'https://example.test/events',
    nyxid_callback_url: 'https://example.test/callback',
  },
});
const json = (value: unknown) => new Response(JSON.stringify(value));
afterEach(() => vi.unstubAllGlobals());

it('keeps a second-page editor and exact uncertain PUT through failed and successful status refreshes', async () => {
  const first = record('first', 'First page'),
    second = record('second', 'Second page');
  const writes: { path: string; request: RequestInit }[] = [];
  let status = 200;
  vi.stubGlobal('EventSource', undefined);
  vi.stubGlobal(
    'fetch',
    vi.fn<typeof fetch>(async (url, init) => {
      if (init?.method === 'PUT') {
        writes.push({ path: String(url), request: init });
        throw new TypeError('Uncertain save');
      }
      if (String(url).includes('/v1/channels?after='))
        return json({ items: [second], next_cursor: null });
      if (url === '/api/event-gateway/v1/channels')
        return new Response(JSON.stringify({ items: [first], next_cursor: 'first' }), { status });
      return json({});
    }),
  );
  await act(async () => {
    render(<EventGateway session={session} denied={vi.fn()} />);
  });
  const sidebar = within(screen.getByRole('region', { name: 'Channels' }));
  const tree = within(sidebar.getByRole('tree', { name: 'Channels' }));
  async function openSecondPage() {
    // Flush the mocked page response before looking up the newly visible row.
    await act(async () =>
      fireEvent.click(sidebar.getByRole('button', { name: 'Load more channels' })),
    );
    fireEvent.click(tree.getByRole('button', { name: /^Second page/ }));
    const detail = within(screen.getByRole('region', { name: 'Second page details' }));
    const refresh = detail.getByRole('button', { name: 'Refresh channel status' });
    fireEvent.click(await detail.findByRole('button', { name: /^Channel: Second page/ }));
    return { settings: within(screen.getByRole('dialog', { name: 'Channel settings' })), refresh };
  }

  const { settings, refresh } = await openSecondPage();
  const input = settings.getByLabelText('Channel name');
  fireEvent.change(input, { target: { value: 'Uncertain second-page draft' } });
  await act(async () => fireEvent.click(settings.getByRole('button', { name: 'Save channel' })));
  expect(writes).toHaveLength(1);
  const original = writes[0]!;
  for (const nextStatus of [503, 200]) {
    status = nextStatus;
    await act(async () => fireEvent.click(refresh));
    expect(input).toBeInTheDocument();
    expect(input).toHaveValue('Uncertain second-page draft');
    expect(settings.getByRole('button', { name: 'Retry same request' })).toBeDisabled();
    expect(settings.getByRole('button', { name: 'Delete channel' })).toBeDisabled();
    await act(async () => fireEvent.submit(input.closest('form')!));
    expect(writes).toHaveLength(1);
  }
  fireEvent.click(settings.getByRole('button', { name: 'Close' }));
  const { settings: reopened } = await openSecondPage();
  expect(reopened.getByLabelText('Channel name')).toBe(input);
  expect(input).toHaveValue('Uncertain second-page draft');
  const retry = reopened.getByRole('button', { name: 'Retry same request' });
  expect(retry).toBeEnabled();
  expect(writes).toHaveLength(1);
  await act(async () => fireEvent.click(retry));
  expect(writes).toHaveLength(2);
  expect(writes[1]?.path).toBe(original.path);
  expect(writes[1]?.request).toMatchObject({
    method: original.request.method,
    body: original.request.body,
    headers: original.request.headers,
  });
  expect(new Headers(original.request.headers).get('Idempotency-Key')).toBeTruthy();
}, 15_000);

it('treats a public owner-kind change as an identity mismatch even with an equal subject', () => {
  const previous = record('one', 'Channel');
  const next: Channel = {
    ...previous,
    version: 8,
    definition: { ...previous.definition, owner: { kind: 'organization', subject: 'owner' } },
  };
  const merged = mergeChannelEvidence(mergeChannelEvidence(undefined, previous), next, true);
  expect(channelResponseMatches(previous, next)).toBe(false);
  expect(channelIsWritable(merged, false)).toBe(false);
});
