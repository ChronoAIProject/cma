import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import type { AgentUsage } from '../api/types';
import { ContextRing } from './ContextRing';
import { contextFraction, usageDescriptionLines } from './usageDescription';

const usage: AgentUsage = {
  agentId: 'agt_1',
  throughSeq: 4,
  inputTokens: 1200,
  outputTokens: 300,
  contextUsed: 54210,
  contextWindow: 200000,
  currentTurn: { turnSequence: 3, inputTokens: 900, outputTokens: 40 },
};

const ring = () => screen.getByRole('button', { name: 'Context usage' });

it('explains repeated context across model calls and uses only the latest context for the arc', async () => {
  const multiRequest: AgentUsage = {
    ...usage,
    inputTokens: 186070,
    outputTokens: 555,
    contextUsed: 21264,
    contextWindow: 258400,
    currentTurn: { turnSequence: 3, inputTokens: 63218, outputTokens: 256 },
  };
  const { container } = render(<ContextRing usage={multiRequest} />);
  const arc = container.querySelector('.context-ring__arc')!;
  const circumference = 2 * Math.PI * 8;
  const [drawn] = arc.getAttribute('stroke-dasharray')!.split(' ').map(Number);
  expect(drawn).toBeCloseTo((circumference * 21264) / 258400, 3);
  await userEvent.tab();
  const tooltip = screen.getByRole('tooltip');
  expect(tooltip).toBeVisible();
  expect(tooltip).toHaveTextContent('Latest context usage reported by the model provider.');
  expect(tooltip).toHaveTextContent('Each call may include earlier context again.');
  expect(tooltip).toHaveTextContent('Usage from the model calls in this turn.');
  expect(tooltip).toHaveTextContent('Billed usage is unavailable here.');
  expect(ring()).toHaveAccessibleDescription(
    /Context 21,264 \/ 258,400 \(8%\).*Total tokens 186,625 186,070 input · 555 output.*Each call may include earlier context again\..*This turn 63,218 input · 256 output.*Provider-reported input may include cache reads/,
  );
  expect(usageDescriptionLines(multiRequest).join(' ')).toContain(
    'Total tokens: 186,625 (186,070 input · 555 output · Cache split unknown). Input and output reported across all model calls for this Agent. Each call may include earlier context again.',
  );
});

it('says not reported instead of drawing zero when usage or its ceiling is missing', () => {
  const { container, rerender } = render(<ContextRing />);
  expect(container.querySelector('.context-ring__arc')).toBeNull();
  expect(ring()).toHaveAccessibleDescription(/Context not reported.*Total tokens not reported/);
  expect(usageDescriptionLines().join(' ')).toContain('Total tokens: not reported.');
  expect(usageDescriptionLines().join(' ')).toContain('Billed usage is unavailable here.');
  expect(usageDescriptionLines().join(' ')).not.toContain('This turn');
  rerender(<ContextRing usage={{ ...usage, contextWindow: undefined, currentTurn: undefined }} />);
  expect(container.querySelector('.context-ring__arc')).toBeNull();
  expect(ring()).toHaveAccessibleDescription(/^Context 54,210 Latest context usage/);
  expect(ring()).not.toHaveAccessibleDescription(/This turn/);
  expect(contextFraction({ ...usage, contextWindow: 0 })).toBeUndefined();
  expect(contextFraction({ ...usage, contextUsed: 300000 })).toBe(1);
});

it('shows the tooltip on hover and on keyboard focus, and Escape hides it without moving focus', async () => {
  const user = userEvent.setup();
  render(<ContextRing usage={usage} />);
  expect(screen.queryByRole('tooltip')).not.toBeInTheDocument();
  await user.hover(ring());
  expect(screen.getByRole('tooltip')).toBeVisible();
  await user.unhover(ring());
  expect(screen.queryByRole('tooltip')).not.toBeInTheDocument();
  await user.tab();
  expect(ring()).toHaveFocus();
  expect(screen.getByRole('tooltip')).toBeVisible();
  expect(ring()).toHaveAttribute('aria-expanded', 'true');
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('tooltip')).not.toBeInTheDocument();
  expect(ring()).toHaveFocus();
  await user.tab();
  await user.tab();
  expect(screen.getByRole('tooltip')).toBeVisible();
});

it('toggles the tooltip on touch and closes it on an outside press', async () => {
  const user = userEvent.setup();
  render(
    <>
      <ContextRing usage={usage} />
      <button type="button">Elsewhere</button>
    </>,
  );
  const tap = (target: HTMLElement) => user.pointer({ keys: '[TouchA]', target });
  expect(screen.queryByRole('tooltip')).not.toBeInTheDocument();
  await tap(ring());
  expect(screen.getByRole('tooltip')).toBeVisible();
  await tap(ring());
  expect(screen.queryByRole('tooltip')).not.toBeInTheDocument();
  await tap(ring());
  await tap(screen.getByRole('button', { name: 'Elsewhere' }));
  expect(screen.queryByRole('tooltip')).not.toBeInTheDocument();
});
