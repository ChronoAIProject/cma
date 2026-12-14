import {
  chooseStudioSource,
  enterChannelField,
  enterStudioAgent,
  nextStudioStep,
} from './fields.test-support';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { RelayCapabilitiesContext, type RelayDiscovery } from '../RelayCapabilities';
import { ChannelStudio } from '../studio/ChannelStudio';
import type { Channel } from '../channelTypes';
import {
  fitPartition,
  partitionIssue,
  partitionKeyUnavailable,
  replyIssue,
  schemaIssue,
  validateAuthoringRules,
} from '../studio/contracts/grouping';
import { channelCredentials, defaultSource, type Fields } from './model';

afterEach(() => vi.unstubAllGlobals());

const advertised = (dynamic: boolean) =>
  ({
    status: 'ready',
    authoring: {
      dynamic_sources_writes_enabled: dynamic,
      platforms: [
        {
          id: 'telegram',
          label: 'Telegram',
          verification_modes: [{ id: 'native_event', writes_enabled: true }],
        },
      ],
    },
  }) as unknown as RelayDiscovery;
const legacy = advertised(false);
const extended = advertised(true);
const unknown: RelayDiscovery = { status: 'failed' };
const custom = defaultSource('custom');
const relay = defaultSource('nyxid_relay');

it.each(['nyxid_relay', 'telegram'])('disallows thread grouping with WhatsApp and %s', (type) => {
  const chat = defaultSource(type);
  const whatsapp = defaultSource('whatsapp');
  for (const sources of [
    [chat, whatsapp],
    [whatsapp, chat],
  ]) {
    expect(partitionKeyUnavailable(extended, 'thread', sources)).toMatch(/WhatsApp/);
    expect(partitionIssue(extended, { key: 'thread' }, sources)?.message).toMatch(/WhatsApp/);
  }
  expect(partitionKeyUnavailable(extended, 'thread', [chat])).toBeUndefined();
});

it.each(['relay', 'custom'])('adds a supported source when starting with %s', (first) => {
  newChannel(extended);
  if (first === 'custom') chooseStudioSource('Custom webhook');
  else chooseStudioSource('Telegram', 'Relay');
  fireEvent.click(screen.getByRole('button', { name: 'Add source' }));
  chooseStudioSource('Telegram', 'Direct');
  expect(screen.getByLabelText('Bot ID')).toBeVisible();
  if (first === 'relay') {
    fireEvent.click(screen.getByRole('button', { name: 'Editing source' }));
    expect(screen.getByRole('option', { name: 'Telegram · Relay' })).toBeVisible();
  }
});

it('limits Direct Discord to one source and allows it again after removal', () => {
  newChannel({
    ...extended,
    authoring: {
      ...extended.authoring!,
      native_discord_writes_enabled: true,
      native_discord_auto_activation_enabled: true,
      multi_consumer_writes_enabled: true,
    },
  });
  chooseStudioSource('Discord');
  fireEvent.click(screen.getByRole('button', { name: 'Add source' }));
  expect(screen.getByRole('radio', { name: 'Discord' })).toBeDisabled();
  chooseStudioSource('Telegram');
  choose('Editing source', 'Discord');
  fireEvent.click(screen.getByRole('button', { name: 'Remove source' }));
  fireEvent.click(screen.getByRole('button', { name: 'Add source' }));
  expect(screen.getByRole('radio', { name: 'Discord' })).toBeEnabled();
  chooseStudioSource('Discord');
  expect(screen.getByLabelText('Discord bot user ID')).toBeVisible();
});

it('explains why a retained synchronous reply does not serve Telegram', () => {
  newChannel(extended);
  connectCustom();
  choose('Destination 1 type', 'Synchronous response');
  nextStudioStep();
  expect(
    within(screen.getByLabelText('Delivery pipeline')).getByText('Automatic final replies'),
  ).toBeVisible();
  back();
  back();
  chooseStudioSource('Telegram');
  enterChannelField('Bot ID', '123456');
  nextStudioStep();
  nextStudioStep();
  expect(screen.getByRole('heading', { name: 'Fix these fields to continue' })).toBeVisible();
  expect(
    screen.getAllByText(/Synchronous response requires a Custom event producer/).length,
  ).toBeGreaterThan(0);
  fireEvent.click(screen.getByLabelText('Destination 1 type', { selector: 'button' }));
  expect(screen.getByRole('option', { name: /Synchronous response/ })).toHaveAttribute(
    'aria-disabled',
    'true',
  );
});

