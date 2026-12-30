import { chooseOptionValue } from '../test/select';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent, { type UserEvent } from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { agentClient } from '../test/agent';
import { SessionSettings } from './SessionSettings';
import { AgentSettingsError } from '../api/rest/agentSettings';

afterEach(() => vi.useRealTimers());

const defaults = {
  model: 'gpt-6',
  reasoning_effort: 'high',
  permission_mode: 'autonomous',
} as const;
const catalog = async () => [
  { id: 'gpt-6', label: 'GPT-6', available: true },
  { id: 'invalid', label: 'Retired model', available: true },
  { id: 'gpt-6-updated', label: 'Updated model', available: true },
];

const chip = () => screen.getByRole('button', { name: /^Model and reasoning effort/ });
const card = () => screen.getByRole('dialog', { name: 'Model and reasoning effort' });
const slider = () => within(card()).getByRole('slider', { name: 'Reasoning effort' });
const model = (name: string) => within(card()).getByRole('radio', { name });

async function openCard(user: UserEvent) {
  if (screen.queryByRole('dialog', { name: 'Model and reasoning effort' }) === null)
    await user.click(await screen.findByRole('button', { name: /^Model and reasoning effort:/ }));
  return card();
}

/** Move the effort slider to a stop with the keyboard, as a person would. */
async function chooseEffort(user: UserEvent, label: string) {
  await openCard(user);
  slider().focus();
  const stops = ['Minimal', 'Low', 'Medium', 'High', 'Very high'];
  const delta = stops.indexOf(label) - Number(slider().getAttribute('aria-valuenow'));
  await user.keyboard((delta < 0 ? '{ArrowLeft}' : '{ArrowRight}').repeat(Math.abs(delta)));
  expect(slider()).toHaveAttribute('aria-valuetext', label);
}

function draw(client: ReturnType<typeof agentClient>, busy = false) {
  return (
    <CmaClientProvider client={client}>
      <SessionSettings
        agentId="agent-one"
        active
        runtimeReady
        applyBlockedBy={busy ? 'turn' : undefined}
      />
    </CmaClientProvider>
  );
}

it('shows the retained runtime warning while keeping the saved settings editable', async () => {
  render(
    draw(
      agentClient({
        readAgentModels: catalog,
        readAgentSettings: async () => ({
          ...defaults,
          retained_choice_warning: 'model_and_effort',
        }),
        updateAgentSettings: vi.fn().mockResolvedValue(defaults),
      }),
    ),
  );
  expect(
    await screen.findByText(
      'This Agent could not use the saved model and reasoning effort. It runs with its original model. Choose another model, or restart the Agent to try again.',
    ),
  ).toBeVisible();
  expect(chip()).toBeEnabled();
  expect(chip()).toHaveAccessibleName('Model and reasoning effort: gpt-6, High');
});

