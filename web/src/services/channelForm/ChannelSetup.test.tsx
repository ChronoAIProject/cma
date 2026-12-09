import { act, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { RelayCapabilitiesContext } from '../RelayCapabilities';
import { ChannelEditor } from '../ChannelEditor';
import { channelInput, enterChannelField } from './fields.test-support';
import { available } from './NativeLarkSourceFields.fixtures';

afterEach(() => vi.unstubAllGlobals());

it('shows the required Agent ID in Review for empty and whitespace-only drafts', () => {
  render(<ChannelEditor ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />);
  fireEvent.click(screen.getByRole('button', { name: 'Agent target' }));
  fireEvent.click(screen.getByRole('option', { name: 'Use an existing agent' }));
  const review = within(screen.getByRole('group', { name: 'Review' }));
  for (const value of ['', '   ', '\u3000', ' agt_fixture ', '']) {
    enterChannelField('Agent ID', value);
    expect(review.getByText(`Existing Agent: ${value.trim() || 'ID required'}`)).toBeVisible();
  }
});

it.each([
  [2, 'Add producer'],
  [3, 'Remove producer 2'],
  [4, 'Remove producer 3'],
] as const)(
  'moves focus to a surviving control after removing producer %i',
  async (count, name) => {
    const user = userEvent.setup();
    render(
      <RelayCapabilitiesContext value={available}>
        <ChannelEditor ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />
      </RelayCapabilitiesContext>,
    );
    const add = screen.getByRole('button', { name: 'Add producer' });
    for (let index = 1; index < count; index++) await user.click(add);
    const remove = screen.getByRole('button', { name: `Remove producer ${count}` });
    remove.focus();
    await user.keyboard('{Enter}');

    expect(remove).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name })).toHaveFocus();
  },
);

it('focuses a blank channel name before other required fields and submits a trimmed name', async () => {
  const fetcher = vi.fn().mockResolvedValue(new Response('{}'));
  vi.stubGlobal('fetch', fetcher);
  render(<ChannelEditor ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />);
  const name = screen.getByLabelText('Channel name');
  const create = screen.getByRole('button', { name: 'Create channel' });
  fireEvent.click(create);
  expect(name).toHaveFocus();
  fireEvent.change(name, { target: { value: '      ' } });
  fireEvent.click(create);
  expect(name).toHaveFocus();
  expect(name).toBeInvalid();
  expect(name).toHaveAccessibleDescription(/Enter a channel name/);
  expect(
    within(screen.getByRole('group', { name: 'Review' })).getByText('Name required'),
  ).toBeVisible();
  expect(fetcher).not.toHaveBeenCalled();

  for (const [label, value] of [
    ['Channel name', '  Relay updates  '],
    ['Model', 'gpt-fixture'],
    ['NyxID issuer', 'https://example.test'],
    ['Signing key ID', 'relay-key'],
    ['Route IDs 1', 'relay-route'],
    ['NyxID channel key', 'fixture-channel-key'],
    ['Provider agent key', 'fixture-agent-key'],
  ] as const) {
    enterChannelField(label, value);
  }
  await act(async () => fireEvent.click(create));
  expect(fetcher).toHaveBeenCalledOnce();
  expect(JSON.parse(fetcher.mock.calls[0]![1].body).name).toBe('Relay updates');
});