function newChannel(discovery: RelayDiscovery = { status: 'legacy' }) {
  const fetcher = vi.fn();
  vi.stubGlobal('fetch', fetcher);
  render(
    <RelayCapabilitiesContext value={discovery}>
      <ChannelStudio ownerSubject="owner" onDone={vi.fn()} denied={vi.fn()} />
    </RelayCapabilitiesContext>,
  );
  return fetcher;
}
function choose(label: string, option: string) {
  fireEvent.click(screen.getByLabelText(label, { selector: 'button' }));
  fireEvent.click(screen.getByRole('option', { name: option }));
}

function back() {
  fireEvent.click(screen.getByRole('button', { name: 'Back' }));
}

function fillAgent() {
  enterChannelField('Model', 'gpt-fixture');
  enterChannelField('Provider agent key', 'fixture-provider');
}

function connectCustom() {
  chooseStudioSource('Custom webhook');
  choose('Authentication method', 'NyxID agent key');
  enterChannelField('Channel name', 'Custom event channel');
  nextStudioStep();
  fillAgent();
}

it('refuses partition shapes with the exact pointer and message the v1 gateway returns', () => {
  expect(partitionIssue(legacy, { version: 1, key: 'conversation_and_sender' }, [custom])).toEqual({
    path: '/partition/key',
    message: 'custom sources require fixed, event_subject, or per_event',
  });
  expect(partitionIssue(extended, { version: 1, key: 'conversation' }, [custom])).toEqual({
    path: '/partition/key',
    message: 'custom sources require fixed, event_subject, or per_event',
  });
  expect(partitionIssue(legacy, { version: 1, key: 'event_subject' }, [relay])).toEqual({
    path: '/partition/key',
    message: 'requires a custom source',
  });
  expect(
    partitionIssue(legacy, { version: 1, key: 'conversation', custom_key: 'fixed' }, [
      relay,
      custom,
    ])?.path,
  ).toBe('/partition/custom_key');
  for (const [discovery, partition, sources] of [
    [legacy, { version: 1, key: 'event_subject' }, [custom]],
    [legacy, { version: 1, key: 'fixed' }, [relay, custom]],
    [legacy, { version: 1, key: 'conversation_and_sender' }, [relay]],
    [extended, { version: 1, key: 'conversation', custom_key: 'per_event' }, [relay, custom]],
    // Native sources are outside the write gate's legacy check.
    [legacy, { version: 1, key: 'conversation' }, [defaultSource('discord')]],
  ] as const)
    expect(partitionIssue(discovery, partition, sources)).toBeUndefined();
});

it('fits a valid grouping to new producers and leaves valid groupings alone', () => {
  const draft = (sources: Fields[], partition: Fields = { version: 1, key: 'conversation' }) => ({
    sources,
    partition,
  });
  expect(fitPartition(legacy, draft([custom])).partition).toEqual({
    version: 1,
    key: 'event_subject',
  });
  expect(fitPartition(legacy, draft([relay, custom])).partition).toEqual({
    version: 1,
    key: 'fixed',
  });
  expect(fitPartition(extended, draft([relay, custom])).partition).toEqual({
    version: 1,
    key: 'conversation',
    custom_key: 'event_subject',
  });
  expect(fitPartition(legacy, draft([relay], { version: 1, key: 'per_event' })).partition).toEqual({
    version: 1,
    key: 'conversation_and_sender',
  });
  const valid = draft([relay]);
  expect(fitPartition(legacy, valid)).toBe(valid);
});

