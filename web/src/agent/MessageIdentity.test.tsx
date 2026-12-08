import { fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { agentMascotAssets } from '../brand/agentMascotAssets';
import { applyAppearance } from '../theme/appearance';
import { MessageStream } from './MessageStream';
import { conversationFromTranscript } from './conversation';
import type { ConversationMessage } from './model';
import type { MessageUser } from './MessageIdentity';

const user: MessageUser = {
  displayName: 'Ada Lovelace',
  handle: 'ada',
};
const messages: readonly ConversationMessage[] = [
  { id: 'owner', role: 'user', content: 'Recorded message', status: 'complete' },
  { id: 'reply', role: 'assistant', content: 'Recorded reply', status: 'complete' },
  { id: 'live', role: 'assistant', content: 'Incoming reply', status: 'streaming' },
];
const conversation = {
  ...conversationFromTranscript({ agentId: 'agent', throughSeq: 0, turns: [] }),
  messages,
};

function draw(identity?: MessageUser) {
  return (
    <MessageStream
      conversation={conversation}
      onApproval={vi.fn()}
      user={identity}
      optimisticMessages={[{ id: 'pending', content: 'New message', state: 'sending' }]}
    />
  );
}

afterEach(() => applyAppearance('light'));

it.each(['light', 'dark'] as const)(
  'uses the refreshed %s mark for the named assistant',
  (theme) => {
    applyAppearance(theme);
    render(draw(user));

    const [message] = screen.getAllByRole('article', { name: 'Chrono Agent' });
    const avatar = message!.querySelector('.message__avatar')!;
    const poster = avatar.querySelector('img');

    expect(avatar).toHaveAttribute('aria-hidden', 'true');
    expect(poster).toHaveAttribute('src', agentMascotAssets.ready[theme].posters[32]);
    expect(poster).toHaveAttribute('width', '32');
    expect(poster).toHaveAttribute('height', '32');
    expect(poster).toHaveAttribute('alt', '');
    expect(within(message!).queryByRole('img')).not.toBeInTheDocument();
  },
);

it('labels recorded and optimistic messages and draws one Agent mark per run', () => {
  render(draw(user));
  const own = screen.getAllByRole('article', { name: 'Ada Lovelace' });
  expect(own).toHaveLength(2);
  for (const row of own) {
    expect(within(row).queryByText('Ada Lovelace')).not.toBeInTheDocument();
    expect(row.querySelector('.message__avatar')).toBeNull();
  }
  expect(within(own[0]!).getByText('Recorded message')).toBeVisible();
  expect(within(own[1]!).getByText('Sending…')).toBeVisible();
  const agents = screen.getAllByRole('article', { name: 'Chrono Agent' });
  expect(agents).toHaveLength(2);
  // The live reply continues the recorded one, so only the first draws the identity.
  expect(within(agents[1]!).queryByText('Chrono Agent')).toBeNull();
  expect(agents[1]!.querySelector('.message__avatar')).toHaveAttribute('data-continued');
  expect(agents[1]!.querySelector('.message__avatar')!.childElementCount).toBe(0);
  for (const row of agents.slice(0, 1)) {
    expect(within(row).getByText('Chrono Agent')).toBeVisible();
    const avatar = row.querySelector('.message__avatar')!;
    expect(avatar).toHaveAttribute('aria-hidden', 'true');
    const poster = avatar.querySelector('.agent-mascot__poster');
    expect(poster).toHaveAttribute('alt', '');
    expect(poster).toHaveAttribute('width', '32');
    expect(row.querySelector('canvas')).toBeNull();
  }
  expect(agents[1]).toHaveAttribute('data-streaming');
});

it('retains copy and timestamps without votes when no owned final answer is confirmed', () => {
  render(draw(user));
  for (const row of screen.getAllByRole('article', { name: 'Ada Lovelace' })) {
    expect(within(row).queryByRole('button', { name: 'Helpful' })).toBeNull();
    expect(within(row).queryByRole('button', { name: 'Needs improvement' })).toBeNull();
    expect(within(row).getByRole('button', { name: 'Copy content' })).toBeEnabled();
    expect(row.querySelector('time')).toBeNull();
  }
  for (const row of screen.getAllByRole('article', { name: 'Chrono Agent' })) {
    const assistant = within(row);
    const copy = assistant.queryByRole('button', { name: 'Copy content' });
    if (row.hasAttribute('data-streaming')) {
      expect(assistant.queryByRole('group', { name: 'Message actions' })).not.toBeInTheDocument();
      expect(copy).not.toBeInTheDocument();
    } else {
      expect(assistant.getByRole('button', { name: 'Helpful' })).toBeDisabled();
      expect(assistant.getByRole('button', { name: 'Needs improvement' })).toBeDisabled();
      expect(copy).toBeEnabled();
    }
  }
});

it('uses the handle as the accessible author when the account has no display name', () => {
  render(draw({ displayName: ' ', handle: 'ada-lovelace' }));
  expect(screen.getAllByRole('article', { name: 'ada-lovelace' })).toHaveLength(2);
  expect(screen.queryByText('ada-lovelace')).not.toBeInTheDocument();
});

it('does not attribute unknown shared authors to the current viewer', () => {
  render(
    <MessageStream
      conversation={conversation}
      onApproval={vi.fn()}
      unknownUserName="Participant"
    />,
  );
  expect(screen.getByRole('article', { name: 'Participant' })).toHaveTextContent(
    'Recorded message',
  );
  expect(screen.queryByRole('article', { name: 'You' })).not.toBeInTheDocument();
});

describe('identity runs', () => {
  const base = conversationFromTranscript({ agentId: 'agent', throughSeq: 0, turns: [] });
  const named = (row: HTMLElement) => row.querySelector('.message__role')?.textContent ?? null;

  it('groups assistant identity across tool calls and keeps named user articles', () => {
    render(
      <MessageStream
        conversation={{
          ...base,
          messages: [
            { order: 1, id: 'ask', role: 'user', content: 'Deploy it', status: 'complete' },
            { order: 2, id: 'more', role: 'user', content: 'Then report', status: 'complete' },
            { order: 3, id: 'first', role: 'assistant', content: 'Starting', status: 'complete' },
            { order: 5, id: 'second', role: 'assistant', content: 'Live now', status: 'complete' },
            { order: 6, id: 'thanks', role: 'user', content: 'Thanks', status: 'complete' },
          ],
          toolCalls: [{ order: 4, id: 'call', title: 'Check status', status: 'completed' }],
        }}
        onApproval={vi.fn()}
        user={user}
      />,
    );
    const own = screen.getAllByRole('article', { name: 'Ada Lovelace' });
    const agent = screen.getAllByRole('article', { name: 'Chrono Agent' });
    expect(own.map(named)).toEqual([null, null, null]);
    expect(agent.map(named)).toEqual(['Chrono Agent', null]);
    expect(own[1]!.querySelector('img')).toBeNull();
    expect(agent[1]!.querySelector('.message__avatar img')).toBeNull();
    const process = screen.getByRole('button', { name: 'Check status Duration unavailable' });
    expect(process).toHaveAttribute('aria-expanded', 'false');
    fireEvent.click(process);
    expect(process).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByRole('article', { name: 'Tool call: Check status' })).toBeInTheDocument();
  });
});