it('loads actual settings and retains the same update body and key after an uncertain response', async () => {
  const user = userEvent.setup();
  const update = vi
    .fn()
    .mockRejectedValueOnce(new Error('Lost response'))
    .mockResolvedValue({ ...defaults, reasoning_effort: 'medium' });
  render(
    draw(
      agentClient({
        readAgentModels: catalog,
        readAgentSettings: async () => defaults,
        updateAgentSettings: update,
      }),
    ),
  );
  expect(
    await screen.findByRole('button', { name: 'Model and reasoning effort: gpt-6, High' }),
  ).toHaveTextContent('gpt-6 High');
  expect(screen.getByRole('button', { name: 'Permission mode' })).toHaveTextContent('Autonomous');
  expect(screen.queryByRole('button', { name: 'Apply settings' })).not.toBeInTheDocument();
  await chooseEffort(user, 'Medium');
  expect(within(card()).getByText('Medium', { selector: 'p' })).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Apply settings' })).toBeNull();
  await screen.findByText('Settings not confirmed.');
  await openCard(user);
  expect(within(card()).getByRole('radio', { checked: true })).toBeDisabled();
  expect(slider()).toHaveAttribute('aria-disabled', 'true');
  expect(screen.getByRole('button', { name: 'Permission mode' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Retry settings update' }));
  await screen.findByText('Settings applied to this Agent.');
  expect(update.mock.calls[1]?.[1]).toEqual(update.mock.calls[0]?.[1]);
  expect(update.mock.calls[1]?.[2].idempotencyKey).toBe(update.mock.calls[0]?.[2].idempotencyKey);
  await openCard(user);
  expect(await within(card()).findByRole('radio', { name: 'GPT-6' })).toBeEnabled();
});

it('does not offer an apply operation while a turn is active', async () => {
  const user = userEvent.setup();
  const update = vi.fn();
  render(
    draw(
      agentClient({
        readAgentModels: catalog,
        readAgentSettings: async () => defaults,
        updateAgentSettings: update,
      }),
      true,
    ),
  );
  await chooseEffort(user, 'Low');
  expect(screen.queryByRole('button', { name: 'Apply settings' })).toBeNull();
  expect(
    screen.getByText('Settings can be changed after the current turn finishes.'),
  ).toBeVisible();
  expect(update).not.toHaveBeenCalled();
});

it('selects the checked model without editing the confirmed settings', async () => {
  const user = userEvent.setup();
  const update = vi.fn().mockResolvedValue(defaults);
  render(
    draw(
      agentClient({
        readAgentModels: catalog,
        readAgentSettings: async () => ({ ...defaults, reasoning_effort: 'medium' }),
        updateAgentSettings: update,
      }),
    ),
  );
  await chooseEffort(user, 'High');
  await waitFor(() => expect(update).toHaveBeenCalledOnce());
  await openCard(user);
  await user.click(model('GPT-6'));
  expect(model('GPT-6')).toBeChecked();
  expect(slider()).toHaveAttribute('aria-valuetext', 'High');
  expect(screen.queryByText('Settings applied to this Agent.')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Apply settings' })).not.toBeInTheDocument();
  expect(update).toHaveBeenCalledTimes(1);
});

it('allows correction after a definitive rejection without replaying its command key', async () => {
  const user = userEvent.setup();
  const update = vi
    .fn()
    .mockRejectedValueOnce(new AgentSettingsError('Invalid model', 422))
    .mockResolvedValue({ ...defaults, model: 'gpt-6-updated' });
  render(
    draw(
      agentClient({
        readAgentModels: catalog,
        readAgentSettings: async () => defaults,
        updateAgentSettings: update,
      }),
    ),
  );
  await openCard(user);
  await user.click(await within(card()).findByRole('radio', { name: 'Retired model' }));
  expect(chip()).toHaveTextContent('Retired model High');
  await screen.findByText('The update was rejected. Check your changes, then try again.');
  await openCard(user);
  expect(await within(card()).findByRole('radio', { name: 'GPT-6' })).toBeEnabled();
  await user.click(await within(card()).findByRole('radio', { name: 'Updated model' }));
  await waitFor(() => expect(update).toHaveBeenCalledTimes(2));
  expect(screen.queryByRole('alert')).toBeNull();
  expect(update.mock.calls[1]?.[2].idempotencyKey).not.toBe(
    update.mock.calls[0]?.[2].idempotencyKey,
  );
});

it.each(['reset', 'refresh', 'conflict'] as const)(
  'keeps a rejected model selection recoverable after %s',
  async (action) => {
    const user = userEvent.setup();
    const refusal =
      action === 'conflict'
        ? new AgentSettingsError(
            'Changed',
            409,
            undefined,
            'agent_operation_in_flight',
            'stale_revision',
          )
        : new AgentSettingsError('Invalid model', 422);
    const next = { ...defaults, model: 'gpt-6-updated' };
    const update = vi.fn().mockRejectedValueOnce(refusal).mockResolvedValue(next);
    render(
      draw(
        agentClient({
          readAgentModels: catalog,
          readAgentSettings: async () => defaults,
          updateAgentSettings: update,
        }),
      ),
    );
    await openCard(user);
    await user.click(await within(card()).findByRole('radio', { name: 'Updated model' }));
    await screen.findByRole('alert');
    if (action === 'reset') {
      await user.click(within(card()).getByRole('button', { name: 'Reset to current settings' }));
      await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
      expect(chip()).toHaveTextContent('GPT-6 High');
      expect(update).toHaveBeenCalledOnce();
    } else {
      await user.keyboard('{Escape}');
      await user.click(screen.getByRole('button', { name: 'Refresh current settings' }));
      await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
      const retry = await screen.findByRole('button', { name: 'Retry settings update' });
      await user.click(retry);
      await waitFor(() => expect(update).toHaveBeenCalledTimes(2));
      expect(update.mock.calls[1]?.[1]).toEqual(next);
    }
    await waitFor(() =>
      expect(screen.queryByRole('button', { name: 'Retry settings update' })).toBeNull(),
    );
  },
);

it('waits for runtime confirmation when the server reports pending settings', async () => {
  vi.useFakeTimers();
  const read = vi
    .fn()
    .mockResolvedValueOnce({ ...defaults, pending: true })
    .mockResolvedValue({ ...defaults, pending: false });
  render(
    draw(
      agentClient({
        readAgentModels: async () => [{ id: 'gpt-6', label: 'GPT-6', available: true }],
        readAgentSettings: read,
        updateAgentSettings: vi.fn(),
      }),
    ),
  );
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(screen.getByText('Waiting for settings to be confirmed.')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Permission mode' })).toBeDisabled();
  fireEvent.click(chip());
  expect(within(card()).getByRole('radio', { checked: true })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Permission mode' })).toHaveAccessibleDescription(
    'Selected mode is Autonomous. Settings confirmation is pending.',
  );
  expect(screen.queryByText('Settings applied to this Agent.')).not.toBeInTheDocument();
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(screen.queryByText('Waiting for settings to be confirmed.')).not.toBeInTheDocument();
  expect(within(card()).getByRole('radio', { name: 'GPT-6' })).toBeEnabled();
});

it('loads the scoped model catalog, preserves an unavailable current model, and never invents choices', async () => {
  const user = userEvent.setup();
  let unavailable!: (error: Error) => void;
  const readModels = vi
    .fn()
    .mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          unavailable = reject;
        }),
    )
    .mockResolvedValue([{ id: 'available-model', label: 'Available model', available: true }]);
  render(
    draw(
      agentClient({
        readAgentModels: readModels,
        readAgentSettings: async () => defaults,
        updateAgentSettings: vi.fn(),
      }),
    ),
  );
  await openCard(user);
  await within(card()).findByText('Loading available models…');
  expect(within(card()).queryByText('Current model is not in the available catalog.')).toBeNull();
  await act(async () => unavailable(new Error('Catalog unavailable')));
  await within(card()).findByText('Catalog unavailable');
  expect(within(card()).getByRole('radio', { checked: true })).toBeDisabled();
  expect(within(card()).queryByText('Current model is not in the available catalog.')).toBeNull();
  await user.click(within(card()).getByRole('button', { name: 'Retry models' }));
  const missing = model('gpt-6');
  expect(missing).toBeDisabled();
  expect(missing).toHaveAccessibleDescription('Current model is not in the available catalog.');
  await user.click(model('Available model'));
  expect(model('Available model')).toBeChecked();
  expect(chip()).toHaveTextContent('Available model High');
});

it('distinguishes look-alike model labels and applies the selected catalog ID', async () => {
  const user = userEvent.setup();
  const saved = { ...defaults, model: 'gpt-6-astra' };
  const selected = { ...defaults, model: 'gpt-5.6-sol-preview' };
  const update = vi.fn().mockResolvedValue(selected);
  render(
    draw(
      agentClient({
        readAgentModels: async () => [
          { id: 'gpt-5.6-sol-preview', label: 'GPT-5.6 (Sol)', available: true },
          { id: 'gpt-5.6-sol', label: 'GPT-5.6 Sol', available: true },
          { id: 'gpt-6-astra', label: 'GPT-6 (Astra)', available: true },
          { id: 'gpt-6-astra-preview', label: 'GPT-6 Astra', available: true },
          { id: 'gpt-6', label: 'GPT-6', available: true },
        ],
        readAgentSettings: async () => saved,
        updateAgentSettings: update,
      }),
    ),
  );
  await openCard(user);
  expect(chip()).toHaveTextContent('GPT-6 (Astra) · gpt-6-astra High');
  expect(model('GPT-6 (Astra) · gpt-6-astra')).toBeChecked();
  expect(model('GPT-6 Astra · gpt-6-astra-preview')).toBeVisible();
  expect(model('GPT-5.6 Sol · gpt-5.6-sol')).toBeVisible();
  expect(model('GPT-6')).toBeVisible();
  await user.click(model('GPT-5.6 (Sol) · gpt-5.6-sol-preview'));
  expect(chip()).toHaveTextContent('GPT-5.6 (Sol) · gpt-5.6-sol-preview High');
  await waitFor(() => expect(update).toHaveBeenCalledOnce());
  expect(update.mock.calls[0]?.[1]).toEqual(selected);
});

it('keeps retained runtime models disabled while applying reasoning changes to the saved model', async () => {
  const user = userEvent.setup();
  const update = vi.fn().mockResolvedValue({ ...defaults, reasoning_effort: 'medium' });
  render(
    draw(
      agentClient({
        readAgentModels: async () => [
          { id: 'gpt-6', label: 'GPT-6', available: false },
          { id: 'gpt-6-astra', label: 'GPT-6 Astra', available: false },
        ],
        readAgentSettings: async () => defaults,
        updateAgentSettings: update,
      }),
    ),
  );
  await openCard(user);
  await within(card()).findByText(/Model changes are unavailable for this Agent/);
  expect(model('GPT-6')).toBeChecked();
  const unsupported = model('GPT-6 Astra');
  expect(unsupported).toBeDisabled();
  expect(unsupported).toHaveAccessibleDescription('This Agent cannot select this model yet.');
  await user.click(unsupported);
  expect(model('GPT-6')).toBeChecked();
  await user.keyboard('{Escape}');
  await chooseEffort(user, 'Medium');
  expect(screen.getByRole('button', { name: 'Permission mode' })).toBeEnabled();
  await waitFor(() => expect(update).toHaveBeenCalledOnce());
  expect(update.mock.calls[0]?.[1]).toEqual({ ...defaults, reasoning_effort: 'medium' });
});

it('refreshes capability after a turn and preserves reasoning edits when a model draft becomes unavailable', async () => {
  const user = userEvent.setup();
  const readModels = vi
    .fn()
    .mockResolvedValueOnce([{ id: 'gpt-6-astra', label: 'GPT-6 Astra', available: true }])
    .mockResolvedValue([{ id: 'gpt-6-astra', label: 'GPT-6 Astra', available: false }]);
  const update = vi.fn().mockResolvedValue({ ...defaults, reasoning_effort: 'medium' });
  const client = agentClient({
    readAgentModels: readModels,
    readAgentSettings: async () => defaults,
    updateAgentSettings: update,
  });
  const { rerender } = render(draw(client, true));
  await openCard(user);
  await user.click(await within(card()).findByRole('radio', { name: 'GPT-6 Astra' }));
  await chooseEffort(user, 'Medium');
  expect(update).not.toHaveBeenCalled();
  rerender(draw(client, false));
  await within(card()).findByText(/Model changes are unavailable for this Agent/);
  expect(model('gpt-6')).toBeChecked();
  expect(chip()).toHaveTextContent('gpt-6 Medium');
  await waitFor(() => expect(update).toHaveBeenCalledOnce());
  expect(update.mock.calls[0]?.[1]).toEqual({ ...defaults, reasoning_effort: 'medium' });
  expect(readModels.mock.calls.length).toBeGreaterThanOrEqual(2);
});

it('never saves an unconfirmed permission change with an automatic effort change', async () => {
  const user = userEvent.setup();
  const initial = { ...defaults, permission_mode: 'guarded' } as const;
  const update = vi.fn().mockResolvedValue({ ...initial, reasoning_effort: 'medium' });
  render(
    draw(
      agentClient({
        readAgentModels: catalog,
        readAgentSettings: async () => initial,
        updateAgentSettings: update,
      }),
    ),
  );
  await user.click(await screen.findByRole('button', { name: 'Permission mode' }));
  await user.click(screen.getByRole('menuitemradio', { name: 'Autonomous' }));
  await chooseEffort(user, 'Medium');
  await waitFor(() =>
    expect(update).toHaveBeenCalledExactlyOnceWith(
      'agent-one',
      { ...initial, reasoning_effort: 'medium' },
      expect.any(Object),
    ),
  );
  expect(screen.getByRole('button', { name: 'Permission mode' })).toHaveAccessibleDescription(
    /^Current mode is Guarded/,
  );
  expect(screen.getByRole('button', { name: 'Apply settings' })).toBeEnabled();
});

it('describes both permission modes before applying the selected wire value', async () => {
  const update = vi.fn().mockResolvedValue({ ...defaults, permission_mode: 'guarded' });
  render(
    draw(
      agentClient({
        readAgentModels: async () => [{ id: 'gpt-6', label: 'GPT-6', available: true }],
        readAgentSettings: async () => defaults,
        updateAgentSettings: update,
      }),
    ),
  );
  const actor = userEvent.setup();
  const permission = await screen.findByRole('button', { name: 'Permission mode' });
  expect(permission).toHaveAccessibleDescription(/^Current mode.*Autonomous/);
  await actor.click(permission);
  const options = within(screen.getByRole('menu', { name: 'Permission mode' }));
  expect(options.getAllByRole('menuitemradio')).toHaveLength(2);
  const guarded = options.getByRole('menuitemradio', { name: 'Guarded', checked: false });
  const autonomous = options.getByRole('menuitemradio', { name: 'Autonomous', checked: true });
  expect(guarded).toHaveAccessibleDescription('Asks before sensitive actions.');
  expect(autonomous).toHaveAccessibleDescription('Acts without routine approval.');
  await actor.keyboard('{Escape}');
  await chooseOptionValue(actor, permission, 'guarded');
  expect(permission).toHaveTextContent('Guarded');
  expect(permission).toHaveAccessibleDescription(
    'Current mode is Autonomous. Guarded is selected. Use Apply settings to confirm.',
  );
  expect(update).not.toHaveBeenCalled();
  await actor.click(screen.getByRole('button', { name: 'Apply settings' }));
  await screen.findByText('Settings applied to this Agent.');
  expect(permission).toHaveAccessibleDescription('Current mode is Guarded.');
  expect(update.mock.calls[0]?.[1]).toEqual({ ...defaults, permission_mode: 'guarded' });
});

it('operates the effort slider from the keyboard and announces each stop by name', async () => {
  const user = userEvent.setup();
  render(
    draw(
      agentClient({
        readAgentModels: catalog,
        readAgentSettings: async () => defaults,
        updateAgentSettings: async (_, settings) => settings,
      }),
    ),
  );
  await openCard(user);
  // Opening the card puts focus on the slider, which starts at the Agent's effort.
  expect(slider()).toHaveFocus();
  expect(slider()).toHaveAttribute('aria-valuetext', 'High');
  expect(slider()).toHaveAttribute('aria-valuenow', '3');
  expect(slider()).toHaveAttribute('aria-valuemax', '4');
  await user.keyboard('{ArrowRight}');
  expect(slider()).toHaveAttribute('aria-valuetext', 'Very high');
  await user.keyboard('{ArrowRight}');
  expect(slider()).toHaveAttribute('aria-valuetext', 'Very high');
  await user.keyboard('{Home}');
  expect(slider()).toHaveAttribute('aria-valuetext', 'Minimal');
  await user.keyboard('{ArrowLeft}');
  expect(slider()).toHaveAttribute('aria-valuetext', 'Minimal');
  await user.keyboard('{PageUp}');
  expect(slider()).toHaveAttribute('aria-valuetext', 'Low');
  await user.keyboard('{End}');
  expect(slider()).toHaveAttribute('aria-valuetext', 'Very high');
  await user.keyboard('{ArrowDown}');
  expect(slider()).toHaveAttribute('aria-valuetext', 'High');
  expect(chip()).toHaveTextContent('GPT-6 High');
  expect(screen.queryByRole('button', { name: 'Apply settings' })).not.toBeInTheDocument();
});

it('previews a drag and saves only the final stop on release', async () => {
  const user = userEvent.setup();
  const update = vi.fn().mockResolvedValue({ ...defaults, reasoning_effort: 'x_high' });
  render(
    draw(
      agentClient({
        readAgentModels: catalog,
        readAgentSettings: async () => defaults,
        updateAgentSettings: update,
      }),
    ),
  );
  await openCard(user);
  vi.spyOn(slider(), 'getBoundingClientRect').mockReturnValue(
    DOMRect.fromRect({ x: 100, y: 0, width: 200, height: 20 }),
  );
  fireEvent.pointerDown(slider(), { button: 0, clientX: 148, pointerId: 1 });
  expect(slider()).toHaveAttribute('aria-valuetext', 'Low');
  Object.defineProperty(slider(), 'hasPointerCapture', { value: () => true });
  fireEvent.pointerMove(slider(), { clientX: 400, pointerId: 1 });
  expect(slider()).toHaveAttribute('aria-valuetext', 'Very high');
  expect(update).not.toHaveBeenCalled();
  fireEvent.pointerUp(slider(), { button: 0, clientX: 400, pointerId: 1 });
  await waitFor(() =>
    expect(update).toHaveBeenCalledExactlyOnceWith(
      'agent-one',
      { ...defaults, reasoning_effort: 'x_high' },
      expect.any(Object),
    ),
  );
  expect(screen.queryByRole('button', { name: 'Apply settings' })).toBeNull();
});

it('resets model and effort to the confirmed settings, and is unavailable when they match', async () => {
  const user = userEvent.setup();
  render(
    draw(
      agentClient({
        readAgentModels: catalog,
        readAgentSettings: async () => defaults,
        updateAgentSettings: vi.fn(),
      }),
      true,
    ),
  );
  await openCard(user);
  const reset = within(card()).getByRole('button', { name: 'Reset to current settings' });
  expect(reset).toBeDisabled();
  await user.click(await within(card()).findByRole('radio', { name: 'Updated model' }));
  await chooseEffort(user, 'Low');
  expect(chip()).toHaveTextContent('Updated model Low');
  expect(reset).toBeEnabled();
  await user.click(reset);
  expect(chip()).toHaveTextContent('GPT-6 High');
  expect(reset).toBeDisabled();
  expect(screen.queryByRole('button', { name: 'Apply settings' })).not.toBeInTheDocument();
});

it('closes the dialog with one Escape from a model radio or an outside press', async () => {
  const user = userEvent.setup();
  render(
    <>
      {draw(
        agentClient({
          readAgentModels: catalog,
          readAgentSettings: async () => defaults,
          updateAgentSettings: vi.fn(),
        }),
      )}
      <p>Conversation</p>
    </>,
  );
  await openCard(user);
  expect(chip()).toHaveAttribute('aria-expanded', 'true');
  await user.click(model('GPT-6'));
  await user.keyboard('{Escape}');
  expect(
    screen.queryByRole('dialog', { name: 'Model and reasoning effort' }),
  ).not.toBeInTheDocument();
  expect(chip()).toHaveFocus();
  await user.click(chip());
  await user.click(within(card()).getByRole('slider'));
  expect(card()).toBeInTheDocument();
  await user.click(screen.getByText('Conversation'));
  expect(
    screen.queryByRole('dialog', { name: 'Model and reasoning effort' }),
  ).not.toBeInTheDocument();
});
