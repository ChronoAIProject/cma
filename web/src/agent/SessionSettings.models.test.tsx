import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { agentClient } from '../test/agent';
import { chooseOptionValue } from '../test/select';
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

it('preserves a model proposal and its label while the catalog refreshes after a turn', async () => {
  const user = userEvent.setup();
  const saved = {
    model: 'gpt-6',
    reasoning_effort: 'high',
    permission_mode: 'autonomous',
  } as const;
  const next = { ...saved, model: astra.id, reasoning_effort: 'medium' };
  let finishRefresh!: (value: typeof models) => void;
  const readModels = vi
    .fn()
    .mockResolvedValueOnce(models)
    .mockResolvedValueOnce(models)
    .mockImplementation(
      () =>
        new Promise<typeof models>((resolve) => {
          finishRefresh = resolve;
        }),
    );
  const update = vi.fn().mockResolvedValue(next);
  const client = agentClient({
    readAgentModels: readModels,
    readAgentSettings: async () => saved,
    updateAgentSettings: update,
  });
  const draw = (busy = false) => (
    <CmaClientProvider client={client}>
      <SessionSettings
        agentId="agent-one"
        active
        runtimeReady
        applyBlockedBy={busy ? 'turn' : undefined}
      />
    </CmaClientProvider>
  );
  const { rerender } = render(draw());
  await user.click(await screen.findByRole('button', { name: /^Agent settings:/ }));
  const chip = await screen.findByRole('button', {
    name: 'Model and reasoning effort: GPT-6, High',
  });
  await user.click(chip);
  const card = within(screen.getByRole('dialog', { name: 'Model and reasoning effort' }));
  await chooseOptionValue(user, card.getByRole('button', { name: 'Model' }), next.model);
  const effort = card.getByRole('slider', { name: 'Reasoning effort' });
  effort.focus();
  await user.keyboard('{ArrowLeft}');
  expect(effort).toHaveAttribute('aria-valuetext', 'Medium');

  rerender(draw(true));
  await waitFor(() => expect(readModels).toHaveBeenCalledTimes(2));
  rerender(draw());
  await waitFor(() => expect(readModels).toHaveBeenCalledTimes(3));
  const apply = screen.getByRole('button', { name: 'Apply settings' });
  expect(apply).toBeDisabled();
  expect(chip).toHaveTextContent(`${astra.label} Medium`);
  expect(chip).toHaveAccessibleName(`Model and reasoning effort: ${astra.label}, Medium`);
  expect(update).not.toHaveBeenCalled();

  await act(async () => finishRefresh(models));
  await waitFor(() => expect(apply).toBeEnabled());
  await user.click(apply);
  expect(await screen.findByText('Settings applied to this Agent.')).toBeVisible();
  expect(update).toHaveBeenCalledExactlyOnceWith('agent-one', next, expect.any(Object));
});
