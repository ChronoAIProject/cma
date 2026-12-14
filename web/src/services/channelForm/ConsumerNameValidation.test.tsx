import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ChannelStudio } from '../studio/ChannelStudio';
import type { Channel } from '../channelTypes';
import type { EditorSection } from '../channelForm/model';
import { fixtureProfile } from './model.fixtures';
import {
  consumerNameError,
  consumerNameErrorMessage,
  consumerNamePattern,
} from '../studio/contracts/routing';

// Mirrors the backend ConsumerName grammar boundary table in
// api/crates/cmaeg-core/tests/consumer_view.rs (`^[a-z][a-z0-9_-]{1,31}$`).
const validConsumerNames = [
  'ab',
  'qa',
  'default',
  'reviewer',
  'agent_1',
  'agent-test',
  'nyx-bot_2',
  `a${'b'.repeat(31)}`,
] as const;

const reservedGrammarValidNames = [
  'all',
  'everyone',
  'here',
  'to',
  'csm_0123456789ab',
  'csm_x',
] as const;

const invalidConsumerNames = [
  '',
  '   ',
  'a',
  'A',
  'Reviewer',
  'agentA',
  '1st',
  '_x',
  '-x',
  'bad name',
  ' default',
  'default ',
  'rev.iewer',
  'réviewer',
  `a${'b'.repeat(32)}`,
] as const;

function channelFixture(): Channel {
  return {
    channel_id: 'channel_fixture',
    record_id: 'record_fixture',
    version: 7,
    provider: { slug: 'cma', level: 'l3' },
    definition: {
      name: 'Existing channel',
      sources: [],
      profile: fixtureProfile('owner'),
      provider: { slug: 'cma', binding_id: 'binding_original' },
      reply: { ack_after_ms: 1500 },
      routing: {
        version: 1,
        default_consumer: { name: 'default' },
        consumers: [
          {
            id: 'csm_0123456789ab',
            name: 'reviewer',
            label: 'Review',
            profile: fixtureProfile('owner'),
            profile_digest: 'digest',
            provider: { slug: 'cma', binding_id: 'binding_reviewer' },
            agent_key_hash: 'public_hash',
            pending: false,
            created_at: '2026-10-01T00:00:00Z',
          },
        ],
        rules: [],
        default_targets: ['default'],
        max_targets: 4,
        reply_label: 'auto',
      },
    },
    endpoints: {
      custom_event_url: 'https://example.test/events',
      nyxid_callback_url: 'https://example.test/callback',
    },
  };
}

afterEach(() => vi.unstubAllGlobals());

describe('consumerNameError', () => {
  it.each(validConsumerNames)('accepts valid consumer name %j', (value) => {
    expect(consumerNameError(value)).toBeUndefined();
  });

  it.each(reservedGrammarValidNames)(
    'leaves grammar-valid reserved word %j for backend authority',
    (value) => {
      expect(consumerNameError(value)).toBeUndefined();
    },
  );

  it.each([...invalidConsumerNames, undefined, null])(
    'rejects invalid consumer name %j',
    (value) => {
      expect(consumerNameError(value)).toBe(consumerNameErrorMessage);
    },
  );
});

