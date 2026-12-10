import { act, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import type { Channel } from '../channelTypes';
import { SendPanel } from './SendPanel';
import { Inspector } from './Inspector';
import { RelayCapabilitiesContext, type RelayDiscovery } from '../RelayCapabilities';
import type { OutboundReceipt } from '../outboundStatus';

const channel: Channel = {
  channel_id: 'focus-channel',
  record_id: 'focus-record',
  version: 1,
  provider: { slug: 'cma_codex', level: 'l2' },
  definition: {
    name: 'Synthetic messages',
    sources: [{ type: 'nyxid_relay', platform: 'telegram', route_ids: ['saved-route'] }],
  },
  endpoints: {
    custom_event_url: 'https://example.test/events',
    nyxid_callback_url: 'https://example.test/relay',
  },
};
const capabilities: RelayDiscovery = {
  status: 'ready',
  authoring: {
    outbound_messages_writes_enabled: true,
    dynamic_sources_writes_enabled: false,
    relay_raw_verification_writes_enabled: false,
    multi_consumer_writes_enabled: false,
    native_bot_mentions_writes_enabled: false,
    thread_contract_writes_enabled: false,
    platforms: [{ id: 'telegram', label: 'Telegram', verification_modes: [] }],
  },
};
const prepared: OutboundReceipt = {
  delivery_id: 'delivery',
  route_id: 'saved-route',
  status: 'prepared',
  delivery: null,
};
const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status });

function deferred() {
  let resolve!: (response: Response) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<Response>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
});

async function reviewMessage(removeRoute = false) {
  vi.stubEnv('VITE_OUTBOUND_SEPARATE_MESSAGE_ENABLED', 'false');
  const user = userEvent.setup({ delay: null });
  const fetcher = vi.fn<typeof fetch>().mockResolvedValueOnce(json(prepared, 201));
  vi.stubGlobal('fetch', fetcher);
  const denied = vi.fn();
  const selection = { kind: 'producer', index: 0 } as const;
  const inspector = (current: Channel) => (
    <RelayCapabilitiesContext value={capabilities}>
      <Inspector
        channel={current}
        id="outbound-focus"
        selection={selection}
        renderSend={(onConfigureRoutes) => (
          <SendPanel
            onConfigureRoutes={onConfigureRoutes}
            owner="synthetic-owner"
            channel={current}
            selection={selection}
            denied={denied}
          />
        )}
      >
        {null}
      </Inspector>
    </RelayCapabilitiesContext>
  );
  const view = render(inspector(channel));
  const close = screen.getByRole('button', { name: 'Close' });
  const nav = within(screen.getByRole('tablist', { name: 'Channel inspector' }));
  const sendTab = nav.getByRole('tab', { name: 'Send Message' });
  await user.click(sendTab);
  expect(sendTab).toHaveFocus();
  expect(sendTab).toHaveAttribute('aria-selected', 'true');
  await user.tab();
  expect(screen.getByRole('tabpanel', { name: 'Send Message' })).toContainElement(
    document.activeElement as HTMLElement,
  );
  const region = screen.getByRole('region', { name: 'Send to saved destination' });
  const review = within(region);
  const input = review.getByRole('textbox', { name: 'Message text' });
  input.focus();
  fireEvent.change(input, { target: { value: 'Synthetic delivery focus check' } });
  await user.tab();
  expect(review.getByRole('button', { name: 'Review message' })).toHaveFocus();
  await user.keyboard('{Enter}');
  const status = review.getByRole('status');
  expect(status).toHaveFocus();
  expect(status).toHaveTextContent('Review the destination, then send when ready.');
  expect(fetcher).toHaveBeenCalledTimes(1);
  if (removeRoute) {
    const updated = structuredClone(channel);
    updated.definition.sources[0] = {
      type: 'nyxid_relay',
      platform: 'telegram',
      route_ids: ['replacement'],
    };
    view.rerender(inspector(updated));
  }
  return { user, fetcher, denied, region, review, status, close };
}

type Review = Awaited<ReturnType<typeof reviewMessage>>;

function expectReviewFocus({ region, close }: Review) {
  expect(document.activeElement).not.toBe(document.body);
  expect(close).not.toHaveFocus();
  expect(region).toContainElement(document.activeElement as HTMLElement);
}

async function startRead(view: Review) {
  const response = deferred();
  view.fetcher.mockReturnValueOnce(response.promise);
  const check = view.review.getByRole('button', { name: 'Check delivery status' });
  check.focus();
  expectReviewFocus(view);
  await view.user.keyboard('{Enter}');
  expect(check).toHaveFocus();
  expect(check).toHaveAttribute('aria-disabled', 'true');
  // Native disabling can drop focus in browsers even if jsdom retains it.
  expect(check).not.toBeDisabled();
  expectReviewFocus(view);
  const calls = view.fetcher.mock.calls.length;
  await view.user.keyboard('{Enter} ');
  expect(view.fetcher).toHaveBeenCalledTimes(calls);
  expect(check).toHaveFocus();
  expect(view.fetcher.mock.calls.at(-1)).toEqual([
    '/api/event-gateway/v1/channels/focus-channel/outbound-messages/delivery',
    expect.objectContaining({ method: 'GET' }),
  ]);
  return response;
}

