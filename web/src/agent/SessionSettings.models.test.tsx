import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { agentClient } from '../test/agent';
import { SessionSettings } from './SessionSettings';

const sol = { id: 'gpt-6.2-sol', label: 'GPT-6.2 (Sol)', available: true };
const astra = { id: 'gpt-6.2-astra', label: 'GPT-6.2 (Astra)', available: true };
const models = [{ id: 'gpt-6', label: 'GPT-6', available: true }, sol, astra];

it.each([
  { previous: '', label: 'Provider default', next: sol },
  { previous: 'gpt-6', label: 'GPT-6', next: astra },
])('shows $label and applies the exact $next.id choice', async ({ previous, label, next }) => {
  const user = userEvent.setup();
  const settings = {
    model: previous,
    reasoning_effort: 'high',
    permission_mode: 'autonomous',
  } as const;
  const nextSettings = { ...settings, model: next.id };
  const update = vi.fn().mockResolvedValue(nextSettings);
  const client = agentClient({
    readAgentModels: async () => models,
    readAgentSettings: async () => settings,
    updateAgentSettings: update,
  });
  render(
    <CmaClientProvider client={client}>
      <SessionSettings agentId="agent-one" active runtimeReady />
    </CmaClientProvider>,
  );

  const summary = await screen.findByRole('button', { name: /^Agent settings:/ });
  await user.click(summary);
  const chip = await screen.findByRole('button', {
    name: `Model and reasoning effort: ${label}, High`,
  });
  expect(summary).toHaveTextContent(`${label} · High`);
  expect(chip).not.toHaveAttribute('aria-controls');
  await user.click(chip);
  const card = screen.getByRole('dialog', { name: 'Model and reasoning effort' });
  expect(card.id).not.toBe('');
  expect(chip).toHaveAttribute('aria-controls', card.id);
  expect(document.getElementById(card.id)).toBe(card);
  await user.click(within(card).getByRole('button', { name: 'Model' }));
  const menu = await screen.findByRole('menu', { name: 'Model' });
  const selected = within(menu).getByRole('menuitemradio', { checked: true });
  expect(selected).toHaveAccessibleName(previous === '' ? /^Provider default\b/ : label);
  expect(selected).toHaveAttribute('aria-disabled', previous === '' ? 'true' : 'false');
  for (const option of [sol, astra]) {
    expect(within(menu).getByRole('menuitemradio', { name: option.label })).toBeEnabled();
  }
  expect(update).not.toHaveBeenCalled();
  await user.click(within(menu).getByRole('menuitemradio', { name: next.label }));
  await user.click(screen.getByRole('button', { name: 'Apply settings' }));
  expect(await screen.findByText('Settings applied to this Agent.')).toBeVisible();
  expect(update).toHaveBeenCalledExactlyOnceWith('agent-one', nextSettings, expect.any(Object));
  expect(summary).toHaveTextContent(`${next.label} · High`);
});
