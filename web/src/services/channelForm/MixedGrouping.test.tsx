import { chooseStudioSource, enterChannelField, nextStudioStep } from './fields.test-support';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ChannelStudio } from '../studio/ChannelStudio';
import type { Channel } from '../channelTypes';
import { RelayCapabilitiesContext, type RelayDiscovery } from '../RelayCapabilities';
import { defaultSource } from './model';

afterEach(() => vi.unstubAllGlobals());

const discovery = {
  status: 'ready',
  authoring: { dynamic_sources_writes_enabled: true, platforms: [] },
} as unknown as RelayDiscovery;

function mixedChannel(mode: 'new' | 'saved') {
  const fetcher = vi.fn();
  vi.stubGlobal('fetch', fetcher);
  const channel: Channel = {
    channel_id: 'synthetic-channel',
    record_id: 'synthetic-record',
    version: 2,
    provider: { slug: 'cma_codex', level: 'l3' },
    endpoints: { custom_event_url: '', nyxid_callback_url: '' },
    definition: {
      name: 'Mixed channel',
      sources: [defaultSource('nyxid_relay'), defaultSource('custom')],
      partition: { version: 1, key: 'conversation', custom_key: 'event_subject' },
      reply: { auto_final: true, sinks: [{ type: 'source' }] },
    },
  };
  render(
    <RelayCapabilitiesContext value={discovery}>
      <ChannelStudio
        channel={mode === 'saved' ? channel : undefined}
        ownerSubject="owner"
        onDone={vi.fn()}
        denied={vi.fn()}
      />
    </RelayCapabilitiesContext>,
  );
  if (mode === 'new') {
    chooseStudioSource('Telegram');
    enterChannelField('Bot ID', '123456');
    enterChannelField('Channel name', 'Mixed channel');
    fireEvent.click(screen.getByRole('button', { name: 'Add source' }));
    chooseStudioSource('Custom webhook');
    choose('Authentication method', 'NyxID agent key');
    nextStudioStep();
    choose('Group incoming messages by', 'Each conversation');
  }
  return fetcher;
}

function choiceButton(label: string) {
  const field = screen.getByText(label, { selector: 'label' }).parentElement!;
  return within(field).getByLabelText(label, { selector: 'button' });
}

function choose(label: string, option: string) {
  fireEvent.click(choiceButton(label));
  const listbox = document.querySelector<HTMLElement>('[role="listbox"]');
  expect(listbox).toBeTruthy();
  fireEvent.click(within(listbox!).getByRole('option', { name: option }));
}

function expectCustomGrouping(label: string, sameGroupingDisabled: boolean) {
  const grouping = choiceButton('Group custom events by');
  expect(grouping).toHaveTextContent(label);
  fireEvent.click(grouping);
  const listbox = document.querySelector<HTMLElement>('[role="listbox"]');
  expect(listbox).toBeTruthy();
  const options = within(listbox!);
  const selected = options.getByRole('option', { selected: true });
  expect(selected).toHaveTextContent(label);
  expect(selected).not.toHaveAttribute('aria-disabled', 'true');
  const same = options.getByRole('option', { name: /Use the same grouping/ });
  if (sameGroupingDisabled) {
    expect(same).toHaveAttribute('aria-disabled', 'true');
    expect(same).not.toHaveAttribute('aria-selected', 'true');
  } else {
    expect(same).not.toHaveAttribute('aria-disabled', 'true');
    expect(same).toHaveAttribute('aria-selected', 'true');
    expect(
      options.getByRole('option', { name: /A new conversation for every event/ }),
    ).toHaveAttribute('aria-disabled', 'true');
  }
  fireEvent.keyDown(listbox!, { key: 'Escape' });
}

describe.each(['new', 'saved'] as const)('%s mixed channel', (mode) => {
  it.each(['Each event subject', 'A new conversation for every event'])(
    'restores an enabled custom grouping after sharing conversations from %s',
    (initial) => {
      const fetcher = mixedChannel(mode);
      expectCustomGrouping('Each event subject', true);
      if (initial !== 'Each event subject') {
        choose('Group custom events by', initial);
        expectCustomGrouping(initial, true);
      }

      choose('Group incoming messages by', 'One shared conversation');
      expectCustomGrouping('Use the same grouping', false);
      choose('Group incoming messages by', 'Each conversation');
      expect(choiceButton('Group incoming messages by')).toHaveTextContent('Each conversation');
      expectCustomGrouping('Each event subject', true);

      if (mode === 'new') {
        fireEvent.click(screen.getByRole('button', { name: 'Back' }));
        fireEvent.click(screen.getByRole('button', { name: 'Editing source' }));
        expect(screen.getByRole('option', { name: 'Telegram' })).toBeVisible();
        expect(screen.getByRole('option', { name: 'Custom webhook' })).toBeVisible();
      }
      expect(fetcher).not.toHaveBeenCalled();
    },
  );

  it('preserves a valid explicit custom grouping across chat groupings', () => {
    mixedChannel(mode);
    choose('Group custom events by', 'A new conversation for every event');
    for (const label of ['Each thread', 'Each sender in each conversation', 'Each conversation']) {
      choose('Group incoming messages by', label);
      expect(choiceButton('Group incoming messages by')).toHaveTextContent(label);
      expectCustomGrouping('A new conversation for every event', true);
    }
  });
});

it.each(['conversation_and_sender', 'thread'])(
  'restores inherited %s grouping on a saved Telegram-only channel',
  async (key) => {
    const channel: Channel = {
      channel_id: 'synthetic-channel',
      record_id: 'synthetic-record',
      version: 2,
      provider: { slug: 'cma_codex', level: 'l3' },
      endpoints: { custom_event_url: '', nyxid_callback_url: '' },
      definition: {
        name: 'Telegram channel',
        sources: [{ ...defaultSource('nyxid_relay'), route_ids: ['first', 'second'] }],
        partition: { version: 1, key, custom_key: 'event_subject' },
        reply: { auto_final: true, sinks: [{ type: 'source' }] },
      },
    };
    const fetcher = vi.fn<typeof fetch>().mockImplementation(async (_url, init) => {
      const body = JSON.parse(String(init?.body));
      return Response.json({
        ...channel,
        version: 3,
        definition: { ...channel.definition, ...body },
      });
    });
    vi.stubGlobal('fetch', fetcher);
    render(
      <RelayCapabilitiesContext value={discovery}>
        <ChannelStudio channel={channel} onDone={vi.fn()} denied={vi.fn()} />
      </RelayCapabilitiesContext>,
    );
    fireEvent.click(choiceButton('Group custom events by'));
    const inherit = screen.getByRole('option', { name: /Use the same grouping/ });
    expect(inherit).not.toHaveAttribute('aria-disabled', 'true');
    fireEvent.click(inherit);
    expect(screen.queryByText('Group custom events by', { selector: 'label' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Save configuration' }));
    await screen.findByText('Changes saved.');
    const body = JSON.parse(String(fetcher.mock.calls[0]?.[1]?.body));
    expect(body.partition).toEqual({ version: 1, key });
    expect(body.sources[0].route_ids).toEqual(['first', 'second']);
  },
);
