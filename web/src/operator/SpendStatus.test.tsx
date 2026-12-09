import { act, cleanup, fireEvent, screen } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import { ApiError, type PlatformSpend } from '@cma/client';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import { SpendStatus } from './SpendStatus';
import { operatorClient } from './testFixtures';

const open: PlatformSpend = {
  metering_enabled: true,
  settings_revision: 4,
  levels: { warning: 800, stop: 1000, disposable: 900 },
  committed: 120,
  ledger: {
    period_start: '2026-11-01T00:00:00Z',
    period_end: '2026-12-01T00:00:00Z',
    settings_revision: 4,
    spent: 100,
    reserved: 20,
    adjustments: 0,
    cloud: {
      observed_through: '2026-11-20T00:00:00Z',
      units: 40,
      recorded_at: '2026-11-20T00:05:00Z',
      settings_revision: 4,
    },
    closures: [],
  },
};

const closed: PlatformSpend = {
  ...open,
  ledger: {
    ...open.ledger!,
    cloud: undefined,
    closures: [
      {
        reason: 'metering_unavailable',
        since: '2026-11-21T00:00:00Z',
        settings_revision: 4,
        committed_at_entry: 120,
      },
      {
        reason: 'spend_warning',
        since: '2026-11-19T00:00:00Z',
        settings_revision: 4,
        committed_at_entry: 800,
      },
    ],
  },
};

async function check(spend: PlatformSpend) {
  const client = operatorClient();
  client.admin.readSpend.mockResolvedValueOnce(spend);
  const user = userEvent.setup();
  render(<SpendStatus client={client} disabled={false} />);
  await user.click(screen.getByRole('button', { name: 'Check platform spend' }));
  return { client, user };
}

function enterObservation(observedThrough: string, units = '55') {
  fireEvent.change(screen.getByLabelText('Observed through (RFC 3339)'), {
    target: { value: observedThrough },
  });
  fireEvent.change(screen.getByLabelText('Cloud units'), { target: { value: units } });
}

it.each([
  '2025-02-29T12:00:00Z',
  '2026-04-31T12:00:00Z',
  '1900-02-29T12:00:00Z',
  '2026-13-01T12:00:00Z',
  '2026-00-01T12:00:00Z',
  '2026-01-32T12:00:00Z',
  '2026-01-00T12:00:00Z',
  '2026-11-21T24:00:00Z',
  '2026-11-21T12:60:00Z',
  '2026-11-21T12:00:61Z',
  '2025-02-29T00:30:00+01:00',
  '2026-04-31T23:30:00-02:00',
  '2026-11-21T24:00:00+08:00',
  '2026-11-21T12:00:00+24:00',
  '2026-11-21T12:00:00+01:60',
  '2026-11-21T12:00:00',
])('rejects invalid observation timestamp %s before writing (#5882)', async (timestamp) => {
  const { client, user } = await check(open);
  client.admin.recordSpendObservation.mockResolvedValue(open);
  enterObservation(timestamp);

  await user.click(screen.getByRole('button', { name: 'Record cloud observation' }));

  expect(client.admin.recordSpendObservation).not.toHaveBeenCalled();
  expect(screen.getByText(/Enter an RFC 3339 time/)).toBeVisible();
  expect(screen.getByLabelText('Observed through (RFC 3339)')).toBeInvalid();
  expect(screen.getByLabelText('Observed through (RFC 3339)')).toHaveValue(timestamp);
  expect(screen.getByLabelText('Cloud units')).toHaveValue('55');
});

it.each([
  '2024-02-29T23:59:59Z',
  '2000-02-29T12:00:00Z',
  '2026-04-30T12:00:00Z',
  '2024-02-29T00:30:00+01:00',
  '2024-02-29T23:30:00-02:00',
  '2026-12-31T23:59:59.123456789-05:30',
  '2026-11-21T12:00:00+08:00',
  '2026-11-21T12:00:00+00:00',
  '2026-11-21T12:00:00-00:00',
])('records valid observation timestamp %s unchanged (#5882)', async (timestamp) => {
  const { client, user } = await check(open);
  client.admin.recordSpendObservation.mockResolvedValue(open);
  enterObservation(timestamp);

  await user.click(screen.getByRole('button', { name: 'Record cloud observation' }));

  expect(client.admin.recordSpendObservation).toHaveBeenCalledExactlyOnceWith({
    source: 'cloud',
    observed_through: timestamp,
    units: 55,
  });
  expect(screen.getByText('Cloud observation recorded.')).toBeVisible();
  expect(screen.getByLabelText('Observed through (RFC 3339)')).toHaveValue('');
  expect(screen.getByLabelText('Cloud units')).toHaveValue('');
});

