import { act, fireEvent, render, screen, within, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { stubHorizontalStripLayout } from '../test/horizontalStrip';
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
afterEach(() => vi.restoreAllMocks());

function configurationViewport(narrow: boolean) {
  const query = Object.assign(new EventTarget(), { matches: narrow });
  const matchMedia = window.matchMedia.bind(window);
  vi.spyOn(window, 'matchMedia').mockImplementation((media) =>
    media === '(max-width: 720px)' ? (query as unknown as MediaQueryList) : matchMedia(media),
  );
  return (matches: boolean) => {
    query.matches = matches;
    act(() => query.dispatchEvent(new Event('change')));
  };
}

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
it('navigates actual conditional settings, excludes nested fields and retains drafts through toolsets', async () => {
  const scroll = vi.fn();
  Element.prototype.scrollIntoView = scroll;
  const tree = (selection: ChannelSelection) => (
    <NodeInspector channel={channel} id="settings" selection={selection}>
      <Editor />
    </NodeInspector>
  );
  const { rerender } = render(tree({ kind: 'channel' }));
  const nav = screen.getByRole('navigation', { name: 'Configuration sections' });
  await screen.findByRole('button', { name: 'Connection' });
  expect(within(nav).queryByRole('button', { name: 'Nested field' })).not.toBeInTheDocument();
  await userEvent.type(screen.getByLabelText('Draft name'), 'Unsaved edit');
  await userEvent.click(screen.getByRole('button', { name: 'Toggle reply settings' }));
  const destination = await within(nav).findByRole('button', { name: 'Reply settings' });
  await userEvent.click(destination);
  expect(scroll).toHaveBeenCalled();
  expect(document.activeElement).toHaveTextContent('Conditional reply settings');
  rerender(tree({ kind: 'toolsets' }));
  const toolsLink = await screen.findByRole('button', { name: 'Event tools' });
  const catalog = screen.getByRole('region', { name: 'Tool catalog' });
  expect(screen.queryByRole('heading', { name: 'Tool catalog' })).not.toBeInTheDocument();
  await userEvent.click(toolsLink);
  expect(within(catalog).getByRole('group', { name: 'Event tools' })).toHaveFocus();
  expect(
    screen.getAllByText('Available tools depend on the event, platform and permissions.'),
  ).toHaveLength(1);
  expect(within(nav).queryByRole('button', { name: 'Connection' })).not.toBeInTheDocument();
  expect(screen.getByText('Tool availability is not reported by this gateway.')).toBeVisible();
  expect(screen.queryByText('readEventContext')).not.toBeInTheDocument();
  expect(screen.getByText(/Existing agent. Uses its current tool setup./)).toBeVisible();
  rerender(tree({ kind: 'channel' }));
  expect(await screen.findByLabelText('Draft name')).toHaveValue('Unsaved edit');
  expect(within(nav).queryByRole('button', { name: 'Event tools' })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'Toggle reply settings' }));
  await waitFor(() =>
    expect(within(nav).queryByRole('button', { name: 'Reply settings' })).not.toBeInTheDocument(),
  );
});

