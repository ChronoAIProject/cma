import { act, fireEvent, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { renderServiceWithQueryClient as render } from '../data/services/test-support';
import { AddressedChannel } from './AddressedChannel';
import { RelayCapabilitiesContext } from './RelayCapabilities';
import { channelCapabilities } from '../../build/fixtures/eventGateway';
import { ChannelNodeTests } from './ChannelNodeTests';
import type { Channel } from './ChannelEditor';

// Render the real graph without React's deferred Suspense reveal in jsdom.
vi.mock('./DeliveryFlow', async () => ({
  DeliveryFlow: (await import('./DeliveryFlowCanvas')).DeliveryFlowCanvas,
}));

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const session = {
  authenticated: true as const,
  subject: 'owner',
  permissions: ['cma-eg:channels:test', 'cma-eg:channels:update'],
  expires_at: 9999999999,
};

const channel: Channel = {
  channel_id: 'chan-isolation',
  record_id: 'rec-isolation',
  version: 4,
  provider: { slug: 'nyxbot', level: 'l2' },
  definition: {
    name: 'Order assistant',
    sources: [
      {
        type: 'nyxid_relay',
        platform: 'telegram',
        route_ids: ['telegram-route-1'],
        admission: { type: 'all' },
      },
      {
        type: 'nyxid_relay',
        platform: 'whatsapp',
        route_ids: ['whatsapp-route-1'],
        admission: { type: 'all' },
      },
    ],
    provider: {
      slug: 'nyxbot',
      binding_id: 'binding-default',
      target: { type: 'profile' as const },
    },
    routing: {
      consumers: [
        {
          id: 'reviewer',
          name: 'reviewer',
          label: 'Secondary consumer',
          provider: { slug: 'cma_codex', binding_id: 'binding-reviewer' },
        },
      ],
    },
  },
  endpoints: {
    custom_event_url: 'https://gateway.example/events',
    nyxid_callback_url: 'https://gateway.example/callback',
  },
};

const producerCheckPayload = {
  source_index: 0,
  platform: 'telegram',
  scope: 'configuration_only',
  external_delivery_tested: false,
  checks: [
    {
      id: 'configuration',
      label: 'Saved configuration',
      status: 'passed',
      detail: 'The saved channel definition passes schema and policy validation.',
    },
    {
      id: 'routes',
      label: 'Attached routes',
      status: 'passed',
      detail: 'Relay route identifiers are configured.',
    },
    {
      id: 'credential',
      label: 'Relay credential',
      status: 'passed',
      detail: 'A relay credential is retained securely.',
    },
    {
      id: 'external_delivery',
      label: 'External delivery',
      status: 'unavailable',
      detail: 'Send a message from the configured platform to verify incoming delivery.',
    },
  ],
};

function stubGatewayFetch() {
  const fetcher = vi.fn<typeof fetch>().mockImplementation(async (url, init) => {
    if (
      url === '/api/event-gateway/v1/channels/chan-isolation/sources/0/test' &&
      init?.method === 'POST'
    ) {
      return new Response(JSON.stringify(producerCheckPayload));
    }
    if (
      url === '/api/event-gateway/v1/channels/chan-isolation/consumers/default/test' &&
      init?.method === 'POST'
    ) {
      return new Response(
        JSON.stringify({ first_text: 'Consumer test reply', accepted_after_ms: 35 }),
      );
    }
    return new Response(JSON.stringify({ items: [] }));
  });
  vi.stubGlobal('fetch', fetcher);
  vi.stubGlobal('EventSource', undefined);
  return fetcher;
}

it('reopens the relay composer and its uncertain receipt after a native source', async () => {
  const fetcher = stubGatewayFetch();
  fetcher.mockImplementation(async (url, init) => {
    if (String(url).endsWith('/outbound-messages') && init?.method === 'POST')
      return Response.json({
        delivery_id: 'fixture-delivery',
        route_id: 'telegram-route-1',
        status: 'prepared',
        delivery: null,
      });
    if (String(url).endsWith('/send') && init?.method === 'POST')
      return Response.json({ detail: 'Unconfirmed fixture delivery' }, { status: 503 });
    return Response.json({ items: [] });
  });
  const fixture = {
    ...channel,
    record_id: 'outbound-isolation',
    definition: {
      ...channel.definition,
      sources: [
        channel.definition.sources[0],
        { type: 'telegram', bot_id: '42', admission: { type: 'all' } },
      ],
    },
  };
  const user = userEvent.setup();
  render(
    <RelayCapabilitiesContext
      value={{ status: 'ready', authoring: channelCapabilities.relay_authoring }}
    >
      <AddressedChannel
        channel={fixture}
        active
        writable
        deletable={false}
        session={session}
        denied={vi.fn()}
        onChanged={vi.fn()}
        onDeleted={vi.fn()}
      />
    </RelayCapabilitiesContext>,
  );
  const relayNode = await screen.findByRole('button', {
    name: /^Producer: Telegram, NyxID relay,/,
  });
  const nativeNode = screen.getByRole('button', { name: /^Producer: Telegram, Direct webhook,/ });
  const showSend = async (node: HTMLElement) => {
    await user.click(node);
    await user.click(screen.getByRole('tab', { name: 'Send Message' }));
  };
  await showSend(relayNode);
  const message = screen.getByRole('textbox', { name: 'Message text' });
  expect(message).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Close' }));
  await showSend(nativeNode);
  expect(screen.getByText(/Send is unavailable for this source/)).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Close' }));
  await showSend(relayNode);
  await user.type(screen.getByRole('textbox', { name: 'Message text' }), 'Synthetic relay message');
  const review = screen.getByRole('button', { name: 'Review message' });
  expect(review).toBeEnabled();
  await user.click(review);
  await screen.findByText('Review the destination, then send when ready.');
  await user.click(screen.getByRole('button', { name: 'Send message' }));
  const refusal = /Sending was not confirmed/;
  expect(await screen.findByText(refusal)).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Close' }));
  await showSend(relayNode);
  expect(screen.getByRole('button', { name: 'Check delivery status' })).toBeVisible();
  expect(fetcher.mock.calls.filter(([, init]) => init?.method === 'POST')).toHaveLength(2);
});

it('never shows a producer test result under the consumer test action after switching nodes in AddressedChannel', async () => {
  const fetcher = stubGatewayFetch();
  render(
    <AddressedChannel
      channel={channel}
      active
      writable
      deletable={false}
      session={session}
      denied={vi.fn()}
      onChanged={vi.fn()}
      onDeleted={vi.fn()}
    />,
  );

  // Open the Telegram producer node and run Check configuration.
  const producerNode = await screen.findByRole('button', {
    name: /^Producer: Telegram, NyxID relay,/,
  });
  fireEvent.click(producerNode);
  const producerDialog = screen.getByRole('complementary', { name: 'Telegram' });
  const producerTests = within(producerDialog).getByRole('region', { name: 'Node test' });
  await act(async () => {
    fireEvent.click(within(producerTests).getByRole('button', { name: 'Check configuration' }));
  });
  expect(
    within(producerTests).getByText(
      'Configuration check completed. External delivery was not tested.',
    ),
  ).toBeVisible();
  expect(within(producerTests).getByText('Attached routes')).toBeVisible();
  expect(within(producerTests).getByText('Relay credential')).toBeVisible();
  expect(within(producerTests).getByText('External delivery')).toBeVisible();

  // Close the producer dialog and open the untested Default consumer node.
  fireEvent.click(within(producerDialog).getByRole('button', { name: 'Close' }));
  fireEvent.click(screen.getByRole('button', { name: /^Consumer: Default consumer, nyxbot,/ }));

  const consumerDialog = screen.getByRole('complementary', { name: 'Default consumer' });
  const consumerTests = within(consumerDialog).getByRole('region', { name: 'Node test' });
  expect(within(consumerTests).getByRole('button', { name: 'Send test event' })).toBeEnabled();
  expect(
    within(consumerTests).queryByText(
      'Configuration check completed. External delivery was not tested.',
    ),
  ).not.toBeInTheDocument();
  expect(within(consumerTests).queryByText('Attached routes')).not.toBeInTheDocument();
  expect(within(consumerTests).queryByText('Relay credential')).not.toBeInTheDocument();
  expect(within(consumerTests).queryByText('External delivery')).not.toBeInTheDocument();
  expect(within(consumerTests).queryByRole('status')).not.toBeInTheDocument();
  expect(within(consumerTests).queryByRole('alert')).not.toBeInTheDocument();

  // Run the consumer test, then verify it does not leak into any producer or other consumer.
  await act(async () => {
    fireEvent.click(within(consumerTests).getByRole('button', { name: 'Send test event' }));
  });
  expect(within(consumerTests).getByText('Test turn completed')).toBeVisible();
  expect(within(consumerTests).getByText('Consumer test reply')).toBeVisible();

  // Switch to an untested second consumer: neither producer nor default consumer results appear.
  fireEvent.click(within(consumerDialog).getByRole('button', { name: 'Close' }));
  fireEvent.click(
    screen.getByRole('button', { name: /^Consumer: Secondary consumer, cma_codex,/ }),
  );
  const secondaryDialog = screen.getByRole('complementary', { name: 'Secondary consumer' });
  const secondaryTests = within(secondaryDialog).getByRole('region', { name: 'Node test' });
  expect(within(secondaryTests).getByRole('button', { name: 'Send test event' })).toBeEnabled();
  expect(within(secondaryTests).queryByText('Consumer test reply')).not.toBeInTheDocument();
  expect(
    within(secondaryTests).queryByText(
      'Configuration check completed. External delivery was not tested.',
    ),
  ).not.toBeInTheDocument();

  // Switch to an untested second producer: neither Telegram's nor Default consumer's result appears.
  fireEvent.click(within(secondaryDialog).getByRole('button', { name: 'Close' }));
  fireEvent.click(screen.getByRole('button', { name: /^Producer: WhatsApp, NyxID relay,/ }));
  const secondProducerDialog = screen.getByRole('complementary', { name: 'WhatsApp' });
  const secondProducerTests = within(secondProducerDialog).getByRole('region', {
    name: 'Node test',
  });
  expect(
    within(secondProducerTests).getByRole('button', { name: 'Check configuration' }),
  ).toBeEnabled();
  expect(within(secondProducerTests).queryByText('Consumer test reply')).not.toBeInTheDocument();
  expect(
    within(secondProducerTests).queryByText(
      'Configuration check completed. External delivery was not tested.',
    ),
  ).not.toBeInTheDocument();

  // Reopen the original Telegram producer: only its own producer result is retained.
  fireEvent.click(within(secondProducerDialog).getByRole('button', { name: 'Close' }));
  fireEvent.click(producerNode);
  const reopenedProducer = screen.getByRole('complementary', { name: 'Telegram' });
  const reopenedProducerTests = within(reopenedProducer).getByRole('region', { name: 'Node test' });
  expect(
    within(reopenedProducerTests).getByText(
      'Configuration check completed. External delivery was not tested.',
    ),
  ).toBeVisible();
  expect(within(reopenedProducerTests).queryByText('Consumer test reply')).not.toBeInTheDocument();

  // Reopen Default consumer: only its own consumer result is retained.
  fireEvent.click(within(reopenedProducer).getByRole('button', { name: 'Close' }));
  fireEvent.click(screen.getByRole('button', { name: /^Consumer: Default consumer, nyxbot,/ }));
  const reopenedConsumer = screen.getByRole('complementary', { name: 'Default consumer' });
  const reopenedConsumerTests = within(reopenedConsumer).getByRole('region', { name: 'Node test' });
  expect(within(reopenedConsumerTests).getByText('Consumer test reply')).toBeVisible();
  expect(
    within(reopenedConsumerTests).queryByText(
      'Configuration check completed. External delivery was not tested.',
    ),
  ).not.toBeInTheDocument();

  const postCalls = fetcher.mock.calls.filter(([, init]) => init?.method === 'POST');
  expect(postCalls.map(([url]) => url)).toEqual([
    '/api/event-gateway/v1/channels/chan-isolation/sources/0/test',
    '/api/event-gateway/v1/channels/chan-isolation/consumers/default/test',
  ]);
});

it('isolates producer and consumer results across channels and in-flight completions', async () => {
  let finishProducer!: (response: Response) => void;
  const fetcher = vi.fn<typeof fetch>().mockImplementation(async (url) => {
    if (url === '/api/event-gateway/v1/channels/channel-a/sources/0/test') {
      return new Promise<Response>((resolve) => {
        finishProducer = resolve;
      });
    }
    return new Response(JSON.stringify(producerCheckPayload));
  });
  vi.stubGlobal('fetch', fetcher);

  const denied = vi.fn();
  const { rerender } = render(
    <ChannelNodeTests
      channelId="channel-a"
      channelVersion={1}
      selection={{ kind: 'producer', index: 0 }}
      denied={denied}
    />,
  );

  await userEvent.click(screen.getByRole('button', { name: 'Check configuration' }));
  expect(screen.getByRole('button', { name: 'Checking configuration…' })).toBeDisabled();

  // Switch to the consumer while the producer check is still in flight.
  rerender(
    <ChannelNodeTests
      channelId="channel-a"
      channelVersion={1}
      selection={{ kind: 'consumer', id: 'default' }}
      denied={denied}
    />,
  );
  expect(screen.getByRole('button', { name: 'Send test event' })).toBeEnabled();

  await act(async () => finishProducer(new Response(JSON.stringify(producerCheckPayload))));
  expect(
    screen.queryByText('Configuration check completed. External delivery was not tested.'),
  ).not.toBeInTheDocument();
  expect(screen.queryByText('Attached routes')).not.toBeInTheDocument();

  // Switching to the same producer index on another channel never inherits channel-a's result.
  rerender(
    <ChannelNodeTests
      channelId="channel-b"
      channelVersion={1}
      selection={{ kind: 'producer', index: 0 }}
      denied={denied}
    />,
  );
  expect(
    screen.queryByText('Configuration check completed. External delivery was not tested.'),
  ).not.toBeInTheDocument();

  // Returning to channel-a producer shows its own completed check.
  rerender(
    <ChannelNodeTests
      channelId="channel-a"
      channelVersion={1}
      selection={{ kind: 'producer', index: 0 }}
      denied={denied}
    />,
  );
  expect(
    screen.getByText('Configuration check completed. External delivery was not tested.'),
  ).toBeVisible();
});

it('isolates producer and consumer failure alerts across node switches', async () => {
  const fetcher = vi.fn<typeof fetch>().mockImplementation(async (url) => {
    if (url === '/api/event-gateway/v1/channels/chan-err/sources/0/test') {
      return new Response(JSON.stringify({ detail: 'Producer credential missing' }), {
        status: 422,
      });
    }
    return new Response(JSON.stringify({ detail: 'Consumer binding unavailable' }), {
      status: 422,
    });
  });
  vi.stubGlobal('fetch', fetcher);

  const denied = vi.fn();
  const { rerender } = render(
    <ChannelNodeTests
      channelId="chan-err"
      channelVersion={2}
      selection={{ kind: 'producer', index: 0 }}
      denied={denied}
    />,
  );

  await userEvent.click(screen.getByRole('button', { name: 'Check configuration' }));
  expect(await screen.findByText('Producer credential missing')).toBeVisible();

  rerender(
    <ChannelNodeTests
      channelId="chan-err"
      channelVersion={2}
      selection={{ kind: 'consumer', id: 'default' }}
      denied={denied}
    />,
  );
  expect(screen.getByRole('button', { name: 'Send test event' })).toBeEnabled();
  expect(screen.queryByText('Producer credential missing')).not.toBeInTheDocument();

  await userEvent.click(screen.getByRole('button', { name: 'Send test event' }));
  expect(await screen.findByText('Consumer binding unavailable')).toBeVisible();

  rerender(
    <ChannelNodeTests
      channelId="chan-err"
      channelVersion={2}
      selection={{ kind: 'producer', index: 0 }}
      denied={denied}
    />,
  );
  expect(screen.getByText('Producer credential missing')).toBeVisible();
  expect(screen.queryByText('Consumer binding unavailable')).not.toBeInTheDocument();
});
