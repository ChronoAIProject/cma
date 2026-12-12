import { fireEvent, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { renderWithQueryClient as render } from '../test/query';
import { Operations } from './Operations';
import { operatorClient, stored } from './testFixtures';
import type { ScalarDefinition } from './scalarSettings';

vi.mock('./scalarSettings', async (original) => {
  const module = await original<typeof import('./scalarSettings')>();
  const extra: ScalarDefinition = {
    id: 'sample_limit',
    label: 'Sample limit',
    description: 'Sample integer setting.',
    category: 'sandbox-limits',
    type: 'integer',
    path: ['limits', 'sample_limit'],
    minimum: 1,
    maximum: 5,
  };
  return { ...module, scalarDefinitions: [...module.scalarDefinitions, extra] };
});

it('navigates, validates and saves an additional integer from its definition alone', async () => {
  const user = userEvent.setup();
  const client = operatorClient();
  const limits = { ...stored.settings.limits, sample_limit: 2, retained_value: 7 };
  client.admin.readSettings.mockResolvedValue({
    ...stored,
    settings: { ...stored.settings, limits },
  });
  window.history.replaceState(null, '', '/operations?tab=settings&section=sandbox-limits');
  render(<Operations client={client} capabilities={['configure_platform']} />);

  const rail = screen.getByRole('navigation', { name: 'Platform settings sections' });
  await user.click(within(rail).getByRole('link', { name: 'Sample Limit' }));
  const card = await screen.findByRole('region', { name: 'Sample limit' });
  await user.click(within(card).getByRole('button', { name: 'Edit Sample limit' }));
  const input = within(card).getByRole('spinbutton', { name: 'Sample limit' });
  expect(input).toHaveValue(2);
  const save = screen.getByRole('button', { name: 'Save settings' });
  fireEvent.change(input, { target: { value: '6' } });
  expect(save).toBeDisabled();
  expect(input).toHaveAccessibleDescription('Enter a whole number from 1 to 5.');
  fireEvent.change(input, { target: { value: '4' } });
  await user.click(save);
  expect(client.admin.replaceSettings).toHaveBeenCalledWith(
    {
      expected_revision: stored.revision,
      settings: { ...stored.settings, limits: { ...limits, sample_limit: 4 } },
    },
    { signal: expect.any(AbortSignal) },
  );
});
