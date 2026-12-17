import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { FormEvent } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import type { AgentUsage } from '../api/types';
import { ComposerUsage } from './ComposerUsage';
import * as usageDescription from './usageDescription';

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

const context = () => screen.getByRole('button', { name: /^Context usage:/ });
const details = () => screen.getByRole('dialog', { name: 'Composer usage' });

afterEach(() => vi.restoreAllMocks());

it('only formats the usage rows when displayed values change', () => {
  const summary = vi.spyOn(usageDescription, 'usageSummary');
  const { rerender } = render(<ComposerUsage usage={usage} />);
  expect(summary).toHaveBeenCalledOnce();
  summary.mockClear();

  for (let chunk = 1; chunk <= 10; chunk++) {
    rerender(
      <ComposerUsage
        usage={{
          ...usage,
          throughSeq: usage.throughSeq + chunk,
          currentTurn: { ...usage.currentTurn },
        }}
      />,
    );
  }
  expect(context()).toHaveAttribute('aria-expanded', 'false');
  expect(summary).not.toHaveBeenCalled();

  rerender(
    <ComposerUsage
      usage={{
        ...usage,
        contextUsed: 16_000,
        outputTokens: 330,
        currentTurn: { ...usage.currentTurn, outputTokens: 20 },
      }}
    />,
  );
  expect(summary).toHaveBeenCalledOnce();
  expect(context()).toHaveAccessibleName('Context usage: 80%');
  expect(context()).toHaveAccessibleDescription(/29,901 input · 20 output/);
  expect(context()).toHaveAccessibleDescription(/56,330 tokens/);
});

it('keeps one context ring and reports exact counts together on hover', async () => {
  const user = userEvent.setup();
  render(<ComposerUsage usage={usage} />);
  expect(screen.getAllByRole('button')).toHaveLength(1);
  const ring = screen.getByRole('button', { name: 'Context usage: 77%' });
  expect(ring).toHaveTextContent('77%');
  await user.hover(ring);
  const details = await screen.findByRole('dialog', { name: 'Composer usage' });
  expect(details).toHaveTextContent('15,400 / 20,000 (77%)');
  expect(details).toHaveTextContent('29,901 input · 11 output');
  expect(details).toHaveTextContent('13,500 cached input');
  expect(details).toHaveTextContent(
    '56,321 tokens · 22,000 uncached input · 34,000 cached input · 321 output',
  );
});

it('distinguishes missing reports, missing limits, and reported zero', () => {
  const { rerender } = render(<ComposerUsage />);
  const original = context();
  expect(original).toHaveTextContent('–');
  expect(original).toHaveAccessibleName('Context usage: not reported');
  expect(original).toHaveAccessibleDescription(
    /Context not reported.*This turn not reported.*Agent total not reported/i,
  );
  rerender(
    <ComposerUsage usage={{ ...usage, contextWindow: undefined, currentTurn: undefined }} />,
  );
  expect(original).toHaveAccessibleDescription(/15,400.*limit not reported/i);
  expect(original).toHaveAccessibleDescription(/This turn not reported/i);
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
  expect(original).toHaveAccessibleName('Context usage: 0%');
  expect(original).toHaveAccessibleDescription(/0 input.*0 output/);
});

it('keeps focus during usage updates and closes details on Escape', async () => {
  const user = userEvent.setup();
  const { rerender } = render(<ComposerUsage usage={usage} />);
  await user.tab();
  expect(context()).toHaveFocus();
  expect(details()).toHaveTextContent('15,400 / 20,000');
  rerender(
    <ComposerUsage usage={{ ...usage, currentTurn: { ...usage.currentTurn, inputTokens: 18 } }} />,
  );
  expect(context()).toHaveFocus();
  expect(details()).toHaveTextContent('18 input · 11 output');
  expect(details()).toHaveTextContent('Cache split unknown');
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(context()).toHaveFocus();
});

it('toggles the details by touch without submitting the composer', async () => {
  const user = userEvent.setup();
  const submit = vi.fn((event: FormEvent<HTMLFormElement>) => event.preventDefault());
  render(
    <form onSubmit={submit}>
      <ComposerUsage usage={usage} />
    </form>,
  );
  const tap = (target: HTMLElement) => user.pointer({ keys: '[TouchA]', target });
  expect(context()).toHaveAttribute('type', 'button');
  await tap(context());
  expect(details()).toHaveTextContent('This turn');
  await tap(context());
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(submit).not.toHaveBeenCalled();
});