it.each([
  ['', '9', /Enter an RFC 3339 time/],
  ['2026-11-22T00:00:00Z', '4.5', /Enter a whole number of accounting units/],
])(
  'clears previous success when validation rejects %s / %s (#5893)',
  async (time, units, error) => {
    const { client, user } = await check(open);
    client.admin.recordSpendObservation.mockResolvedValue(open);
    enterObservation('2026-11-21T00:00:00Z');
    await user.click(screen.getByRole('button', { name: 'Record cloud observation' }));
    expect(screen.getByText('Cloud observation recorded.')).toBeVisible();

    enterObservation(time, units);
    await user.click(screen.getByRole('button', { name: 'Record cloud observation' }));

    expect(screen.getByText(error)).toBeVisible();
    expect(screen.queryByText('Cloud observation recorded.')).not.toBeInTheDocument();
    expect(client.admin.recordSpendObservation).toHaveBeenCalledTimes(1);
    expect(screen.getByLabelText('Observed through (RFC 3339)')).toHaveValue(time);
    expect(screen.getByLabelText('Cloud units')).toHaveValue(units);

    enterObservation('2026-11-22T00:00:00Z', '9');
    expect(screen.queryByText(error)).not.toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Record cloud observation' }));
    expect(client.admin.recordSpendObservation).toHaveBeenCalledTimes(2);
    expect(screen.getByText('Cloud observation recorded.')).toBeVisible();
  },
);

it('clears previous success while the next observation is pending and after server rejection (#5893)', async () => {
  const { client, user } = await check(open);
  client.admin.recordSpendObservation.mockResolvedValueOnce(open);
  enterObservation('2026-11-21T00:00:00Z');
  await user.click(screen.getByRole('button', { name: 'Record cloud observation' }));
  expect(screen.getByText('Cloud observation recorded.')).toBeVisible();

  let reject!: (error: unknown) => void;
  client.admin.recordSpendObservation.mockImplementationOnce(
    () =>
      new Promise((_, fail) => {
        reject = fail;
      }),
  );
  enterObservation('2026-11-22T00:00:00Z', '9');
  await user.click(screen.getByRole('button', { name: 'Record cloud observation' }));
  expect(screen.getByRole('status')).toHaveTextContent('Recording cloud observation…');
  expect(screen.queryByText('Cloud observation recorded.')).not.toBeInTheDocument();

  await act(async () => reject(new ApiError(422, 'Invalid', 'invalid_request')));
  expect(screen.getByRole('alert')).toHaveTextContent('The observation was refused.');
  expect(screen.queryByText('Cloud observation recorded.')).not.toBeInTheDocument();
  expect(client.admin.recordSpendObservation).toHaveBeenCalledTimes(2);
  expect(screen.getByLabelText('Observed through (RFC 3339)')).toHaveValue('2026-11-22T00:00:00Z');
  expect(screen.getByLabelText('Cloud units')).toHaveValue('9');
});

it('distinguishes metering that is not enabled from an unavailable enabled period (#4955)', async () => {
  const { client } = await check({ metering_enabled: false, settings_revision: 1 });
  const status = screen.getByRole('status');
  expect(status).toHaveTextContent(
    'Platform spend metering is not enabled. Configure Platform period and Cloud metering to enable it.',
  );
  expect(status).not.toHaveTextContent(/in the platform period/i);
  expect(screen.getByRole('link', { name: 'Platform period' })).toHaveAttribute(
    'href',
    '#setting-platform_period',
  );
  expect(screen.getByRole('link', { name: 'Cloud metering' })).toHaveAttribute(
    'href',
    '#setting-cloud_metering',
  );
  expect(screen.queryByText(/Metering unavailable/)).not.toBeInTheDocument();
  expect(
    screen.queryByRole('button', { name: 'Record cloud observation' }),
  ).not.toBeInTheDocument();
  expect(client.admin.recordSpendObservation).not.toHaveBeenCalled();
});

