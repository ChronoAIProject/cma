import { act, fireEvent, screen, within } from '@testing-library/react';
import { renderServiceWithQueryClient as render } from '../data/services/test-support';
import { afterEach, expect, it, vi } from 'vitest';
import { EventGateway } from './EventGateway';
import './DeliveryFlowCanvas';
import { chooseStudioSource, nextStudioStep } from './channelForm/fields.test-support';
import type { Channel } from './ChannelEditor';

afterEach(() => {
  sessionStorage.clear();
  vi.unstubAllGlobals();
});

const session = {
  authenticated: true as const,
  subject: 'fixture-owner',
  permissions: ['cma-eg:admin'],
  expires_at: 9999999999,
};
const gateway = '/api/event-gateway/v1';
const channelName = 'Telegram group welcome';
const firstGroup = '-10001';
const secondGroup = '-10002';
const privateChat = '42';
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

function select(label: string, value: string) {
  fireEvent.click(screen.getByRole('button', { name: label }));
  fireEvent.click(screen.getByRole('option', { name: (name) => name === value }));
}

function fill(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label, { exact: true }), { target: { value } });
}

function fillNewChannel() {
  chooseStudioSource('Telegram', 'Relay');
  fill('Channel name', channelName);
  fill('NyxID issuer', 'https://example.test');
  fill('Signing key ID', 'fixture-signing-key');
  fill('Route IDs 1', 'fixture-route');
  fill('NyxID channel key', 'fixture-channel-key');
  select('Admission policy', 'Sender, chat and group rules');
  select('Senders policy', 'open');
  select('Chats policy', 'allowlist');
  select('Group messages', 'all');
  [firstGroup, secondGroup, privateChat].forEach((id, index) => {
    fireEvent.click(screen.getByRole('button', { name: 'Add Chats IDs' }));
    fill('Chats IDs ' + (index + 1), id);
  });
}

it.each([
  { capability: 'OFF', enabled: false },
  { capability: 'ON', enabled: true },
])(
  'round-trips Telegram relay welcome settings with capability $capability',
  async ({ enabled }) => {
    let saved: Channel | undefined;
    const fetcher = vi.fn<typeof fetch>().mockImplementation(async (url, init) => {
      if (url === gateway + '/channel-capabilities') {
        return json({
          relay_authoring: {
            native_telegram_member_joins_enabled: true,
            relay_telegram_member_joins_enabled: enabled,
            dynamic_sources_writes_enabled: false,
            relay_raw_verification_writes_enabled: false,
            multi_consumer_writes_enabled: true,
            native_bot_mentions_writes_enabled: false,
            thread_contract_writes_enabled: false,
            platforms: [
              {
                id: 'telegram',
                label: 'Telegram',
                verification_modes: [{ id: 'native_event', writes_enabled: true }],
              },
            ],
          },
        });
      }
      if (url === gateway + '/channels' && init?.method === 'POST') {
        const body = JSON.parse(String(init.body));
        saved = {
          record_id: body.record_id,
          channel_id: 'fixture-channel',
          version: 1,
          provider: { slug: 'cma_codex', level: 'l2' },
          definition: {
            name: body.name,
            sources: body.sources,
            reply: body.reply,
            partition: body.partition,
            profile: body.profile,
            schema_version: body.schema_version,
          },
          endpoints: {
            custom_event_url: 'https://example.test/events',
            nyxid_callback_url: 'https://example.test/callback',
          },
        };
        return json(saved, 201);
      }
      if (url === gateway + '/channels') return json({ items: saved ? [saved] : [] });
      if (url === gateway + '/channels/fixture-channel' && saved) return json(saved);
      if (url === gateway + '/channels/fixture-channel/activity') return json({ items: [] });
      throw new Error('Unexpected Event Gateway fixture request: ' + String(url));
    });
    vi.stubGlobal('fetch', fetcher);
    vi.stubGlobal('EventSource', undefined);

    const page = <EventGateway session={session} denied={vi.fn()} />;
    const initial = await act(async () => render(page));
    const workspace = within(screen.getByRole('region', { name: 'Channel workspace' }));
    fireEvent.click(workspace.getByRole('button', { name: 'New channel' }));
    fillNewChannel();

    const welcome = (id: string) => 'Welcome new members in ' + id;
    expect(screen.queryByRole('checkbox', { name: welcome(privateChat) })).not.toBeInTheDocument();
    if (enabled) {
      const group = screen.getByRole('group', { name: 'Welcome new Telegram group members' });
      expect(group).toHaveTextContent('Set the Telegram Bot ID and relay route.');
      expect(within(group).queryByRole('checkbox')).not.toBeInTheDocument();
    }
    fill('Bot ID', '77');
    if (enabled) {
      const first = await screen.findByRole('checkbox', { name: welcome(firstGroup) });
      expect(first).toBeEnabled();
      expect(first).not.toBeChecked();
      expect(screen.getByRole('checkbox', { name: welcome(secondGroup) })).not.toBeChecked();
      fireEvent.click(first);
      expect(first).toBeChecked();
    } else {
      expect(
        screen.queryByRole('group', { name: 'Welcome new Telegram group members' }),
      ).not.toBeInTheDocument();
    }

    nextStudioStep();
    fill('Model', 'gpt-6.2-sol');
    fill('Provider agent key', 'fixture-agent-key');
    nextStudioStep();
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Create channel' })));
    await screen.findByRole('heading', { name: channelName });
    const posts = fetcher.mock.calls.filter(([, init]) => init?.method === 'POST');
    expect(posts).toHaveLength(1);
    const [url, request] = posts[0]!;
    expect(url).toBe(gateway + '/channels');
    const source = JSON.parse(String(request?.body)).sources[0];
    expect(source).toMatchObject({
      type: 'nyxid_relay',
      platform: 'telegram',
      bot_id: '77',
      route_ids: ['fixture-route'],
      admission: {
        type: 'scoped',
        senders: { type: 'open' },
        chats: { type: 'allowlist', ids: [firstGroup, secondGroup, privateChat] },
        groups: 'all',
      },
    });
    if (enabled) expect(source.member_join_chat_ids).toEqual([firstGroup]);
    else expect(source).not.toHaveProperty('member_join_chat_ids');

    initial.unmount();
    fetcher.mockClear();
    await act(async () => render(page));
    const sidebar = within(screen.getByRole('region', { name: 'Channels' }));
    fireEvent.click(await sidebar.findByRole('button', { name: new RegExp('^' + channelName) }));
    const map = within(await screen.findByRole('region', { name: 'Delivery map' }));
    fireEvent.click(await map.findByRole('button', { name: /^Producer: Telegram, NyxID relay,/ }));
    const editor = within(screen.getByRole('complementary'));
    expect(editor.getByLabelText('Chats IDs 1')).toHaveValue(firstGroup);
    expect(editor.getByLabelText('Chats IDs 2')).toHaveValue(secondGroup);
    expect(editor.getByLabelText('Chats IDs 3')).toHaveValue(privateChat);
    expect(editor.queryByRole('checkbox', { name: welcome(privateChat) })).not.toBeInTheDocument();
    if (enabled) {
      expect(await editor.findByRole('checkbox', { name: welcome(firstGroup) })).toBeChecked();
      expect(editor.getByRole('checkbox', { name: welcome(secondGroup) })).not.toBeChecked();
    } else {
      expect(
        editor.queryByRole('group', { name: 'Welcome new Telegram group members' }),
      ).not.toBeInTheDocument();
    }
    expect(fetcher).toHaveBeenCalledWith(
      gateway + '/channels',
      expect.not.objectContaining({ method: 'POST' }),
    );
  },
  15_000,
);
