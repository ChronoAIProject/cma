import { chooseStudioSource, enterChannelField, nextStudioStep } from './fields.test-support';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { ChannelStudio } from '../studio/ChannelStudio';
import type { Channel } from '../channelTypes';
import type { EditorSection } from '../channelForm/model';
import { Inspector } from '../studio/Inspector';
import { RelayCapabilitiesContext } from '../RelayCapabilities';
import { fixtureProfile } from './model.fixtures';

function savedChannel(): Channel {
  return {
    channel_id: 'synthetic-channel',
    record_id: 'synthetic-record',
    version: 2,
    provider: { slug: 'cma_codex', level: 'l3' },
    definition: {
      name: 'Synthetic relay',
      schema_version: 1,
      profile: fixtureProfile('synthetic-owner'),
      provider: { slug: 'cma_codex' },
      sources: [
        {
          type: 'nyxid_relay',
          platform: 'telegram',
          issuer: 'https://example.test',
          key_id: 'relay-key',
          route_ids: ['relay-route'],
          admission: { type: 'all' },
        },
      ],
      partition: { version: 1, key: 'conversation_and_sender' },
      reply: { auto_final: true, ack_after_ms: 1500, sinks: [{ type: 'source' }] },
    },
    endpoints: { custom_event_url: '', nyxid_callback_url: '' },
  };
}

function namedFieldsetLegends(): string[] {
  return screen
    .getAllByRole('group')
    .map((group) => group.querySelector(':scope > legend')?.textContent?.trim())
    .filter((name): name is string => Boolean(name));
}

afterEach(() => vi.unstubAllGlobals());

it('gives Producer and Agent provider credential fieldsets unique accessible group names in New channel (#4674)', async () => {
  const fetcher = vi.fn().mockResolvedValue(new Response('{}'));
  vi.stubGlobal('fetch', fetcher);
  render(<ChannelStudio ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />);

  expect(screen.queryByRole('group', { name: 'Private credentials' })).not.toBeInTheDocument();

  chooseStudioSource('Telegram', 'Relay');
  const producer = screen.getByRole('group', { name: 'Producer credentials' });
  const channelKey = within(producer).getByLabelText('NyxID channel key');
  expect(channelKey).toHaveAttribute('type', 'password');
  expect(channelKey).not.toBeRequired();
  for (const [label, value] of [
    ['Channel name', 'Accessible credentials'],
    ['NyxID issuer', 'https://example.test'],
    ['Signing key ID', 'relay-key'],
    ['Route IDs 1', 'relay-route'],
  ] as const)
    enterChannelField(label, value);
  fireEvent.change(channelKey, { target: { value: 'synthetic-channel-secret' } });
  expect(
    screen.queryByRole('group', { name: 'Agent provider credentials' }),
  ).not.toBeInTheDocument();
  nextStudioStep();
  const agent = screen.getByRole('group', { name: 'Agent provider credentials' });
  const agentKey = within(agent).getByLabelText('Provider agent key');
  expect(agentKey).toHaveAttribute('type', 'password');
  expect(agentKey).toBeRequired();
  expect(screen.queryByRole('group', { name: 'Producer credentials' })).not.toBeInTheDocument();
  const legends = namedFieldsetLegends();
  expect(new Set(legends).size).toBe(legends.length);
  enterChannelField('Model', 'gpt-fixture');
  fireEvent.change(agentKey, { target: { value: 'synthetic-provider-secret' } });
  nextStudioStep();
  fireEvent.click(screen.getByRole('button', { name: 'Create channel' }));

  await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
  expect(JSON.parse(fetcher.mock.calls[0]![1].body).credentials).toEqual({
    channel_key: 'synthetic-channel-secret',
    agent_key: 'synthetic-provider-secret',
  });
});