it('defaults a new Custom event channel to a grouping the gateway accepts', async () => {
  const fetcher = newChannel();
  connectCustom();
  const grouping = screen.getByLabelText('Group incoming messages by', { selector: 'button' });
  expect(grouping).toHaveAccessibleName('Each event subject Group incoming messages by');
  expect(
    screen.queryByLabelText('Group custom events by', { selector: 'button' }),
  ).not.toBeInTheDocument();
  fireEvent.click(grouping);
  for (const name of [/Each sender in each conversation/, /^Each conversation/, /Each thread/])
    expect(screen.getByRole('option', { name })).toHaveAttribute('aria-disabled', 'true');
  expect(screen.getByRole('option', { name: /Each event subject/ })).not.toHaveAttribute(
    'aria-disabled',
    'true',
  );
  expect(fetcher).not.toHaveBeenCalled();
});

it.each([
  ['legacy', legacy],
  ['extended', extended],
  ['unknown', unknown],
] as const)(
  'resets a disabled grouping when the last Custom producer becomes messaging (%s capabilities)',
  (_, discovery) => {
    const fetcher = newChannel(discovery);
    if (discovery.status === 'failed') {
      expect(screen.getByRole('radio', { name: 'Custom webhook' })).toBeDisabled();
      expect(fetcher).not.toHaveBeenCalled();
      return;
    }
    connectCustom();
    choose('Group incoming messages by', 'Each event subject');
    back();
    chooseStudioSource('Telegram');
    enterChannelField('Bot ID', '123456');
    nextStudioStep();

    const grouping = screen.getByLabelText('Group incoming messages by', { selector: 'button' });
    expect(grouping).toHaveTextContent('Each sender in each conversation');
    fireEvent.click(grouping);
    const selected = screen.getByRole('option', { selected: true });
    expect(selected).toHaveTextContent('Each sender in each conversation');
    expect(selected).not.toHaveAttribute('aria-disabled', 'true');
    const unsupported = screen.getByRole('option', { name: /Each event subject/ });
    expect(unsupported).toHaveAttribute('aria-disabled', 'true');
    expect(unsupported).not.toHaveAttribute('aria-selected', 'true');
    expect(fetcher).not.toHaveBeenCalled();
  },
);

it.each([legacy, extended, unknown])('preserves enabled grouping choices (%j)', (discovery) => {
  for (const [sources, key] of [
    [[relay], 'conversation'],
    [[relay], 'fixed'],
    [[relay, custom], 'event_subject'],
    [[custom], 'per_event'],
  ] as const) {
    const draft = { sources, partition: { version: 1, key } };
    expect(fitPartition(discovery, draft)).toBe(draft);
  }
});

it('does not promise automatic answers once the last reply destination is removed', () => {
  const fetcher = newChannel();
  connectCustom();
  fireEvent.click(screen.getByRole('button', { name: 'Remove destination 1' }));
  nextStudioStep();
  expect(screen.queryByText('Automatic final replies')).not.toBeInTheDocument();
  expect(
    screen.getByRole('button', {
      name: /Add a reply destination or turn off Send final answers automatically/,
    }),
  ).toBeVisible();
  expect(fetcher).not.toHaveBeenCalled();
});

it('offers each single-use reply destination once', () => {
  newChannel();
  connectCustom();
  fireEvent.click(screen.getByRole('button', { name: 'Add reply destination' }));
  expect(screen.getByLabelText('Destination 2 type', { selector: 'button' })).toHaveTextContent(
    'Synchronous response',
  );
  fireEvent.click(screen.getByLabelText('Destination 2 type', { selector: 'button' }));
  const original = screen.getByRole('option', { name: /Original conversation/ });
  expect(original).toHaveAttribute('aria-disabled', 'true');
  expect(original).toHaveTextContent('Already used by destination 1.');
});