async function expectNextReviewAction(view: Review, name: string) {
  expectReviewFocus(view);
  expect(view.status).toHaveFocus();
  await view.user.tab();
  expectReviewFocus(view);
  expect(view.review.getByRole('button', { name })).toHaveFocus();
}

it.each([
  {
    name: 'still prepared',
    reads: 2,
    receipt: prepared,
    message: 'Review the destination, then send when ready.',
    next: 'Send message',
  },
  {
    name: 'delivery pending',
    reads: 2,
    receipt: { ...prepared, status: 'committed' },
    message: 'Delivery is in progress or uncertain.',
    next: 'Check delivery status',
  },
  {
    name: 'delivered',
    reads: 1,
    receipt: { ...prepared, status: 'committed', delivery: { outcome: 'confirmed' } },
    message: 'The platform accepted the message.',
    next: 'New message',
  },
  {
    name: 'rejected',
    reads: 1,
    receipt: { ...prepared, status: 'committed', delivery: { outcome: 'rejected' } },
    message: 'The message was rejected without confirmed delivery.',
    next: 'New message',
  },
  {
    name: 'provider failure',
    reads: 2,
    receipt: {
      ...prepared,
      status: 'committed',
      delivery: { outcome: 'unknown', reason: 'provider_failure' },
    },
    message: 'Sending failed. The provider reported an error.',
    next: 'Check delivery status',
  },
  ...(['saved', 'removed', 'refused'] as const).map((handoff) => ({
    name: `cancelled (${handoff})`,
    handoff,
    reads: 1,
    receipt: { ...prepared, status: 'cancelled' },
    message: 'Cancelled before sending.',
    next: 'New message',
  })),
])('keeps focus and forward Tab in the review after a $name read (#5329)', async (result) => {
  const handoff = 'handoff' in result ? result.handoff : undefined;
  const view = await reviewMessage(handoff === 'removed');
  for (let attempt = 0; attempt < result.reads; attempt++) {
    const response = await startRead(view);
    await act(async () => response.resolve(json(result.receipt)));
    expect(view.status).toHaveTextContent(result.message);
    await expectNextReviewAction(view, result.next);
  }
  if (handoff === 'refused')
    vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(() => {
      throw new Error('Synthetic journal refusal');
    });
  if (handoff) {
    await view.user.keyboard('{Enter}');
    if (handoff === 'refused') expect(view.status).toHaveTextContent('Cancelled before sending.');
    else
      expect(
        view.review.getByLabelText(handoff === 'removed' ? 'Saved destination' : 'Message text'),
      ).toHaveFocus();
  }
  expect(view.fetcher.mock.calls.map((call) => call[1]?.method)).toEqual([
    'POST',
    ...Array<string>(result.reads).fill('GET'),
  ]);
});

it.each([
  { name: 'network error', status: undefined },
  { name: 'API error', status: 503 },
  { name: 'authorization error', status: 401 },
  { name: 'permission error', status: 403 },
  { name: 'invalid receipt', status: 200 },
])(
  'keeps focus and forward Tab in the review after repeated $name reads (#5329)',
  async (error) => {
    const view = await reviewMessage();
    for (let attempt = 0; attempt < 2; attempt++) {
      const response = await startRead(view);
      await act(async () => {
        if (error.status === undefined) response.reject(new TypeError('Synthetic network failure'));
        else response.resolve(json({ detail: 'Synthetic API failure' }, error.status));
      });
      expect(view.review.getByRole('alert')).toHaveTextContent(
        error.status === undefined
          ? 'Synthetic network failure'
          : error.status === 200
            ? 'The message status could not be verified.'
            : 'Synthetic API failure',
      );
      expect(view.status).toHaveTextContent('Delivery is in progress or uncertain.');
      expect(view.review.getByRole('button', { name: 'Check delivery status' })).toHaveAttribute(
        'aria-disabled',
        'false',
      );
      await expectNextReviewAction(view, 'Check delivery status');
    }
    expect(view.denied.mock.calls).toEqual(error.status === 401 ? [[401], [401]] : []);
    expect(view.fetcher.mock.calls.map((call) => call[1]?.method)).toEqual(['POST', 'GET', 'GET']);
  },
);

it.each(['success', 'error'])(
  'respects focus moved out of the review during a %s read',
  async (outcome) => {
    const view = await reviewMessage();
    const response = await startRead(view);
    const overview = within(screen.getByRole('tablist', { name: 'Channel inspector' })).getByRole(
      'tab',
      { name: 'Connection' },
    );
    overview.focus();
    await act(async () => {
      if (outcome === 'success') response.resolve(json({ ...prepared, status: 'cancelled' }));
      else response.reject(new TypeError('Synthetic network failure'));
    });
    expect(overview).toHaveFocus();
    expect(view.close).not.toHaveFocus();
  },
);
