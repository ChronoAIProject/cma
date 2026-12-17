import { openSettingsEditors } from '../test/settingsTestSupport';
import { fireEvent, screen } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import { PlatformSettings } from './PlatformSettings';
import {
  MAX_PAUSE_AFTER_SECONDS,
  MAX_SANDBOX_LIMIT,
  MAX_U32_LIMIT,
  MIN_PAUSE_AFTER_SECONDS,
  validateIdleThreshold,
  validateSettingsNumericFields,
} from './settingsDraft';
import { operatorClient, settings, stored } from './testFixtures';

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
    expect(client.admin.replaceSettings).toHaveBeenCalledWith(
      {
        expected_revision: 4,
        settings: {
          ...settings,
          limits: { ...settings.limits, [field]: boundary },
        },
      },
      { signal: expect.any(AbortSignal) },
    );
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
  expect(client.admin.replaceSettings).toHaveBeenCalledWith(
    {
      expected_revision: 4,
      settings: {
        ...settings,
        limits: { ...settings.limits, visitor_max_launches_per_day: 65_536 },
      },
    },
    { signal: expect.any(AbortSignal) },
  );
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

it('rejects combined idle thresholds below 60 seconds and re-enables save at 0h 1m 0s', async () => {
  const client = operatorClient();
  const user = userEvent.setup();
  client.admin.readSettings.mockResolvedValue({
    ...stored,
    settings: {
      ...settings,
      inactivity: { auto_pause_enabled: true, pause_after_seconds: 1800 },
    },
  });
  render(<PlatformSettings client={client} />);
  await openSettingsEditors();

  const hours = await screen.findByLabelText('Pause after hours', { selector: 'input' });
  const minutes = screen.getByLabelText('Pause after minutes', { selector: 'input' });
  const seconds = screen.getByLabelText('Pause after seconds', { selector: 'input' });
  const group = screen.getByRole('group', { name: 'Automatic pause idle threshold' });
  const save = screen.getByRole('button', { name: 'Save settings' });
  const form = save.closest('form')!;

  expect(save).toBeEnabled();
  for (const input of [hours, minutes, seconds])
    expect(input).toHaveAttribute('aria-invalid', 'false');

  // 0h 0m 0s -> invalid
  fireEvent.change(minutes, { target: { value: '0' } });
  const minMessage = 'Idle threshold must be at least 60 seconds (1 minute).';
  expect(screen.getByRole('alert')).toHaveTextContent(minMessage);
  expect(group).toHaveAccessibleDescription(minMessage);
  for (const input of [hours, minutes, seconds]) {
    expect(input).toHaveAttribute('aria-invalid', 'true');
    expect(input).toHaveAccessibleDescription(minMessage);
  }
  expect(save).toBeDisabled();
  fireEvent.submit(form);
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();

  // 0h 0m 59s -> still invalid
  fireEvent.change(seconds, { target: { value: '59' } });
  expect(screen.getByRole('alert')).toHaveTextContent(minMessage);
  for (const input of [hours, minutes, seconds])
    expect(input).toHaveAttribute('aria-invalid', 'true');
  expect(save).toBeDisabled();
  fireEvent.submit(form);
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();

  // 0h 1m 0s (60s) -> valid
  fireEvent.change(minutes, { target: { value: '1' } });
  fireEvent.change(seconds, { target: { value: '0' } });
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(group).not.toHaveAttribute('aria-describedby');
  for (const input of [hours, minutes, seconds]) {
    expect(input).toHaveAttribute('aria-invalid', 'false');
    expect(input).not.toHaveAttribute('aria-describedby');
  }
  expect(save).toBeEnabled();
  await user.click(save);
  await screen.findByText('Settings saved at revision 5.');
  expect(client.admin.replaceSettings).toHaveBeenCalledWith(
    {
      expected_revision: 4,
      settings: {
        ...settings,
        inactivity: { auto_pause_enabled: true, pause_after_seconds: MIN_PAUSE_AFTER_SECONDS },
      },
    },
    { signal: expect.any(AbortSignal) },
  );
});

