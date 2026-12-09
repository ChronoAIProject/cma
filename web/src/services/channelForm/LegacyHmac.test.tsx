import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { teamChannel } from '../../../build/fixtures/eventGateway';
import { ChannelStudio } from '../studio/ChannelStudio';
import type { Channel } from '../channelTypes';
import { fixtureProfile } from './model.fixtures';

afterEach(() => vi.unstubAllGlobals());

it.each(['producer', 'channel'] as const)(
  'keeps a saved HMAC reference editable during an unrelated %s update',
  async (kind) => {
    const channel: Channel = {
      ...teamChannel,
      definition: {
        ...teamChannel.definition,
        profile: fixtureProfile('local-owner'),
        partition: { version: 1, key: 'event_subject' },
        sources: [{ type: 'custom', auth: { type: 'hmac', key_id: ' legacy' } }],
        reply: {
          auto_final: true,
          ack_after_ms: 0,
          sinks: [
            { type: 'result_webhook', url: 'https://example.test/result', hmac_key_id: ' legacy' },
          ],
        },
      },
    };
    const fetcher = vi
      .fn<typeof fetch>()
      .mockResolvedValue(Response.json({ ...channel, version: channel.version + 1 }));
    vi.stubGlobal('fetch', fetcher);
    render(
      <ChannelStudio
        channel={channel}
        section={kind === 'producer' ? { kind, index: 0 } : { kind }}
        denied={vi.fn()}
        onDone={vi.fn()}
      />,
    );
    const label = kind === 'producer' ? 'HMAC key ID' : 'Destination 1 HMAC key ID';
    const id = screen.getByLabelText(label);
    expect(id).toHaveValue(' legacy');
    expect(id).toBeValid();
    fireEvent.change(id, { target: { value: ' changed' } });
    expect(id).toBeInvalid();
    fireEvent.change(id, { target: { value: ' legacy' } });
    expect(id).toBeValid();
    fireEvent.change(
      screen.getByLabelText(kind === 'producer' ? 'Prompt template' : 'Channel name'),
      {
        target: { value: 'Unrelated edit' },
      },
    );
    fireEvent.click(
      screen.getByRole('button', {
        name: kind === 'producer' ? 'Save producer' : 'Save configuration',
      }),
    );
    await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
    const request = JSON.parse(String(fetcher.mock.calls[0]?.[1]?.body));
    expect(request).not.toHaveProperty('credentials');
    expect(
      kind === 'producer' ? request.sources[0].auth.key_id : request.reply.sinks[0].hmac_key_id,
    ).toBe(' legacy');
  },
);
