import { act, fireEvent, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import type { StoredPlatformSettings } from '@cma/client';
import { renderWithQueryClient as render } from '../test/query';
import { PlatformSettings } from './PlatformSettings';
import { operatorClient, settings, stored } from './testFixtures';
import { testBudget } from '../test/spendTestFixtures';

it('preserves an unsubmitted cloud observation when saving a budget revision (#5916)', async () => {
  const client = operatorClient();
  const initial: StoredPlatformSettings = {
    ...stored,
    model_budget_writes_available: true,
    model_request_budget_writes_available: true,
    platform_spend_writes_available: true,
    settings: { ...settings, model_budget: structuredClone(testBudget) },
  };
  client.admin.readSettings.mockResolvedValue(initial);
  client.admin.readSpend.mockResolvedValue({ metering_enabled: true, settings_revision: 4 });
  let finish!: (value: StoredPlatformSettings) => void;
  client.admin.replaceSettings.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const user = userEvent.setup();
  render(<PlatformSettings client={client} />);
  await user.click(await screen.findByRole('button', { name: 'Check platform spend' }));
  fireEvent.change(screen.getByLabelText('Observed through (RFC 3339)'), {
    target: { value: '2026-11-21T12:00:00+08:00' },
  });
  fireEvent.change(screen.getByLabelText('Cloud units'), { target: { value: '66' } });

  await user.click(screen.getByRole('button', { name: 'Edit Default owner policy' }));
  fireEvent.change(screen.getByLabelText('Per-turn cap (accounting units)'), {
    target: { value: '125' },
  });
  await user.click(screen.getByRole('button', { name: 'Save settings' }));
  const savedSettings = {
    ...initial.settings,
    model_budget: {
      ...testBudget,
      default_policy: { ...testBudget.default_policy!, turn_limit: 125 },
    },
  };
  expect(client.admin.replaceSettings).toHaveBeenCalledExactlyOnceWith(
    { expected_revision: 4, settings: savedSettings },
    { signal: expect.any(AbortSignal) },
  );
  expect(screen.getByLabelText('Observed through (RFC 3339)')).toBeDisabled();
  expect(screen.getByLabelText('Cloud units')).toBeDisabled();
  expect(client.admin.recordSpendObservation).not.toHaveBeenCalled();

  await act(async () => finish({ ...initial, revision: 5, settings: savedSettings }));
  expect(screen.getByText('Settings saved at revision 5.')).toBeVisible();
  client.admin.readSpend.mockResolvedValue({ metering_enabled: true, settings_revision: 5 });
  await user.click(screen.getByRole('button', { name: 'Check platform spend' }));

  expect(screen.getByLabelText('Observed through (RFC 3339)')).toHaveValue(
    '2026-11-21T12:00:00+08:00',
  );
  expect(screen.getByLabelText('Cloud units')).toHaveValue('66');
  expect(screen.getByLabelText('Cloud units')).toBeEnabled();
  expect(client.admin.recordSpendObservation).not.toHaveBeenCalled();

  client.admin.recordSpendObservation.mockResolvedValue({
    metering_enabled: true,
    settings_revision: 5,
  });
  await user.click(screen.getByRole('button', { name: 'Record cloud observation' }));
  expect(client.admin.recordSpendObservation).toHaveBeenCalledExactlyOnceWith({
    source: 'cloud',
    observed_through: '2026-11-21T12:00:00+08:00',
    units: 66,
  });
  expect(screen.getByText('Cloud observation recorded.')).toBeVisible();
  expect(screen.getByLabelText('Observed through (RFC 3339)')).toHaveValue('');
  expect(screen.getByLabelText('Cloud units')).toHaveValue('');
});
