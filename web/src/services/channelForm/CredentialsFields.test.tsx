import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { ChannelEditor, type Channel, type EditorSection } from '../ChannelEditor';
import { NodeInspector } from '../NodeInspector';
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
  render(<ChannelEditor ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />);

  expect(screen.queryByRole('group', { name: 'Private credentials' })).not.toBeInTheDocument();

  const producerGroups = screen.getAllByRole('group', { name: 'Producer credentials' });
  const agentGroups = screen.getAllByRole('group', { name: 'Agent provider credentials' });
  expect(producerGroups).toHaveLength(1);
  expect(agentGroups).toHaveLength(1);

  const producerGroup = producerGroups[0]!;
  const agentGroup = agentGroups[0]!;
  expect(producerGroup.querySelector(':scope > legend')).toHaveTextContent('Producer credentials');
  expect(agentGroup.querySelector(':scope > legend')).toHaveTextContent(
    'Agent provider credentials',
  );

  const legends = namedFieldsetLegends();
  expect(new Set(legends).size).toBe(legends.length);

  const channelKey = within(producerGroup).getByLabelText('NyxID channel key');
  const agentKey = within(agentGroup).getByLabelText('Provider agent key');
  expect(channelKey).toHaveAttribute('type', 'password');
  expect(channelKey).not.toBeRequired();
  expect(agentKey).toHaveAttribute('type', 'password');
  expect(agentKey).toBeRequired();

  for (const [label, value] of [
    ['Channel name', 'Accessible credentials'],
    ['Model', 'gpt-fixture'],
    ['NyxID issuer', 'https://example.test'],
    ['Signing key ID', 'relay-key'],
    ['Route IDs 1', 'relay-route'],
  ] as const) {
    fireEvent.change(screen.getByLabelText(label), { target: { value } });
  }
  fireEvent.change(channelKey, { target: { value: 'synthetic-channel-secret' } });
  fireEvent.change(agentKey, { target: { value: 'synthetic-provider-secret' } });
  fireEvent.click(screen.getByRole('button', { name: 'Create channel' }));

  await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
  expect(JSON.parse(fetcher.mock.calls[0]![1].body).credentials).toEqual({
    channel_key: 'synthetic-channel-secret',
    agent_key: 'synthetic-provider-secret',
  });
});

it('uses distinct Channel HMAC and Agent provider credential groups for managed connections with webhook replies (#4674)', async () => {
  vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response(JSON.stringify({ items: [] }))));
  render(
    <RelayCapabilitiesContext value={{ status: 'ready', managedTelegramSetup: true }}>
      <ChannelEditor ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />
    </RelayCapabilitiesContext>,
  );

  fireEvent.click(screen.getByLabelText('Use an existing CMA-managed Telegram connection'));
  await screen.findByText(/No saved CMA connections/);
  fireEvent.click(screen.getByRole('button', { name: 'Destination 1 type' }));
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Result webhook' }));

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
  render(<ChannelEditor ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />);

  fireEvent.click(screen.getByRole('button', { name: 'Producer 1 connection type' }));
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Direct Telegram bot' }));
  fireEvent.click(screen.getByRole('button', { name: 'Add producer' }));

  expect(screen.queryByRole('group', { name: 'Private credentials' })).not.toBeInTheDocument();

  const producerGroup = screen.getByRole('group', { name: 'Producer credentials' });
  const agentGroup = screen.getByRole('group', { name: 'Agent provider credentials' });
  expect(within(producerGroup).getByLabelText('Telegram bot token')).toHaveAttribute(
    'type',
    'password',
  );
  expect(within(producerGroup).getByLabelText('Telegram webhook secret')).toHaveAttribute(
    'type',
    'password',
  );
  expect(within(producerGroup).getByRole('button', { name: 'Add HMAC credential' })).toBeVisible();
  expect(within(agentGroup).getByLabelText('Provider agent key')).toBeRequired();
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
      <NodeInspector channel={channel} id="credentials-test" selection={section}>
        <ChannelEditor channel={channel} section={section} onDone={vi.fn()} denied={vi.fn()} />
      </NodeInspector>,
    );

    expect(screen.queryByRole('group', { name: 'Private credentials' })).not.toBeInTheDocument();
    const group = screen.getByRole('group', { name: groupName });
    expect(group.querySelector(':scope > legend')).toHaveTextContent(groupName);
    const control = within(group).getByLabelText(controlLabel);
    if (section.kind !== 'channel') {
      expect(control).toHaveAttribute('type', 'password');
      expect(control).not.toBeRequired();
    }

    const nav = screen.getByRole('navigation', { name: 'Configuration sections' });
    expect(await within(nav).findByRole('button', { name: groupName })).toBeVisible();
  },
);