it('removes an added producer and keeps the surviving draft and its alternate connection settings', () => {
  render(
    <RelayCapabilitiesContext value={available}>
      <ChannelEditor ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />
    </RelayCapabilitiesContext>,
  );
  // Follow native legends and labels to avoid repeated whole-editor accessibility scans in jsdom.
  const connection = screen.getByText('Connection', { selector: 'legend' }).closest('fieldset')!;
  const connectionFields = within(connection);
  const producer = (name: string) =>
    connectionFields.getByText(name, { selector: 'legend' }).closest('fieldset')!;

  enterChannelField('Channel name', 'Team channel', connection);
  enterChannelField('NyxID channel key', 'fixture-key', connection);
  for (let added = 0; added < 2; added++) {
    const addProducer = connectionFields.getByRole('button', { name: 'Add producer' });
    expect(addProducer).toBeVisible();
    fireEvent.click(addProducer);
  }
  const first = within(producer('Producer 1'));
  expect(first.queryByRole('button', { name: 'Remove producer 1' })).not.toBeInTheDocument();
  const secondProducer = producer('Producer 2');
  const thirdProducer = producer('Producer 3');
  const third = within(thirdProducer);
  enterChannelField('Prompt template', 'Remove me', secondProducer);
  fireEvent.click(
    within(secondProducer).getByRole('button', { name: 'Producer 2 connection type' }),
  );
  fireEvent.click(screen.getByRole('option', { name: 'Direct Lark / Feishu app' }));
  fireEvent.click(third.getByRole('button', { name: 'Producer 3 connection type' }));
  fireEvent.click(screen.getByRole('option', { name: 'Custom event' }));
  enterChannelField('Prompt template', 'Keep me', thirdProducer);
  fireEvent.click(third.getByRole('button', { name: 'Producer 3 connection type' }));
  fireEvent.click(screen.getByRole('option', { name: 'Direct Telegram bot' }));
  enterChannelField('Bot ID', '123', thirdProducer);

  const removeProducer = within(secondProducer).getByRole('button', { name: 'Remove producer 2' });
  expect(removeProducer).toBeVisible();
  fireEvent.click(removeProducer);
  expect(
    connectionFields.queryByText('Producer 3', { selector: 'legend' }),
  ).not.toBeInTheDocument();
  expect(producer('Producer 1')).toHaveTextContent('NyxID messaging connection');
  const survivingProducer = producer('Producer 2');
  expect(channelInput('Bot ID', survivingProducer)).toHaveValue('123');
  expect(channelInput('Channel name', connection)).toHaveValue('Team channel');
  expect(channelInput('NyxID channel key', connection)).toHaveValue('fixture-key');
  fireEvent.click(
    within(survivingProducer).getByRole('button', { name: 'Producer 2 connection type' }),
  );
  fireEvent.click(screen.getByRole('option', { name: 'Custom event' }));
  expect(channelInput('Prompt template', survivingProducer)).toHaveValue('Keep me');
});

it('keeps required Agent identity visible while optional expert controls stay collapsed', () => {
  const fetcher = vi.fn();
  vi.stubGlobal('fetch', fetcher);
  render(<ChannelEditor onDone={vi.fn()} denied={vi.fn()} />);
  const owner = screen.getByLabelText('Owner subject');
  expect(owner.closest('details')).toHaveAttribute('open');
  expect(owner).toHaveAccessibleDescription('Required.');
  expect(screen.getByText('Advanced model connection').closest('details')).not.toHaveAttribute(
    'open',
  );
  expect(screen.getByLabelText('Service scope 1')).toBeVisible();
  expect(screen.getByLabelText('Permission mode')).toBeVisible();
  const access = within(screen.getByRole('group', { name: 'Access & reply policy' }));
  expect(access.getByRole('button', { name: 'Admission policy' })).toHaveTextContent(
    'All messages',
  );
  expect(
    access.getByLabelText('Group incoming messages by', { selector: 'button' }),
  ).toHaveAccessibleName('Each sender in each conversation Group incoming messages by');
  expect(fetcher).not.toHaveBeenCalled();
});

it('omits blank service scope rows from the channel review', () => {
  render(<ChannelEditor ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />);
  const review = within(screen.getByRole('group', { name: 'Review' }));
  const scope = review.getByText('Service scope').nextElementSibling;
  const first = screen.getByLabelText('Service scope 1');
  const second = screen.getByLabelText('Service scope 2');
  fireEvent.change(first, { target: { value: '' } });
  fireEvent.change(second, { target: { value: '' } });
  expect(scope).toHaveTextContent(/^No services selected$/);

  fireEvent.change(second, { target: { value: 'second-service' } });
  expect(scope).toHaveTextContent(/^second-service$/);
  fireEvent.change(first, { target: { value: 'first-service' } });
  expect(scope).toHaveTextContent(/^first-service, second-service$/);
  fireEvent.change(second, { target: { value: '   ' } });
  expect(scope).toHaveTextContent(/^first-service$/);
});

it('reveals a newly added required expert field and preserves the draft across disclosure changes', () => {
  render(<ChannelEditor ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />);
  const details = screen.getByText('Advanced Agent tools and environment').closest('details')!;
  fireEvent.click(screen.getByText('Advanced Agent tools and environment'));
  fireEvent.click(screen.getByRole('button', { name: 'Add skill' }));
  const skill = screen.getByLabelText('Skill 1 ID');
  expect(skill).toBeRequired();
  expect(details).toHaveAttribute('open');
  fireEvent.change(skill, { target: { value: 'local-skill' } });
  fireEvent.click(screen.getByText('Advanced Agent tools and environment'));
  expect(details).not.toHaveAttribute('open');
  fireEvent.change(screen.getByLabelText('Channel name'), {
    target: { value: 'Retained channel' },
  });
  fireEvent.click(screen.getByText('Advanced Agent tools and environment'));
  expect(screen.getByLabelText('Skill 1 ID')).toHaveValue('local-skill');
  expect(
    within(screen.getByRole('group', { name: 'Review' })).getByText('Retained channel'),
  ).toBeVisible();
});

