import { render, screen } from '@testing-library/react';
import { expect, it } from 'vitest';
import { ConversationEmpty } from './ConversationEmpty';

it('greets a ready Agent with a decorative pixel poster above the prompt', () => {
  const { container } = render(<ConversationEmpty message="Start the conversation." />);
  expect(screen.getAllByText('Start the conversation.')).toHaveLength(1);
  expect(container.querySelector('.agent-mascot__artwork')).toHaveAttribute('aria-hidden', 'true');
  const poster = container.querySelector('.agent-mascot__poster');
  expect(poster).toHaveAttribute('src', expect.stringContaining('/ready/poster-'));
  expect(poster).toHaveAttribute('width', '96');
  expect(poster).toHaveAttribute('height', '96');
  expect(container.querySelector('.agent-mascot__sprite')).toBeNull();
});

it.each([
  ['provisioning', 'preparing'],
  ['preparing', 'preparing'],
  ['creating', 'preparing'],
  ['starting', 'preparing'],
  ['rotating', 'preparing'],
  ['active', 'ready'],
  ['working', 'working'],
  ['waiting_approval', 'question'],
  ['pausing', 'rest'],
  ['paused', 'rest'],
  ['reviving', 'preparing'],
  ['failed', 'failed'],
  ['stopped', 'rest'],
  ['stopping', 'rest'],
  ['restarting', 'preparing'],
  ['deleting', 'rest'],
  ['retiring', 'rest'],
  ['retired', 'rest'],
  ['removing', 'rest'],
  ['removed', 'rest'],
  ['deleted', 'rest'],
] as const)('shows a still %s poster', (status, action) => {
  const { container } = render(<ConversationEmpty message="No messages yet." status={status} />);
  expect(container.querySelector('.agent-mascot__poster')).toHaveAttribute(
    'src',
    expect.stringContaining(`/${action}/poster-`),
  );
  expect(container.querySelector('.agent-mascot__sprite')).toBeNull();
});
