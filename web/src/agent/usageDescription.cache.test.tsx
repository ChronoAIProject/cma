import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import type { AgentUsage } from '../api/types';
import { ComposerUsage } from './ComposerUsage';

const usage = {
  agentId: 'agent',
  throughSeq: 8,
  inputTokens: 1_000,
  cachedInputTokens: 800,
  outputTokens: 20,
  contextUsed: 700,
  currentTurn: { turnSequence: 3, inputTokens: 40, cachedInputTokens: 0, outputTokens: 5 },
} satisfies AgentUsage;

it('shows cache reads as a subset and keeps keyboard focus when a newer snapshot lacks the split', async () => {
  const user = userEvent.setup();
  const view = render(<ComposerUsage usage={usage} />);
  await user.tab();
  const trigger = screen.getByRole('button', { name: /^Context usage:/ });
  const tooltip = screen.getByRole('dialog', { name: 'Composer usage' });
  expect(tooltip).toHaveTextContent(
    '1,020 tokens · 200 uncached input · 800 cached input · 20 output',
  );
  expect(tooltip).toHaveTextContent('40 input · 5 output · 40 uncached input · 0 cached input');
  expect(trigger).toHaveAccessibleDescription(/200 uncached input · 800 cached input/);

  view.rerender(<ComposerUsage usage={{ ...usage, cachedInputTokens: undefined }} />);
  expect(tooltip).toHaveTextContent('1,020 tokens · 1,000 input · 20 output · Cache split unknown');
  expect(trigger).toHaveFocus();
  await user.keyboard('{Escape}');
  expect(tooltip).not.toBeVisible();
  expect(trigger).toHaveFocus();
});

it('keeps reported totals when the cache count is outside the input subset', async () => {
  render(<ComposerUsage usage={{ ...usage, cachedInputTokens: 1_001 }} />);
  const user = userEvent.setup();
  await user.tab();
  expect(screen.getByRole('dialog', { name: 'Composer usage' })).toHaveTextContent(
    '1,020 tokens · 1,000 input · 20 output · Cache split unknown',
  );
});