it('blocks Review for an incomplete result webhook and confirms readiness once it is configured', () => {
  const fetcher = newChannel();
  enterStudioAgent();
  fillAgent();
  choose('Destination 1 type', 'Result webhook');
  const checkIncomplete = () => {
    nextStudioStep();
    expect(screen.getByRole('heading', { name: 'Fix these fields to continue' })).toBeVisible();
    expect(screen.queryByText('Automatic final replies')).not.toBeInTheDocument();
  };
  checkIncomplete();
  enterChannelField('Destination 1 URL', 'https://example.test/result');
  checkIncomplete();
  enterChannelField('Destination 1 HMAC key ID', 'result');
  checkIncomplete();
  fireEvent.click(screen.getByRole('button', { name: 'Add HMAC credential' }));
  enterChannelField('HMAC 1 key ID', 'result');
  enterChannelField('HMAC 1 secret', btoa('synthetic result signing'));
  nextStudioStep();
  expect(
    within(screen.getByLabelText('Delivery pipeline')).getByText('Automatic final replies'),
  ).toBeVisible();
  back();
  fireEvent.click(screen.getByRole('checkbox', { name: /^Send final answers automatically/ }));
  nextStudioStep();
  expect(
    within(screen.getByLabelText('Delivery pipeline')).getByText('No automatic reply'),
  ).toBeVisible();
  expect(fetcher).not.toHaveBeenCalled();
});

it('refuses repeated and missing reply destinations, but keeps a saved empty list', () => {
  const webhook = { type: 'result_webhook', url: 'https://example.test/a', hmac_key_id: 'k' };
  expect(replyIssue({ auto_final: true, sinks: [{ type: 'source' }, { type: 'source' }] })).toEqual(
    expect.objectContaining({ path: '/reply/sinks/1' }),
  );
  expect(
    replyIssue({ sinks: [webhook, { ...webhook, url: ' https://example.test/a ' }] })?.path,
  ).toBe('/reply/sinks/1');
  expect(replyIssue({ sinks: [webhook, { ...webhook, url: 'https://example.test/b' }] })).toBe(
    undefined,
  );
  const automatic = { auto_final: true, sinks: [] };
  const manual = { auto_final: false, sinks: [] };
  expect(replyIssue(automatic)?.path).toBe('/reply/sinks');
  expect(replyIssue(manual)).toBeUndefined();
  expect(replyIssue(automatic, manual)?.path).toBe('/reply/sinks');
  expect(replyIssue(automatic, { auto_final: true, sinks: [{ type: 'source' }] })?.path).toBe(
    '/reply/sinks',
  );
  expect(replyIssue({ ...automatic, ack_after_ms: 10 }, automatic)).toBeUndefined();
  // Repeats a saved channel already had deliver nothing extra and are not re-judged.
  const repeated = { auto_final: true, sinks: [{ type: 'source' }, { type: 'source' }] };
  expect(replyIssue({ ...repeated, ack_after_ms: 10 }, repeated)).toBeUndefined();
});

it('drops HMAC replacement controls and credentials when a Custom source uses an agent key', () => {
  newChannel();
  chooseStudioSource('Custom webhook');
  expect(screen.queryByLabelText('Replace HMAC credentials')).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Add HMAC credential' })).toBeVisible();
  choose('Authentication method', 'NyxID agent key');
  expect(screen.queryByLabelText('Replace HMAC credentials')).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Add HMAC credential' })).not.toBeInTheDocument();
  const draft = { sources: [{ type: 'custom', auth: { type: 'nyxid_key', key_hashes: [] } }] };
  expect(
    channelCredentials(
      { agent_key: 'agent', replace_hmac: true, hmac_secrets: [{ key_id: 'k', secret: 's' }] },
      draft,
      true,
    ),
  ).toEqual({ agent_key: 'agent' });
});

it('does not offer Custom event schemas the v1 gateway refuses', () => {
  newChannel();
  chooseStudioSource('Custom webhook');
  expect(screen.queryByRole('button', { name: 'Add schema validation' })).not.toBeInTheDocument();
  expect(schemaIssue([custom])).toBeUndefined();
  expect(schemaIssue([relay, { ...custom, schema: { type: 'object' } }])).toEqual(
    expect.objectContaining({ path: '/sources/1/schema' }),
  );
});

