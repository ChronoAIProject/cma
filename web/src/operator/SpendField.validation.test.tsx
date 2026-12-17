import { fireEvent, screen } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { PlatformSpend, StoredPlatformSettings } from '@cma/client';
import { PlatformSettings } from './PlatformSettings';
import { openSettingsEditors } from '../test/settingsTestSupport';
import { cloudAmounts, ownerAmounts, platformAmounts } from './spendBudget';
import { testBudget } from '../test/spendTestFixtures';
import { operatorClient, settings, stored } from './testFixtures';

const platformPeriodFields = [
  ...Object.values(platformAmounts),
  'Period start (inclusive, UTC)',
  'Period end (exclusive, UTC)',
] as const;

const ownerPolicyFields = [...Object.values(ownerAmounts), 'Day-boundary timezone (IANA)'] as const;

function expectAllInputsConsistent() {
  for (const input of document.querySelectorAll<HTMLInputElement>('input')) {
    if (!input.validity.valid) {
      expect(input, input.getAttribute('aria-label') ?? input.name).toHaveAttribute(
        'aria-invalid',
        'true',
      );
    }
  }
}

function setupUnconfiguredSpend() {
  const client = operatorClient();
  const initial: StoredPlatformSettings = {
    ...stored,
    model_budget_writes_available: true,
    model_request_budget_writes_available: true,
    platform_spend_writes_available: true,
    settings: { ...settings, model_budget: { enabled: false, owners: [], request_models: [] } },
  };
  client.admin.readSettings.mockResolvedValue(initial);
  client.admin.replaceSettings.mockImplementation(async (body) => ({
    ...initial,
    revision: body.expected_revision + 1,
    settings: body.settings,
  }));
  return { client, user: userEvent.setup() };
}

