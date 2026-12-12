import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import userEvent from '@testing-library/user-event';
import { CmaClientProvider } from '../api/context';
import { agentClient } from '../test/agent';
import { SessionSettings } from './SessionSettings';

const defaults = {
  model: 'gpt-6',
  reasoning_effort: 'high',
  permission_mode: 'autonomous',
} as const;

it('paints saved settings without a model-catalog read and cancels a closed picker read', async () => {
  const readModels = vi.fn<(id: string, options?: { signal?: AbortSignal }) => Promise<never>>(
    () => new Promise<never>(() => undefined),
  );
  const client = agentClient({
    readAgentModels: readModels,
    readAgentSettings: async () => defaults,
    updateAgentSettings: vi.fn(),
  });
  render(
    <CmaClientProvider client={client}>
      <SessionSettings agentId="agt_1" active runtimeReady />
    </CmaClientProvider>,
  );
  const chip = await screen.findByRole('button', { name: /^Model and reasoning effort:/ });
  expect(chip).toHaveTextContent('gpt-6');
  expect(readModels).not.toHaveBeenCalled();
  const permission = screen.getByRole('button', { name: 'Permission mode' });
  fireEvent.click(permission);
  expect(screen.getByRole('menu', { name: 'Permission mode' })).toBeVisible();
  expect(readModels).not.toHaveBeenCalled();
  fireEvent.click(chip);
  await waitFor(() => expect(readModels).toHaveBeenCalledOnce());
  const signal = readModels.mock.calls[0]?.[1]?.signal;
  expect(signal?.aborted).toBe(false);
  fireEvent.click(chip);
  expect(signal?.aborted).toBe(true);
});

it('offers a retry when the settings themselves cannot be read', async () => {
  const user = userEvent.setup();
  const read = vi
    .fn()
    .mockRejectedValueOnce(new Error('Settings unavailable'))
    .mockResolvedValue(defaults);
  const client = agentClient({
    readAgentModels: async () => [{ id: 'gpt-6', label: 'GPT-6', available: true }],
    readAgentSettings: read,
    updateAgentSettings: vi.fn(),
  });
  render(
    <CmaClientProvider client={client}>
      <SessionSettings agentId="agt_1" active runtimeReady />
    </CmaClientProvider>,
  );
  expect(await screen.findByRole('alert')).toHaveTextContent('Current settings could not be read.');
  expect(
    screen.queryByRole('button', { name: /^Model and reasoning effort/ }),
  ).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Retry settings' }));
  const chip = await screen.findByRole(
    'button',
    { name: /^Model and reasoning effort:/ },
    { timeout: 2500 },
  );
  expect(chip).toHaveTextContent('gpt-6 High');
  await user.click(chip);
  expect(await screen.findByRole('radio', { name: 'GPT-6', checked: true })).toBeEnabled();
});