it('hides unavailable section links while retaining pending controls', () => {
  const tree = (available: boolean) => (
    <NodeInspector
      channel={channel}
      id="availability"
      selection={{ kind: 'channel' }}
      sendAvailable={available}
      testsAvailable={available}
      send={<input aria-label="Pending send" defaultValue="Keep original intent" />}
      tests={<p>Run check</p>}
    >
      <Editor />
    </NodeInspector>
  );
  const { rerender } = render(tree(false));
  const nav = screen.getByRole('navigation', { name: 'Configuration sections' });
  expect(within(nav).queryByRole('button', { name: 'Send message' })).not.toBeInTheDocument();
  expect(within(nav).queryByRole('button', { name: 'Tests' })).not.toBeInTheDocument();
  rerender(tree(true));
  expect(screen.getByLabelText('Pending send')).toHaveValue('Keep original intent');
  expect(within(nav).getByRole('button', { name: 'Send message' })).toBeVisible();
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

it('observes horizontal configuration navigation after the layout commit', async () => {
  const resize = configurationViewport(false);
  const observe = vi.spyOn(ResizeObserver.prototype, 'observe');
  const disconnect = vi.spyOn(ResizeObserver.prototype, 'disconnect');
  render(
    <NodeInspector channel={channel} id="responsive" selection={{ kind: 'channel' }}>
      <Editor />
    </NodeInspector>,
  );
  const nav = screen.getByRole('navigation', { name: 'Configuration sections' });
  const overview = within(nav).getByRole('button', { name: 'Overview' });
  expect(observe).not.toHaveBeenCalledWith(nav);
  expect(observe).not.toHaveBeenCalledWith(overview);

  resize(true);
  expect(observe).not.toHaveBeenCalledWith(nav);
  expect(observe).not.toHaveBeenCalledWith(overview);
  resize(false);
  await act(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
  expect(observe).not.toHaveBeenCalledWith(nav);

  resize(true);
  await waitFor(() => expect(observe).toHaveBeenCalledWith(nav));
  expect(observe).toHaveBeenCalledWith(overview);

  const instances = observe.mock.contexts.filter(
    (_, index) => observe.mock.calls[index]?.[0] === nav,
  );
  const observer = instances.at(-1);
  expect(observer).toBeDefined();
  resize(false);
  expect(disconnect.mock.contexts).toContain(observer);
});

it('reveals the active configuration section nav button when opening via Activity and switching sections on narrow viewports', async () => {
  configurationViewport(true);
  const layout = stubHorizontalStripLayout({
    containerSelector: '.channel-config-nav',
    left: 17,
    clientWidth: 341,
    paddingLeft: 8,
    paddingRight: 8,
    gap: 4,
    itemWidths: {
      Overview: 84,
      'Channel settings': 132,
      'Conversation grouping': 168,
      'Routing rules': 124,
      'Send message': 120,
      Tests: 68,
      Activity: 72,
      Delete: 72,
    },
  });
  const sectionScroll = vi.fn();
  Element.prototype.scrollIntoView = sectionScroll;

  function LongEditor() {
    return (
      <>
        <Section title="Channel settings">
          <p>Channel settings body</p>
        </Section>
        <Section title="Conversation grouping">
          <p>Grouping body</p>
        </Section>
        <Section title="Routing rules">
          <p>Routing body</p>
        </Section>
      </>
    );
  }

  const tree = (open: boolean, initialSection: 'overview' | 'activity') => (
    <NodeInspector
      channel={channel}
      id="mobile-activity"
      selection={{ kind: 'channel' }}
      open={open}
      initialSection={initialSection}
      send={<p>Send body</p>}
      tests={<p>Tests body</p>}
      activity={<p>Activity feed</p>}
      danger={<p>Delete channel</p>}
    >
      <LongEditor />
    </NodeInspector>
  );

  try {
    // Mounted closed first (matching AddressedChannel's keepMounted modal lifecycle).
    const { rerender } = render(tree(false, 'overview'));

    // Open directly via the Activity shortcut.
    rerender(tree(true, 'activity'));
    const nav = screen.getByRole('navigation', { name: 'Configuration sections' });
    const activityButton = await within(nav).findByRole('button', { name: 'Activity' });
    await within(nav).findByRole('button', { name: 'Routing rules' });

    await waitFor(() => {
      expect(activityButton).toHaveAttribute('aria-current', 'location');
      expect(nav.scrollLeft).toBeGreaterThan(0);
      expect(activityButton.getBoundingClientRect().right).toBeLessThanOrEqual(
        nav.getBoundingClientRect().right,
      );
      expect(activityButton.getBoundingClientRect().left).toBeGreaterThanOrEqual(
        nav.getBoundingClientRect().left,
      );
    });

    // Close and re-open via Activity again (even if scrollLeft reset to 0 while closed).
    rerender(tree(false, 'activity'));
    nav.scrollLeft = 0;
    rerender(tree(true, 'activity'));
    await waitFor(() => {
      expect(nav.scrollLeft).toBeGreaterThan(0);
      expect(activityButton.getBoundingClientRect().right).toBeLessThanOrEqual(
        nav.getBoundingClientRect().right,
      );
    });

    // Navigating back to Overview reveals the left-hand nav button.
    const overviewButton = within(nav).getByRole('button', { name: 'Overview' });
    fireEvent.click(overviewButton);
    expect(overviewButton).toHaveAttribute('aria-current', 'location');
    expect(nav.scrollLeft).toBe(0);
    expect(overviewButton.getBoundingClientRect().left).toBeGreaterThanOrEqual(
      nav.getBoundingClientRect().left,
    );

    // Keyboard focus on a late off-screen button reveals it horizontally.
    const deleteButton = within(nav).getByRole('button', { name: 'Delete' });
    fireEvent.focus(deleteButton);
    expect(nav.scrollLeft).toBeGreaterThan(0);
    expect(deleteButton.getBoundingClientRect().right).toBeLessThanOrEqual(
      nav.getBoundingClientRect().right,
    );

    // Horizontal reveal never calls scrollIntoView on the navigation buttons.
    for (const target of sectionScroll.mock.instances) {
      expect(nav.contains(target as Node)).toBe(false);
    }
  } finally {
    layout.restore();
  }
});
