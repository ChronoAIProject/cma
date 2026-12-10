import { act, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { RelayCapabilitiesContext, type RelayDiscovery } from '../RelayCapabilities';
import { ChannelStudio } from '../studio/ChannelStudio';
import {
  channelInput,
  chooseStudioSource,
  enterChannelField,
  enterStudioAgent,
  nextStudioStep,
} from './fields.test-support';
import { available } from './NativeLarkSourceFields.fixtures';

afterEach(() => vi.unstubAllGlobals());

const editor = <ChannelStudio ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />;
const withDiscovery = (value: RelayDiscovery) => (
  <RelayCapabilitiesContext value={value}>{editor}</RelayCapabilitiesContext>
);
const choose = (label: string, name: string) => {
  fireEvent.click(screen.getByLabelText(label, { selector: 'button' }));
  fireEvent.click(screen.getByRole('option', { name }));
};
const back = () => fireEvent.click(screen.getByRole('button', { name: 'Back' }));
const readyConnection = {
  connection_ref: 'ready-owned',
  status: 'ready',
  label: 'My Telegram bot',
};
const ready = { ...available, managedTelegramSetup: true };
async function selectManaged() {
  chooseStudioSource('Telegram', 'Managed');
  await screen.findByText('Connection admission');
  await act(async () => {});
  choose('Saved Telegram connection', readyConnection.label);
}

it('requires an Agent ID for empty and whitespace-only drafts and normalizes the valid ID in Review', () => {
  render(editor);
  enterStudioAgent();
  fireEvent.click(screen.getByRole('radio', { name: 'Use an existing agent' }));
  enterChannelField('Model', 'gpt-fixture');
  enterChannelField('Provider agent key', 'fixture-key');
  for (const value of ['', '   ', '\u3000']) {
    enterChannelField('Agent ID', value);
    nextStudioStep();
    expect(screen.getByRole('heading', { name: 'Fix these fields to continue' })).toHaveFocus();
    expect(screen.getByLabelText('Agent ID')).toHaveAccessibleDescription(/Enter an Agent ID/);
  }
  enterChannelField('Agent ID', ' agt_fixture ');
  nextStudioStep();
  expect(screen.getByRole('heading', { name: 'Review channel configuration' })).toHaveFocus();
  expect(screen.getAllByText('agt_fixture')).toHaveLength(2);
});

it.each([
  ['Custom webhook'],
  ['Custom webhook', 'Lark / Feishu'],
  ['Custom webhook', 'Lark / Feishu', 'Discord'],
])('moves focus to a surviving control after removing a source from %j', async (...kinds) => {
  const user = userEvent.setup();
  render(
    withDiscovery({
      ...available,
      authoring: {
        ...available.authoring!,
        dynamic_sources_writes_enabled: true,
        native_discord_writes_enabled: true,
        native_discord_auto_activation_enabled: true,
        multi_consumer_writes_enabled: true,
      },
    }),
  );
  chooseStudioSource('Telegram');
  for (const kind of kinds) {
    await user.click(screen.getByRole('button', { name: 'Add source' }));
    chooseStudioSource(kind);
  }
  const remove = screen.getByRole('button', { name: 'Remove source' });
  remove.focus();
  await user.keyboard('{Enter}');
  expect(screen.getByRole('button', { name: 'Add source' })).toHaveFocus();
  expect(screen.getByRole('radio', { name: kinds.at(-2) ?? 'Telegram' })).toBeChecked();
});

it('focuses the summary for a blank name, links to the field, and submits a trimmed name', async () => {
  const fetcher = vi.fn().mockResolvedValue(new Response('{}'));
  vi.stubGlobal('fetch', fetcher);
  render(editor);
  chooseStudioSource('Telegram');
  for (const value of ['', '      ']) {
    enterChannelField('Channel name', value);
    nextStudioStep();
    expect(screen.getByRole('heading', { name: 'Fix these fields to continue' })).toHaveFocus();
    fireEvent.click(screen.getByRole('button', { name: /Enter a channel name/ }));
    expect(channelInput('Channel name')).toHaveFocus();
    expect(channelInput('Channel name')).toBeInvalid();
  }
  expect(fetcher).not.toHaveBeenCalled();
  enterChannelField('Channel name', '  Telegram updates  ');
  enterChannelField('Bot ID', '123456');
  nextStudioStep();
  enterChannelField('Model', 'gpt-fixture');
  enterChannelField('Provider agent key', 'fixture-agent-key');
  nextStudioStep();
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Create channel' })));
  expect(fetcher).toHaveBeenCalledOnce();
  expect(JSON.parse(fetcher.mock.calls[0]![1].body).name).toBe('Telegram updates');
});

it('removes a source and keeps the surviving draft and alternate connection settings', () => {
  const discovery = {
    ...available,
    authoring: {
      ...available.authoring!,
      platforms: [
        {
          id: 'telegram',
          label: 'Telegram',
          verification_modes: [{ id: 'native_event', writes_enabled: true }],
        },
      ],
    },
  } satisfies RelayDiscovery;
  render(withDiscovery(discovery));
  enterChannelField('Channel name', 'Team channel');
  chooseStudioSource('Custom webhook');
  fireEvent.click(screen.getByRole('button', { name: 'Add source' }));
  chooseStudioSource('Telegram', 'Relay');
  enterChannelField('NyxID issuer', 'https://relay.example');
  enterChannelField('NyxID channel key', 'fixture-key');
  fireEvent.click(screen.getByRole('radio', { name: 'Direct' }));
  enterChannelField('Bot ID', '123');
  choose('Editing source', 'Custom webhook');
  fireEvent.click(screen.getByRole('button', { name: 'Remove source' }));
  expect(channelInput('Bot ID')).toHaveValue('123');
  expect(channelInput('Channel name')).toHaveValue('Team channel');
  fireEvent.click(screen.getByRole('radio', { name: 'Relay' }));
  expect(channelInput('NyxID channel key')).toHaveValue('fixture-key');
  expect(channelInput('NyxID issuer')).toHaveValue('https://relay.example');
});

it('shows required Agent identity and keeps profile permissions and model connection in disclosures', () => {
  render(editor);
  chooseStudioSource('Telegram');
  expect(screen.getByRole('button', { name: 'Admission policy' })).toHaveTextContent(
    'All messages',
  );
  enterStudioAgent();
  const owner = screen.getByLabelText('Owner subject');
  expect(owner).toBeRequired();
  expect(owner).toHaveAccessibleDescription('Required.');
  expect(screen.getByText('Advanced model connection').closest('details')).not.toHaveAttribute(
    'open',
  );
  fireEvent.click(screen.getByText('Profile permissions'));
  expect(screen.getByLabelText('Service scope 1')).toBeVisible();
  expect(screen.getByLabelText('Permission mode')).toBeVisible();
  expect(
    screen.getByLabelText('Group incoming messages by', { selector: 'button' }),
  ).toHaveAccessibleName('Each sender in each conversation Group incoming messages by');
});

it('omits blank service scope rows from the submitted profile', async () => {
  const fetcher = vi.fn().mockResolvedValue(new Response('{}'));
  vi.stubGlobal('fetch', fetcher);
  render(editor);
  enterStudioAgent();
  enterChannelField('Model', 'gpt-fixture');
  enterChannelField('Provider agent key', 'fixture-provider');
  fireEvent.click(screen.getByText('Profile permissions'));
  enterChannelField('Service scope 1', 'first-service');
  enterChannelField('Service scope 2', '   ');
  nextStudioStep();
  expect(screen.getByRole('heading', { name: 'Fix these fields to continue' })).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Remove Service scope 2' }));
  nextStudioStep();
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Create channel' })));
  expect(JSON.parse(fetcher.mock.calls[0]![1].body).profile.permission.service_scope).toEqual([
    'first-service',
  ]);
});

it('reveals a newly added required expert field and preserves the draft across disclosure and step changes', () => {
  render(editor);
  enterStudioAgent();
  const summary = screen.getByText('Advanced Agent tools and environment');
  fireEvent.click(summary);
  const details = summary.closest('details')!;
  fireEvent.click(screen.getByRole('button', { name: 'Add skill' }));
  const skill = screen.getByLabelText('Skill 1 ID');
  expect(skill).toBeRequired();
  expect(details).toHaveAttribute('open');
  fireEvent.change(skill, { target: { value: 'local-skill' } });
  fireEvent.click(summary);
  expect(details).not.toHaveAttribute('open');
  back();
  enterChannelField('Channel name', 'Retained channel');
  nextStudioStep();
  fireEvent.click(screen.getByText('Advanced Agent tools and environment'));
  expect(screen.getByLabelText('Skill 1 ID')).toHaveValue('local-skill');
});

it('retains HMAC credential editing for managed connections with webhook replies', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn().mockResolvedValue(new Response(JSON.stringify({ items: [readyConnection] }))),
  );
  render(withDiscovery(ready));
  enterChannelField('Channel name', 'Managed channel');
  await selectManaged();
  nextStudioStep();
  choose('Destination 1 type', 'Result webhook');
  expect(screen.getByRole('button', { name: 'Add HMAC credential' })).toBeVisible();
  expect(screen.queryByLabelText('Replace HMAC credentials')).not.toBeInTheDocument();
  expect(screen.getByLabelText('Provider agent key')).toBeRequired();
  expect(screen.queryByLabelText('Telegram bot token')).not.toBeInTheDocument();
  expect(screen.queryByLabelText('NyxID channel key')).not.toBeInTheDocument();
});

