import { renderWithQueryClient } from '../test/query';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { ChannelPartitionRecovery } from './ChannelPartitionRecovery';
import { ChannelActivityView } from './ChannelActivity';
import { ChannelActivityPreview } from './ChannelActivityPreview';
import { ChannelNodeTests } from './ChannelNodeTests';
import { recoveryConsumers } from './partitionRecovery';
import type { Channel } from './channelTypes';
import type { ActivityConsumer, ChannelActivityFeed } from './useChannelActivity';

const channel: Channel = {
  channel_id: 'channel',
  record_id: 'record',
  version: 3,
  provider: { slug: 'cma_codex', level: 'l1' },
  definition: {
    name: 'Channel',
    sources: [],
    provider: { slug: 'cma_codex', target: { type: 'profile' } },
  },
  endpoints: {
    custom_event_url: 'https://example.test/events',
    nyxid_callback_url: 'https://example.test/callback',
  },
};
const session = {
  authenticated: true as const,
  subject: 'owner',
  expires_at: 9999999999,
  permissions: ['cma-eg:channels:read', 'cma-eg:channels:update'],
};
const inspection = {
  consumer_id: 'default',
  transport_conversation_id: 'transport',
  reset_advice: { eligible: true, reason: null },
  mapping: {
    binding_id: 'binding',
    generation: 1,
    conversation_id: 'original',
    agent_id: 'old-agent',
    state: 'ready',
    agent_status: 'deleted',
  },
};
const receipt = {
  consumer_id: 'default',
  transport_conversation_id: 'transport',
  reset: {
    binding_id: 'binding',
    generation: 1,
    conversation_id: 'successor-conversation',
    incarnation: 1,
    previous_agent_id: 'old-agent',
    previous_conversation_id: 'original',
    successor_agent_id: 'successor',
    state: 'reserved',
  },
};
const refused = (consumer_id: string, refusal_code: string): ActivityConsumer => ({
  consumer_id,
  display_name: consumer_id,
  refusal_code,
  state: 'refused',
  deliveries: [],
});
const feed: ChannelActivityFeed = {
  page: {
    items: [
      {
        event_id: 'event',
        source: { type: 'custom' },
        actor: { id: 'person' },
        conversation: { id: 'display-only', kind: 'thread' },
        occurred_at: '2026-11-30T00:00:00Z',
        received_at: '2026-11-30T00:00:01Z',
        consumers: [
          refused('unavailable-consumer', 'partition_agent_unavailable'),
          refused('missing-consumer', 'partition_agent_missing'),
          refused('temporary-consumer', 'provider_unavailable'),
        ],
      },
    ],
    cursor: 'cursor',
    retention_days: 7,
    limit: 50,
    has_more: false,
  },
  connection: 'live',
  retry: vi.fn(),
};

afterEach(() => {
  sessionStorage.clear();
  vi.unstubAllGlobals();
});