it('uses distinct Channel HMAC and Agent provider credential groups for managed connections with webhook replies (#4674)', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn().mockResolvedValue(
      Response.json({
        items: [{ connection_ref: 'fixture-ready', status: 'ready', label: 'Fixture bot' }],
      }),
    ),
  );
  render(
    <RelayCapabilitiesContext value={{ status: 'ready', managedTelegramSetup: true }}>
      <ChannelStudio ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />
    </RelayCapabilitiesContext>,
  );

  chooseStudioSource('Telegram', 'Managed');
  await waitFor(() => expect(screen.queryByText(/Loading connections/)).not.toBeInTheDocument());
  fireEvent.click(screen.getByRole('button', { name: 'Saved Telegram connection' }));
  fireEvent.click(screen.getByRole('option', { name: 'Fixture bot' }));
  enterChannelField('Channel name', 'Managed webhook');
  nextStudioStep();
  fireEvent.click(screen.getByLabelText('Destination 1 type', { selector: 'button' }));
  fireEvent.click(screen.getByRole('option', { name: 'Result webhook' }));

  expect(screen.queryByRole('group', { name: 'Private credentials' })).not.toBeInTheDocument();
  expect(screen.queryByRole('group', { name: 'Producer credentials' })).not.toBeInTheDocument();

  const hmacGroup = screen.getByRole('group', { name: 'Channel HMAC credentials' });
  const agentGroup = screen.getByRole('group', { name: 'Agent provider credentials' });
  expect(within(hmacGroup).getByRole('button', { name: 'Add HMAC credential' })).toBeVisible();
  expect(within(agentGroup).getByLabelText('Provider agent key')).toBeRequired();

  const legends = namedFieldsetLegends();
  expect(new Set(legends).size).toBe(legends.length);
});

it('keeps credential group names unique when combining direct and HMAC producers in New channel (#4674)', () => {
  render(<ChannelStudio ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />);

  chooseStudioSource('Telegram');
  const producer = screen.getByRole('group', { name: 'Producer credentials' });
  for (const label of ['Telegram bot token', 'Telegram webhook secret'])
    expect(within(producer).getByLabelText(label)).toHaveAttribute('type', 'password');
  enterChannelField('Bot ID', '123456');
  enterChannelField('Channel name', 'Mixed credentials');
  fireEvent.click(screen.getByRole('button', { name: 'Add source' }));
  chooseStudioSource('Custom webhook');
  expect(screen.getAllByRole('group', { name: 'Producer credentials' })).toHaveLength(1);
  expect(screen.queryByRole('group', { name: 'Private credentials' })).not.toBeInTheDocument();
  expect(screen.queryByLabelText('Telegram bot token')).not.toBeInTheDocument();
  enterChannelField('HMAC key ID', 'fixture-signing-key');
  fireEvent.click(screen.getByRole('button', { name: 'Add HMAC credential' }));
  enterChannelField('HMAC 1 key ID', 'fixture-signing-key');
  enterChannelField('HMAC 1 secret', btoa('synthetic secret'));
  nextStudioStep();
  expect(screen.getByLabelText('Provider agent key')).toBeRequired();
});

it.each([
  [{ kind: 'producer', index: 0 }, 'Producer credentials', 'NyxID channel key'],
  [{ kind: 'consumer', id: 'default' }, 'Agent provider credentials', 'Provider agent key'],
  [{ kind: 'channel' }, 'Channel HMAC credentials', 'Replace HMAC credentials'],
] as readonly (readonly [EditorSection, string, string])[])(
  'uses context-specific credential group and navigation names when editing %j (#4674)',
  async (section, groupName, controlLabel) => {
    const channel = savedChannel();
    render(
      <Inspector channel={channel} id="credentials-test" selection={section}>
        <ChannelStudio channel={channel} section={section} onDone={vi.fn()} denied={vi.fn()} />
      </Inspector>,
    );

    expect(screen.queryByRole('group', { name: 'Private credentials' })).not.toBeInTheDocument();
    const group = screen.getByRole('group', { name: groupName });
    expect(group.querySelector(':scope > legend')).toHaveTextContent(groupName);
    const control = within(group).getByLabelText(controlLabel);
    if (section.kind !== 'channel') {
      expect(control).toHaveAttribute('type', 'password');
      expect(control).not.toBeRequired();
    }

    const nav = screen.getByRole('tablist', { name: 'Channel inspector' });
    expect(
      await within(nav).findByRole('tab', {
        name: section.kind === 'consumer' ? 'Agent & Replies' : 'Connection',
        selected: true,
      }),
    ).toBeVisible();
  },
);