it('retains HMAC credential editing for managed connections with webhook replies', async () => {
  vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response(JSON.stringify({ items: [] }))));
  render(
    <RelayCapabilitiesContext value={{ status: 'ready', managedTelegramSetup: true }}>
      <ChannelEditor ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />
    </RelayCapabilitiesContext>,
  );
  fireEvent.click(screen.getByLabelText('Use an existing CMA-managed Telegram connection'));
  await screen.findByText(/No saved CMA connections/);
  fireEvent.click(screen.getByRole('button', { name: 'Destination 1 type' }));
  fireEvent.click(screen.getByRole('option', { name: 'Result webhook' }));
  expect(screen.getByRole('button', { name: 'Add HMAC credential' })).toBeVisible();
  expect(screen.queryByLabelText('Replace HMAC credentials')).not.toBeInTheDocument();
  expect(screen.getByLabelText('Provider agent key')).toBeRequired();
  expect(screen.queryByLabelText('Telegram bot token')).not.toBeInTheDocument();
  expect(screen.queryByLabelText('NyxID channel key')).not.toBeInTheDocument();
});

it.each(['loading', 'legacy', 'failed', 'ready'] as const)(
  'shows Telegram relay guidance without offering managed setup (%s)',
  (status) => {
    const fetcher = vi.fn();
    vi.stubGlobal('fetch', fetcher);
    render(
      <RelayCapabilitiesContext value={{ status }}>
        <ChannelEditor ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />
      </RelayCapabilitiesContext>,
    );
    const producer = screen.getByRole('button', { name: 'Producer 1 connection type' });
    fireEvent.click(producer);
    expect(screen.queryByRole('option', { name: /managed Telegram/i })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole('option', { name: 'Direct Telegram bot' }));
    fireEvent.click(producer);
    fireEvent.click(screen.getByRole('option', { name: 'NyxID messaging connection' }));
    expect(
      screen.getByText(
        'Connect your Telegram bot in NyxID, then select a relay route for that bot.',
      ),
    ).toBeVisible();
    expect(
      screen.queryByLabelText('Use an existing CMA-managed Telegram connection'),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole('button', { name: 'Saved Telegram connection' }),
    ).not.toBeInTheDocument();
    expect(fetcher).not.toHaveBeenCalled();
  },
);

it('selects a saved Telegram connection in Connection setup and retains it after capability refresh', async () => {
  const fetcher = vi.fn().mockResolvedValue(
    new Response(
      JSON.stringify({
        items: [{ connection_ref: 'ready-owned', status: 'ready', label: 'My Telegram bot' }],
      }),
    ),
  );
  vi.stubGlobal('fetch', fetcher);
  const view = (enabled: boolean) => (
    <RelayCapabilitiesContext value={{ status: 'ready', managedTelegramSetup: enabled }}>
      <ChannelEditor ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />
    </RelayCapabilitiesContext>
  );
  const mounted = render(view(true));
  const setup = within(screen.getByRole('group', { name: 'Connection setup' }));
  const toggle = setup.getByLabelText('Use an existing CMA-managed Telegram connection');
  expect(fetcher).not.toHaveBeenCalled();
  fireEvent.click(toggle);
  const picker = setup.getByRole('button', { name: 'Saved Telegram connection' });
  fireEvent.click(picker);
  fireEvent.click(await screen.findByRole('option', { name: 'My Telegram bot' }));
  expect(picker).toHaveTextContent('My Telegram bot');
  mounted.rerender(view(false));
  expect(setup.getByLabelText('Use an existing CMA-managed Telegram connection')).toBeChecked();
  expect(setup.getByRole('button', { name: 'Saved Telegram connection' })).toHaveTextContent(
    'My Telegram bot',
  );
  expect(fetcher.mock.calls.map(([url]) => url)).toEqual([
    '/api/event-gateway/v1/channel-connections',
  ]);
});