function recovery({
  value = channel,
  permissions = session.permissions,
  writable = true,
}: { value?: Channel; permissions?: string[]; writable?: boolean } = {}) {
  return renderWithQueryClient(
    <ChannelPartitionRecovery
      channel={value}
      consumers={recoveryConsumers(value)}
      session={{ ...session, permissions }}
      active
      writable={writable}
      requested={{ consumer: 'default' }}
      denied={vi.fn()}
    />,
  );
}
function inspect(key = ' original + subject ') {
  fireEvent.change(screen.getByRole('textbox', { name: 'Exact partition key' }), {
    target: { value: key },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Inspect partition' }));
}

it('shows three different explanations and links the owner to the exact consumer', () => {
  const open = vi.fn();
  render(
    <>
      <ChannelActivityPreview feed={feed} />
      <ChannelActivityView feed={feed} inspectPartition={(consumer) => () => open(consumer)} />
    </>,
  );
  const latest = within(screen.getByRole('region', { name: 'Latest channel activity' }));
  expect(latest.getByText(/cannot accept input/)).toBeVisible();
  expect(latest.getByText(/could not be found/)).toBeVisible();
  expect(latest.getByText(/provider could not be reached/)).toBeVisible();
  const facts = (consumer: string) =>
    within(
      screen.getByRole('region', {
        name: `Response and delivery for ${consumer}, event event`,
      }),
    );
  fireEvent.click(facts('unavailable-consumer').getByRole('button', { name: 'Inspect partition' }));
  fireEvent.click(facts('missing-consumer').getByRole('button', { name: 'Inspect partition' }));
  expect(open.mock.calls).toEqual([['unavailable-consumer'], ['missing-consumer']]);
  expect(facts('temporary-consumer').queryByRole('button')).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Reset deleted partition' })).not.toBeInTheDocument();
});

it('shows the temporary provider explanation in the consumer test', async () => {
  vi.stubGlobal(
    'fetch',
    vi
      .fn()
      .mockResolvedValue(
        Response.json(
          { code: 'provider_unavailable', detail: 'provider unavailable' },
          { status: 503 },
        ),
      ),
  );
  render(<ChannelNodeTests channelId="channel" selection={{ kind: 'channel' }} denied={vi.fn()} />);
  fireEvent.click(screen.getByRole('button', { name: 'Send test event' }));
  expect(await screen.findByText(/provider could not be reached/)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Inspect partition' })).not.toBeInTheDocument();
});

it.each([
  { status: 'ready', message: /Mapped Agent status: ready/ },
  { status: null, message: /no retained Agent deletion record/ },
  { status: undefined, message: /did not report the Agent status/ },
])('shows $status without offering reset', async ({ status, message }) => {
  const fetcher = vi.fn().mockResolvedValue(
    Response.json({
      ...inspection,
      reset_advice: { eligible: false, reason: 'partition_reset_agent_not_deleted' },
      mapping: { ...inspection.mapping, agent_status: status },
    }),
  );
  vi.stubGlobal('fetch', fetcher);
  recovery();
  inspect();
  expect(await screen.findByText(message)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Reset deleted partition' })).not.toBeInTheDocument();
  expect(fetcher).toHaveBeenCalledTimes(1);
});

it.each([
  {
    advice: undefined,
    message: /could not verify reset eligibility/,
  },
  {
    advice: { eligible: false, reason: 'partition_reset_cleanup_pending' },
    message: /cleanup is still in progress/,
  },
  {
    advice: { eligible: false, reason: 'partition_reset_disabled' },
    message: /reset is currently disabled/,
  },
  {
    advice: { eligible: false, reason: 'partition_reset_eligibility_unknown' },
    message: /could not verify reset eligibility/,
  },
  {
    advice: { eligible: true, reason: 'partition_reset_parents_unavailable' },
    message: /could not verify reset eligibility/,
  },
  {
    advice: { eligible: 'true', reason: null },
    message: /could not be inspected/,
  },
])('only offers a new reset on affirmative advice: $advice', async ({ advice, message }) => {
  const fetcher = vi.fn().mockResolvedValue(Response.json({ ...inspection, reset_advice: advice }));
  vi.stubGlobal('fetch', fetcher);
  recovery();
  inspect();
  expect(await screen.findByText(message)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Reset deleted partition' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Confirm reset' })).not.toBeInTheDocument();
  expect(fetcher).toHaveBeenCalledTimes(1);
  expect(sessionStorage.length).toBe(0);
});

it.each([false, true])(
  'explains a profile revision change without overriding reset advice (%s)',
  async (eligible) => {
    const fetcher = vi.fn().mockResolvedValue(
      Response.json({
        ...inspection,
        assigned_profile_digest: 'assigned',
        desired_profile_drift: {
          profile_digest: 'current',
          prompt: true,
          skills: false,
          model: false,
          service_scope: false,
        },
        reset_advice: { eligible, reason: eligible ? null : 'partition_reset_eligibility_unknown' },
      }),
    );
    vi.stubGlobal('fetch', fetcher);
    recovery();
    inspect();
    expect(await screen.findByText(/assigned to a different profile revision/)).toBeVisible();
    if (eligible) {
      const reset = screen.getByRole('button', { name: 'Reset deleted partition' });
      fireEvent.click(reset);
      const explanation = /using the current channel profile/;
      expect(screen.getByText(explanation)).toBeVisible();
      expect(screen.getByRole('button', { name: 'Keep it' })).toHaveAccessibleDescription(
        explanation,
      );
      expect(screen.getByRole('button', { name: 'Confirm reset' })).toHaveAccessibleDescription(
        explanation,
      );
    } else {
      expect(screen.getByText(/could not verify reset eligibility/)).toBeVisible();
      expect(
        screen.queryByRole('button', { name: 'Reset deleted partition' }),
      ).not.toBeInTheDocument();
    }
    expect(fetcher).toHaveBeenCalledTimes(1);
  },
);

it('does not allow a reset when inspection cannot access the mapping', async () => {
  const fetcher = vi.fn().mockResolvedValue(new Response(null, { status: 404 }));
  vi.stubGlobal('fetch', fetcher);
  recovery();
  inspect();
  expect(await screen.findByText(/No accessible mapping was found/)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Reset deleted partition' })).not.toBeInTheDocument();
  expect(fetcher).toHaveBeenCalledTimes(1);
});

it.each([
  {
    kind: 'read-only',
    permissions: ['cma-eg:channels:read'],
    writable: true,
    borrowed: false,
    message: /with update access/,
  },
  {
    kind: 'stale',
    permissions: session.permissions,
    writable: false,
    borrowed: false,
    message: /with update access/,
  },
  {
    kind: 'borrowed',
    permissions: session.permissions,
    writable: true,
    borrowed: true,
    message: /borrows an existing Agent/,
  },
])(
  'can read a $kind mapping without offering reset',
  async ({ permissions, writable, borrowed, message }) => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(Response.json(inspection)));
    const value = borrowed
      ? {
          ...channel,
          definition: {
            ...channel.definition,
            provider: {
              slug: 'cma_codex',
              target: { type: 'existing_agent' as const, agent_id: 'old-agent' },
            },
          },
        }
      : channel;
    recovery({ value, permissions, writable });
    inspect();
    expect(await screen.findByText(message)).toBeVisible();
    expect(
      screen.queryByRole('button', { name: 'Reset deleted partition' }),
    ).not.toBeInTheDocument();
  },
);

it.each([
  ['partition_reset_disabled', /currently disabled/],
  ['partition_reset_cleanup_pending', /cleanup is still in progress/],
  ['partition_reset_parents_unavailable', /parent Sandbox or Workspace is unavailable/],
])('explains %s and requires another inspection', async (detail, message) => {
  const fetcher = vi
    .fn()
    .mockResolvedValueOnce(Response.json(inspection))
    .mockResolvedValueOnce(Response.json({ code: 'conflict', detail }, { status: 409 }));
  vi.stubGlobal('fetch', fetcher);
  recovery();
  inspect();
  fireEvent.click(await screen.findByRole('button', { name: 'Reset deleted partition' }));
  expect(fetcher).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole('button', { name: 'Confirm reset' }));
  expect(await screen.findByText(message)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Retry original reset' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Reset deleted partition' })).not.toBeInTheDocument();
  expect(fetcher).toHaveBeenCalledTimes(2);
});