it('shows an open period with its levels, commitment and latest cloud observation', async () => {
  await check(open);
  await screen.findByText('Platform spend is open. New spend commitments are admitted.');
  expect(screen.getByText('Warning level').nextSibling).toHaveTextContent('800');
  expect(screen.getByText('Stop level').nextSibling).toHaveTextContent('1000');
  expect(screen.getByText('Disposable level').nextSibling).toHaveTextContent('900');
  expect(screen.getByText('Committed').nextSibling).toHaveTextContent('120');
  expect(screen.getByText('Latest cloud observation').nextSibling).toHaveTextContent(
    /40 units through/,
  );
});

it('lists every closure with its start and reports a missing cloud observation', async () => {
  await check(closed);
  await screen.findByText('Platform spend is closed to new commitments.');
  expect(screen.getByText(/Metering unavailable since/)).toBeInTheDocument();
  expect(screen.getByText(/Spend warning since/)).toBeInTheDocument();
  expect(screen.getByText('None recorded in this period')).toBeInTheDocument();
});

it('validates and records a cloud observation, then shows the returned state', async () => {
  const { client, user } = await check(open);
  await screen.findByRole('button', { name: 'Record cloud observation' });
  await user.type(screen.getByLabelText('Observed through (RFC 3339)'), '2026-11-21');
  await user.type(screen.getByLabelText('Cloud units'), '4.5');
  await user.click(screen.getByRole('button', { name: 'Record cloud observation' }));
  expect(screen.getByText(/Enter an RFC 3339 time/)).toBeInTheDocument();
  expect(screen.getByText('Enter a whole number of accounting units.')).toBeInTheDocument();
  expect(client.admin.recordSpendObservation).not.toHaveBeenCalled();

  client.admin.recordSpendObservation.mockResolvedValueOnce(closed);
  await user.clear(screen.getByLabelText('Observed through (RFC 3339)'));
  await user.type(screen.getByLabelText('Observed through (RFC 3339)'), '2026-11-21T00:00:00Z');
  await user.clear(screen.getByLabelText('Cloud units'));
  await user.type(screen.getByLabelText('Cloud units'), '55');
  await user.click(screen.getByRole('button', { name: 'Record cloud observation' }));
  await screen.findByText('Cloud observation recorded.');
  expect(client.admin.recordSpendObservation).toHaveBeenCalledWith({
    source: 'cloud',
    observed_through: '2026-11-21T00:00:00Z',
    units: 55,
  });
  expect(screen.getByText('Platform spend is closed to new commitments.')).toBeInTheDocument();
  expect(screen.getByLabelText('Cloud units')).toHaveValue('');
});

it('explains a refused observation and keeps the entry without retrying', async () => {
  const { client, user } = await check(open);
  client.admin.recordSpendObservation.mockRejectedValueOnce(
    new ApiError(422, 'Invalid', 'invalid_request'),
  );
  await user.type(
    await screen.findByLabelText('Observed through (RFC 3339)'),
    '2026-11-21T00:00:00Z',
  );
  await user.type(screen.getByLabelText('Cloud units'), '55');
  await user.click(screen.getByRole('button', { name: 'Record cloud observation' }));
  await screen.findByText(/a different observation for the same time may already exist/);
  expect(client.admin.recordSpendObservation).toHaveBeenCalledTimes(1);
  expect(screen.getByLabelText('Cloud units')).toHaveValue('55');
  expect(
    screen.getByText('Platform spend is open. New spend commitments are admitted.'),
  ).toBeInTheDocument();
});

it('keeps a cloud observation draft when a concurrent spend check holds the request slot', async () => {
  const { client, user } = await check(open);
  await user.type(
    await screen.findByLabelText('Observed through (RFC 3339)'),
    '2026-11-21T00:00:00Z',
  );
  const units = screen.getByLabelText('Cloud units');
  await user.type(units, '55');
  let finish!: (value: PlatformSpend) => void;
  client.admin.readSpend.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const checkButton = screen.getByRole('button', { name: 'Check platform spend' });
  const recordButton = screen.getByRole('button', { name: 'Record cloud observation' });

  act(() => {
    fireEvent.click(checkButton);
    fireEvent.click(recordButton);
  });
  expect(recordButton).toHaveAttribute('aria-disabled', 'true');
  expect(client.admin.readSpend).toHaveBeenCalledTimes(2);
  expect(client.admin.recordSpendObservation).not.toHaveBeenCalled();
  await act(async () => finish(open));
  expect(recordButton).not.toHaveAttribute('aria-disabled');
  expect(units).toHaveValue('55');
});

