import { fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { expect, it } from 'vitest';
import { NodeInspector } from './NodeInspector';
import { Section, TextField } from './channelForm/Fields';
import type { Channel } from './ChannelEditor';
import type { ChannelSelection } from './channelTopology';

const channel: Channel = {
  channel_id: 'navigation-fixture',
  record_id: 'navigation-record',
  version: 1,
  provider: { slug: 'cma_codex', level: 'l2' },
  definition: {
    name: 'Team updates',
    sources: [{ type: 'custom', auth: { type: 'hmac' } }],
    provider: { slug: 'cma_codex', target: { type: 'existing_agent', agent_id: 'existing-agent' } },
  },
  endpoints: {
    custom_event_url: 'https://example.test/events',
    nyxid_callback_url: 'https://example.test/callback',
  },
};
function Editor() {
  const [value, setValue] = useState('');
  const [extra, setExtra] = useState(false);
  return (
    <>
      <Section title="Connection" description="Choose the incoming connection.">
        <TextField label="Draft name" value={value} onChange={setValue} />
        <Section title="Nested field">
          <p>Not a second navigation destination</p>
        </Section>
      </Section>
      <button type="button" onClick={() => setExtra((current) => !current)}>
        Toggle reply settings
      </button>
      {extra ? (
        <Section title="Reply settings">
          <p>Conditional reply settings</p>
        </Section>
      ) : null}
    </>
  );
}
it('keeps the draft and disclosures through tab and tool switches', async () => {
  const tree = (selection: ChannelSelection) => (
    <NodeInspector channel={channel} id="settings" selection={selection}>
      <Editor />
    </NodeInspector>
  );
  const { rerender } = render(tree({ kind: 'channel' }));
  const tabs = screen.getByRole('tablist', { name: 'Channel inspector' });
  const connection = within(tabs).getByRole('tab', { name: 'Connection' });
  expect(connection).toHaveAttribute('aria-selected', 'true');
  expect(within(tabs).getAllByRole('tab')).toHaveLength(4);
  await userEvent.type(screen.getByLabelText('Draft name'), 'Unsaved edit');
  await userEvent.click(screen.getByRole('button', { name: 'Toggle reply settings' }));
  await userEvent.click(within(tabs).getByRole('tab', { name: 'Advanced / JSON' }));
  expect(screen.getByText('Conditional reply settings')).not.toBeVisible();

  rerender(tree({ kind: 'toolsets' }));
  expect(screen.getByRole('heading', { name: 'Event tools' })).toHaveFocus();
  expect(screen.queryByRole('tablist')).not.toBeInTheDocument();
  expect(screen.getByText('Tool availability is not reported by this gateway.')).toBeVisible();
  expect(screen.queryByText('readEventContext')).not.toBeInTheDocument();
  expect(screen.getByText(/Existing agent. Uses its current tool setup./)).toBeVisible();

  rerender(tree({ kind: 'channel' }));
  expect(connection).toHaveAttribute('aria-selected', 'true');
  expect(screen.getByLabelText('Draft name')).toHaveValue('Unsaved edit');
  expect(screen.getByText('Conditional reply settings')).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Toggle reply settings' }));
  expect(screen.queryByText('Conditional reply settings')).not.toBeInTheDocument();
});

it('shows send availability while retaining a mounted draft', async () => {
  const tree = (available: boolean) => (
    <NodeInspector
      channel={channel}
      id="availability"
      selection={{ kind: 'channel' }}
      sendAvailable={available}
      testsAvailable={available}
      send={available ? <p>Send to saved destination</p> : undefined}
      tests={<p>Run check</p>}
    >
      <Editor />
    </NodeInspector>
  );
  const { rerender } = render(tree(false));
  await userEvent.type(screen.getByLabelText('Draft name'), 'Keep original intent');
  await userEvent.click(screen.getByRole('tab', { name: 'Send Message' }));
  expect(screen.getByText('Choose a saved relay source to send a message.')).toBeVisible();
  rerender(tree(true));
  expect(screen.getByText('Send to saved destination')).toBeVisible();
  await userEvent.click(screen.getByRole('tab', { name: 'Connection' }));
  expect(screen.getByLabelText('Draft name')).toHaveValue('Keep original intent');
  expect(screen.getByText('Run check')).toBeVisible();
});

it('shows saved sender and chat rules separately and scopes ID disclosure to the source', async () => {
  const relay = {
    source_id: 'source-fixture',
    type: 'nyxid_relay',
    platform: 'telegram',
    bot_id: 'bot-before',
    admission: {
      type: 'scoped',
      senders: { type: 'allowlist', ids: ['sender-without-name-1001'] },
      chats: { type: 'allowlist', ids: ['private-chat-2002'] },
      groups: 'mention_or_reply_to_bot',
    },
  };
  const tree = (source: typeof relay) => (
    <NodeInspector
      channel={{ ...channel, definition: { ...channel.definition, sources: [source] } }}
      id="saved-rules"
      selection={{ kind: 'producer', index: 0 }}
    >
      <Editor />
    </NodeInspector>
  );
  const { rerender } = render(tree(relay));
  const summary = screen.getByRole('region', { name: 'Who can trigger' });
  expect(summary).toHaveTextContent('Both the sender and the conversation must match.');
  expect(summary).toHaveTextContent(/quoted messages, threads, and authorized history/i);
  expect(summary).toHaveTextContent('1 sender ID');
  expect(summary).toHaveTextContent('1 conversation ID');
  expect(summary).not.toHaveTextContent('sender-without-name-1001');
  await userEvent.click(within(summary).getByRole('button', { name: 'Show full IDs' }));
  expect(summary).toHaveTextContent('sender-without-name-1001');
  expect(summary).toHaveTextContent('private-chat-2002');
  rerender(tree({ ...relay, bot_id: 'bot-after' }));
  expect(screen.getByRole('region', { name: 'Who can trigger' })).not.toHaveTextContent(
    'sender-without-name-1001',
  );
});

it.each([
  ['mention_or_reply_to_bot', 'Mention or reply to the bot'],
  [undefined, 'Saved trigger rules are unavailable for this source.'],
])('reports the saved group policy %s in the producer overview', (groups, expected) => {
  const saved = {
    ...channel,
    definition: {
      ...channel.definition,
      sources: [
        {
          type: 'nyxid_relay',
          platform: 'telegram',
          admission: { type: 'scoped', senders: { type: 'open' }, chats: { type: 'open' }, groups },
        },
      ],
    },
  };
  render(
    <NodeInspector channel={saved} id="producer" selection={{ kind: 'producer', index: 0 }}>
      <Editor />
    </NodeInspector>,
  );
  expect(screen.getByRole('region', { name: 'Who can trigger' })).toHaveTextContent(expected);
});

it('supports keyboard tab selection and returns focus to the canvas opener', async () => {
  function Workspace() {
    const [open, setOpen] = useState(false);
    return (
      <>
        <button type="button" onClick={() => setOpen(true)}>
          Open settings
        </button>
        <NodeInspector
          channel={channel}
          id="keyboard"
          selection={{ kind: 'channel' }}
          open={open}
          onClose={() => setOpen(false)}
          send={<p>Send body</p>}
        >
          <Editor />
        </NodeInspector>
      </>
    );
  }
  const user = userEvent.setup();
  render(<Workspace />);
  const opener = screen.getByRole('button', { name: 'Open settings' });
  await user.click(opener);
  expect(screen.getByRole('heading', { name: 'Channel settings' })).toHaveFocus();
  await user.click(screen.getByRole('tab', { name: 'Connection' }));
  await user.keyboard('{ArrowRight}{ArrowRight}');
  const send = screen.getByRole('tab', { name: 'Send Message' });
  expect(send).toHaveFocus();
  expect(send).toHaveAttribute('aria-selected', 'true');
  expect(screen.getByRole('tabpanel', { name: 'Send Message' })).toHaveTextContent('Send body');
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('complementary')).not.toBeInTheDocument();
  expect(opener).toHaveFocus();
});

it('copies the same redacted JSON shown for the selected source', async () => {
  const user = userEvent.setup();
  const source = {
    type: 'custom',
    auth: { type: 'hmac', signing_secret: 'fixture-signing-value' },
    private_settings: { credential: 'fixture-private-value' },
  };
  render(
    <NodeInspector
      channel={{ ...channel, definition: { ...channel.definition, sources: [source] } }}
      selection={{ kind: 'producer', index: 0 }}
      id="preview"
    >
      {null}
    </NodeInspector>,
  );
  await user.click(screen.getByRole('tab', { name: 'Advanced / JSON' }));
  const json = screen.getByRole('region', { name: 'Saved JSON' });
  const preview = json.querySelector('pre')!.textContent!;
  expect(JSON.parse(preview)).toEqual({ type: 'custom', authentication: 'hmac', route_count: 0 });
  expect(json).not.toHaveTextContent(/fixture-signing-value|fixture-private-value/);
  await user.click(within(json).getByRole('button', { name: 'Copy redacted JSON' }));
  expect(await navigator.clipboard.readText()).toBe(preview);
  expect(within(json).getByRole('status')).toHaveTextContent('Redacted JSON copied.');
});