it('announces progress until the first reset actually needs recovery', async () => {
  let respond!: (response: Response) => void;
  const pending = new Promise<Response>((resolve) => {
    respond = resolve;
  });
  const fetcher = vi
    .fn()
    .mockResolvedValueOnce(Response.json(inspection))
    .mockReturnValueOnce(pending);
  vi.stubGlobal('fetch', fetcher);
  recovery();
  inspect();
  fireEvent.click(await screen.findByRole('button', { name: 'Reset deleted partition' }));
  const confirm = screen.getByRole('button', { name: 'Confirm reset' });
  confirm.focus();
  fireEvent.click(confirm);

  const retry = { name: 'Retry original reset' };
  const previousReset = /A previous reset is awaiting confirmation/;
  expect(screen.queryByText(previousReset)).not.toBeInTheDocument();
  expect(screen.queryByRole('button', retry)).not.toBeInTheDocument();
  const progress = screen.getByText('Resetting partition…');
  expect(progress).toHaveAttribute('role', 'status');
  expect(progress).toBeVisible();
  const inspectButton = screen.getByRole('button', { name: 'Inspect partition' });
  expect(inspectButton).toHaveFocus();

  respond(Response.json({ code: 'unavailable' }, { status: 503 }));
  expect(await screen.findByText(/outcome is unknown/)).toBeVisible();
  expect(screen.queryByText('Resetting partition…')).not.toBeInTheDocument();
  expect(screen.getByText(previousReset).closest('[role="alert"]')).toBeVisible();
  expect(screen.getByRole('button', retry)).toBeEnabled();
  expect(inspectButton).toHaveFocus();
});

