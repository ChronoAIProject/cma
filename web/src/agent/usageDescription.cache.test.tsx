import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import type { AgentUsage } from '../api/types';
import { ContextRing } from './ContextRing';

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
  const view = render(<ContextRing usage={usage} />);
  await user.tab();
  const trigger = screen.getByRole('button', { name: 'Context usage' });
  const tooltip = screen.getByRole('tooltip');
  expect(tooltip).toHaveTextContent('1,020 200 uncached input · 800 cached input · 20 output');
  expect(tooltip).toHaveTextContent('40 uncached input · 0 cached input · 5 output');
  expect(trigger).toHaveAccessibleDescription(/200 uncached input · 800 cached input/);

  view.rerender(<ContextRing usage={{ ...usage, cachedInputTokens: undefined }} />);
  expect(tooltip).toHaveTextContent('1,020 1,000 input · 20 output · Cache split unknown');
  expect(trigger).toHaveFocus();
  await user.keyboard('{Escape}');
  expect(tooltip).not.toBeVisible();
  expect(trigger).toHaveFocus();
});

it('keeps reported totals when the cache count is outside the input subset', async () => {
  render(<ContextRing usage={{ ...usage, cachedInputTokens: 1_001 }} />);
  await userEvent.tab();
  expect(screen.getByRole('tooltip')).toHaveTextContent(
    '1,020 1,000 input · 20 output · Cache split unknown',
  );
});