it.each(['loading', 'legacy', 'failed', 'ready'] as const)(
  'gates creation while source availability is unconfirmed and keeps managed setup unavailable (%s)',
  (status) => {
    const fetcher = vi.fn();
    vi.stubGlobal('fetch', fetcher);
    render(withDiscovery({ status }));
    if (status === 'loading' || status === 'failed') {
      expect(screen.getByRole('radio', { name: 'Telegram' })).toBeDisabled();
      expect(
        screen.getByText(
          status === 'loading' ? /Loading available sources/ : /Couldn’t load sources/,
        ),
      ).toBeVisible();
    } else {
      chooseStudioSource('Telegram', 'Relay');
      expect(screen.getByLabelText('NyxID issuer')).toBeVisible();
      expect(screen.getByRole('radio', { name: /Managed/ })).toBeDisabled();
    }
    expect(
      screen.queryByRole('button', { name: 'Saved Telegram connection' }),
    ).not.toBeInTheDocument();
    expect(fetcher).not.toHaveBeenCalled();
  },
);

it('selects a saved Telegram connection and retains it after capability refresh', async () => {
  const fetcher = vi
    .fn()
    .mockResolvedValue(new Response(JSON.stringify({ items: [readyConnection] })));
  vi.stubGlobal('fetch', fetcher);
  const mounted = render(withDiscovery(ready));
  expect(fetcher).not.toHaveBeenCalled();
  await selectManaged();
  expect(screen.getByRole('button', { name: 'Saved Telegram connection' })).toHaveTextContent(
    readyConnection.label,
  );
  mounted.rerender(withDiscovery({ ...available, managedTelegramSetup: false }));
  expect(screen.getByRole('button', { name: 'Saved Telegram connection' })).toHaveTextContent(
    readyConnection.label,
  );
  expect(fetcher.mock.calls.map(([url]) => url)).toEqual([
    '/api/event-gateway/v1/channel-connections',
  ]);
});
