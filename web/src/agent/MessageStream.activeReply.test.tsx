import { render, screen, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { conversationFromTranscript, type ConversationState } from './conversation';
import { MessageStream } from './MessageStream';

const current = {
  id: 'event:4',
  runId: '2',
  role: 'assistant',
  status: 'complete',
  finalAnswer: true,
  content: 'Current answer',
  at: '2026-11-29T04:00:00Z',
} satisfies ConversationState['messages'][number];

it('keeps the current reply footer hidden until the turn ends, even with the same message object', () => {
  const conversation = {
    ...conversationFromTranscript({ agentId: 'agent', throughSeq: 0, turns: [] }),
    activeRunId: '2',
    latestTurnId: '2',
    messages: [
      { ...current, id: 'event:1', runId: '1', content: 'Earlier answer' },
      { ...current, id: 'event:3', content: 'Question', role: 'user' as const },
      current,
    ],
  };
  const draw = (state: ConversationState) => (
    <MessageStream conversation={state} onApproval={vi.fn()} />
  );
  const reply = (content: string) => within(screen.getByText(content).closest('article')!);
  const { rerender } = render(draw(conversation));
  const copy = { name: 'Copy content' };
  expect(reply('Earlier answer').getByRole('button', copy)).toBeEnabled();
  expect(reply('Question').getByRole('button', copy)).toBeEnabled();
  expect(reply('Current answer').queryByRole('group', { name: 'Message actions' })).toBeNull();
  expect(screen.getByText('Current answer').closest('article')?.querySelector('time')).toBeNull();
  rerender(draw({ ...conversation, activeRunId: undefined, turnOutcomes: { 2: 'completed' } }));
  expect(reply('Current answer').getByRole('button', copy)).toBeEnabled();
  expect(
    screen.getByText('Current answer').closest('article')?.querySelector('time'),
  ).not.toBeNull();
});