it('reports unavailable writes and unavailable platform spend as retained entries', async () => {
  for (const code of ['model_budget_writes_unavailable', 'platform_spend_unavailable']) {
    const { client, user } = await check(open);
    client.admin.recordSpendObservation.mockRejectedValueOnce(
      new ApiError(503, 'Unavailable', code),
    );
    await user.type(
      await screen.findByLabelText('Observed through (RFC 3339)'),
      '2026-11-21T00:00:00Z',
    );
    await user.type(screen.getByLabelText('Cloud units'), '7');
    await user.click(screen.getByRole('button', { name: 'Record cloud observation' }));
    await screen.findByText(/Your entry has been retained/);
    expect(screen.getByText(code)).toBeInTheDocument();
    expect(screen.getByLabelText('Cloud units')).toHaveValue('7');
    expect(client.admin.recordSpendObservation).toHaveBeenCalledTimes(1);
    cleanup();
  }
});

it('keeps focus on Check platform spend and announces loading and settled status in a persistent polite live region (#4930)', async () => {
  const client = operatorClient();
  let finishFirst!: (value: PlatformSpend) => void;
  let finishSecond!: (value: PlatformSpend) => void;
  client.admin.readSpend
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishFirst = resolve;
        }),
    )
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishSecond = resolve;
        }),
    );

  render(<SpendStatus client={client} disabled={false} />);
  const liveRegion = screen.getByRole('status');
  expect(liveRegion).toHaveAttribute('aria-live', 'polite');
  expect(liveRegion).toHaveAttribute('aria-atomic', 'true');
  expect(liveRegion).toHaveTextContent('');

  const checkButton = screen.getByRole('button', { name: 'Check platform spend' });
  checkButton.focus();
  expect(checkButton).toHaveFocus();

  fireEvent.click(checkButton);
  expect(checkButton).toHaveAttribute('aria-disabled', 'true');
  expect(checkButton).toHaveFocus();
  expect(screen.getByRole('status')).toBe(liveRegion);
  expect(liveRegion).toHaveTextContent('Checking platform spend…');

  await act(async () => finishFirst({ metering_enabled: false, settings_revision: 1 }));
  expect(screen.getByRole('status')).toBe(liveRegion);
  expect(liveRegion).toHaveTextContent(
    'Platform spend metering is not enabled. Configure Platform period and Cloud metering to enable it.',
  );
  expect(checkButton).not.toHaveAttribute('aria-disabled');
  expect(checkButton).toHaveFocus();

  // Second check transitions back through Checking… -> settled on the same live region node.
  fireEvent.click(checkButton);
  expect(liveRegion).toHaveTextContent('Checking platform spend…');

  await act(async () => finishSecond(open));
  expect(screen.getByRole('status')).toBe(liveRegion);
  expect(liveRegion).toHaveTextContent(
    'Platform spend is open. New spend commitments are admitted.',
  );
  expect(checkButton).toHaveFocus();
});

it('clears loading status on error and restores focus to Check platform spend without hijacking user focus (#4930)', async () => {
  const client = operatorClient();
  let rejectFirst!: (reason: unknown) => void;
  let rejectSecond!: (reason: unknown) => void;
  client.admin.readSpend
    .mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          rejectFirst = reject;
        }),
    )
    .mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          rejectSecond = reject;
        }),
    );

  render(
    <>
      <SpendStatus client={client} disabled={false} />
      <button type="button">Other control</button>
    </>,
  );

  const liveRegion = screen.getByRole('status');
  const checkButton = screen.getByRole('button', { name: 'Check platform spend' });
  const otherButton = screen.getByRole('button', { name: 'Other control' });

  checkButton.focus();
  fireEvent.click(checkButton);
  expect(liveRegion).toHaveTextContent('Checking platform spend…');

  await act(async () => rejectFirst(new Error('offline')));
  expect(liveRegion).toHaveTextContent('');
  expect(screen.getByRole('alert')).toHaveTextContent(/operation could not be confirmed/);
  expect(checkButton).toHaveFocus();

  fireEvent.click(checkButton);
  otherButton.focus();
  await act(async () => rejectSecond(new Error('offline')));
  expect(otherButton).toHaveFocus();
});