describe('Platform Settings SpendField accessibility validation', () => {
  it('validates an edited Platform period cap before Save and clears the error without writing', async () => {
    const { client, user } = setupUnconfiguredSpend();
    render(<PlatformSettings client={client} />);

    await user.click(await screen.findByRole('button', { name: 'Edit Platform period' }));
    await user.click(screen.getByRole('button', { name: 'Configure platform period' }));

    const cap = screen.getByLabelText(platformAmounts.period_cap);
    const warning = screen.getByLabelText(platformAmounts.warning_percent);
    const save = screen.getByRole('button', { name: 'Save settings' });
    await user.type(cap, '-1');
    expect(cap).toHaveAttribute('aria-invalid', 'true');
    expect(cap).toHaveAccessibleDescription(/^Enter a whole number from 1 to /);
    expect(save).toBeDisabled();

    await user.tab();
    expect(warning).toHaveFocus();
    expect(warning).toHaveAttribute('aria-invalid', 'false');
    expect(cap).toHaveAttribute('aria-invalid', 'true');
    expect(cap).toHaveAccessibleDescription(/^Enter a whole number from 1 to /);
    expect(save).toBeDisabled();
    expect(client.admin.replaceSettings).not.toHaveBeenCalled();

    await user.clear(cap);
    await user.type(cap, '10000');
    await user.tab();
    expect(cap).toHaveAttribute('aria-invalid', 'false');
    expect(cap).not.toHaveAccessibleDescription();
    expect(save).toBeEnabled();
    expect(screen.getByText('Revision 4')).toBeInTheDocument();
    expect(client.admin.replaceSettings).not.toHaveBeenCalled();
  });

  it('marks all seven Platform period fields aria-invalid with accessible errors when submitted empty and clears them when filled', async () => {
    const { client, user } = setupUnconfiguredSpend();
    render(<PlatformSettings client={client} />);

    await user.click(await screen.findByRole('button', { name: 'Edit Platform period' }));
    await user.click(screen.getByRole('button', { name: 'Configure platform period' }));

    const inputs = platformPeriodFields.map(
      (label) => screen.getByLabelText(label) as HTMLInputElement,
    );
    for (const input of inputs) {
      expect(input).toHaveValue('');
      expect(input).toHaveAttribute('aria-required', 'true');
      expect(input).toHaveAttribute('aria-invalid', 'false');
      expect(input.validity.valid).toBe(true);
    }
    expectAllInputsConsistent();

    const save = screen.getByRole('button', { name: 'Save settings' });
    await user.click(save);

    expect(client.admin.replaceSettings).not.toHaveBeenCalled();
    expect(screen.getByText('Revision 4')).toBeInTheDocument();
    expect(screen.getByRole('alert')).toHaveTextContent(
      'Review the highlighted spend settings fields before saving.',
    );
    expect(inputs[0]).toHaveFocus();

    for (const input of inputs) {
      expect(input).toHaveAttribute('aria-invalid', 'true');
      expect(input.validity.valid).toBe(false);
      expect(input.validationMessage).not.toBe('');
      expect(input).toHaveAttribute('aria-describedby');
      expect(input).toHaveAccessibleDescription(input.validationMessage);
    }
    expectAllInputsConsistent();

    // Correcting one field clears only that field while remaining empty fields stay invalid.
    fireEvent.change(inputs[0]!, { target: { value: '10000' } });
    expect(inputs[0]).toHaveAttribute('aria-invalid', 'false');
    expect(inputs[0]!.validity.valid).toBe(true);
    expect(inputs[0]).not.toHaveAttribute('aria-describedby');
    for (const input of inputs.slice(1)) {
      expect(input).toHaveAttribute('aria-invalid', 'true');
      expect(input.validity.valid).toBe(false);
    }
    expectAllInputsConsistent();

    const validValues: readonly [string, string][] = [
      ['Warning threshold (%)', '70'],
      ['Hard-stop threshold (%)', '90'],
      ['Protected reserve for existing users (accounting units)', '500'],
      ['Unmetered-lag allowance (accounting units)', '100'],
      ['Period start (inclusive, UTC)', '2026-12-01T00:00:00Z'],
      ['Period end (exclusive, UTC)', '2027-01-01T00:00:00Z'],
    ];
    for (const [label, value] of validValues) {
      fireEvent.change(screen.getByLabelText(label), { target: { value } });
    }

    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    for (const input of inputs) {
      expect(input).toHaveAttribute('aria-invalid', 'false');
      expect(input.validity.valid).toBe(true);
      expect(input.validationMessage).toBe('');
      expect(input).not.toHaveAttribute('aria-describedby');
    }
    expectAllInputsConsistent();

    await user.click(save);
    await screen.findByText('Settings saved at revision 5.');
    expect(client.admin.replaceSettings).toHaveBeenCalledWith(
      {
        expected_revision: 4,
        settings: {
          ...settings,
          model_budget: {
            enabled: false,
            owners: [],
            request_models: [],
            platform: {
              period_cap: 10000,
              warning_percent: 70,
              stop_percent: 90,
              protected_reserve: 500,
              lag_allowance: 100,
              period_start: '2026-12-01T00:00:00Z',
              period_end: '2027-01-01T00:00:00Z',
            },
          },
        },
      },
      { signal: expect.any(AbortSignal) },
    );
  });

  it('exposes aria-invalid="true" on empty cloud metering, owner policy, override, and request model SpendFields on click submit', async () => {
    const client = operatorClient();
    const initial: StoredPlatformSettings = {
      ...stored,
      model_budget_writes_available: true,
      model_request_budget_writes_available: true,
      platform_spend_writes_available: true,
      settings: {
        ...settings,
        model_budget: {
          enabled: false,
          platform: structuredClone(testBudget.platform!),
          owners: [],
          request_models: [],
        },
      },
    };
    client.admin.readSettings.mockResolvedValue(initial);
    const user = userEvent.setup();
    render(<PlatformSettings client={client} />);
    await openSettingsEditors();

    await user.click(await screen.findByRole('button', { name: 'Configure cloud metering' }));
    await user.click(screen.getByRole('button', { name: 'Configure default owner policy' }));
    await user.click(screen.getByRole('button', { name: 'Add owner override' }));
    await user.click(screen.getByRole('button', { name: 'Add request model' }));
    expectAllInputsConsistent();

    await user.click(screen.getByRole('button', { name: 'Save settings' }));
    expect(client.admin.replaceSettings).not.toHaveBeenCalled();
    expect(screen.getByRole('alert')).toHaveTextContent(
      'Review the highlighted spend settings fields before saving.',
    );

    const expectedInvalidLabels = [
      ...Object.values(cloudAmounts),
      ...ownerPolicyFields,
      'Owner override 1: owner ID',
      ...ownerPolicyFields.map((label) => `Owner override 1: ${label}`),
      'Request model 1: model name',
      'Request model 1: input overhead (tokens)',
    ];
    for (const label of expectedInvalidLabels) {
      const input = screen.getByLabelText(label) as HTMLInputElement;
      expect(input, label).toHaveAttribute('aria-invalid', 'true');
      expect(input.validity.valid, label).toBe(false);
      expect(input, label).toHaveAccessibleDescription(input.validationMessage);
    }
    expectAllInputsConsistent();
  });

  it('keeps SpendStatus observation inputs consistent and non-blocking for unrelated Platform Settings saves', async () => {
    const { client, user } = setupUnconfiguredSpend();
    const openSpend: PlatformSpend = {
      metering_enabled: true,
      settings_revision: 4,
      levels: { warning: 800, stop: 1000, disposable: 900 },
      committed: 120,
    };
    client.admin.readSpend.mockResolvedValueOnce(openSpend);
    render(<PlatformSettings client={client} />);

    await user.click(await screen.findByRole('button', { name: 'Check platform spend' }));
    const observed = (await screen.findByLabelText(
      'Observed through (RFC 3339)',
    )) as HTMLInputElement;
    const units = screen.getByLabelText('Cloud units') as HTMLInputElement;
    expect(observed).toHaveAttribute('aria-invalid', 'false');
    expect(observed.validity.valid).toBe(true);
    expect(units).toHaveAttribute('aria-invalid', 'false');
    expect(units.validity.valid).toBe(true);
    expectAllInputsConsistent();

    // Empty observation fields inside the settings form must not block Save settings.
    await user.click(screen.getByRole('button', { name: 'Save settings' }));
    await screen.findByText('Settings saved at revision 5.');
    expect(client.admin.replaceSettings).toHaveBeenCalledTimes(1);

    // Submitting empty observation fields marks both invalid with accessible errors.
    client.admin.readSpend.mockResolvedValueOnce(openSpend);
    await user.click(screen.getByRole('button', { name: 'Check platform spend' }));
    const observedAfter = (await screen.findByLabelText(
      'Observed through (RFC 3339)',
    )) as HTMLInputElement;
    const unitsAfter = screen.getByLabelText('Cloud units') as HTMLInputElement;
    await user.click(screen.getByRole('button', { name: 'Record cloud observation' }));
    expect(client.admin.recordSpendObservation).not.toHaveBeenCalled();
    expect(observedAfter).toHaveAttribute('aria-invalid', 'true');
    expect(observedAfter.validity.valid).toBe(false);
    expect(unitsAfter).toHaveAttribute('aria-invalid', 'true');
    expect(unitsAfter.validity.valid).toBe(false);
    expectAllInputsConsistent();

    fireEvent.change(observedAfter, { target: { value: '2026-11-30T00:00:00Z' } });
    fireEvent.change(unitsAfter, { target: { value: '42' } });
    expect(observedAfter).toHaveAttribute('aria-invalid', 'false');
    expect(observedAfter.validity.valid).toBe(true);
    expect(unitsAfter).toHaveAttribute('aria-invalid', 'false');
    expect(unitsAfter.validity.valid).toBe(true);
    expectAllInputsConsistent();
  });
});
