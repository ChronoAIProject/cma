import { useState } from 'react';
import { fireEvent, render, renderHook, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { channelCapabilities, teamChannel } from '../../build/fixtures/eventGateway';
import { ChannelStudio } from './studio/ChannelStudio';
import { Inspector } from './studio/Inspector';
import { ChannelOutboundMessage } from './ChannelOutboundMessage';
import { RelayCapabilitiesContext, type RelayDiscovery } from './RelayCapabilities';
import { newChannelDraft, type Fields } from './channelForm/model';
import { fixtureProfile } from './channelForm/model.fixtures';
import { useStudioRead } from './studio/StudioDiscovery';
import { ServiceError } from './client';
import { prepareChannelSave, prepareStudioSave } from './studio/compile';
import { reconcileEntities } from './studio/fieldRegistry';
import { EventWorkerProfileSchema } from '@cma/client';
import type { Channel } from './channelTypes';

const gateway: RelayDiscovery = {
  status: 'ready',
  authoring: {
    ...channelCapabilities.relay_authoring,
    outbound_messages_writes_enabled: true,
    native_discord_writes_enabled: true,
    native_discord_auto_activation_enabled: true,
    multi_consumer_writes_enabled: true,
    response_recovery_providers: ['cma_codex'],
    dynamic_sources_writes_enabled: true,
  },
};
const relay = {
  ...teamChannel,
  definition: {
    ...teamChannel.definition,
    sources: [
      {
        type: 'nyxid_relay',
        platform: 'telegram',
        issuer: 'fixture',
        key_id: 'fixture',
        route_ids: ['fixture-route'],
        admission: { type: 'all' },
      },
    ],
  },
};
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it('shows the scoped compiled draft and redacts private data from both JSON previews', async () => {
  const previewGateway = {
    ...gateway,
    authoring: {
      ...gateway.authoring!,
      platforms: gateway.authoring!.platforms.map((platform) => ({
        ...platform,
        verification_modes: [
          ...platform.verification_modes,
          { id: 'native_event', writes_enabled: true },
        ],
      })),
    },
  };
  const channel: Channel = {
    ...relay,
    definition: {
      ...relay.definition,
      sources: [
        {
          ...relay.definition.sources[0]!,
          issuer: 'https://relay.example.test',
          bot_username: 'saved-bot',
          opaque: { token: 'synthetic-private-value' },
        },
      ],
    },
  };
  const selection = { kind: 'producer', index: 0 } as const;
  render(
    <RelayCapabilitiesContext value={previewGateway}>
      <ChannelStudio
        channel={channel}
        section={selection}
        denied={vi.fn()}
        onDone={vi.fn()}
        renderEditor={(fields, previewDraft) => (
          <Inspector
            channel={channel}
            selection={selection}
            id="preview"
            previewDraft={previewDraft}
          >
            {fields}
          </Inspector>
        )}
      />
    </RelayCapabilitiesContext>,
  );
  fireEvent.change(screen.getByLabelText('Bot username'), { target: { value: 'draft-bot' } });
  fireEvent.click(screen.getByRole('tab', { name: 'Advanced / JSON' }));
  const saved = screen.getByRole('region', { name: 'Saved JSON' });
  const draft = screen.getByRole('region', { name: 'Draft JSON' });
  expect(JSON.parse(saved.querySelector('pre')!.textContent!)).toMatchObject({
    bot_username: 'saved-bot',
    route_ids: ['fixture-route'],
  });
  expect(draft).toHaveTextContent('draft-bot');
  expect(JSON.parse(draft.querySelector('pre')!.textContent!)).toMatchObject({
    bot_username: 'draft-bot',
    route_ids: ['fixture-route'],
  });
  expect(saved).not.toHaveTextContent('synthetic-private-value');
  expect(draft).not.toHaveTextContent('synthetic-private-value');
});

it.each([true, false])(
  'keeps the actual outbound composer mounted with initial availability %s',
  async (initial) => {
    function Host() {
      const [available, setAvailable] = useState(initial);
      return (
        <RelayCapabilitiesContext value={gateway}>
          <Inspector
            channel={relay}
            selection={{ kind: 'producer', index: 0 }}
            id="review-drawer"
            sendAvailable={available}
            renderSend={(onConfigureRoutes) => (
              <ChannelOutboundMessage
                onConfigureRoutes={onConfigureRoutes}
                owner="fixture-owner"
                channel={relay}
                selection={{ kind: 'producer', index: 0 }}
                denied={vi.fn()}
                onAvailability={setAvailable}
              />
            )}
          >
            <p>Editor controls</p>
          </Inspector>
        </RelayCapabilitiesContext>
      );
    }
    render(<Host />);
    fireEvent.click(screen.getByRole('tab', { name: 'Send Message' }));
    expect(await screen.findByRole('textbox', { name: 'Message text' })).toBeVisible();
  },
);

it('selects the source owning a wizard error before focusing its field', async () => {
  const fields: Fields = {
    ...newChannelDraft('fixture-owner'),
    name: 'Review channel',
    profile: fixtureProfile('fixture-owner'),
    sources: [
      { type: 'telegram', bot_id: '42', admission: { type: 'all' } },
      { type: 'discord', bot_id: 'invalid', intents: 0, admission: { type: 'all' } },
    ],
  };
  render(
    <RelayCapabilitiesContext value={gateway}>
      <ChannelStudio
        initialDraft={{ fields: { ...fields, sources: [] }, open: true, privateFields: false }}
        onDone={vi.fn()}
        denied={vi.fn()}
      />
    </RelayCapabilitiesContext>,
  );
  fireEvent.click(screen.getByRole('radio', { name: 'Telegram' }));
  fireEvent.change(screen.getByLabelText('Bot ID'), { target: { value: '42' } });
  fireEvent.click(screen.getByRole('button', { name: 'Add source' }));
  fireEvent.click(screen.getByRole('radio', { name: 'Discord' }));
  fireEvent.change(screen.getByLabelText('Discord bot user ID'), { target: { value: 'invalid' } });
  fireEvent.click(screen.getByRole('button', { name: 'Editing source' }));
  fireEvent.click(screen.getByRole('option', { name: 'Telegram' }));
  fireEvent.click(screen.getByRole('button', { name: 'Next' }));
  const error = await screen.findByRole('button', { name: /18446744073709551615/ });
  fireEvent.click(error);
  expect(await screen.findByLabelText('Discord bot user ID')).toHaveFocus();
});

it.each([401, 403, 404])('preserves HTTP %s for the discovery notice', async (status) => {
  const load = vi.fn(async () => {
    throw new ServiceError(status, 'synthetic refusal');
  });
  const { result } = renderHook(() => useStudioRead(true, load, vi.fn()));
  await waitFor(() =>
    expect(result.current.read.status).toBe(status === 404 ? 'failed' : 'denied'),
  );
  expect(result.current.read).toMatchObject({ code: status });
});

it('uses the same GitHub byte rule for saved-source edits and wizard submission', () => {
  const source = {
    type: 'github' as const,
    app_ref: 'fixture-app',
    installation_ids: [7],
    repository_ids: [13],
    events: ['push'],
    actions: ['created'],
  };
  const fields = {
    ...newChannelDraft('fixture-owner'),
    name: 'Review channel',
    profile: fixtureProfile('fixture-owner'),
    sources: [source],
    partition: { version: 1, key: 'fixed' },
    reply: { auto_final: false, ack_after_ms: 0, sinks: [] },
  };
  const baseline = { ...teamChannel, definition: fields as Channel['definition'] };
  const invalid = { ...source, events: ['x'.repeat(513)] };
  const values = { draft: { ...fields, sources: [invalid] }, credentials: {}, routing: {} };
  const legacy = prepareChannelSave({
    values,
    baseline,
    kind: 'channel',
    section: { kind: 'producer', index: 0 },
    discovery: gateway,
  });
  const entities = reconcileEntities(values);
  const typed = prepareStudioSave(
    {
      baseline,
      entities,
      context: { owner: 'fixture-owner', authEpoch: 1, draftRevision: 1, capabilityRevision: 1 },
      capabilities: {
        gateway,
        github: {
          status: 'supported',
          apps: [
            {
              app_ref: 'fixture-app',
              display_name: 'Fixture',
              status: 'verified',
              webhook_url: 'https://example.test/hook',
              webhookCredentialPresent: true,
              installations: [{ id: 7, status: 'active', repositories: [13] }],
            },
          ],
        },
      },
      draft: {
        name: fields.name,
        provider: 'cma_codex',
        target: { type: 'profile' },
        profile: EventWorkerProfileSchema(fields.profile),
        sources: [{ kind: 'manual', entity: entities['/sources/0']!, source: invalid }],
        partition: { version: 1, key: 'fixed' },
        reply: { auto_final: false, ack_after_ms: 0, sinks: [] },
        routing: {},
        credentials: {},
        definitions: fields,
      },
    },
    { kind: 'definition', selection: entities['/sources/0']! },
  );
  expect(typed.valid).toBe(false);
  expect(legacy.valid).toBe(false);
});

it('gives a restored source error a usable field link', async () => {
  const fields: Fields = {
    ...newChannelDraft('fixture-owner'),
    name: 'Restored channel',
    profile: fixtureProfile('fixture-owner'),
    sources: [{ type: 'telegram', bot_id: 'invalid', admission: { type: 'all' } }],
  };
  render(
    <RelayCapabilitiesContext value={gateway}>
      <ChannelStudio
        initialDraft={{ fields, open: true, privateFields: false }}
        onDone={vi.fn()}
        denied={vi.fn()}
      />
    </RelayCapabilitiesContext>,
  );
  fireEvent.click(screen.getByRole('button', { name: 'Next' }));
  const link = await screen.findByRole('button', { name: /9223372036854775807/ });
  fireEvent.click(link);
  expect(screen.getByLabelText('Bot ID')).toHaveFocus();
});

it('discards one producer draft without clearing the channel draft or sending a request', () => {
  const fetcher = vi.fn().mockResolvedValue(Response.json({ items: [] }));
  vi.stubGlobal('fetch', fetcher);
  const view = (selection: { kind: 'channel' } | { kind: 'producer'; index: number }) => (
    <ChannelStudio channel={relay} section={selection} onDone={vi.fn()} denied={vi.fn()} />
  );
  const { rerender } = render(view({ kind: 'channel' }));
  fireEvent.change(screen.getByLabelText('Channel name'), { target: { value: 'Unsaved name' } });
  rerender(view({ kind: 'producer', index: 0 }));
  fireEvent.change(screen.getByLabelText('NyxID issuer'), { target: { value: 'Unsaved issuer' } });
  fireEvent.click(screen.getByRole('button', { name: 'Discard configuration changes' }));
  expect(screen.getByLabelText('NyxID issuer')).toHaveValue('fixture');
  rerender(view({ kind: 'channel' }));
  expect(screen.getByLabelText('Channel name')).toHaveValue('Unsaved name');
  expect(fetcher).not.toHaveBeenCalled();
});
