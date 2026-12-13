import { act, render, screen, waitFor, within } from '@testing-library/react';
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

  const chip = await screen.findByRole('button', { name: /^Model and reasoning effort:/ });
  expect(chip).toHaveAccessibleName(`Model and reasoning effort: ${previous || label}, High`);
  expect(within(chip).getByText(previous || label, { exact: true })).toBeVisible();
  expect(within(chip).getByText('High', { exact: true })).toBeVisible();
  expect(chip).not.toHaveAttribute('aria-controls');
  await user.click(chip);
  const card = screen.getByRole('dialog', { name: 'Model and reasoning effort' });
  expect(card.id).not.toBe('');
  expect(chip).toHaveAttribute('aria-controls', card.id);
  expect(document.getElementById(card.id)).toBe(card);
  const group = within(card).getByRole('radiogroup', { name: 'Model' });
  expect(within(card).queryByRole('button', { name: 'Model' })).toBeNull();
  await within(group).findByRole('radio', { name: sol.label });
  expect(within(group).getAllByRole('radio')).toHaveLength(
    models.length + (previous === '' ? 1 : 0),
  );
  const selected = within(group).getByRole('radio', { name: label, checked: true });
  expect(selected).toHaveAttribute('value', previous);
  if (previous === '') {
    expect(selected).toBeDisabled();
    expect(selected).toHaveAccessibleDescription('The runtime chooses the model.');
  } else {
    expect(selected).toBeEnabled();
  }
  for (const option of [sol, astra]) {
    const radio = within(group).getByRole('radio', { name: option.label });
    expect(radio).toHaveAttribute('type', 'radio');
    expect(radio).toHaveAttribute('value', option.id);
    expect(radio).toBeEnabled();
  }
  expect(update).not.toHaveBeenCalled();
  await user.click(within(group).getByRole('radio', { name: next.label }));
  expect(screen.queryByRole('button', { name: 'Apply settings' })).toBeNull();
  await waitFor(() =>
    expect(update).toHaveBeenCalledExactlyOnceWith('agent-one', nextSettings, expect.any(Object)),
  );
  expect(chip).toHaveAccessibleName(`Model and reasoning effort: ${next.label}, High`);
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
  const { rerender } = render(draw(true));
  const chip = await screen.findByRole('button', {
    name: 'Model and reasoning effort: gpt-6, High',
  });
  await user.click(chip);
  const card = within(screen.getByRole('dialog', { name: 'Model and reasoning effort' }));
  await user.click(await card.findByRole('radio', { name: astra.label }));
  const effort = card.getByRole('slider', { name: 'Reasoning effort' });
  effort.focus();
  await user.keyboard('{ArrowLeft}');
  expect(effort).toHaveAttribute('aria-valuetext', 'Medium');

  await user.keyboard('{Escape}');
  expect(chip).toHaveAccessibleName('Model and reasoning effort: GPT-6, High');
  expect(chip).toHaveTextContent('GPT-6 High');
  await user.click(chip);
  expect(screen.getByRole('radio', { name: astra.label })).toBeChecked();
  expect(screen.getByRole('slider')).toHaveAttribute('aria-valuetext', 'Medium');

  rerender(draw());
  await waitFor(() => expect(readModels).toHaveBeenCalledTimes(2));
  rerender(draw(true));
  await waitFor(() => expect(readModels).toHaveBeenCalledTimes(3));
  expect(screen.queryByRole('button', { name: 'Apply settings' })).toBeNull();
  expect(chip).toHaveTextContent(`${astra.label} Medium`);
  expect(chip).toHaveAccessibleName(`Model and reasoning effort: ${astra.label}, Medium`);
  expect(update).not.toHaveBeenCalled();

  rerender(draw());
  await waitFor(() => expect(readModels).toHaveBeenCalledTimes(4));
  await act(async () => finishRefresh(models));
  await waitFor(() =>
    expect(update).toHaveBeenCalledExactlyOnceWith('agent-one', next, expect.any(Object)),
  );
});
