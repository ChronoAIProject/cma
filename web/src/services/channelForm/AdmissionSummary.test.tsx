import { render, screen } from '@testing-library/react';
import { expect, it } from 'vitest';
import type { AdmissionPolicy } from '../../api-client/cmaeg/types/channels';
import { AdmissionSummary } from '../studio/AdmissionFields';

const scenarios: { admission: AdmissionPolicy; expected: string[] }[] = [
  {
    admission: { type: 'all' },
    expected: ['All eligible senders and conversations.', 'Any eligible group message', 'Ignored'],
  },
  {
    admission: { type: 'allowlist', sender_ids: [] },
    expected: ['An empty allowlist blocks all triggers', 'Empty allowlist'],
  },
  {
    admission: {
      type: 'scoped',
      senders: { type: 'allowlist', ids: ['saved-sender'] },
      chats: { type: 'open' },
      groups: 'deny',
    },
    expected: ['1 sender ID', 'No restriction', 'No group messages'],
  },
  {
    admission: {
      type: 'scoped',
      senders: { type: 'open' },
      chats: { type: 'allowlist', ids: ['saved-chat-a', 'saved-chat-b'] },
      groups: 'reply_to_bot',
      bot_messages: 'native_mentions',
    },
    expected: ['2 conversation IDs', 'Reply to the bot', 'Verified mentions in groups only'],
  },
  {
    admission: {
      type: 'scoped',
      senders: { type: 'allowlist', ids: ['saved-sender'] },
      chats: { type: 'allowlist', ids: [] },
      groups: 'mention',
    },
    expected: [
      'Both the sender and the conversation must match',
      'blocks all triggers',
      'Mention the bot',
    ],
  },
];

it.each(scenarios)(
  'describes the saved $admission.type policy without inferring live enforcement',
  ({ admission, expected }) => {
    render(<AdmissionSummary admission={admission} version={7} connected />);
    const view = screen.getByRole('region', { name: 'Who can trigger' });
    for (const copy of expected) expect(view).toHaveTextContent(copy);
    expect(view).toHaveTextContent(
      'Saved channel version 7. Live enforcement has not been verified here.',
    );
    expect(view).toHaveTextContent('The connection manages the bot identity and credentials.');
    expect(view).toHaveTextContent('Trigger rules are saved in this channel.');
    expect(view).not.toHaveTextContent('saved-sender');
  },
);

it('reports an unrecognized rule as unavailable and offers no ID disclosure', () => {
  render(<AdmissionSummary admission={{ type: 'future-mode' }} version={7} connected={false} />);
  expect(screen.getByText('Saved trigger rules are unavailable for this source.')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Show full IDs' })).not.toBeInTheDocument();
});
