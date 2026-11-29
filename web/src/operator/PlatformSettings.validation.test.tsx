import { openSettingsEditors } from './settingsTestSupport';
import { fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import { PlatformSettings } from './PlatformSettings';
import { MAX_SANDBOX_LIMIT, MAX_U32_LIMIT, validateSettingsNumericFields } from './settingsDraft';
import { operatorClient, settings } from './testFixtures';

it.each([
  ['Agent log retention (days)', MAX_U32_LIMIT, ['-1', '', '1.5', '4294967296']],
  ['Sandboxes per user', MAX_SANDBOX_LIMIT, ['-1', '', '1.5', '65536', '4294967296']],
  ['Visitor Sandboxes', MAX_SANDBOX_LIMIT, ['-1', '', '1.5', '65536', '4294967296']],
  ['Visitor launches per day', MAX_U32_LIMIT, ['-1', '', '1.5', '4294967296']],
])(
  'validates %s against its live policy bounds and clears errors when corrected',
  async (label, max, invalidValues) => {
    const client = operatorClient();
    render(<PlatformSettings client={client} />);
    await openSettingsEditors();
    const input = (await screen.findByLabelText(label, { selector: 'input' })) as HTMLInputElement;
    const save = screen.getByRole('button', { name: 'Save settings' });
    const form = save.closest('form')!;
    const original = input.value;
    expect(input.min).toBe('0');
    expect(input.max).toBe(String(max));

    for (const value of invalidValues) {
      fireEvent.change(input, { target: { value } });
      expect(input.validity.valid).toBe(false);
      if (Number(value) > max) expect(input.validity.rangeOverflow).toBe(true);
      expect(input).toHaveAttribute('aria-invalid', 'true');
      expect(input).toHaveAccessibleDescription(`Enter a whole number from 0 to ${max}.`);
      expect(save).toBeDisabled();
      fireEvent.submit(form);
      expect(client.admin.replaceSettings).not.toHaveBeenCalled();
    }

    fireEvent.change(input, { target: { value: original } });
    expect(input.validity.valid).toBe(true);
    expect(input).toHaveAttribute('aria-invalid', 'false');
    expect(input).not.toHaveAttribute('aria-describedby');
    expect(save).toBeEnabled();
    await userEvent.click(save);
    await screen.findByText('Settings saved at revision 5.');
  },
);

it.each([
  ['Sandboxes per user', 'max_sandboxes_per_user'],
  ['Visitor Sandboxes', 'visitor_max_sandboxes'],
] as const)('allows saving 0 and 65535 for %s', async (label, field) => {
  for (const boundary of [0, MAX_SANDBOX_LIMIT]) {
    const client = operatorClient();
    const { unmount } = render(<PlatformSettings client={client} />);
    await openSettingsEditors();
    const input = (await screen.findByLabelText(label, { selector: 'input' })) as HTMLInputElement;
    const save = screen.getByRole('button', { name: 'Save settings' });

    fireEvent.change(input, { target: { value: String(boundary) } });
    expect(input.validity.valid).toBe(true);
    expect(input.validity.rangeOverflow).toBe(false);
    expect(input).toHaveAttribute('aria-invalid', 'false');
    expect(input).not.toHaveAttribute('aria-describedby');
    expect(save).toBeEnabled();

    await userEvent.click(save);
    await screen.findByText('Settings saved at revision 5.');
    expect(client.admin.replaceSettings).toHaveBeenCalledWith({
      expected_revision: 4,
      settings: {
        ...settings,
        limits: { ...settings.limits, [field]: boundary },
      },
    });
    unmount();
  }
});

it('keeps Visitor launches per day open above 65535 within u32 bounds', async () => {
  const client = operatorClient();
  render(<PlatformSettings client={client} />);
  await openSettingsEditors();
  const input = (await screen.findByLabelText('Visitor launches per day', {
    selector: 'input',
  })) as HTMLInputElement;
  const save = screen.getByRole('button', { name: 'Save settings' });

  fireEvent.change(input, { target: { value: '65536' } });
  expect(input.validity.valid).toBe(true);
  expect(input).toHaveAttribute('aria-invalid', 'false');
  expect(save).toBeEnabled();

  await userEvent.click(save);
  await screen.findByText('Settings saved at revision 5.');
  expect(client.admin.replaceSettings).toHaveBeenCalledWith({
    expected_revision: 4,
    settings: {
      ...settings,
      limits: { ...settings.limits, visitor_max_launches_per_day: 65_536 },
    },
  });
});

it('validates draft numeric bounds consistently with the live policy', () => {
  expect(
    validateSettingsNumericFields({
      ...settings,
      limits: {
        max_sandboxes_per_user: MAX_SANDBOX_LIMIT,
        visitor_max_sandboxes: 0,
        visitor_max_launches_per_day: MAX_U32_LIMIT,
      },
    }),
  ).toEqual({});

  expect(
    validateSettingsNumericFields({
      ...settings,
      inactivity: { ...settings.inactivity, pause_after_seconds: 59 },
      retention: { agent_log_days: MAX_U32_LIMIT + 1 },
      limits: {
        max_sandboxes_per_user: MAX_SANDBOX_LIMIT + 1,
        visitor_max_sandboxes: MAX_SANDBOX_LIMIT + 1,
        visitor_max_launches_per_day: -1,
      },
    }),
  ).toEqual({
    'inactivity.pause_after_seconds': 'Enter a whole number from 60 to 86400.',
    'retention.agent_log_days': `Enter a whole number from 0 to ${MAX_U32_LIMIT}.`,
    'limits.max_sandboxes_per_user': 'Enter a whole number from 0 to 65535.',
    'limits.visitor_max_sandboxes': 'Enter a whole number from 0 to 65535.',
    'limits.visitor_max_launches_per_day': `Enter a whole number from 0 to ${MAX_U32_LIMIT}.`,
  });
});