it('refuses a retained Custom schema until it is removed', async () => {
  const channel = {
    channel_id: 'chan',
    record_id: 'rec',
    version: 3,
    provider: { slug: 'cma_codex' },
    endpoints: {},
    definition: {
      schema_version: 1,
      name: 'Events',
      provider: { slug: 'cma_codex' },
      profile: {},
      sources: [
        { type: 'custom', auth: { type: 'hmac', key_id: 'events' }, schema: { type: 'object' } },
      ],
      partition: { version: 1, key: 'event_subject' },
      reply: { auto_final: true, ack_after_ms: 0, sinks: [{ type: 'sync' }] },
    },
  } as unknown as Channel;
  const fetcher = vi
    .fn()
    .mockResolvedValue(new Response(JSON.stringify({ ...channel, version: 4 }), { status: 200 }));
  vi.stubGlobal('fetch', fetcher);
  render(
    <ChannelStudio
      channel={channel}
      section={{ kind: 'producer', index: 0 }}
      onDone={vi.fn()}
      denied={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name: 'Save producer' }));
  expect(await screen.findByRole('alert')).toHaveTextContent(
    'Event schema validation is not supported by this gateway',
  );
  expect(fetcher).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Remove schema validation' }));
  fireEvent.click(screen.getByRole('button', { name: 'Save producer' }));
  await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
  expect(JSON.parse(fetcher.mock.calls[0]![1].body).sources[0]).not.toHaveProperty('schema');
});

it('re-judges only changed settings when a saved channel is edited', () => {
  const saved = {
    sources: [relay],
    partition: { version: 1, key: 'conversation' },
    reply: { auto_final: true, sinks: [] },
  };
  expect(() => validateAuthoringRules(legacy, { ...saved, name: 'Renamed' }, saved)).not.toThrow();
  expect(() =>
    validateAuthoringRules(legacy, { ...saved, sources: [relay, custom] }, saved),
  ).toThrow('/partition/key: custom sources require fixed, event_subject, or per_event');
});

it('leaves custom-event grouping to the gateway until it advertises its capabilities', () => {
  const partition = { version: 1, key: 'conversation', custom_key: 'fixed' };
  expect(partitionIssue(unknown, partition, [relay, custom])).toBeUndefined();
  expect(partitionIssue(legacy, partition, [relay, custom])?.path).toBe('/partition/custom_key');
  // Reader rules still apply: a Custom-only channel cannot use chat grouping.
  expect(partitionIssue(unknown, { version: 1, key: 'conversation' }, [custom])?.path).toBe(
    '/partition/key',
  );
});

it("keeps the owner's grouping when only the separate custom grouping is invalid", () => {
  const draft = {
    sources: [relay, custom],
    partition: { version: 1, key: 'fixed', custom_key: 'event_subject' },
  };
  expect(fitPartition(extended, draft).partition).toEqual({ version: 1, key: 'fixed' });
});

it('requires an explicit destination again after removing the default chat reply', async () => {
  const fetcher = newChannel();
  enterStudioAgent('Chat replies');
  fillAgent();
  fireEvent.click(screen.getByRole('button', { name: 'Remove destination 1' }));
  nextStudioStep();
  expect(
    screen.getByRole('button', {
      name: /Add a reply destination or turn off Send final answers automatically/,
    }),
  ).toBeVisible();
  expect(fetcher).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Add reply destination' }));
  expect(screen.getByLabelText('Destination 1 type', { selector: 'button' })).toHaveTextContent(
    'Original conversation',
  );
  nextStudioStep();
  expect(
    within(screen.getByLabelText('Delivery pipeline')).getByText('Automatic final replies'),
  ).toBeVisible();
  fetcher.mockResolvedValue(new Response(null, { status: 400 }));
  fireEvent.click(screen.getByRole('button', { name: 'Create channel' }));
  await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
  expect(JSON.parse(fetcher.mock.calls[0]![1].body).reply).toMatchObject({
    auto_final: true,
    sinks: [{ type: 'source' }],
  });
});
