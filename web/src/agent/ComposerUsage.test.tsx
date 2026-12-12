import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import type { AgentUsage } from '../api/types';
import { ComposerUsage } from './ComposerUsage';

const usage = {
  agentId: 'agent',
  throughSeq: 4,
  inputTokens: 56_000,
  outputTokens: 321,
  cachedInputTokens: 34_000,
  contextUsed: 15_400,
  contextWindow: 20_000,
  currentTurn: {
    turnSequence: 2,
    inputTokens: 29_901,
    cachedInputTokens: 13_500,
    outputTokens: 11,
  },
} satisfies AgentUsage;

const context = () => screen.getByRole('button', { name: 'Context usage' });
const tokens = () => screen.getByRole('button', { name: 'Turn token usage' });
const tooltip = () => screen.getByRole('tooltip');

it('keeps compact turn counts on the face and separates the exact details on hover', async () => {
  const user = userEvent.setup();
  render(<ComposerUsage usage={usage} />);
  expect(context()).toHaveTextContent('77%');
  expect(tokens()).toHaveTextContent('29.9k11');
  expect(tokens()).not.toHaveTextContent(/56,321|13,500/);
  expect(tokens()).toHaveAccessibleDescription(/29,901 input.*11 output.*13,500 cached input/);
  await user.hover(context());
  expect(tooltip()).toHaveTextContent('15,400 / 20,000 (77%)');
  expect(tooltip()).not.toHaveTextContent(/cached|Agent total/);
  await user.hover(tokens());
  expect(tooltip()).toHaveTextContent('29,901 input · 11 output');
  expect(tooltip()).toHaveTextContent('13,500 cached input');
  expect(tooltip()).toHaveTextContent(
    '56,321 tokens · 22,000 uncached input · 34,000 cached input · 321 output',
  );
  expect(tooltip()).not.toHaveTextContent('15,400');
});

it('keeps the same controls for missing reports, missing limits and reported zero', () => {
  const { rerender } = render(<ComposerUsage />);
  const original = context();
  expect(original).toHaveTextContent('–');
  expect(tokens()).toHaveTextContent('––');
  expect(tokens()).toHaveAccessibleDescription(/not reported/i);
  rerender(
    <ComposerUsage usage={{ ...usage, contextWindow: undefined, currentTurn: undefined }} />,
  );
  expect(original).toHaveAccessibleDescription(/15,400.*limit not reported/);
  expect(tokens()).toHaveTextContent('––');
  rerender(
    <ComposerUsage
      usage={{
        ...usage,
        contextUsed: 0,
        currentTurn: { turnSequence: 3, inputTokens: 0, outputTokens: 0 },
      }}
    />,
  );
  expect(context()).toBe(original);
  expect(original).toHaveTextContent('0%');
  expect(tokens()).toHaveTextContent('00');
  expect(tokens()).toHaveAccessibleDescription(/0 input.*0 output/);
});

it('preserves keyboard focus as counts change and closes details on Escape', async () => {
  const user = userEvent.setup();
  const { rerender } = render(<ComposerUsage usage={usage} />);
  await user.tab();
  expect(context()).toHaveFocus();
  expect(tooltip()).toHaveTextContent('Context usage');
  await user.tab();
  rerender(
    <ComposerUsage usage={{ ...usage, currentTurn: { ...usage.currentTurn, inputTokens: 18 } }} />,
  );
  expect(tokens()).toHaveFocus();
  expect(tooltip()).toHaveTextContent('18 input · 11 output');
  expect(tooltip()).toHaveTextContent('Cache split unknown');
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('tooltip')).toBeNull();
  expect(tokens()).toHaveFocus();
});

it('opens each detail independently on touch without submitting the composer', async () => {
  const user = userEvent.setup();
  render(
    <form>
      <ComposerUsage usage={usage} />
    </form>,
  );
  const tap = (target: HTMLElement) => user.pointer({ keys: '[TouchA]', target });
  expect(context()).toHaveAttribute('type', 'button');
  expect(tokens()).toHaveAttribute('type', 'button');
  await tap(context());
  expect(tooltip()).toHaveTextContent('Context usage');
  await tap(tokens());
  expect(tooltip()).toHaveTextContent('This turn');
  await tap(tokens());
  expect(screen.queryByRole('tooltip')).toBeNull();
});