it('rejects combined idle thresholds above 24 hours and accepts 24h 0m 0s', async () => {
  const client = operatorClient();
  const user = userEvent.setup();
  client.admin.readSettings.mockResolvedValue({
    ...stored,
    settings: {
      ...settings,
      inactivity: { auto_pause_enabled: true, pause_after_seconds: 1800 },
    },
  });
  render(<PlatformSettings client={client} />);
  await openSettingsEditors();

  const hours = await screen.findByLabelText('Pause after hours', { selector: 'input' });
  const minutes = screen.getByLabelText('Pause after minutes', { selector: 'input' });
  const seconds = screen.getByLabelText('Pause after seconds', { selector: 'input' });
  const save = screen.getByRole('button', { name: 'Save settings' });
  const form = save.closest('form')!;
  const maxMessage = 'Idle threshold must be at most 24 hours (86400 seconds).';

  // 24h 30m 0s -> invalid
  fireEvent.change(hours, { target: { value: '24' } });
  expect(screen.getByRole('alert')).toHaveTextContent(maxMessage);
  for (const input of [hours, minutes, seconds]) {
    expect(input).toHaveAttribute('aria-invalid', 'true');
    expect(input).toHaveAccessibleDescription(maxMessage);
  }
  expect(save).toBeDisabled();
  fireEvent.submit(form);
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();

  // 24h 0m 1s -> still invalid
  fireEvent.change(minutes, { target: { value: '0' } });
  fireEvent.change(seconds, { target: { value: '1' } });
  expect(screen.getByRole('alert')).toHaveTextContent(maxMessage);
  expect(save).toBeDisabled();
  fireEvent.submit(form);
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();

  // 24h 0m 0s (86400s) -> valid
  fireEvent.change(seconds, { target: { value: '0' } });
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  for (const input of [hours, minutes, seconds])
    expect(input).toHaveAttribute('aria-invalid', 'false');
  expect(save).toBeEnabled();
  await user.click(save);
  await screen.findByText('Settings saved at revision 5.');
  expect(client.admin.replaceSettings).toHaveBeenCalledWith(
    {
      expected_revision: 4,
      settings: {
        ...settings,
        inactivity: { auto_pause_enabled: true, pause_after_seconds: MAX_PAUSE_AFTER_SECONDS },
      },
    },
    { signal: expect.any(AbortSignal) },
  );
});

it('keeps save blocked when disabling auto pause with an invalid threshold until corrected', async () => {
  const client = operatorClient();
  const user = userEvent.setup();
  client.admin.readSettings.mockResolvedValue({
    ...stored,
    settings: {
      ...settings,
      inactivity: { auto_pause_enabled: true, pause_after_seconds: 900 },
    },
  });
  render(<PlatformSettings client={client} />);
  await openSettingsEditors();

  fireEvent.change(await screen.findByLabelText('Pause after minutes', { selector: 'input' }), {
    target: { value: '0' },
  });
  const save = screen.getByRole('button', { name: 'Save settings' });
  expect(save).toBeDisabled();

  await user.click(screen.getByLabelText('Enable auto pause'));
  const pauseSeconds = screen.getByLabelText('Pause after (seconds)', { selector: 'input' });
  expect(pauseSeconds).toHaveValue(0);
  expect(pauseSeconds).toHaveAttribute('aria-invalid', 'true');
  expect(save).toBeDisabled();
  fireEvent.submit(save.closest('form')!);
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();

  fireEvent.change(pauseSeconds, { target: { value: '60' } });
  expect(pauseSeconds).toHaveAttribute('aria-invalid', 'false');
  expect(save).toBeEnabled();
  await user.click(save);
  await screen.findByText('Settings saved at revision 5.');
  expect(client.admin.replaceSettings).toHaveBeenCalledWith(
    {
      expected_revision: 4,
      settings: {
        ...settings,
        inactivity: { auto_pause_enabled: false, pause_after_seconds: 60 },
      },
    },
    { signal: expect.any(AbortSignal) },
  );
});

it('validates idle threshold bounds directly', () => {
  for (const seconds of [-1, 0, 59]) {
    expect(validateIdleThreshold(seconds)).toBe(
      'Idle threshold must be at least 60 seconds (1 minute).',
    );
  }
  for (const seconds of [60, 900, 86_400]) expect(validateIdleThreshold(seconds)).toBeUndefined();
  for (const seconds of [86_401, 90_000]) {
    expect(validateIdleThreshold(seconds)).toBe(
      'Idle threshold must be at most 24 hours (86400 seconds).',
    );
  }
  for (const seconds of [Number.NaN, 60.5, Number.POSITIVE_INFINITY]) {
    expect(validateIdleThreshold(seconds)).toBe(
      'Idle threshold must be a whole number between 60 seconds and 24 hours.',
    );
  }
});