describe('Consumer policy form validation', () => {
  it('enforces consumer name grammar on the default consumer and blocks invalid saves', async () => {
    const channel = channelFixture();
    const fetcher = vi.fn().mockImplementation(async (_url, init) => {
      const { routing } = JSON.parse(String(init?.body));
      return Response.json({
        ...channel,
        version: 8,
        definition: { ...channel.definition, routing },
      });
    });
    vi.stubGlobal('fetch', fetcher);

    render(
      <ChannelStudio
        channel={channel}
        section={{ kind: 'consumer', id: 'default' }}
        onDone={vi.fn()}
        denied={vi.fn()}
      />,
    );

    const input = screen.getByRole('textbox', { name: 'Consumer name' }) as HTMLInputElement;
    const save = screen.getByRole('button', { name: 'Save consumer policy' });
    expect(input).toHaveValue('default');
    expect(input).toHaveAttribute('required');
    expect(input).toHaveAttribute('minlength', '2');
    expect(input).toHaveAttribute('maxlength', '32');
    expect(input).toHaveAttribute('pattern', consumerNamePattern);
    expect(input).toBeValid();
    expect(input).not.toHaveAttribute('aria-invalid');
    expect(save).toBeEnabled();

    for (const invalid of invalidConsumerNames) {
      fireEvent.change(input, { target: { value: invalid } });
      expect(input).toBeInvalid();
      expect(input.validity.valid).toBe(false);
      expect(input).toHaveAttribute('aria-invalid', 'true');
      expect(input).toHaveAccessibleDescription(`Required. ${consumerNameErrorMessage}`);
      expect(screen.getByText(consumerNameErrorMessage)).toBeVisible();
      expect(save).toBeDisabled();
      fireEvent.submit(save.closest('form')!);
      expect(fetcher).not.toHaveBeenCalled();
    }

    for (const valid of ['qa', 'agent_1', 'agent-test', `a${'b'.repeat(31)}`]) {
      fireEvent.change(input, { target: { value: valid } });
      expect(input).toBeValid();
      expect(input.validity.valid).toBe(true);
      expect(input).not.toHaveAttribute('aria-invalid');
      expect(screen.queryByText(consumerNameErrorMessage)).not.toBeInTheDocument();
      expect(save).toBeEnabled();
    }

    fireEvent.change(input, { target: { value: 'agent-test' } });
    await userEvent.click(save);
    await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
    expect(fetcher.mock.calls[0]![0]).toBe(
      '/api/event-gateway/v1/channels/channel_fixture/routing',
    );
    expect(JSON.parse(String(fetcher.mock.calls[0]![1]?.body))).toMatchObject({
      expected_version: 7,
      routing: { default_consumer: { name: 'agent-test' } },
    });
    await screen.findByText('Changes saved.');
  });

  it.each([
    ['default', 'all', '/routing/default_consumer/name'],
    ['csm_0123456789ab', 'csm_x', '/routing/consumers/0/name'],
  ] as const)(
    'surfaces backend-authoritative reserved-name refusal on %s consumer name field',
    async (consumerId, reservedName, pointer) => {
      const channel = channelFixture();
      const serverReason = 'must be a unique, unreserved consumer name';
      const fetcher = vi
        .fn<typeof fetch>()
        .mockResolvedValueOnce(
          new Response(
            JSON.stringify({
              status: 400,
              code: 'invalid_request',
              detail: `${pointer}: ${serverReason}`,
            }),
            { status: 400, headers: { 'Content-Type': 'application/problem+json' } },
          ),
        )
        .mockImplementationOnce(async (_url, init) => {
          const { routing } = JSON.parse(String(init?.body));
          return Response.json({
            ...channel,
            version: 8,
            definition: { ...channel.definition, routing },
          });
        });
      vi.stubGlobal('fetch', fetcher);

      render(
        <ChannelStudio
          channel={channel}
          section={{ kind: 'consumer', id: consumerId }}
          onDone={vi.fn()}
          denied={vi.fn()}
        />,
      );

      const input = screen.getByRole('textbox', { name: 'Consumer name' });
      const save = screen.getByRole('button', { name: 'Save consumer policy' });
      fireEvent.change(input, { target: { value: reservedName } });
      expect(input).toBeValid();
      expect(save).toBeEnabled();

      await userEvent.click(save);
      const alert = await screen.findByRole('alert');
      expect(alert).toHaveTextContent(`Consumer name: ${serverReason}`);
      expect(input).toHaveAttribute('aria-invalid', 'true');
      expect(input).toBeInvalid();
      expect(input).toHaveFocus();
      expect(screen.getByText(serverReason)).toBeVisible();

      fireEvent.change(input, { target: { value: 'qa' } });
      expect(input).toBeValid();
      expect(input).not.toHaveAttribute('aria-invalid');
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();

      await userEvent.click(screen.getByRole('button', { name: 'Save consumer policy' }));
      await screen.findByText('Changes saved.');
      expect(fetcher).toHaveBeenCalledTimes(2);
    },
  );

  it('keeps channel routing saves unblocked by an unsaved invalid consumer name draft', () => {
    const channel = channelFixture();
    const view = (section: EditorSection) => (
      <ChannelStudio channel={channel} section={section} onDone={vi.fn()} denied={vi.fn()} />
    );
    const { rerender } = render(view({ kind: 'consumer', id: 'default' }));
    fireEvent.change(screen.getByRole('textbox', { name: 'Consumer name' }), {
      target: { value: 'A' },
    });
    expect(screen.getByRole('button', { name: 'Save consumer policy' })).toBeDisabled();

    rerender(view({ kind: 'channel' }));
    expect(screen.getByRole('button', { name: 'Save routing' })).toBeEnabled();
  });
});