it('requires a fresh inspection when a partition key changes during confirmation', async () => {
  const fetcher = vi.fn().mockResolvedValue(Response.json(inspection));
  vi.stubGlobal('fetch', fetcher);
  recovery();
  inspect();
  fireEvent.click(await screen.findByRole('button', { name: 'Reset deleted partition' }));
  expect(screen.getByRole('button', { name: 'Confirm reset' })).toBeVisible();
  fireEvent.change(screen.getByRole('textbox', { name: 'Exact partition key' }), {
    target: { value: 'other partition' },
  });
  expect(screen.queryByRole('button', { name: 'Confirm reset' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Reset deleted partition' })).not.toBeInTheDocument();
  expect(fetcher).toHaveBeenCalledTimes(1);
  expect(sessionStorage.length).toBe(0);
});

it('keeps the exact request across remount and a conflict until a scoped receipt arrives', async () => {
  const key = ' original + subject ';
  const fetcher = vi
    .fn()
    .mockResolvedValueOnce(Response.json(inspection))
    .mockRejectedValueOnce(new DOMException('Timeout', 'TimeoutError'))
    .mockResolvedValueOnce(
      Response.json({
        ...inspection,
        reset_advice: { eligible: false, reason: 'partition_reset_eligibility_unknown' },
      }),
    )
    .mockResolvedValueOnce(
      Response.json(
        { code: 'conflict', detail: 'partition_reset_mapping_changed' },
        { status: 409 },
      ),
    )
    .mockResolvedValueOnce(Response.json({ ...receipt, consumer_id: 'csm_aaaaaaaaaaaa' }))
    .mockResolvedValueOnce(Response.json(receipt));
  vi.stubGlobal('fetch', fetcher);
  const first = recovery();
  inspect(key);
  const reset = await screen.findByRole('button', { name: 'Reset deleted partition' });
  expect(fetcher).toHaveBeenCalledTimes(1);
  const read = new URL(fetcher.mock.calls[0]![0], 'https://example.test');
  expect(read.pathname).toBe('/api/event-gateway/v1/channels/channel/partition');
  expect(read.searchParams.get('partition_key')).toBe(key);
  expect(read.searchParams.get('consumer_id')).toBe('default');
  fireEvent.click(reset);
  expect(fetcher).toHaveBeenCalledTimes(1);
  expect(sessionStorage.length).toBe(0);
  fireEvent.click(screen.getByRole('button', { name: 'Confirm reset' }));
  expect(await screen.findByText(/outcome is unknown/)).toBeVisible();
  first.unmount();

  recovery({ value: { ...channel, version: 4 } });
  const retry = () => fireEvent.click(screen.getByRole('button', { name: 'Retry original reset' }));
  expect(fetcher).toHaveBeenCalledTimes(2);
  inspect(key);
  expect(await screen.findByText(/could not verify reset eligibility/)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Reset deleted partition' })).not.toBeInTheDocument();
  retry();
  expect(await screen.findByText(/earlier reset still needs confirmation/)).toBeVisible();
  retry();
  expect(await screen.findByText(/outcome is unknown/)).toBeVisible();
  retry();
  expect(await screen.findByText(/successor Agent is reserved/)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Retry original reset' })).not.toBeInTheDocument();
  expect(sessionStorage.length).toBe(0);

  const writes = fetcher.mock.calls.filter(([, init]) => init?.method === 'POST');
  expect(writes).toHaveLength(4);
  const [url, init] = writes[0]!;
  expect(url).toBe('/api/event-gateway/v1/channels/channel/partition/resets');
  expect(init.headers['Idempotency-Key']).toMatch(/^[!-~]{1,128}$/);
  expect(JSON.parse(init.body)).toEqual({
    partition_key: key,
    expected_version: 3,
    expected_agent_id: 'old-agent',
  });
  for (const [retryUrl, retryInit] of writes) {
    expect(retryUrl).toBe(url);
    expect(retryInit.body).toBe(init.body);
    expect(retryInit.headers['Idempotency-Key']).toBe(init.headers['Idempotency-Key']);
  }
});
